//! Five-defense symmetric Markdown ZIP archive importer mirroring
//! `transfer/markdown/zip_parse.go`.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, Mutex};

use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use kdoc_transfer::{
    ArchiveImportPreview, ImportArchiveState, ImportBlockingCode, ImportBlockingError,
    ImportImageKind, ImportImageRef, ImportLinkStats, ImportTreeNode, ImportWarning,
    ImportWarningCode, MAX_DRAWING_SCHEMA_BYTES, MAX_DRAWING_SVG_BYTES, MAX_IMPORT_IMAGES,
    MAX_IMPORT_WARNINGS, MAX_SPACE_TREE_DEPTH, NodeKind, TransferError, ZIP_BOMB_RATIO_THRESHOLD,
    clamp_title, copy_zip_entry_bounded, deterministic_doc_placeholder_id, extract_svg_dimensions,
    is_safe_kdoc_link_href, is_valid_tree_node_path, is_zip_symlink, new_import_blocking_error,
    new_import_warning, posix_path_base, posix_path_ext, read_zip_entry_bounded, sanitize_filename,
    sha256_hex, sniff_import_image_media_type, validate_drawing_schema, validate_drawing_svg,
    validate_kdoc_body,
};

use crate::parser::{parse_markdown, resolve_anchor_slug, walk_pending_links};
use crate::render_bundle::posix_path_dir;
use crate::types::{
    ImportedDrawing, MarkdownError, ParseOptions, ParsedDocument, ResolvedLocalDrawing,
    ResolvedLocalImage, ResolvedLocalImageMeta,
};

pub const DEFAULT_MAX_ZIP_MARKDOWN_ENTRY_BYTES: u64 = 20 << 20;
pub const DEFAULT_MAX_ZIP_EXPANSION_RATIO: usize = 20;
pub const DEFAULT_MAX_ZIP_FILES: usize = 40_000;
pub const DEFAULT_MAX_ZIP_DOCUMENTS: usize = 10_000;
const ZIP_IMAGE_SNIFF_PREFIX: usize = 64 << 10;

/// Configures ZIP safety limits and Space parent depth.
#[derive(Debug, Clone, Default)]
pub struct ArchiveParseOptions {
    pub max_compressed_bytes: u64,
    pub max_uncompressed_bytes: u64,
    pub max_markdown_entry_bytes: u64,
    pub max_expansion_ratio: usize,
    pub max_files: usize,
    pub max_documents: usize,
    pub max_tree_depth: usize,
    pub parent_depth: usize,
    /// When true, images are sniffed from their first 64 KiB without retaining
    /// full bytes; callers can load individual entries via `ParsedArchive::read_image_bytes`.
    pub skip_image_bytes: bool,
}

impl ArchiveParseOptions {
    fn with_defaults(&self) -> Self {
        Self {
            max_compressed_bytes: self.max_compressed_bytes,
            max_uncompressed_bytes: self.max_uncompressed_bytes,
            max_markdown_entry_bytes: if self.max_markdown_entry_bytes == 0 {
                DEFAULT_MAX_ZIP_MARKDOWN_ENTRY_BYTES
            } else {
                self.max_markdown_entry_bytes
            },
            max_expansion_ratio: if self.max_expansion_ratio == 0 {
                DEFAULT_MAX_ZIP_EXPANSION_RATIO
            } else {
                self.max_expansion_ratio
            },
            max_files: if self.max_files == 0 {
                DEFAULT_MAX_ZIP_FILES
            } else {
                self.max_files
            },
            max_documents: if self.max_documents == 0 {
                DEFAULT_MAX_ZIP_DOCUMENTS
            } else {
                self.max_documents
            },
            max_tree_depth: if self.max_tree_depth == 0 {
                MAX_SPACE_TREE_DEPTH
            } else {
                self.max_tree_depth
            },
            parent_depth: self.parent_depth,
            skip_image_bytes: self.skip_image_bytes,
        }
    }
}

/// One parsed Markdown document inside a ZIP archive.
#[derive(Debug, Clone)]
pub struct ParsedArchiveDocument {
    pub placeholder_doc_id: String,
    pub parent_doc_id: String,
    pub entry_path: String,
    pub node_path: String,
    pub title: String,
    pub depth: usize,
    pub directory_folded: bool,
    pub parsed: ParsedDocument,
}

/// One folder or document node in the parsed archive tree.
#[derive(Debug, Clone)]
pub struct ParsedArchiveNode {
    pub path: String,
    pub kind: NodeKind,
    pub title: String,
    pub depth: usize,
    pub directory_folded: bool,
    pub entry_path: String,
    pub placeholder_doc_id: String,
    pub document_count: usize,
    pub byte_size: usize,
    pub children: Vec<ParsedArchiveNode>,
}

trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

#[derive(Clone)]
struct LazyZipHandle {
    archive: Arc<Mutex<ZipArchive<Box<dyn ReadSeek>>>>,
}

impl std::fmt::Debug for LazyZipHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LazyZipHandle(..)")
    }
}

/// Complete output of parsing a Markdown ZIP archive.
#[derive(Debug, Clone)]
pub struct ParsedArchive {
    pub state: ImportArchiveState,
    pub tree: Vec<ParsedArchiveNode>,
    pub documents: HashMap<String, usize>,
    pub ordered_docs: Vec<ParsedArchiveDocument>,
    pub document_count: usize,
    pub folder_count: usize,
    pub image_count: usize,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub image_entry_paths: HashMap<String, String>,
    pub drawings: Vec<ImportedDrawing>,
    pub link_stats: ImportLinkStats,
    pub warnings: Vec<ImportWarning>,
    pub blocking_errors: Vec<ImportBlockingError>,
    pub source_sha256: String,
    pub byte_size: usize,
    pub byte_size64: u64,
    zip_handle: Option<LazyZipHandle>,
    image_zip_indices: HashMap<String, usize>,
    max_expansion_ratio: usize,
}

