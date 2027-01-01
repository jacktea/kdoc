//! Nested ZIP archive reader and two-phase cross-page link resolver for
//! Notion exports mirroring `transfer/notion/archive.go`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Cursor;

use kdoc_markdown::ResolvedLocalImage;
use kdoc_transfer::{
    ArchiveImportPreview, ImportArchiveState, ImportBlockingCode, ImportBlockingError,
    ImportImageRef, ImportLinkStats, ImportTreeNode, ImportWarning, ImportWarningCode,
    MAX_IMPORT_WARNINGS, MAX_SPACE_TREE_DEPTH, NodeKind, TransferError, ZIP_BOMB_RATIO_THRESHOLD,
    clamp_title, deterministic_doc_placeholder_id, is_zip_symlink, new_import_blocking_error,
    new_import_warning, posix_path_base, posix_path_ext, read_zip_entry_bounded, sha256_hex,
    sniff_import_image_media_type, validate_kdoc_body,
};
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value, json};
use zip::ZipArchive;

use super::parse::{parse_markdown, strip_notion_id};
use super::{NotionError, ParseOptions, ParsedDocument};

pub const DEFAULT_MAX_ARCHIVE_FILES: usize = 20_000;
pub const DEFAULT_MAX_ARCHIVE_DOCUMENTS: usize = 5_000;
pub const DEFAULT_MAX_MARKDOWN_ENTRY_BYTES: u64 = 16 << 20;
pub const DEFAULT_MAX_IMAGE_ENTRY_BYTES: u64 = 16 << 20;
pub const DEFAULT_MAX_NESTED_ZIP_BYTES: u64 = 64 << 20;
pub const DEFAULT_MAX_EXPANSION_RATIO: usize = 20;
pub const DEFAULT_MAX_NESTED_ZIP_DEPTH: usize = 1;

#[derive(Debug, Clone, Default)]
pub struct ArchiveParseOptions {
    pub max_files: usize,
    pub max_documents: usize,
    pub max_markdown_entry_bytes: u64,
    pub max_image_entry_bytes: u64,
    pub max_nested_zip_bytes: u64,
    pub max_expansion_ratio: usize,
    pub max_tree_depth: usize,
}

