//! Single-pass streaming `.dfpkg` V1/V2 writer mirroring `transfer/nativepkg/writer.go`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, BufWriter, Read, Seek, Write};

use kdoc_core::Verdict;
use kdoc_transfer::{deterministic_zip_options, normalize_kdoc_arrays};
use serde::Serialize;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::model::{
    AssetEntry, BlobRef, BoardDocumentEntry, DEFAULT_EXPORTED_AT, DEFAULT_MAX_ASSET_BYTES,
    DEFAULT_MAX_DOCUMENTS, DEFAULT_MAX_DRAWING_PNG_BYTES, DEFAULT_MAX_DRAWING_SCHEMA_BYTES,
    DEFAULT_MAX_DRAWING_SVG_BYTES, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_FILES,
    DEFAULT_MAX_KDOC_JSON_BYTES, DEFAULT_MAX_TREE_DEPTH, DocumentBundle, DocumentKind,
    DocumentMetadata, DrawingEntry, ErrorCode, FORMAT_NAME, FORMAT_VERSION_V1, FORMAT_VERSION_V2,
    FileDocumentEntry, FileEntry, Manifest, ManifestSource, ManifestStats, PackageContentMode,
    PackageError, PackageKind, PackageScope, SUPPORTED_KDOC_VERSION, SnippetEntry, SpaceNodeKind,
    SpaceSnapshot, TemplateMeta, Variant, canonical_json_sha256, hex_lower, hex_sha256,
    is_valid_id, is_valid_locale, is_valid_sha256_hex, validate_space_tree,
};
use crate::validator;

const STREAM_WRITER_BUFFER_SIZE: usize = 64 * 1024;
const COPY_BUF_SIZE: usize = 32 * 1024;

/// Callback yielding a fresh stream reader for a blob when using `PackageInput::blob_streams`.
pub type BlobStreamOpener = Box<dyn FnMut() -> io::Result<Box<dyn Read>>>;

/// Configuration for `StreamWriter` and `write_package`.
#[derive(Debug, Clone)]
pub struct WriterConfig {
    pub kind: PackageKind,
    pub scope: PackageScope,
    pub content_mode: PackageContentMode,
    /// Fixed RFC 3339 timestamp; empty defaults to `DEFAULT_EXPORTED_AT` (zero clock usage).
    pub exported_at: String,
    pub locales: Vec<String>,
    pub source: ManifestSource,
    pub skipped_unapproved_count: i64,
    pub template_meta: Option<TemplateMeta>,
    pub max_files: usize,
    pub max_documents: usize,
    pub max_tree_depth: usize,
    pub max_asset_bytes: u64,
    pub max_file_bytes: u64,
    pub max_kdoc_json_bytes: u64,
    pub max_drawing_schema_bytes: u64,
    pub max_drawing_svg_bytes: u64,
    pub max_drawing_png_bytes: u64,
}

impl WriterConfig {
    pub fn new(kind: PackageKind, scope: PackageScope, content_mode: PackageContentMode) -> Self {
        Self {
            kind,
            scope,
            content_mode,
            exported_at: String::new(),
            locales: Vec::new(),
            source: ManifestSource::default(),
            skipped_unapproved_count: 0,
            template_meta: None,
            max_files: 0,
            max_documents: 0,
            max_tree_depth: 0,
            max_asset_bytes: 0,
            max_file_bytes: 0,
            max_kdoc_json_bytes: 0,
            max_drawing_schema_bytes: 0,
            max_drawing_svg_bytes: 0,
            max_drawing_png_bytes: 0,
        }
    }

    fn normalized(mut self) -> Self {
        if self.max_files == 0 {
            self.max_files = DEFAULT_MAX_FILES;
        }
        if self.max_documents == 0 {
            self.max_documents = DEFAULT_MAX_DOCUMENTS;
        }
        if self.max_tree_depth == 0 {
            self.max_tree_depth = DEFAULT_MAX_TREE_DEPTH;
        }
        if self.max_asset_bytes == 0 {
            self.max_asset_bytes = DEFAULT_MAX_ASSET_BYTES;
        }
        if self.max_file_bytes == 0 {
            self.max_file_bytes = DEFAULT_MAX_FILE_BYTES;
        }
        if self.max_kdoc_json_bytes == 0 {
            self.max_kdoc_json_bytes = DEFAULT_MAX_KDOC_JSON_BYTES;
        }
        if self.max_drawing_schema_bytes == 0 {
            self.max_drawing_schema_bytes = DEFAULT_MAX_DRAWING_SCHEMA_BYTES;
        }
        if self.max_drawing_svg_bytes == 0 {
            self.max_drawing_svg_bytes = DEFAULT_MAX_DRAWING_SVG_BYTES;
        }
        if self.max_drawing_png_bytes == 0 {
            self.max_drawing_png_bytes = DEFAULT_MAX_DRAWING_PNG_BYTES;
        }
        if self.exported_at.trim().is_empty() {
            self.exported_at = DEFAULT_EXPORTED_AT.to_string();
        }
        self
    }
}