impl ParsedArchive {
    /// Lazily loads raw bytes of one archive-local image entry using the shared
    /// streaming ZIP handle and cached entry index (`O(1)` lookup).
    pub fn read_image_bytes(
        &self,
        placeholder_asset_id: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>, MarkdownError> {
        if let Some(raw) = self.image_bytes.get(placeholder_asset_id)
            && !raw.is_empty()
        {
            if max_bytes > 0 && (raw.len() as u64) > max_bytes {
                return Err(MarkdownError::InvalidArchive(format!(
                    "image {placeholder_asset_id:?} exceeds size limit"
                )));
            }
            return Ok(raw.clone());
        }
        let Some(entry_path) = self.image_entry_paths.get(placeholder_asset_id) else {
            return Err(MarkdownError::InvalidArchive(format!(
                "archive entry path missing for image {placeholder_asset_id:?}"
            )));
        };
        let Some(handle) = &self.zip_handle else {
            return Err(MarkdownError::InvalidArchive(format!(
                "zip handle unavailable for image {entry_path:?}"
            )));
        };
        let mut archive = handle
            .archive
            .lock()
            .map_err(|_| MarkdownError::InvalidArchive("zip handle mutex poisoned".to_string()))?;
        let mut file = if let Some(&idx) = self.image_zip_indices.get(placeholder_asset_id) {
            archive
                .by_index(idx)
                .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?
        } else {
            archive
                .by_name(entry_path)
                .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?
        };
        let ratio = if self.max_expansion_ratio == 0 {
            DEFAULT_MAX_ZIP_EXPANSION_RATIO
        } else {
            self.max_expansion_ratio
        };
        read_zip_entry_bounded(&mut file, max_bytes, ratio, ZIP_BOMB_RATIO_THRESHOLD)
            .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))
    }

    /// Converts this archive result into the domain-level `ArchiveImportPreview`.
    pub fn to_archive_import_preview(
        &self,
        preview_job_id: Option<&str>,
        expires_at: Option<&str>,
    ) -> ArchiveImportPreview {
        let (job_id, exp) = if self.state == ImportArchiveState::Ready
            && let Some(id) = preview_job_id.filter(|s| !s.is_empty())
            && let Some(at) = expires_at.filter(|s| !s.is_empty())
        {
            (Some(id.to_string()), Some(at.to_string()))
        } else {
            (None, None)
        };
        ArchiveImportPreview {
            state: self.state,
            mode: "archive".to_string(),
            format: "archive_markdown".to_string(),
            preview_job_id: job_id,
            expires_at: exp,
            document_count: self.document_count,
            folder_count: self.folder_count,
            image_count: self.image_count,
            byte_size: self.byte_size,
            source_sha256: self.source_sha256.clone(),
            link_stats: self.link_stats,
            tree: self.tree.iter().map(to_domain_tree_node).collect(),
            warnings: self.warnings.clone(),
            blocking_errors: self.blocking_errors.clone(),
        }
    }

    fn add_warning(&mut self, code: ImportWarningCode, message: &str, entry_path: &str) {
        self.append_warning(new_import_warning(code, message, entry_path));
    }

    fn append_warning(&mut self, w: ImportWarning) {
        if self.warnings.len() < MAX_IMPORT_WARNINGS {
            self.warnings.push(w);
        }
    }

    fn add_blocking(&mut self, code: ImportBlockingCode, message: &str, entry_path: &str) {
        self.state = ImportArchiveState::Blocked;
        if self.blocking_errors.len() < MAX_IMPORT_WARNINGS {
            self.blocking_errors
                .push(new_import_blocking_error(code, message, entry_path));
        }
    }
}

fn to_domain_tree_node(n: &ParsedArchiveNode) -> ImportTreeNode {
    ImportTreeNode {
        path: n.path.clone(),
        kind: n.kind,
        title: n.title.clone(),
        depth: n.depth,
        directory_folded: n.directory_folded,
        entry_path: n.entry_path.clone(),
        document_count: n.document_count,
        byte_size: n.byte_size,
        children: n.children.iter().map(to_domain_tree_node).collect(),
    }
}

/// Validates and parses an in-memory Markdown ZIP archive.
///
/// When `opts.skip_image_bytes` is `false`, the archive is parsed directly from
/// the borrowed slice with zero copy. When `true`, ownership is promoted once
/// into an `Arc<[u8]>` so `ParsedArchive::read_image_bytes` can lazily read
/// entries without duplicating the buffer.
pub fn parse_archive(
    zip_bytes: &[u8],
    opts: &ArchiveParseOptions,
) -> Result<ParsedArchive, MarkdownError> {
    if opts.skip_image_bytes {
        return parse_archive_shared(Arc::<[u8]>::from(zip_bytes), opts);
    }
    let sha = sha256_hex(zip_bytes);
    let opts_eff = opts.with_defaults();
    let size = zip_bytes.len() as u64;
    let mut archive = new_parsed_archive(sha, size, opts_eff.max_expansion_ratio);
    if check_compressed_limit(&mut archive, size, opts_eff.max_compressed_bytes) {
        return Ok(archive);
    }
    let mut zr = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| MarkdownError::InvalidArchive(format!("corrupt zip archive: {e}")))?;
    let _ = parse_archive_from_zip(&mut zr, &mut archive, size, &opts_eff)?;
    Ok(archive)
}

/// Zero-copy shared-buffer entry point for in-memory archives (ideal for WASM
/// or pre-loaded byte buffers with `skip_image_bytes = true`).
pub fn parse_archive_shared(
    zip_bytes: Arc<[u8]>,
    opts: &ArchiveParseOptions,
) -> Result<ParsedArchive, MarkdownError> {
    let sha = sha256_hex(&zip_bytes);
    let size = zip_bytes.len() as u64;
    parse_archive_reader(Cursor::new(zip_bytes), size, Some(&sha), opts)
}