impl ArchiveParseOptions {
    fn with_defaults(&self) -> Self {
        Self {
            max_files: if self.max_files == 0 {
                DEFAULT_MAX_ARCHIVE_FILES
            } else {
                self.max_files
            },
            max_documents: if self.max_documents == 0 {
                DEFAULT_MAX_ARCHIVE_DOCUMENTS
            } else {
                self.max_documents
            },
            max_markdown_entry_bytes: if self.max_markdown_entry_bytes == 0 {
                DEFAULT_MAX_MARKDOWN_ENTRY_BYTES
            } else {
                self.max_markdown_entry_bytes
            },
            max_image_entry_bytes: if self.max_image_entry_bytes == 0 {
                DEFAULT_MAX_IMAGE_ENTRY_BYTES
            } else {
                self.max_image_entry_bytes
            },
            max_nested_zip_bytes: if self.max_nested_zip_bytes == 0 {
                DEFAULT_MAX_NESTED_ZIP_BYTES
            } else {
                self.max_nested_zip_bytes
            },
            max_expansion_ratio: if self.max_expansion_ratio == 0 {
                DEFAULT_MAX_EXPANSION_RATIO
            } else {
                self.max_expansion_ratio
            },
            max_tree_depth: if self.max_tree_depth == 0 {
                MAX_SPACE_TREE_DEPTH
            } else {
                self.max_tree_depth
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedArchiveDocument {
    pub entry_path: String,
    pub tree_path: String,
    pub placeholder_doc_id: String,
    pub notion_page_id: String,
    pub parsed: ParsedDocument,
}

#[derive(Debug, Clone)]
pub struct ParsedArchiveNode {
    pub path: String,
    pub kind: NodeKind,
    pub title: String,
    pub depth: usize,
    pub entry_path: String,
    pub document_count: usize,
    pub byte_size: usize,
    pub children: Vec<ParsedArchiveNode>,
}

#[derive(Debug, Clone)]
pub struct ParsedArchive {
    pub state: ImportArchiveState,
    pub document_count: usize,
    pub folder_count: usize,
    pub image_count: usize,
    pub byte_size: usize,
    pub source_sha256: String,
    pub link_stats: ImportLinkStats,
    pub tree: Vec<ParsedArchiveNode>,
    pub documents: Vec<ParsedArchiveDocument>,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub warnings: Vec<ImportWarning>,
    pub blocking_errors: Vec<ImportBlockingError>,
}

impl Default for ParsedArchive {
    fn default() -> Self {
        Self {
            state: ImportArchiveState::Ready,
            document_count: 0,
            folder_count: 0,
            image_count: 0,
            byte_size: 0,
            source_sha256: String::new(),
            link_stats: ImportLinkStats::default(),
            tree: Vec::new(),
            documents: Vec::new(),
            images: Vec::new(),
            image_bytes: HashMap::new(),
            warnings: Vec::new(),
            blocking_errors: Vec::new(),
        }
    }
}

impl ParsedArchive {
    pub fn to_archive_import_preview(
        &self,
        preview_job_id: Option<&str>,
        expires_at: Option<&str>,
    ) -> ArchiveImportPreview {
        fn convert(nodes: &[ParsedArchiveNode]) -> Vec<ImportTreeNode> {
            nodes
                .iter()
                .map(|n| ImportTreeNode {
                    path: n.path.clone(),
                    kind: n.kind,
                    title: n.title.clone(),
                    depth: n.depth,
                    directory_folded: false,
                    entry_path: n.entry_path.clone(),
                    document_count: n.document_count,
                    byte_size: n.byte_size,
                    children: convert(&n.children),
                })
                .collect()
        }
        ArchiveImportPreview {
            state: self.state,
            mode: "archive".to_string(),
            format: "archive_notion".to_string(),
            preview_job_id: preview_job_id.map(str::to_string),
            expires_at: expires_at.map(str::to_string),
            document_count: self.document_count,
            folder_count: self.folder_count,
            image_count: self.image_count,
            byte_size: self.byte_size,
            source_sha256: self.source_sha256.clone(),
            link_stats: self.link_stats,
            tree: convert(&self.tree),
            warnings: self.warnings.clone(),
            blocking_errors: self.blocking_errors.clone(),
        }
    }
}

struct CollectedZip {
    md_entries: BTreeMap<String, Vec<u8>>,
    img_entries: HashMap<String, Vec<u8>>,
    file_count: usize,
    warnings: Vec<ImportWarning>,
    blocking: Vec<ImportBlockingError>,
}

pub fn parse_archive(
    raw: &[u8],
    opts: &ArchiveParseOptions,
) -> Result<ParsedArchive, NotionError> {
    let opts = opts.with_defaults();
    let mut archive = ParsedArchive {
        state: ImportArchiveState::Ready,
        byte_size: raw.len(),
        source_sha256: sha256_hex(raw),
        ..Default::default()
    };

    let mut collected = CollectedZip {
        md_entries: BTreeMap::new(),
        img_entries: HashMap::new(),
        file_count: 0,
        warnings: Vec::new(),
        blocking: Vec::new(),
    };
    collect_zip(raw, 0, &opts, &mut collected)?;

    archive.warnings.extend(collected.warnings);
    if !collected.blocking.is_empty() {
        archive.state = ImportArchiveState::Blocked;
        archive.blocking_errors = collected.blocking;
        return Ok(archive);
    }
    if collected.md_entries.is_empty() {
        archive.state = ImportArchiveState::Blocked;
        archive.blocking_errors.push(new_import_blocking_error(
            ImportBlockingCode::InvalidPackageStructure,
            "Notion archive contains no Markdown documents",
            "",
        ));
        return Ok(archive);
    }

    // Phase 1: parse each Markdown entry with deferred links.
    let mut doc_id_by_entry: HashMap<String, String> = HashMap::new();
    let mut doc_id_by_notion_id: HashMap<String, String> = HashMap::new();
    let mut seen_img_ids: HashSet<String> = HashSet::new();
    let mut docs = Vec::with_capacity(collected.md_entries.len());

    for (seq, (entry_path, md_bytes)) in collected.md_entries.iter().enumerate() {
        let depth = entry_path.matches('/').count() + 1;
        if depth > opts.max_tree_depth {
            archive.state = ImportArchiveState::Blocked;
            archive.blocking_errors.push(new_import_blocking_error(
                ImportBlockingCode::ImportTreeDepthExceeded,
                "archive folder nesting exceeds max tree depth",
                entry_path,
            ));
            return Ok(archive);
        }
        let doc_id = deterministic_doc_placeholder_id(entry_path, seq + 1);
        let dir = posix_dir(entry_path);
        let img_resolver = |href: &str| -> Option<ResolvedLocalImage> {
            let decoded = percent_decode_str(href).decode_utf8().ok()?;
            let clean = resolve_relative_posix(&dir, &decoded)?;
            let data = collected.img_entries.get(&clean)?.clone();
            let media_type = sniff_import_image_media_type(&data, &clean)?.to_string();
            Some(ResolvedLocalImage {
                resolved_source_ref: clean,
                data,
                media_type,
            })
        };
        let parsed = match parse_markdown(
            md_bytes,
            &ParseOptions {
                file_name: posix_path_base(entry_path).to_string(),
                entry_path: entry_path.clone(),
                previous_body: None,
                resolve_local_image: Some(&img_resolver),
                defer_links: true,
            },
        ) {
            Ok(doc) => doc,
            Err(err) => {
                archive.state = ImportArchiveState::Blocked;
                archive.blocking_errors.push(new_import_blocking_error(
                    ImportBlockingCode::InvalidPackageStructure,
                    &format!("failed to parse markdown entry: {err}"),
                    entry_path,
                ));
                return Ok(archive);
            }
        };
        doc_id_by_entry.insert(entry_path.clone(), doc_id.clone());
        if !parsed.notion_page_id.is_empty() {
            doc_id_by_notion_id.insert(parsed.notion_page_id.clone(), doc_id.clone());
        }
        for img in &parsed.images {
            if seen_img_ids.insert(img.placeholder_asset_id.clone()) {
                archive.images.push(img.clone());
                if let Some(bytes) = parsed.image_bytes.get(&img.placeholder_asset_id) {
                    archive
                        .image_bytes
                        .insert(img.placeholder_asset_id.clone(), bytes.clone());
                }
            }
        }
        for w in &parsed.warnings {
            if archive.warnings.len() < MAX_IMPORT_WARNINGS {
                archive.warnings.push(w.clone());
            }
        }
        let tree_path = strip_notion_path_segments(entry_path);
        docs.push(ParsedArchiveDocument {
            entry_path: entry_path.clone(),
            tree_path,
            placeholder_doc_id: doc_id,
            notion_page_id: parsed.notion_page_id.clone(),
            parsed,
        });
    }

    // Phase 2: resolve __pendingLink marks into documentLink or plain text + validate.
    let mut link_stats = ImportLinkStats::default();
    for doc in &mut docs {
        let dir = posix_dir(&doc.entry_path);
        let mut doc_warnings = Vec::new();
        resolve_pending_links(
            &mut doc.parsed.body,
            &dir,
            &doc.entry_path,
            &doc_id_by_entry,
            &doc_id_by_notion_id,
            &mut doc.parsed.link_stats,
            &mut doc_warnings,
        );
        for w in doc_warnings {
            if archive.warnings.len() < MAX_IMPORT_WARNINGS {
                archive.warnings.push(w);
            }
        }
        if let Err(err) = validate_kdoc_body(&doc.parsed.body) {
            archive.state = ImportArchiveState::Blocked;
            archive.blocking_errors.push(new_import_blocking_error(
                ImportBlockingCode::InvalidPackageStructure,
                &err.to_string(),
                &doc.entry_path,
            ));
            return Ok(archive);
        }
        link_stats.external += doc.parsed.link_stats.external;
        link_stats.relative_total += doc.parsed.link_stats.relative_total;
        link_stats.resolved += doc.parsed.link_stats.resolved;
        link_stats.unresolved += doc.parsed.link_stats.unresolved;
    }

    let (tree, folder_count) = build_notion_tree(&docs);
    archive.document_count = docs.len();
    archive.folder_count = folder_count;
    archive.image_count = archive.images.len();
    archive.link_stats = link_stats;
    archive.tree = tree;
    archive.documents = docs;
    Ok(archive)
}

fn collect_zip(
    raw: &[u8],
    nested_depth: usize,
    opts: &ArchiveParseOptions,
    out: &mut CollectedZip,
) -> Result<(), NotionError> {
    let mut zr = ZipArchive::new(Cursor::new(raw))
        .map_err(|e| NotionError::InvalidArchive(format!("invalid zip: {e}")))?;

    for i in 0..zr.len() {
        let mut f = zr
            .by_index(i)
            .map_err(|e| NotionError::InvalidArchive(format!("zip entry error: {e}")))?;
        let raw_name = f.name().to_string();
        if is_zip_symlink(&f) {
            out.blocking.push(new_import_blocking_error(
                ImportBlockingCode::ImportArchiveUnsafe,
                "symlink entry forbidden in Notion archive",
                &raw_name,
            ));
            return Ok(());
        }
        let is_dir = f.is_dir() || raw_name.ends_with('/');
        let trimmed = raw_name.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let Some(clean) = validate_archive_path(trimmed) else {
            out.blocking.push(new_import_blocking_error(
                ImportBlockingCode::ImportArchiveUnsafe,
                "unsafe path traversal or absolute path in archive",
                &raw_name,
            ));
            return Ok(());
        };
        if is_dir {
            continue;
        }
        if is_system_file(&clean) {
            if out.warnings.len() < MAX_IMPORT_WARNINGS {
                out.warnings.push(new_import_warning(
                    ImportWarningCode::SystemFileIgnored,
                    "ignored OS metadata file",
                    &clean,
                ));
            }
            continue;
        }

        out.file_count += 1;
        if out.file_count > opts.max_files {
            out.blocking.push(new_import_blocking_error(
                ImportBlockingCode::TransferLimitExceeded,
                "archive file count exceeds safety limit",
                &clean,
            ));
            return Ok(());
        }

        let ext = posix_path_ext(&clean).to_ascii_lowercase();
        match ext.as_str() {
            ".zip" => {
                if nested_depth >= DEFAULT_MAX_NESTED_ZIP_DEPTH {
                    out.blocking.push(new_import_blocking_error(
                        ImportBlockingCode::ImportArchiveUnsafe,
                        "nested zip depth exceeded",
                        &clean,
                    ));
                    return Ok(());
                }
                match read_zip_entry_bounded(
                    &mut f,
                    opts.max_nested_zip_bytes,
                    opts.max_expansion_ratio,
                    ZIP_BOMB_RATIO_THRESHOLD,
                ) {
                    Ok(nested_bytes) => {
                        collect_zip(&nested_bytes, nested_depth + 1, opts, out)?;
                        if !out.blocking.is_empty() {
                            return Ok(());
                        }
                    }
                    Err(e) => {
                        let code = match e {
                            TransferError::ZipEntryTooLarge { .. }
                            | TransferError::ZipExpansionTooLarge { .. } => {
                                ImportBlockingCode::ImportPayloadTooLarge
                            }
                            _ => ImportBlockingCode::ImportArchiveUnsafe,
                        };
                        out.blocking
                            .push(new_import_blocking_error(code, &e.to_string(), &clean));
                        return Ok(());
                    }
                }
            }
            ".md" | ".markdown" => {
                if out.md_entries.len() >= opts.max_documents {
                    out.blocking.push(new_import_blocking_error(
                        ImportBlockingCode::TransferLimitExceeded,
                        "archive document count exceeds limit",
                        &clean,
                    ));
                    return Ok(());
                }
                match read_zip_entry_bounded(
                    &mut f,
                    opts.max_markdown_entry_bytes,
                    opts.max_expansion_ratio,
                    ZIP_BOMB_RATIO_THRESHOLD,
                ) {
                    Ok(bytes) => {
                        out.md_entries.insert(clean, bytes);
                    }
                    Err(e) => {
                        out.blocking.push(new_import_blocking_error(
                            ImportBlockingCode::ImportPayloadTooLarge,
                            &e.to_string(),
                            &clean,
                        ));
                        return Ok(());
                    }
                }
            }
            ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".svg" => {
                match read_zip_entry_bounded(
                    &mut f,
                    opts.max_image_entry_bytes,
                    opts.max_expansion_ratio,
                    ZIP_BOMB_RATIO_THRESHOLD,
                ) {
                    Ok(bytes) => {
                        out.img_entries.insert(clean, bytes);
                    }
                    Err(e) => {
                        out.blocking.push(new_import_blocking_error(
                            ImportBlockingCode::ImportPayloadTooLarge,
                            &e.to_string(),
                            &clean,
                        ));
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_archive_path(raw: &str) -> Option<String> {
    if raw.is_empty() || raw.contains('\0') || raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    if raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':' {
        return None;
    }
    let norm = raw.replace('\\', "/");
    let clean = norm.trim_end_matches('/');
    if clean.is_empty() {
        return None;
    }
    for seg in clean.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
    }
    Some(clean.to_string())
}

fn is_system_file(clean_path: &str) -> bool {
    if clean_path.starts_with("__MACOSX/") || clean_path == "__MACOSX" {
        return true;
    }
    let base = posix_path_base(clean_path);
    base == ".DS_Store" || base == "Thumbs.db" || base.starts_with("._")
}

fn posix_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn resolve_relative_posix(dir: &str, raw_href: &str) -> Option<String> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') {
        return None;
    }
    let mut segs: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    let norm = trimmed.replace('\\', "/");
    for part in norm.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            other => segs.push(other),
        }
    }
    (!segs.is_empty()).then(|| segs.join("/"))
}

fn strip_notion_path_segments(entry_path: &str) -> String {
    let parts: Vec<&str> = entry_path.split('/').collect();
    let mut out = Vec::with_capacity(parts.len());
    for (i, part) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        let target = if is_last {
            let ext = posix_path_ext(part);
            part.strip_suffix(ext).unwrap_or(part)
        } else {
            part
        };
        let (clean, _) = strip_notion_id(target);
        out.push(clamp_title(&clean, "Untitled"));
    }
    out.join("/")
}

fn resolve_pending_links(
    node: &mut Value,
    dir: &str,
    entry_path: &str,
    by_entry: &HashMap<String, String>,
    by_notion_id: &HashMap<String, String>,
    stats: &mut ImportLinkStats,
    warnings: &mut Vec<ImportWarning>,
) {
    match node {
        Value::Object(map) => {
            if let Some(marks_val) = map.get_mut("marks").and_then(Value::as_array_mut) {
                let mut next_marks = Vec::with_capacity(marks_val.len());
                for m in marks_val.drain(..) {
                    if m.get("type").and_then(Value::as_str) == Some("__pendingLink") {
                        let raw_href = m
                            .get("attrs")
                            .and_then(|a| a.get("rawHref"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let occ_id = m
                            .get("attrs")
                            .and_then(|a| a.get("occurrenceId"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        stats.relative_total += 1;
                        if let Some(target_doc_id) =
                            match_notion_link_target(dir, raw_href, by_entry, by_notion_id)
                        {
                            stats.resolved += 1;
                            let mut attrs = Map::new();
                            attrs.insert(
                                "occurrenceId".to_string(),
                                Value::String(occ_id.to_string()),
                            );
                            attrs.insert(
                                "documentId".to_string(),
                                Value::String(target_doc_id),
                            );
                            next_marks.push(json!({ "type": "documentLink", "attrs": attrs }));
                        } else {
                            stats.unresolved += 1;
                            warnings.push(new_import_warning(
                                ImportWarningCode::LinkTargetUnresolved,
                                &format!("unresolved Notion page link {raw_href:?}"),
                                entry_path,
                            ));
                        }
                    } else {
                        next_marks.push(m);
                    }
                }
                if next_marks.is_empty() {
                    map.remove("marks");
                } else {
                    *marks_val = next_marks;
                }
            }
            if let Some(ch) = map.get_mut("content") {
                resolve_pending_links(
                    ch,
                    dir,
                    entry_path,
                    by_entry,
                    by_notion_id,
                    stats,
                    warnings,
                );
            }
        }
        Value::Array(arr) => {
            for item in arr {
                resolve_pending_links(
                    item,
                    dir,
                    entry_path,
                    by_entry,
                    by_notion_id,
                    stats,
                    warnings,
                );
            }
        }
        _ => {}
    }
}

fn match_notion_link_target(
    dir: &str,
    raw_href: &str,
    by_entry: &HashMap<String, String>,
    by_notion_id: &HashMap<String, String>,
) -> Option<String> {
    let trimmed = raw_href.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let path_only = trimmed.split('#').next().unwrap_or(trimmed);
    let decoded = percent_decode_str(path_only).decode_utf8().ok()?;
    if let Some(resolved) = resolve_relative_posix(dir, &decoded)
        && let Some(id) = by_entry.get(&resolved)
    {
        return Some(id.clone());
    }
    let base = posix_path_base(&decoded);
    let ext = posix_path_ext(base);
    let stem = base.strip_suffix(ext).unwrap_or(base);
    let (_, notion_id) = strip_notion_id(stem);
    if !notion_id.is_empty() {
        return by_notion_id.get(&notion_id).cloned();
    }
    None
}

fn build_notion_tree(docs: &[ParsedArchiveDocument]) -> (Vec<ParsedArchiveNode>, usize) {
    let mut folders: BTreeMap<String, ParsedArchiveNode> = BTreeMap::new();
    let mut roots: Vec<ParsedArchiveNode> = Vec::new();
    let mut children_map: BTreeMap<String, Vec<ParsedArchiveNode>> = BTreeMap::new();

    for doc in docs {
        let segs: Vec<&str> = doc.tree_path.split('/').collect();
        for depth in 1..segs.len() {
            let folder_path = segs[..depth].join("/");
            folders
                .entry(folder_path.clone())
                .or_insert_with(|| ParsedArchiveNode {
                    path: folder_path,
                    kind: NodeKind::Folder,
                    title: segs[depth - 1].to_string(),
                    depth,
                    entry_path: String::new(),
                    document_count: 0,
                    byte_size: 0,
                    children: Vec::new(),
                });
        }
        let doc_node = ParsedArchiveNode {
            path: doc.tree_path.clone(),
            kind: NodeKind::Document,
            title: doc.parsed.suggested_title.clone(),
            depth: segs.len(),
            entry_path: doc.entry_path.clone(),
            document_count: 1,
            byte_size: doc.parsed.byte_size,
            children: Vec::new(),
        };
        if segs.len() == 1 {
            roots.push(doc_node);
        } else {
            let parent = segs[..segs.len() - 1].join("/");
            children_map.entry(parent).or_default().push(doc_node);
        }
    }

    let folder_count = folders.len();
    let mut folder_paths: Vec<String> = folders.keys().cloned().collect();
    folder_paths.sort_by_key(|p| std::cmp::Reverse(p.matches('/').count()));

    for fp in folder_paths {
        let mut node = folders.remove(&fp).expect("present");
        if let Some(ch) = children_map.remove(&fp) {
            node.children = ch;
        }
        node.document_count = node.children.iter().map(|c| c.document_count).sum();
        node.byte_size = node.children.iter().map(|c| c.byte_size).sum();
        if let Some((parent, _)) = fp.rsplit_once('/') {
            children_map.entry(parent.to_string()).or_default().push(node);
        } else {
            roots.push(node);
        }
    }
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    (roots, folder_count)
}