/// Complete in-memory/streamed package payload accepted by `write_package`.
pub struct PackageInput {
    pub config: WriterConfig,
    pub space: Option<SpaceSnapshot>,
    pub documents: Vec<DocumentBundle>,
    pub assets: Vec<AssetEntry>,
    pub drawings: Vec<DrawingEntry>,
    pub snippets: Vec<SnippetEntry>,
    pub files: Vec<FileDocumentEntry>,
    pub boards: Vec<BoardDocumentEntry>,
    pub blobs: BTreeMap<String, Vec<u8>>,
    pub blob_streams: BTreeMap<String, BlobStreamOpener>,
}

/// Streaming single-pass writer producing deterministic `.dfpkg` V1/V2 ZIP archives.
pub struct StreamWriter<W: Write + Seek> {
    zw: ZipWriter<BufWriter<W>>,
    cfg: WriterConfig,
    closed: bool,
    copy_buf: Vec<u8>,

    files: BTreeMap<String, FileEntry>,
    written_blobs: HashMap<String, u64>,
    referenced_blobs: HashSet<String>,

    wrote_space: bool,
    folder_count: usize,
    space_doc_ids: HashSet<String>,
    space_doc_kinds: HashMap<String, DocumentKind>,
    cover_asset_id: String,

    written_docs: HashMap<String, bool>,
    doc_kinds: HashMap<String, DocumentKind>,
    doc_variant_counts: HashMap<String, usize>,
    written_variants: HashSet<String>,
    seen_locales: BTreeSet<String>,
    variant_count: usize,

    wrote_assets: bool,
    asset_ids: HashSet<String>,
    asset_count: usize,

    wrote_drawings: bool,
    drawing_count: usize,

    wrote_snippets: bool,
    snippet_count: usize,

    wrote_files: bool,
    file_doc_ids: HashSet<String>,
    file_count: usize,

    wrote_boards: bool,
    board_doc_ids: HashSet<String>,
    board_count: usize,
}