/// Streams and validates a Markdown ZIP archive from a `Read + Seek + Send + 'static`
/// reader (such as a `std::fs::File` or `Cursor<Arc<[u8]>>`) without buffering
/// the archive or (when `opts.skip_image_bytes` is true) its image blobs in memory.
pub fn parse_archive_reader<R: Read + Seek + Send + 'static>(
    mut reader: R,
    size: u64,
    source_sha256: Option<&str>,
    opts: &ArchiveParseOptions,
) -> Result<ParsedArchive, MarkdownError> {
    let opts = opts.with_defaults();
    let sha = match source_sha256.filter(|s| !s.is_empty()) {
        Some(s) => s.to_string(),
        None => {
            reader
                .seek(SeekFrom::Start(0))
                .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
            let mut hasher = Sha256::new();
            let mut buf = [0u8; 32 << 10];
            loop {
                let n = reader
                    .read(&mut buf)
                    .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            reader
                .seek(SeekFrom::Start(0))
                .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
            encode_hex(&hasher.finalize())
        }
    };

    let mut archive = new_parsed_archive(sha, size, opts.max_expansion_ratio);
    if check_compressed_limit(&mut archive, size, opts.max_compressed_bytes) {
        return Ok(archive);
    }

    let boxed: Box<dyn ReadSeek> = Box::new(reader);
    let mut zr = ZipArchive::new(boxed)
        .map_err(|e| MarkdownError::InvalidArchive(format!("corrupt zip archive: {e}")))?;
    let image_zip_indices = parse_archive_from_zip(&mut zr, &mut archive, size, &opts)?;

    if opts.skip_image_bytes
        && archive.state == ImportArchiveState::Ready
        && !archive.image_entry_paths.is_empty()
    {
        archive.image_zip_indices = image_zip_indices;
        archive.zip_handle = Some(LazyZipHandle {
            archive: Arc::new(Mutex::new(zr)),
        });
    }
    Ok(archive)
}

fn new_parsed_archive(source_sha256: String, size: u64, max_expansion_ratio: usize) -> ParsedArchive {
    ParsedArchive {
        state: ImportArchiveState::Ready,
        tree: Vec::new(),
        documents: HashMap::new(),
        ordered_docs: Vec::new(),
        document_count: 0,
        folder_count: 0,
        image_count: 0,
        images: Vec::new(),
        image_bytes: HashMap::new(),
        image_entry_paths: HashMap::new(),
        drawings: Vec::new(),
        link_stats: ImportLinkStats::default(),
        warnings: Vec::new(),
        blocking_errors: Vec::new(),
        source_sha256,
        byte_size: size.min(usize::MAX as u64) as usize,
        byte_size64: size,
        zip_handle: None,
        image_zip_indices: HashMap::new(),
        max_expansion_ratio,
    }
}

fn check_compressed_limit(archive: &mut ParsedArchive, size: u64, max_compressed_bytes: u64) -> bool {
    if max_compressed_bytes > 0 && size > max_compressed_bytes {
        archive.add_blocking(
            ImportBlockingCode::ImportPayloadTooLarge,
            &format!(
                "compressed archive size {size} exceeds limit {max_compressed_bytes} bytes"
            ),
            "",
        );
        return true;
    }
    false
}

fn parse_archive_from_zip<R: Read + Seek>(
    zr: &mut ZipArchive<R>,
    archive: &mut ParsedArchive,
    size: u64,
    opts: &ArchiveParseOptions,
) -> Result<HashMap<String, usize>, MarkdownError> {

    struct ZipImageEntry {
        path: String,
        zip_index: usize,
        media_type: String,
        byte_size: usize,
        data: Vec<u8>,
    }

    let mut md_entries: HashMap<String, Vec<u8>> = HashMap::new();
    let mut md_order: Vec<String> = Vec::new();
    let mut image_entries: HashMap<String, ZipImageEntry> = HashMap::new();
    let mut image_lower: HashMap<String, String> = HashMap::new();
    let mut drawing_schema_entries: HashMap<String, Vec<u8>> = HashMap::new();
    let mut drawing_schema_lower: HashMap<String, String> = HashMap::new();
    let mut explicit_dirs: HashSet<String> = HashSet::new();
    let mut explicit_dir_order: Vec<String> = Vec::new();

    let mut total_uncompressed: u64 = 0;
    let mut non_system_files = 0usize;

    let entry_count = zr.len();
    for i in 0..entry_count {
        let mut file = zr
            .by_index(i)
            .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
        let raw_name = file.name().to_string();
        if is_zip_symlink(&file) {
            archive.add_blocking(
                ImportBlockingCode::ImportArchiveUnsafe,
                &format!("symlink entry {raw_name:?} is not allowed in archive"),
                &raw_name,
            );
            continue;
        }

        let (clean_path, is_dir, ignored, unsafe_reason) =
            inspect_zip_entry_path(&raw_name, file.is_dir());
        if let Some(reason) = unsafe_reason {
            archive.add_blocking(ImportBlockingCode::ImportArchiveUnsafe, &reason, &raw_name);
            continue;
        }
        if ignored {
            archive.add_warning(
                ImportWarningCode::SystemFileIgnored,
                &format!("ignored system or hidden archive entry {raw_name:?}"),
                &clean_path,
            );
            continue;
        }
        if is_dir {
            if !clean_path.is_empty() && explicit_dirs.insert(clean_path.clone()) {
                explicit_dir_order.push(clean_path);
            }
            continue;
        }

        non_system_files += 1;
        if non_system_files > opts.max_files {
            archive.add_blocking(
                ImportBlockingCode::ImportArchiveUnsafe,
                &format!("archive file count exceeds limit {}", opts.max_files),
                &clean_path,
            );
            return Ok(HashMap::new());
        }

        let remaining = if opts.max_uncompressed_bytes > 0 {
            Some(opts.max_uncompressed_bytes.saturating_sub(total_uncompressed))
        } else {
            None
        };

        let ext = posix_path_ext(&clean_path).to_ascii_lowercase();
        if ext == ".md" || ext == ".markdown" {
            let exists = md_entries.contains_key(&clean_path);
            if !exists && md_entries.len() >= opts.max_documents {
                archive.add_blocking(
                    ImportBlockingCode::ImportArchiveUnsafe,
                    &format!("archive document count exceeds limit {}", opts.max_documents),
                    &clean_path,
                );
                return Ok(HashMap::new());
            }
            let mut md_budget = opts.max_markdown_entry_bytes;
            let mut size_msg = format!(
                "markdown entry {clean_path:?} exceeds limit {md_budget} bytes"
            );
            if let Some(rem) = remaining
                && rem < md_budget
            {
                md_budget = rem;
                size_msg = format!(
                    "uncompressed archive size exceeds limit {} bytes",
                    opts.max_uncompressed_bytes
                );
            }
            match read_zip_entry_bounded(
                &mut file,
                md_budget,
                opts.max_expansion_ratio,
                ZIP_BOMB_RATIO_THRESHOLD,
            ) {
                Ok(data) => {
                    total_uncompressed = total_uncompressed.saturating_add(data.len() as u64);
                    if !exists {
                        md_order.push(clean_path.clone());
                    }
                    md_entries.insert(clean_path, data);
                }
                Err(err) => {
                    if record_read_failure(archive, &clean_path, err, &size_msg, opts.max_expansion_ratio) {
                        return Ok(HashMap::new());
                    }
                }
            }
        } else if clean_path.to_ascii_lowercase().ends_with(".drawing.json") {
            let mut cap_w = PrefixCaptureWriter::new(MAX_DRAWING_SCHEMA_BYTES + 1);
            let size_msg = format!(
                "uncompressed archive size exceeds limit {} bytes",
                opts.max_uncompressed_bytes
            );
            match copy_zip_entry_bounded(
                &mut cap_w,
                &mut file,
                remaining,
                opts.max_expansion_ratio,
                ZIP_BOMB_RATIO_THRESHOLD,
            ) {
                Ok(entry_size) => {
                    total_uncompressed = total_uncompressed.saturating_add(entry_size);
                    if entry_size > MAX_DRAWING_SCHEMA_BYTES as u64 {
                        archive.add_warning(
                            ImportWarningCode::ImageUnavailable,
                            &format!(
                                "drawing schema {clean_path:?} exceeds 4 MiB limit and was ignored"
                            ),
                            &clean_path,
                        );
                    } else {
                        drawing_schema_lower
                            .insert(clean_path.to_ascii_lowercase(), clean_path.clone());
                        drawing_schema_entries.insert(clean_path, cap_w.into_bytes());
                    }
                }
                Err(err) => {
                    if record_read_failure(archive, &clean_path, err, &size_msg, opts.max_expansion_ratio) {
                        return Ok(HashMap::new());
                    }
                }
            }
        } else if opts.skip_image_bytes {
            let mut cap_w = PrefixCaptureWriter::new(ZIP_IMAGE_SNIFF_PREFIX);
            let size_msg = format!(
                "uncompressed archive size exceeds limit {} bytes",
                opts.max_uncompressed_bytes
            );
            match copy_zip_entry_bounded(
                &mut cap_w,
                &mut file,
                remaining,
                opts.max_expansion_ratio,
                ZIP_BOMB_RATIO_THRESHOLD,
            ) {
                Ok(entry_size) => {
                    total_uncompressed = total_uncompressed.saturating_add(entry_size);
                    let sample = cap_w.into_bytes();
                    if let Some(mt) = sniff_import_image_media_type(&sample, &clean_path) {
                        image_lower.insert(clean_path.to_ascii_lowercase(), clean_path.clone());
                        image_entries.insert(
                            clean_path.clone(),
                            ZipImageEntry {
                                path: clean_path,
                                zip_index: i,
                                media_type: mt.to_string(),
                                byte_size: entry_size.min(usize::MAX as u64) as usize,
                                data: Vec::new(),
                            },
                        );
                    }
                }
                Err(err) => {
                    if record_read_failure(archive, &clean_path, err, &size_msg, opts.max_expansion_ratio) {
                        return Ok(HashMap::new());
                    }
                }
            }
        } else {
            let mut buf = Vec::new();
            let size_msg = format!(
                "uncompressed archive size exceeds limit {} bytes",
                opts.max_uncompressed_bytes
            );
            match copy_zip_entry_bounded(
                &mut buf,
                &mut file,
                remaining,
                opts.max_expansion_ratio,
                ZIP_BOMB_RATIO_THRESHOLD,
            ) {
                Ok(entry_size) => {
                    total_uncompressed = total_uncompressed.saturating_add(entry_size);
                    if let Some(mt) = sniff_import_image_media_type(&buf, &clean_path) {
                        image_lower.insert(clean_path.to_ascii_lowercase(), clean_path.clone());
                        image_entries.insert(
                            clean_path.clone(),
                            ZipImageEntry {
                                path: clean_path,
                                zip_index: i,
                                media_type: mt.to_string(),
                                byte_size: buf.len(),
                                data: buf,
                            },
                        );
                    }
                }
                Err(err) => {
                    if record_read_failure(archive, &clean_path, err, &size_msg, opts.max_expansion_ratio) {
                        return Ok(HashMap::new());
                    }
                }
            }
        }
    }

    if total_uncompressed > ZIP_BOMB_RATIO_THRESHOLD
        && size > 0
        && u128::from(total_uncompressed)
            > (opts.max_expansion_ratio as u128).saturating_mul(u128::from(size))
    {
        archive.add_blocking(
            ImportBlockingCode::ImportArchiveUnsafe,
            &format!(
                "total archive expansion ratio exceeds limit {}:1",
                opts.max_expansion_ratio
            ),
            "",
        );
        return Ok(HashMap::new());
    }

    if !archive.blocking_errors.is_empty() {
        return Ok(HashMap::new());
    }
    if md_entries.is_empty() {
        archive.add_blocking(
            ImportBlockingCode::ImportUnsupportedFormat,
            "archive contains no Markdown (.md) documents",
            "",
        );
        return Ok(HashMap::new());
    }

    // Preload paired drawing SVGs even when skip_image_bytes=true so validation runs.
    let mut drawing_svg_cache: HashMap<String, Vec<u8>> = HashMap::new();
    for schema_path in drawing_schema_entries.keys() {
        if let Some(stem) = strip_suffix_ignore_case(schema_path, ".drawing.json") {
            let svg_candidate = format!("{stem}.svg");
            let target = if image_entries.contains_key(&svg_candidate) {
                Some(svg_candidate)
            } else {
                image_lower
                    .get(&svg_candidate.to_ascii_lowercase())
                    .cloned()
            };
            if let Some(svg_path) = target {
                let entry = &image_entries[&svg_path];
                if entry.data.is_empty() {
                    if let Ok(mut f) = zr.by_index(entry.zip_index)
                        && let Ok(loaded) = read_zip_entry_bounded(
                            &mut f,
                            MAX_DRAWING_SVG_BYTES as u64,
                            opts.max_expansion_ratio,
                            ZIP_BOMB_RATIO_THRESHOLD,
                        )
                    {
                        drawing_svg_cache.insert(svg_path, loaded);
                    }
                } else {
                    drawing_svg_cache.insert(svg_path, entry.data.clone());
                }
            }
        }
    }

    // Build directory hierarchy preserving ZIP order.
    let mut root_dir = ZipDirNode::new("", "");
    for entry_path in &md_order {
        let dir = posix_path_dir(entry_path);
        let d = ensure_dir(&mut root_dir, dir);
        d.md_files.push(entry_path.clone());
        d.add_child(ZipDirChild::File(entry_path.clone()));
    }
    for dir_path in &explicit_dir_order {
        ensure_dir(&mut root_dir, dir_path);
    }
    for img_path in image_entries.keys() {
        mark_assets_ancestors(&mut root_dir, img_path);
    }
    for schema_path in drawing_schema_entries.keys() {
        mark_assets_ancestors(&mut root_dir, schema_path);
    }

    // Phase 1: parse all Markdown documents.
    let mut parsed_by_entry: HashMap<String, ParsedDocument> = HashMap::with_capacity(md_entries.len());
    for entry_path in &md_order {
        let data = &md_entries[entry_path];
        let entry_dir = posix_path_dir(entry_path).to_string();

        let drawing_resolver = |raw_dest: &str| -> Option<ResolvedLocalDrawing> {
            let (mut target_path, escapes) = resolve_relative_zip_path(&entry_dir, raw_dest);
            if escapes
                || target_path.is_empty()
                || !target_path.to_ascii_lowercase().ends_with(".svg")
            {
                return None;
            }
            let schema_candidate = format!(
                "{}.drawing.json",
                &target_path[..target_path.len() - 4]
            );
            let schema_path = if drawing_schema_entries.contains_key(&schema_candidate) {
                schema_candidate
            } else {
                drawing_schema_lower
                    .get(&schema_candidate.to_ascii_lowercase())
                    .cloned()?
            };
            let svg_entry = if let Some(e) = image_entries.get(&target_path) {
                e
            } else if let Some(canon) = image_lower.get(&target_path.to_ascii_lowercase()) {
                target_path = canon.clone();
                &image_entries[&target_path]
            } else {
                return Some(ResolvedLocalDrawing {
                    valid: false,
                    reason: format!(
                        "paired drawing SVG {target_path:?} is missing for schema {schema_path:?}"
                    ),
                    source_svg_path: String::new(),
                    source_schema_path: String::new(),
                    title: String::new(),
                    width_px: 0,
                    height_px: 0,
                    svg_bytes: Vec::new(),
                    schema_bytes: Vec::new(),
                });
            };
            let svg_data = if !svg_entry.data.is_empty() {
                svg_entry.data.clone()
            } else {
                drawing_svg_cache
                    .get(&target_path)
                    .cloned()
                    .unwrap_or_default()
            };
            if svg_data.is_empty() {
                return Some(ResolvedLocalDrawing {
                    valid: false,
                    reason: format!(
                        "paired drawing SVG {target_path:?} is missing for schema {schema_path:?}"
                    ),
                    source_svg_path: String::new(),
                    source_schema_path: String::new(),
                    title: String::new(),
                    width_px: 0,
                    height_px: 0,
                    svg_bytes: Vec::new(),
                    schema_bytes: Vec::new(),
                });
            }
            if validate_drawing_svg(&svg_data).is_err() {
                return Some(ResolvedLocalDrawing {
                    valid: false,
                    reason: format!(
                        "paired drawing SVG {target_path:?} failed security validation"
                    ),
                    source_svg_path: String::new(),
                    source_schema_path: String::new(),
                    title: String::new(),
                    width_px: 0,
                    height_px: 0,
                    svg_bytes: Vec::new(),
                    schema_bytes: Vec::new(),
                });
            }
            let schema_bytes = drawing_schema_entries[&schema_path].clone();
            let schema_str = String::from_utf8_lossy(&schema_bytes);
            if validate_drawing_schema(&schema_str).is_err() {
                return Some(ResolvedLocalDrawing {
                    valid: false,
                    reason: format!(
                        "paired drawing schema {schema_path:?} failed ViewSchema validation"
                    ),
                    source_svg_path: String::new(),
                    source_schema_path: String::new(),
                    title: String::new(),
                    width_px: 0,
                    height_px: 0,
                    svg_bytes: Vec::new(),
                    schema_bytes: Vec::new(),
                });
            }
            let (width_px, height_px) = extract_svg_dimensions(&svg_data);
            Some(ResolvedLocalDrawing {
                valid: true,
                reason: String::new(),
                source_svg_path: target_path,
                source_schema_path: schema_path,
                title: String::new(),
                width_px,
                height_px,
                svg_bytes: svg_data,
                schema_bytes,
            })
        };

        let image_meta_resolver = |raw_dest: &str| -> Option<ResolvedLocalImageMeta> {
            let (target_path, escapes) = resolve_relative_zip_path(&entry_dir, raw_dest);
            if escapes || target_path.is_empty() {
                return None;
            }
            let img = image_entries.get(&target_path).or_else(|| {
                image_lower
                    .get(&target_path.to_ascii_lowercase())
                    .and_then(|c| image_entries.get(c))
            })?;
            Some(ResolvedLocalImageMeta {
                resolved_source_ref: img.path.clone(),
                byte_size: img.byte_size,
                media_type: img.media_type.clone(),
            })
        };

        let image_resolver = |raw_dest: &str| -> Option<ResolvedLocalImage> {
            let (target_path, escapes) = resolve_relative_zip_path(&entry_dir, raw_dest);
            if escapes || target_path.is_empty() {
                return None;
            }
            let img = image_entries.get(&target_path).or_else(|| {
                image_lower
                    .get(&target_path.to_ascii_lowercase())
                    .and_then(|c| image_entries.get(c))
            })?;
            Some(ResolvedLocalImage {
                resolved_source_ref: img.path.clone(),
                data: img.data.clone(),
                media_type: img.media_type.clone(),
            })
        };

        let parse_opts = ParseOptions {
            file_name: posix_path_base(entry_path).to_string(),
            entry_path: entry_path.clone(),
            defer_links: true,
            resolve_local_drawing: Some(&drawing_resolver),
            resolve_local_image: (!opts.skip_image_bytes).then_some(&image_resolver),
            resolve_local_image_meta: opts.skip_image_bytes.then_some(&image_meta_resolver),
        };
        let parsed = parse_markdown(data, &parse_opts).map_err(|e| {
            MarkdownError::InvalidArchive(format!("failed parsing {entry_path:?}: {e}"))
        })?;
        parsed_by_entry.insert(entry_path.clone(), parsed);
    }

    // Build symmetric tree & assign doc sequence IDs.
    let mut doc_seq = 0usize;
    let mut doc_by_entry_path: HashMap<String, usize> = HashMap::new();
    let mut doc_by_lower_path: HashMap<String, usize> = HashMap::new();
    let mut folded_doc_by_dir: HashMap<String, usize> = HashMap::new();

    #[allow(clippy::too_many_arguments)]
    fn build_children(
        dir: &mut ZipDirNode,
        parent_depth: usize,
        parent_doc_id: &str,
        max_tree_depth: usize,
        archive: &mut ParsedArchive,
        parsed_by_entry: &mut HashMap<String, ParsedDocument>,
        doc_seq: &mut usize,
        doc_by_entry_path: &mut HashMap<String, usize>,
        doc_by_lower_path: &mut HashMap<String, usize>,
        folded_doc_by_dir: &mut HashMap<String, usize>,
    ) -> Vec<ParsedArchiveNode> {
        let mut nodes = Vec::new();
        let order = std::mem::take(&mut dir.children_order);
        for child in order {
            match child {
                ZipDirChild::File(md_path) => {
                    if md_path == dir.folded_entry_path {
                        continue;
                    }
                    let depth = parent_depth + 1;
                    if !is_valid_tree_node_path(&md_path) {
                        archive.add_blocking(
                            ImportBlockingCode::ImportArchiveUnsafe,
                            &format!("unsafe tree node path {md_path:?}"),
                            &md_path,
                        );
                        continue;
                    }
                    if depth > max_tree_depth {
                        archive.add_blocking(
                            ImportBlockingCode::ImportTreeDepthExceeded,
                            &format!(
                                "node {md_path:?} reaches depth {depth}, exceeding Space max depth {max_tree_depth}"
                            ),
                            &md_path,
                        );
                        continue;
                    }
                    let Some(pdoc) = parsed_by_entry.remove(&md_path) else {
                        continue;
                    };
                    *doc_seq += 1;
                    let placeholder_id = deterministic_doc_placeholder_id(&md_path, *doc_seq);
                    let title = pdoc.suggested_title.clone();
                    let byte_size = pdoc.byte_size;
                    let idx = archive.ordered_docs.len();
                    archive.documents.insert(placeholder_id.clone(), idx);
                    doc_by_entry_path.insert(md_path.clone(), idx);
                    doc_by_lower_path.insert(md_path.to_ascii_lowercase(), idx);
                    archive.ordered_docs.push(ParsedArchiveDocument {
                        placeholder_doc_id: placeholder_id.clone(),
                        parent_doc_id: parent_doc_id.to_string(),
                        entry_path: md_path.clone(),
                        node_path: md_path.clone(),
                        title: title.clone(),
                        depth,
                        directory_folded: false,
                        parsed: pdoc,
                    });
                    archive.document_count += 1;
                    nodes.push(ParsedArchiveNode {
                        path: md_path.clone(),
                        kind: NodeKind::Document,
                        title,
                        depth,
                        directory_folded: false,
                        entry_path: md_path,
                        placeholder_doc_id: placeholder_id,
                        document_count: 1,
                        byte_size,
                        children: Vec::new(),
                    });
                }
                ZipDirChild::Dir(seg) => {
                    let Some(sub) = dir.subdirs.get_mut(&seg) else {
                        continue;
                    };
                    if !has_any_markdown(sub) {
                        if !(sub.name.eq_ignore_ascii_case("assets") && sub.has_images) {
                            archive.add_warning(
                                ImportWarningCode::EmptyFolderSkipped,
                                &format!(
                                    "skipped empty directory {:?} without Markdown documents",
                                    sub.path
                                ),
                                &sub.path,
                            );
                        }
                        continue;
                    }
                    let depth = parent_depth + 1;
                    if depth > max_tree_depth {
                        archive.add_blocking(
                            ImportBlockingCode::ImportTreeDepthExceeded,
                            &format!(
                                "directory {:?} reaches depth {depth}, exceeding Space max depth {max_tree_depth}",
                                sub.path
                            ),
                            &sub.path,
                        );
                        continue;
                    }
                    let folded_entry = select_folded_entry(sub);
                    if !folded_entry.is_empty() {
                        sub.folded_entry_path = folded_entry.clone();
                        let Some(pdoc) = parsed_by_entry.remove(&folded_entry) else {
                            continue;
                        };
                        *doc_seq += 1;
                        let mut node_title = pdoc.suggested_title.clone();
                        if pdoc.explicit_title.is_empty()
                            && is_generic_index_file(posix_path_base(&folded_entry))
                        {
                            node_title = clamp_title(&sub.name, &pdoc.suggested_title);
                        }
                        let placeholder_id =
                            deterministic_doc_placeholder_id(&folded_entry, *doc_seq);
                        let pdoc_bytes = pdoc.byte_size;
                        let sub_path = sub.path.clone();
                        let idx = archive.ordered_docs.len();
                        archive.documents.insert(placeholder_id.clone(), idx);
                        doc_by_entry_path.insert(folded_entry.clone(), idx);
                        doc_by_lower_path.insert(folded_entry.to_ascii_lowercase(), idx);
                        folded_doc_by_dir.insert(sub_path.clone(), idx);
                        folded_doc_by_dir.insert(sub_path.to_ascii_lowercase(), idx);
                        archive.ordered_docs.push(ParsedArchiveDocument {
                            placeholder_doc_id: placeholder_id.clone(),
                            parent_doc_id: parent_doc_id.to_string(),
                            entry_path: folded_entry.clone(),
                            node_path: sub_path.clone(),
                            title: node_title.clone(),
                            depth,
                            directory_folded: true,
                            parsed: pdoc,
                        });
                        archive.document_count += 1;

                        let children = build_children(
                            sub,
                            depth,
                            &placeholder_id,
                            max_tree_depth,
                            archive,
                            parsed_by_entry,
                            doc_seq,
                            doc_by_entry_path,
                            doc_by_lower_path,
                            folded_doc_by_dir,
                        );
                        let subtree_docs: usize =
                            1 + children.iter().map(|c| c.document_count).sum::<usize>();
                        let subtree_bytes: usize =
                            pdoc_bytes + children.iter().map(|c| c.byte_size).sum::<usize>();
                        nodes.push(ParsedArchiveNode {
                            path: sub_path,
                            kind: NodeKind::Document,
                            title: node_title,
                            depth,
                            directory_folded: true,
                            entry_path: folded_entry,
                            placeholder_doc_id: placeholder_id,
                            document_count: subtree_docs,
                            byte_size: subtree_bytes,
                            children,
                        });
                    } else {
                        let sub_path = sub.path.clone();
                        let sub_name = sub.name.clone();
                        let children = build_children(
                            sub,
                            depth,
                            "",
                            max_tree_depth,
                            archive,
                            parsed_by_entry,
                            doc_seq,
                            doc_by_entry_path,
                            doc_by_lower_path,
                            folded_doc_by_dir,
                        );
                        let subtree_docs: usize =
                            children.iter().map(|c| c.document_count).sum();
                        let subtree_bytes: usize = children.iter().map(|c| c.byte_size).sum();
                        if subtree_docs == 0 && children.is_empty() {
                            continue;
                        }
                        archive.folder_count += 1;
                        nodes.push(ParsedArchiveNode {
                            path: sub_path,
                            kind: NodeKind::Folder,
                            title: clamp_title(&sub_name, "Folder"),
                            depth,
                            directory_folded: false,
                            entry_path: String::new(),
                            placeholder_doc_id: String::new(),
                            document_count: subtree_docs,
                            byte_size: subtree_bytes,
                            children,
                        });
                    }
                }
            }
        }
        nodes
    }

    archive.tree = build_children(
        &mut root_dir,
        opts.parent_depth,
        "",
        opts.max_tree_depth,
        archive,
        &mut parsed_by_entry,
        &mut doc_seq,
        &mut doc_by_entry_path,
        &mut doc_by_lower_path,
        &mut folded_doc_by_dir,
    );

    // Aggregate images, drawings, and Phase-1 warnings.
    let mut seen_img = HashSet::new();
    let mut seen_drawing = HashSet::new();
    let mut image_zip_indices = HashMap::new();
    let doc_count = archive.ordered_docs.len();
    for i in 0..doc_count {
        let external = archive.ordered_docs[i].parsed.link_stats.external;
        archive.link_stats.external += external;
        let warnings = archive.ordered_docs[i].parsed.warnings.clone();
        for w in warnings {
            archive.append_warning(w);
        }
        let images = archive.ordered_docs[i].parsed.images.clone();
        for img in images {
            if !seen_img.insert(img.placeholder_asset_id.clone()) {
                continue;
            }
            if archive.images.len() >= MAX_IMPORT_IMAGES {
                break;
            }
            if img.kind == ImportImageKind::Local && !img.source_ref.is_empty() {
                if let Some(entry) = image_entries.get(&img.source_ref) {
                    image_zip_indices.insert(img.placeholder_asset_id.clone(), entry.zip_index);
                }
                archive
                    .image_entry_paths
                    .insert(img.placeholder_asset_id.clone(), img.source_ref.clone());
            }
            if let Some(raw) = archive.ordered_docs[i]
                .parsed
                .image_bytes
                .get(&img.placeholder_asset_id)
            {
                archive
                    .image_bytes
                    .insert(img.placeholder_asset_id.clone(), raw.clone());
            }
            archive.images.push(img);
        }
        let drawings = archive.ordered_docs[i].parsed.drawings.clone();
        for drw in drawings {
            if seen_drawing.insert(drw.placeholder_drawing_id.clone()) {
                archive.drawings.push(drw);
            }
        }
    }
    archive.image_count = archive.images.len();

    // Pre-snapshot slug maps and placeholder IDs so Phase 2 borrows cleanly.
    let doc_meta: Vec<(String, std::collections::BTreeMap<String, String>)> = archive
        .ordered_docs
        .iter()
        .map(|d| {
            (
                d.placeholder_doc_id.clone(),
                d.parsed.heading_slug_to_block.clone(),
            )
        })
        .collect();

    // Phase 2: resolve same-archive relative .md links into KDoc documentLink.
    let mut phase2_warnings: Vec<(ImportWarningCode, String, String)> = Vec::new();
    for i in 0..archive.ordered_docs.len() {
        let entry_path = archive.ordered_docs[i].entry_path.clone();
        let entry_dir = posix_path_dir(&entry_path).to_string();
        let self_slugs = &doc_meta[i].1;
        let mut rel_total = 0usize;
        let mut resolved = 0usize;
        let mut unresolved = 0usize;

        walk_pending_links(
            &mut archive.ordered_docs[i].parsed.document,
            &mut |raw_href, occ_id| {
                if let Some(frag) = raw_href.strip_prefix('#') {
                    if let Some(target_id) = resolve_anchor_slug(self_slugs, frag) {
                        let mut attrs = Map::new();
                        attrs.insert("href".to_string(), Value::String(format!("#{target_id}")));
                        let mut mark = Map::new();
                        mark.insert("type".to_string(), Value::String("link".to_string()));
                        mark.insert("attrs".to_string(), Value::Object(attrs));
                        return Some(Value::Object(mark));
                    }
                    if is_safe_kdoc_link_href(raw_href) {
                        let mut attrs = Map::new();
                        attrs.insert("href".to_string(), Value::String(raw_href.to_string()));
                        let mut mark = Map::new();
                        mark.insert("type".to_string(), Value::String("link".to_string()));
                        mark.insert("attrs".to_string(), Value::Object(attrs));
                        return Some(Value::Object(mark));
                    }
                    phase2_warnings.push((
                        ImportWarningCode::LinkTargetUnresolved,
                        format!("anchor {raw_href:?} unresolved in {entry_path:?}"),
                        entry_path.clone(),
                    ));
                    return None;
                }

                rel_total += 1;
                let (rel_target, frag) = match raw_href.split_once('#') {
                    Some((t, f)) => (t, f),
                    None => (raw_href, ""),
                };
                let (resolved_path, escapes) = resolve_relative_zip_path(&entry_dir, rel_target);
                if escapes {
                    unresolved += 1;
                    phase2_warnings.push((
                        ImportWarningCode::LinkTargetOutsideArchive,
                        format!("relative link {raw_href:?} escapes archive root"),
                        entry_path.clone(),
                    ));
                    return None;
                }
                let Some(target_idx) = lookup_archive_target_doc(
                    &resolved_path,
                    &doc_by_entry_path,
                    &doc_by_lower_path,
                    &folded_doc_by_dir,
                ) else {
                    unresolved += 1;
                    phase2_warnings.push((
                        ImportWarningCode::LinkTargetUnresolved,
                        format!("relative link target {raw_href:?} not found in archive"),
                        entry_path.clone(),
                    ));
                    return None;
                };
                let (ref target_doc_id, ref target_slugs) = doc_meta[target_idx];
                let mut attrs = Map::new();
                attrs.insert("occurrenceId".to_string(), Value::String(occ_id.to_string()));
                attrs.insert("documentId".to_string(), Value::String(target_doc_id.clone()));
                if !frag.is_empty()
                    && let Some(blk_id) = resolve_anchor_slug(target_slugs, frag)
                {
                    attrs.insert("blockId".to_string(), Value::String(blk_id.to_string()));
                }
                resolved += 1;
                let mut mark = Map::new();
                mark.insert("type".to_string(), Value::String("documentLink".to_string()));
                mark.insert("attrs".to_string(), Value::Object(attrs));
                Some(Value::Object(mark))
            },
        );

        archive.link_stats.relative_total += rel_total;
        archive.link_stats.resolved += resolved;
        archive.link_stats.unresolved += unresolved;

        validate_kdoc_body(&archive.ordered_docs[i].parsed.document).map_err(|e| {
            MarkdownError::InvalidArchive(format!(
                "post-link validation failed for {entry_path:?}: {e}"
            ))
        })?;
    }
    for (code, msg, p) in phase2_warnings {
        archive.add_warning(code, &msg, &p);
    }

    Ok(image_zip_indices)
}

fn record_read_failure(
    archive: &mut ParsedArchive,
    clean_path: &str,
    err: TransferError,
    size_msg: &str,
    max_ratio: usize,
) -> bool {
    match err {
        TransferError::ZipEntryTooLarge { .. } => {
            archive.add_blocking(ImportBlockingCode::ImportPayloadTooLarge, size_msg, clean_path);
            true
        }
        TransferError::ZipExpansionTooLarge { .. } => {
            archive.add_blocking(
                ImportBlockingCode::ImportArchiveUnsafe,
                &format!(
                    "archive entry {clean_path:?} exceeds max expansion ratio {max_ratio}:1"
                ),
                clean_path,
            );
            true
        }
        other => {
            archive.add_blocking(
                ImportBlockingCode::ImportArchiveUnsafe,
                &format!("failed to read archive entry {clean_path:?}: {other}"),
                clean_path,
            );
            false
        }
    }
}

enum ZipDirChild {
    Dir(String),
    File(String),
}

struct ZipDirNode {
    name: String,
    path: String,
    md_files: Vec<String>,
    subdirs: HashMap<String, ZipDirNode>,
    children_order: Vec<ZipDirChild>,
    child_seen: HashSet<(bool, String)>,
    folded_entry_path: String,
    has_images: bool,
}

impl ZipDirNode {
    fn new(name: &str, path: &str) -> Self {
        Self {
            name: name.to_string(),
            path: path.to_string(),
            md_files: Vec::new(),
            subdirs: HashMap::new(),
            children_order: Vec::new(),
            child_seen: HashSet::new(),
            folded_entry_path: String::new(),
            has_images: false,
        }
    }

    fn add_child(&mut self, child: ZipDirChild) {
        let key = match &child {
            ZipDirChild::Dir(n) => (true, n.clone()),
            ZipDirChild::File(n) => (false, n.clone()),
        };
        if self.child_seen.insert(key) {
            self.children_order.push(child);
        }
    }
}

fn ensure_dir<'a>(root: &'a mut ZipDirNode, dir_path: &str) -> &'a mut ZipDirNode {
    if dir_path.is_empty() || dir_path == "." {
        return root;
    }
    let mut cur = root;
    for seg in dir_path.split('/').filter(|s| !s.is_empty()) {
        if !cur.subdirs.contains_key(seg) {
            let next_path = if cur.path.is_empty() {
                seg.to_string()
            } else {
                format!("{}/{seg}", cur.path)
            };
            cur.subdirs
                .insert(seg.to_string(), ZipDirNode::new(seg, &next_path));
            cur.add_child(ZipDirChild::Dir(seg.to_string()));
        }
        cur = cur.subdirs.get_mut(seg).expect("inserted");
    }
    cur
}

fn mark_assets_ancestors(root: &mut ZipDirNode, entry_path: &str) {
    let dir = posix_path_dir(entry_path);
    if dir.is_empty() {
        return;
    }
    let mut cur = root;
    for seg in dir.split('/').filter(|s| !s.is_empty()) {
        let Some(next) = cur.subdirs.get_mut(seg) else {
            break;
        };
        next.has_images = true;
        cur = next;
    }
}

fn has_any_markdown(d: &ZipDirNode) -> bool {
    if !d.md_files.is_empty() {
        return true;
    }
    d.subdirs.values().any(has_any_markdown)
}

fn is_generic_index_file(base: &str) -> bool {
    base.eq_ignore_ascii_case("index.md")
        || base.eq_ignore_ascii_case("index.markdown")
        || base.eq_ignore_ascii_case("readme.md")
        || base.eq_ignore_ascii_case("readme.markdown")
}

fn select_folded_entry(d: &ZipDirNode) -> String {
    if d.md_files.is_empty() {
        return String::new();
    }
    let mut sorted = d.md_files.clone();
    sorted.sort();
    let (sanitized_dir, _) = sanitize_filename(&d.name, "");
    for p in &sorted {
        let base = posix_path_base(p);
        let ext = posix_path_ext(base);
        let stem = base.strip_suffix(ext).unwrap_or(base);
        if stem.eq_ignore_ascii_case(&d.name)
            || (!sanitized_dir.is_empty() && stem.eq_ignore_ascii_case(&sanitized_dir))
        {
            return p.clone();
        }
    }
    for p in &sorted {
        let base = posix_path_base(p);
        if base.eq_ignore_ascii_case("index.md") || base.eq_ignore_ascii_case("index.markdown") {
            return p.clone();
        }
    }
    for p in &sorted {
        let base = posix_path_base(p);
        if base.eq_ignore_ascii_case("readme.md") || base.eq_ignore_ascii_case("readme.markdown") {
            return p.clone();
        }
    }
    String::new()
}