impl<W: Write + Seek> StreamWriter<W> {
    pub fn new(dst: W, cfg: WriterConfig) -> Result<Self, PackageError> {
        let cfg = cfg.normalized();
        match cfg.kind {
            PackageKind::Document if cfg.scope != PackageScope::Document => {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    "/scope",
                    "document package must declare scope 'document'",
                ));
            }
            PackageKind::Space if cfg.scope == PackageScope::Document => {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    "/scope",
                    "space package must declare scope 'full' or 'subtree'",
                ));
            }
            _ => {}
        }
        if cfg.skipped_unapproved_count < 0 {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "/stats/skippedUnapprovedCount",
                "skippedUnapprovedCount cannot be negative",
            ));
        }
        let bw = BufWriter::with_capacity(STREAM_WRITER_BUFFER_SIZE, dst);
        Ok(Self {
            zw: ZipWriter::new(bw),
            cfg,
            closed: false,
            copy_buf: Vec::new(),
            files: BTreeMap::new(),
            written_blobs: HashMap::new(),
            referenced_blobs: HashSet::new(),
            wrote_space: false,
            folder_count: 0,
            space_doc_ids: HashSet::new(),
            space_doc_kinds: HashMap::new(),
            cover_asset_id: String::new(),
            written_docs: HashMap::new(),
            doc_kinds: HashMap::new(),
            doc_variant_counts: HashMap::new(),
            written_variants: HashSet::new(),
            seen_locales: BTreeSet::new(),
            variant_count: 0,
            wrote_assets: false,
            asset_ids: HashSet::new(),
            asset_count: 0,
            wrote_drawings: false,
            drawing_count: 0,
            wrote_snippets: false,
            snippet_count: 0,
            wrote_files: false,
            file_doc_ids: HashSet::new(),
            file_count: 0,
            wrote_boards: false,
            board_doc_ids: HashSet::new(),
            board_count: 0,
        })
    }

    pub fn has_blob(&self, sha256_hex: &str) -> bool {
        self.written_blobs.contains_key(sha256_hex)
    }

    /// Streams one content-addressed blob using `Deflated` compression.
    /// `max_bytes == 0` falls back to `cfg.max_asset_bytes`.
    pub fn write_blob<R: Read>(
        &mut self,
        expected_sha256: &str,
        reader: R,
        max_bytes: u64,
    ) -> Result<BlobRef, PackageError> {
        let cap = if max_bytes == 0 {
            self.cfg.max_asset_bytes
        } else {
            max_bytes
        };
        self.write_blob_with_method(expected_sha256, reader, cap, CompressionMethod::Deflated)
    }

    /// Streams one content-addressed blob using `Stored` compression (for large V2 files).
    /// `max_bytes == 0` falls back to `cfg.max_file_bytes`.
    pub fn write_stored_blob<R: Read>(
        &mut self,
        expected_sha256: &str,
        reader: R,
        max_bytes: u64,
    ) -> Result<BlobRef, PackageError> {
        let cap = if max_bytes == 0 {
            self.cfg.max_file_bytes
        } else {
            max_bytes
        };
        self.write_blob_with_method(expected_sha256, reader, cap, CompressionMethod::Stored)
    }

    fn write_blob_with_method<R: Read>(
        &mut self,
        expected_sha256: &str,
        mut reader: R,
        max_bytes: u64,
        method: CompressionMethod,
    ) -> Result<BlobRef, PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                "writer already closed",
            ));
        }
        if !is_valid_sha256_hex(expected_sha256) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "",
                format!("invalid blob sha256 {expected_sha256:?}"),
            ));
        }
        let blob_path = format!("blobs/{expected_sha256}");
        if let Some(&existing_size) = self.written_blobs.get(expected_sha256) {
            if existing_size > max_bytes {
                return Err(PackageError::new(
                    ErrorCode::AssetTooLarge,
                    &blob_path,
                    format!("blob size {existing_size} exceeds limit {max_bytes}"),
                ));
            }
            return Ok(BlobRef {
                sha256: expected_sha256.to_string(),
                bytes: existing_size,
                path: blob_path,
            });
        }

        self.reserve_entry_slot(&blob_path)?;
        let opts = zip_options(method);
        self.zw
            .start_file(&blob_path, opts)
            .map_err(|e| PackageError::new(ErrorCode::Io, &blob_path, format!("create blob entry: {e}")))?;

        if self.copy_buf.len() < COPY_BUF_SIZE {
            self.copy_buf.resize(COPY_BUF_SIZE, 0);
        }
        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        loop {
            let rem = max_bytes.saturating_sub(total);
            let to_read = if rem < COPY_BUF_SIZE as u64 {
                (rem as usize).saturating_add(1).min(COPY_BUF_SIZE)
            } else {
                COPY_BUF_SIZE
            };
            let n = reader
                .read(&mut self.copy_buf[..to_read])
                .map_err(|e| PackageError::io(&blob_path, e))?;
            if n == 0 {
                break;
            }
            if (n as u64) > max_bytes.saturating_sub(total) {
                return Err(PackageError::new(
                    ErrorCode::AssetTooLarge,
                    &blob_path,
                    format!("blob exceeds max size {max_bytes} bytes"),
                ));
            }
            let chunk = &self.copy_buf[..n];
            self.zw
                .write_all(chunk)
                .map_err(|e| PackageError::io(&blob_path, e))?;
            hasher.update(chunk);
            total += n as u64;
        }

        let actual_sha = hex_lower(&hasher.finalize());
        if actual_sha != expected_sha256 {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                &blob_path,
                format!("blob sha256 mismatch: expected {expected_sha256}, got {actual_sha}"),
            ));
        }
        self.written_blobs.insert(actual_sha.clone(), total);
        self.files.insert(
            blob_path.clone(),
            FileEntry {
                path: blob_path.clone(),
                sha256: actual_sha.clone(),
                bytes: total,
            },
        );
        Ok(BlobRef {
            sha256: actual_sha,
            bytes: total,
            path: blob_path,
        })
    }

    pub fn write_blob_bytes(&mut self, data: &[u8], max_bytes: u64) -> Result<BlobRef, PackageError> {
        let cap = if max_bytes == 0 {
            self.cfg.max_asset_bytes
        } else {
            max_bytes
        };
        if (data.len() as u64) > cap {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                "",
                format!("blob size {} exceeds limit {cap}", data.len()),
            ));
        }
        let sha = hex_sha256(data);
        self.write_blob(&sha, io::Cursor::new(data), cap)
    }

    pub fn write_blob_from_reader<R: Read>(
        &mut self,
        reader: R,
        max_bytes: u64,
    ) -> Result<BlobRef, PackageError> {
        let cap = if max_bytes == 0 {
            self.cfg.max_asset_bytes
        } else {
            max_bytes
        };
        let mut limited = reader.take(cap.saturating_add(1));
        let mut buf = Vec::new();
        limited.read_to_end(&mut buf)?;
        if (buf.len() as u64) > cap {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                "",
                format!("blob exceeds max size {cap} bytes"),
            ));
        }
        self.write_blob_bytes(&buf, cap)
    }

    pub fn write_space(&mut self, space: &SpaceSnapshot) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "space.json",
                "writer already closed",
            ));
        }
        if self.cfg.kind != PackageKind::Space {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "space.json",
                "space.json is only allowed in kind=space packages",
            ));
        }
        if self.wrote_space {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "space.json",
                "space.json already written",
            ));
        }
        let raw = validate_and_marshal("space", "space.json", space)?;
        validate_space_tree(&space.nodes, self.cfg.max_tree_depth)?;
        self.write_entry_bytes("space.json", &raw)?;

        self.wrote_space = true;
        self.folder_count = 0;
        self.space_doc_ids.clear();
        self.space_doc_kinds.clear();
        for n in &space.nodes {
            match n.kind {
                SpaceNodeKind::Folder => self.folder_count += 1,
                SpaceNodeKind::Document => {
                    if let Some(doc_id) = n.document_id.as_deref() {
                        self.space_doc_ids.insert(doc_id.to_string());
                        self.space_doc_kinds.insert(
                            doc_id.to_string(),
                            n.document_kind.unwrap_or(DocumentKind::Kdoc),
                        );
                    }
                }
            }
        }
        self.cover_asset_id = space
            .space
            .cover_image_asset_id
            .clone()
            .unwrap_or_default();
        Ok(())
    }

    pub fn write_document(&mut self, doc: &DocumentMetadata) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                "writer already closed",
            ));
        }
        if !is_valid_id(&doc.original_id) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "/originalId",
                format!("invalid document id {:?}", doc.original_id),
            ));
        }
        let entry_path = format!("documents/{}/document.json", doc.original_id);
        if self.written_docs.contains_key(&doc.original_id) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &entry_path,
                "duplicate document entry",
            ));
        }
        if self.written_docs.len() >= self.cfg.max_documents {
            return Err(PackageError::new(
                ErrorCode::TransferLimit,
                "",
                format!("document count exceeds max {}", self.cfg.max_documents),
            ));
        }
        if self.cfg.kind == PackageKind::Document && !self.written_docs.is_empty() {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                "kind=document package can contain only one document",
            ));
        }
        let raw = validate_and_marshal("document", &entry_path, doc)?;
        self.write_entry_bytes(&entry_path, &raw)?;
        self.written_docs.insert(doc.original_id.clone(), true);
        self.doc_kinds
            .insert(doc.original_id.clone(), doc.effective_kind());
        Ok(())
    }

    pub fn write_variant(&mut self, doc_id: &str, variant: &Variant) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                "writer already closed",
            ));
        }
        if !self.written_docs.contains_key(doc_id) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                format!("must call write_document({doc_id:?}) before write_variant"),
            ));
        }
        let doc_kind = self.doc_kinds.get(doc_id).copied().unwrap_or(DocumentKind::Kdoc);
        if doc_kind != DocumentKind::Kdoc {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                format!("documents/{doc_id}"),
                format!("{} document cannot have locale variants", doc_kind.as_str()),
            ));
        }
        if !is_valid_locale(&variant.locale) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "/locale",
                format!("invalid locale {:?}", variant.locale),
            ));
        }
        let entry_path = format!("documents/{doc_id}/variants/{}.json", variant.locale);
        if self.written_variants.contains(&entry_path) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &entry_path,
                "duplicate variant locale",
            ));
        }
        let mut normalized = variant.clone();
        normalize_kdoc_arrays(&mut normalized.body);
        let raw = validate_and_marshal("variant", &entry_path, &normalized)?;
        if (raw.len() as u64) > self.cfg.max_kdoc_json_bytes {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                &entry_path,
                format!(
                    "variant JSON size {} exceeds limit {}",
                    raw.len(),
                    self.cfg.max_kdoc_json_bytes
                ),
            ));
        }
        self.write_entry_bytes(&entry_path, &raw)?;
        self.written_variants.insert(entry_path);
        *self
            .doc_variant_counts
            .entry(doc_id.to_string())
            .or_insert(0) += 1;
        self.seen_locales.insert(variant.locale.clone());
        self.variant_count += 1;
        Ok(())
    }

    pub fn write_assets(&mut self, assets: &[AssetEntry]) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/assets.json",
                "writer already closed",
            ));
        }
        if self.wrote_assets {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/assets.json",
                "resources/assets.json already written",
            ));
        }
        for (idx, a) in assets.iter().enumerate() {
            if a.byte_size > self.cfg.max_asset_bytes {
                return Err(PackageError::new(
                    ErrorCode::AssetTooLarge,
                    format!("/{idx}/byteSize"),
                    format!(
                        "asset {:?} size {} exceeds limit {}",
                        a.original_id, a.byte_size, self.cfg.max_asset_bytes
                    ),
                ));
            }
            self.check_written_blob(&a.sha256, a.byte_size, &a.blob_path)?;
        }
        let raw = validate_and_marshal("assets", "resources/assets.json", assets)?;
        self.write_entry_bytes("resources/assets.json", &raw)?;
        for a in assets {
            self.referenced_blobs.insert(a.sha256.clone());
        }
        self.wrote_assets = true;
        self.asset_count = assets.len();
        self.asset_ids.clear();
        for a in assets {
            self.asset_ids.insert(a.original_id.clone());
        }
        Ok(())
    }

    pub fn write_drawings(&mut self, drawings: &[DrawingEntry]) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/drawings.json",
                "writer already closed",
            ));
        }
        if self.wrote_drawings {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/drawings.json",
                "resources/drawings.json already written",
            ));
        }
        for (idx, d) in drawings.iter().enumerate() {
            self.check_vector_blobs(
                idx,
                &d.schema_sha256,
                d.schema_bytes,
                &d.schema_blob_path,
                &d.svg_sha256,
                d.svg_bytes,
                &d.svg_blob_path,
                d.png_sha256.as_deref(),
                d.png_bytes,
                d.png_blob_path.as_deref(),
                "drawing",
            )?;
        }
        let raw = validate_and_marshal("drawings", "resources/drawings.json", drawings)?;
        self.write_entry_bytes("resources/drawings.json", &raw)?;
        for d in drawings {
            self.referenced_blobs.insert(d.schema_sha256.clone());
            self.referenced_blobs.insert(d.svg_sha256.clone());
            if let Some(ps) = &d.png_sha256 {
                self.referenced_blobs.insert(ps.clone());
            }
        }
        self.wrote_drawings = true;
        self.drawing_count = drawings.len();
        Ok(())
    }

    pub fn write_snippets(&mut self, snippets: &[SnippetEntry]) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/snippets.json",
                "writer already closed",
            ));
        }
        if self.wrote_snippets {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/snippets.json",
                "resources/snippets.json already written",
            ));
        }
        let mut copy = snippets.to_vec();
        for s in &mut copy {
            for v in &mut s.variants {
                normalize_kdoc_arrays(&mut v.body);
                if v.body_sha256.is_empty() && !v.body.is_null() {
                    v.body_sha256 = canonical_json_sha256(&v.body)?;
                }
            }
        }
        let raw = validate_and_marshal("snippets", "resources/snippets.json", &copy)?;
        self.write_entry_bytes("resources/snippets.json", &raw)?;
        self.wrote_snippets = true;
        self.snippet_count = copy.len();
        Ok(())
    }

    pub fn write_files(&mut self, files: &[FileDocumentEntry]) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/files.json",
                "writer already closed",
            ));
        }
        if self.wrote_files {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/files.json",
                "resources/files.json already written",
            ));
        }
        if files.is_empty() {
            self.wrote_files = true;
            return Ok(());
        }
        for (idx, f) in files.iter().enumerate() {
            if self.doc_kinds.get(&f.document_id).copied() != Some(DocumentKind::File) {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    format!("/{idx}/documentId"),
                    format!("file entry {:?} does not match a written file document", f.document_id),
                ));
            }
            if f.byte_size > self.cfg.max_file_bytes {
                return Err(PackageError::new(
                    ErrorCode::AssetTooLarge,
                    format!("/{idx}/byteSize"),
                    format!(
                        "file {:?} size {} exceeds limit {}",
                        f.document_id, f.byte_size, self.cfg.max_file_bytes
                    ),
                ));
            }
            self.check_written_blob(&f.sha256, f.byte_size, &f.blob_path)?;
        }
        let raw = validate_and_marshal("files", "resources/files.json", files)?;
        self.write_entry_bytes("resources/files.json", &raw)?;
        for f in files {
            self.referenced_blobs.insert(f.sha256.clone());
        }
        self.wrote_files = true;
        self.file_count = files.len();
        self.file_doc_ids.clear();
        for f in files {
            self.file_doc_ids.insert(f.document_id.clone());
        }
        Ok(())
    }

    pub fn write_boards(&mut self, boards: &[BoardDocumentEntry]) -> Result<(), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/boards.json",
                "writer already closed",
            ));
        }
        if self.wrote_boards {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/boards.json",
                "resources/boards.json already written",
            ));
        }
        if boards.is_empty() {
            self.wrote_boards = true;
            return Ok(());
        }
        for (idx, b) in boards.iter().enumerate() {
            if self.doc_kinds.get(&b.document_id).copied() != Some(DocumentKind::Board) {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    format!("/{idx}/documentId"),
                    format!("board entry {:?} does not match a written board document", b.document_id),
                ));
            }
            self.check_vector_blobs(
                idx,
                &b.schema_sha256,
                b.schema_bytes,
                &b.schema_blob_path,
                &b.svg_sha256,
                b.svg_bytes,
                &b.svg_blob_path,
                b.png_sha256.as_deref(),
                b.png_bytes,
                b.png_blob_path.as_deref(),
                "board",
            )?;
        }
        let raw = validate_and_marshal("boards", "resources/boards.json", boards)?;
        self.write_entry_bytes("resources/boards.json", &raw)?;
        for b in boards {
            self.referenced_blobs.insert(b.schema_sha256.clone());
            self.referenced_blobs.insert(b.svg_sha256.clone());
            if let Some(ps) = &b.png_sha256 {
                self.referenced_blobs.insert(ps.clone());
            }
        }
        self.wrote_boards = true;
        self.board_count = boards.len();
        self.board_doc_ids.clear();
        for b in boards {
            self.board_doc_ids.insert(b.document_id.clone());
        }
        Ok(())
    }

    /// Finalizes missing empty resource manifests, verifies cross-file invariants,
    /// writes `manifest.json` as the final entry, finishes the ZIP archive, and
    /// flushes the buffered writer to surface any underlying I/O error.
    pub fn close(mut self) -> Result<(W, Manifest), PackageError> {
        if self.closed {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "",
                "writer already closed",
            ));
        }
        if !self.wrote_assets {
            self.write_assets(&[])?;
        }
        if !self.wrote_drawings {
            self.write_drawings(&[])?;
        }
        if !self.wrote_snippets {
            self.write_snippets(&[])?;
        }
        self.closed = true;

        match self.cfg.kind {
            PackageKind::Space => {
                if !self.wrote_space {
                    return Err(PackageError::new(
                        ErrorCode::InvalidStructure,
                        "space.json",
                        "kind=space package requires space.json",
                    ));
                }
                if self.space_doc_ids.len() != self.written_docs.len() {
                    return Err(PackageError::new(
                        ErrorCode::InvalidStructure,
                        "space.json",
                        format!(
                            "space document node count {} does not match written documents {}",
                            self.space_doc_ids.len(),
                            self.written_docs.len()
                        ),
                    ));
                }
                for doc_id in &self.space_doc_ids {
                    if !self.written_docs.contains_key(doc_id) {
                        return Err(PackageError::new(
                            ErrorCode::InvalidStructure,
                            "space.json",
                            format!("space node references unwritten document {doc_id:?}"),
                        ));
                    }
                    let space_kind = self
                        .space_doc_kinds
                        .get(doc_id)
                        .copied()
                        .unwrap_or(DocumentKind::Kdoc);
                    let doc_kind = self
                        .doc_kinds
                        .get(doc_id)
                        .copied()
                        .unwrap_or(DocumentKind::Kdoc);
                    if space_kind != doc_kind {
                        return Err(PackageError::new(
                            ErrorCode::ValidationFailed,
                            "space.json",
                            format!(
                                "space node documentKind {:?} does not match document {doc_id:?} kind {:?}",
                                space_kind.as_str(),
                                doc_kind.as_str()
                            ),
                        ));
                    }
                }
                if !self.cover_asset_id.is_empty() && !self.asset_ids.contains(&self.cover_asset_id)
                {
                    return Err(PackageError::new(
                        ErrorCode::ValidationFailed,
                        "space.json",
                        format!(
                            "coverImageAssetId {:?} not found in assets.json",
                            self.cover_asset_id
                        ),
                    ));
                }
            }
            PackageKind::Document => {
                if self.written_docs.len() != 1 {
                    return Err(PackageError::new(
                        ErrorCode::InvalidStructure,
                        "",
                        "kind=document package requires exactly one document",
                    ));
                }
            }
        }

        let mut expected_files = 0usize;
        let mut expected_boards = 0usize;
        for (doc_id, &kind) in &self.doc_kinds {
            match kind {
                DocumentKind::Kdoc => {
                    if self.doc_variant_counts.get(doc_id).copied().unwrap_or(0) == 0 {
                        return Err(PackageError::new(
                            ErrorCode::InvalidStructure,
                            format!("documents/{doc_id}"),
                            "each kdoc document must contain at least one variant",
                        ));
                    }
                }
                DocumentKind::File => {
                    expected_files += 1;
                    if !self.file_doc_ids.contains(doc_id) {
                        return Err(PackageError::new(
                            ErrorCode::InvalidStructure,
                            "resources/files.json",
                            format!("file document {doc_id:?} missing entry in resources/files.json"),
                        ));
                    }
                }
                DocumentKind::Board => {
                    expected_boards += 1;
                    if !self.board_doc_ids.contains(doc_id) {
                        return Err(PackageError::new(
                            ErrorCode::InvalidStructure,
                            "resources/boards.json",
                            format!("board document {doc_id:?} missing entry in resources/boards.json"),
                        ));
                    }
                }
            }
        }
        if expected_files != self.file_count || expected_boards != self.board_count {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "manifest.json",
                "file/board entry counts do not match written documents",
            ));
        }
        for sha in self.written_blobs.keys() {
            if !self.referenced_blobs.contains(sha) {
                return Err(PackageError::new(
                    ErrorCode::InvalidStructure,
                    format!("blobs/{sha}"),
                    format!("unreferenced orphan blob {sha}"),
                ));
            }
        }

        let format_version = if self.file_count > 0 || self.board_count > 0 {
            FORMAT_VERSION_V2
        } else {
            FORMAT_VERSION_V1
        };

        let locales: Vec<String> = if !self.cfg.locales.is_empty() {
            let mut set = BTreeSet::new();
            for loc in &self.cfg.locales {
                set.insert(loc.clone());
            }
            for loc in &self.seen_locales {
                if !set.contains(loc) {
                    return Err(PackageError::new(
                        ErrorCode::ValidationFailed,
                        "/locales",
                        format!("variant locale {loc:?} missing from manifest locales"),
                    ));
                }
            }
            set.into_iter().collect()
        } else {
            self.seen_locales.iter().cloned().collect()
        };

        if format_version == FORMAT_VERSION_V1 && locales.is_empty() {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "/locales",
                "package must include at least one locale",
            ));
        }

        let manifest = Manifest {
            format: FORMAT_NAME.to_string(),
            format_version,
            kind: self.cfg.kind,
            scope: self.cfg.scope,
            kdoc_schema_version: SUPPORTED_KDOC_VERSION,
            exported_at: self.cfg.exported_at.clone(),
            content_mode: self.cfg.content_mode,
            locales,
            source: self.cfg.source.clone(),
            stats: ManifestStats {
                document_count: self.written_docs.len(),
                variant_count: self.variant_count,
                folder_count: self.folder_count,
                asset_count: self.asset_count,
                drawing_count: self.drawing_count,
                snippet_count: self.snippet_count,
                blob_count: self.written_blobs.len(),
                skipped_unapproved_count: self.cfg.skipped_unapproved_count as usize,
                file_count: self.file_count,
                board_count: self.board_count,
            },
            files: self.files.values().cloned().collect(),
            template_meta: self.cfg.template_meta.clone(),
        };

        let manifest_raw = validate_and_marshal("manifest", "manifest.json", &manifest)?;
        self.reserve_entry_slot("manifest.json")?;
        self.zw
            .start_file("manifest.json", deterministic_zip_options())
            .map_err(|e| PackageError::new(ErrorCode::Io, "manifest.json", e.to_string()))?;
        self.zw
            .write_all(&manifest_raw)
            .map_err(|e| PackageError::io("manifest.json", e))?;

        let bw = self
            .zw
            .finish()
            .map_err(|e| PackageError::new(ErrorCode::Io, "", format!("finish zip: {e}")))?;
        let inner = bw
            .into_inner()
            .map_err(|e| PackageError::io("", e.into_error()))?;
        Ok((inner, manifest))
    }

    fn reserve_entry_slot(&self, entry_path: &str) -> Result<(), PackageError> {
        if self.files.len() + 1 >= self.cfg.max_files {
            return Err(PackageError::new(
                ErrorCode::TransferLimit,
                entry_path,
                format!("archive file count exceeds max {}", self.cfg.max_files),
            ));
        }
        Ok(())
    }

    fn write_entry_bytes(&mut self, entry_path: &str, data: &[u8]) -> Result<(), PackageError> {
        self.reserve_entry_slot(entry_path)?;
        self.zw
            .start_file(entry_path, deterministic_zip_options())
            .map_err(|e| PackageError::new(ErrorCode::Io, entry_path, e.to_string()))?;
        self.zw
            .write_all(data)
            .map_err(|e| PackageError::io(entry_path, e))?;
        self.files.insert(
            entry_path.to_string(),
            FileEntry {
                path: entry_path.to_string(),
                sha256: hex_sha256(data),
                bytes: data.len() as u64,
            },
        );
        Ok(())
    }

    fn check_written_blob(
        &self,
        sha: &str,
        expected_bytes: u64,
        path: &str,
    ) -> Result<(), PackageError> {
        let Some(&actual_bytes) = self.written_blobs.get(sha) else {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                path,
                format!("references missing blob {sha}"),
            ));
        };
        if actual_bytes != expected_bytes {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                path,
                format!("declared byte size {expected_bytes} does not match blob {actual_bytes}"),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn check_vector_blobs(
        &self,
        idx: usize,
        schema_sha: &str,
        schema_bytes: u64,
        schema_path: &str,
        svg_sha: &str,
        svg_bytes: u64,
        svg_path: &str,
        png_sha: Option<&str>,
        png_bytes: Option<u64>,
        png_path: Option<&str>,
        label: &str,
    ) -> Result<(), PackageError> {
        if schema_bytes > self.cfg.max_drawing_schema_bytes {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                format!("/{idx}/schemaBytes"),
                format!("{label} schema exceeds limit {}", self.cfg.max_drawing_schema_bytes),
            ));
        }
        if svg_bytes > self.cfg.max_drawing_svg_bytes {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                format!("/{idx}/svgBytes"),
                format!("{label} svg exceeds limit {}", self.cfg.max_drawing_svg_bytes),
            ));
        }
        self.check_written_blob(schema_sha, schema_bytes, schema_path)?;
        self.check_written_blob(svg_sha, svg_bytes, svg_path)?;
        if png_sha.is_some() || png_bytes.is_some() || png_path.is_some() {
            match (png_sha, png_bytes, png_path) {
                (Some(ps), Some(pb), Some(pp)) => {
                    if pb > self.cfg.max_drawing_png_bytes {
                        return Err(PackageError::new(
                            ErrorCode::AssetTooLarge,
                            format!("/{idx}/pngBytes"),
                            format!("{label} png exceeds limit {}", self.cfg.max_drawing_png_bytes),
                        ));
                    }
                    self.check_written_blob(ps, pb, pp)?;
                }
                _ => {
                    return Err(PackageError::new(
                        ErrorCode::ValidationFailed,
                        format!("/{idx}"),
                        format!("incomplete png triple in {label}"),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// Writes a complete deterministic `.dfpkg` V1/V2 package matching Go entry ordering.
pub fn write_package<W: Write + Seek>(
    dst: W,
    input: &mut PackageInput,
) -> Result<(W, Manifest), PackageError> {
    let mut sw = StreamWriter::new(dst, input.config.clone())?;

    let mut blob_keys: BTreeSet<String> = BTreeSet::new();
    for k in input.blobs.keys() {
        blob_keys.insert(k.clone());
    }
    for k in input.blob_streams.keys() {
        blob_keys.insert(k.clone());
    }
    let file_blob_shas: HashSet<&str> = input.files.iter().map(|f| f.sha256.as_str()).collect();

    for sha in blob_keys {
        let is_file_blob = file_blob_shas.contains(sha.as_str());
        let max_bytes = if is_file_blob {
            sw.cfg.max_file_bytes
        } else {
            sw.cfg.max_asset_bytes
        };
        if let Some(data) = input.blobs.get(&sha) {
            if is_file_blob {
                sw.write_stored_blob(&sha, io::Cursor::new(data.as_slice()), max_bytes)?;
            } else {
                sw.write_blob(&sha, io::Cursor::new(data.as_slice()), max_bytes)?;
            }
        } else if let Some(opener) = input.blob_streams.get_mut(&sha) {
            let reader = opener().map_err(|e| PackageError::io(format!("blobs/{sha}"), e))?;
            if is_file_blob {
                sw.write_stored_blob(&sha, reader, max_bytes)?;
            } else {
                sw.write_blob(&sha, reader, max_bytes)?;
            }
        }
    }

    if let Some(space) = &input.space {
        sw.write_space(space)?;
    }

    let mut doc_indices: Vec<usize> = (0..input.documents.len()).collect();
    doc_indices.sort_by(|&a, &b| {
        input.documents[a]
            .document
            .original_id
            .cmp(&input.documents[b].document.original_id)
    });
    for idx in doc_indices {
        let bundle = &input.documents[idx];
        sw.write_document(&bundle.document)?;
        let mut var_indices: Vec<usize> = (0..bundle.variants.len()).collect();
        var_indices.sort_by(|&a, &b| bundle.variants[a].locale.cmp(&bundle.variants[b].locale));
        for v_idx in var_indices {
            sw.write_variant(&bundle.document.original_id, &bundle.variants[v_idx])?;
        }
    }

    sw.write_assets(&input.assets)?;
    sw.write_drawings(&input.drawings)?;
    sw.write_snippets(&input.snippets)?;

    if !input.files.is_empty() {
        let mut sorted_files = input.files.clone();
        sorted_files.sort_by(|a, b| a.document_id.cmp(&b.document_id));
        sw.write_files(&sorted_files)?;
    }
    if !input.boards.is_empty() {
        let mut sorted_boards = input.boards.clone();
        sorted_boards.sort_by(|a, b| a.document_id.cmp(&b.document_id));
        sw.write_boards(&sorted_boards)?;
    }

    sw.close()
}

/// Convenience wrapper writing a complete `.dfpkg` archive into an owned `Vec<u8>`.
pub fn write_package_bytes(input: &mut PackageInput) -> Result<(Vec<u8>, Manifest), PackageError> {
    let cursor = io::Cursor::new(Vec::new());
    let (cursor, manifest) = write_package(cursor, input)?;
    Ok((cursor.into_inner(), manifest))
}

fn zip_options(method: CompressionMethod) -> SimpleFileOptions {
    deterministic_zip_options().compression_method(method)
}

fn validate_and_marshal<T: Serialize + ?Sized>(
    target: &str,
    entry_path: &str,
    value: &T,
) -> Result<Vec<u8>, PackageError> {
    let dom = serde_json::to_value(value).map_err(|e| {
        PackageError::new(
            ErrorCode::ValidationFailed,
            entry_path,
            format!("marshal {target} failed: {e}"),
        )
    })?;
    let res = validator::validate(target, &dom)
        .map_err(|e| PackageError::new(ErrorCode::ValidationFailed, entry_path, e))?;
    if res.verdict != Verdict::Valid {
        let msg = res
            .issues
            .first()
            .map(|i| format!("{target} failed schema validation ({})", i.message))
            .unwrap_or_else(|| format!("{target} failed schema validation"));
        return Err(PackageError::with_issues(
            ErrorCode::ValidationFailed,
            entry_path,
            msg,
            res.issues,
        ));
    }
    serde_json::to_vec(value).map_err(|e| {
        PackageError::new(
            ErrorCode::ValidationFailed,
            entry_path,
            format!("marshal {target} failed: {e}"),
        )
    })
}