fn inspect_zip_entry_path(raw: &str, is_dir: bool) -> (String, bool, bool, Option<String>) {
    if raw.is_empty() {
        return (
            String::new(),
            false,
            false,
            Some("empty archive entry path".to_string()),
        );
    }
    if raw.contains('\0') {
        return (
            String::new(),
            false,
            false,
            Some("archive entry path contains NUL byte".to_string()),
        );
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return (
            String::new(),
            false,
            false,
            Some(format!("absolute archive entry path {raw:?} is forbidden")),
        );
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return (
            String::new(),
            false,
            false,
            Some(format!(
                "drive-prefixed archive entry path {raw:?} is forbidden"
            )),
        );
    }

    let norm = raw.replace('\\', "/");
    let out_is_dir = is_dir || norm.ends_with('/');
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() {
        return (String::new(), true, true, None);
    }

    let mut ignored = false;
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return (
                String::new(),
                false,
                false,
                Some(format!("unsafe path segment {seg:?} in {raw:?}")),
            );
        }
        if seg.eq_ignore_ascii_case("__MACOSX")
            || seg.eq_ignore_ascii_case(".DS_Store")
            || seg.eq_ignore_ascii_case("Thumbs.db")
            || seg.eq_ignore_ascii_case("desktop.ini")
            || seg.starts_with('.')
        {
            ignored = true;
        }
    }
    (trimmed.to_string(), out_is_dir, ignored, None)
}

fn resolve_relative_zip_path(from_dir: &str, raw_target: &str) -> (String, bool) {
    let target = raw_target.trim();
    if target.is_empty() {
        return (String::new(), false);
    }
    let unescaped = percent_decode_str(target)
        .decode_utf8()
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| target.to_string());
    let norm = unescaped.replace('\\', "/");
    if norm.starts_with('/') {
        return (String::new(), true);
    }
    let joined = if from_dir.is_empty() || from_dir == "." {
        norm
    } else {
        format!("{from_dir}/{norm}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return (String::new(), true);
            }
        } else {
            stack.push(seg);
        }
    }
    (stack.join("/"), false)
}

fn lookup_archive_target_doc(
    resolved_path: &str,
    by_exact: &HashMap<String, usize>,
    by_lower: &HashMap<String, usize>,
    by_dir: &HashMap<String, usize>,
) -> Option<usize> {
    if resolved_path.is_empty() {
        return None;
    }
    if let Some(&idx) = by_exact.get(resolved_path) {
        return Some(idx);
    }
    let lower = resolved_path.to_ascii_lowercase();
    if let Some(&idx) = by_lower.get(&lower) {
        return Some(idx);
    }
    let trimmed = resolved_path.trim_end_matches('/');
    if let Some(&idx) = by_dir.get(trimmed) {
        return Some(idx);
    }
    by_dir.get(&trimmed.to_ascii_lowercase()).copied()
}

fn strip_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() < suffix.len() {
        return None;
    }
    let split = s.len() - suffix.len();
    s.is_char_boundary(split)
        .then(|| s[split..].eq_ignore_ascii_case(suffix).then_some(&s[..split]))
        .flatten()
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

struct PrefixCaptureWriter {
    buf: Vec<u8>,
    cap: usize,
}

impl PrefixCaptureWriter {
    fn new(cap: usize) -> Self {
        Self {
            buf: Vec::new(),
            cap,
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

impl Write for PrefixCaptureWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let remain = self.cap.saturating_sub(self.buf.len());
        if remain > 0 {
            let take = remain.min(data.len());
            self.buf.extend_from_slice(&data[..take]);
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
