//! Single-pass fail-closed streaming `.dfpkg` V1/V2 reader mirroring
//! `transfer/nativepkg/reader.go`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use kdoc_core::Verdict;
use kdoc_transfer::{
    TransferError, ZIP_BOMB_RATIO_THRESHOLD, copy_zip_entry_bounded, is_zip_symlink,
    read_zip_entry_bounded,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::model::{
    AssetEntry, BoardDocumentEntry, DEFAULT_MAX_ASSET_BYTES, DEFAULT_MAX_DOCUMENTS,
    DEFAULT_MAX_DRAWING_PNG_BYTES, DEFAULT_MAX_DRAWING_SCHEMA_BYTES, DEFAULT_MAX_DRAWING_SVG_BYTES,
    DEFAULT_MAX_EXPANSION_RATIO, DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_FILES,
    DEFAULT_MAX_KDOC_JSON_BYTES, DEFAULT_MAX_METADATA_BYTES, DEFAULT_MAX_TREE_DEPTH,
    DocumentBundle, DocumentKind, DocumentMetadata, DrawingEntry, ErrorCode, FORMAT_NAME,
    FORMAT_VERSION_V1, FileDocumentEntry, FileEntry, Manifest, PackageError, PackageKind,
    SUPPORTED_FORMAT_VERSION, SUPPORTED_KDOC_VERSION, SnippetEntry, SpaceNodeKind, SpaceSnapshot,
    TemplateMeta, Variant, hex_lower, hex_sha256, is_safe_archive_path, is_valid_id,
    is_valid_locale, is_valid_sha256_hex, json_value_as_whole_i64, validate_space_tree,
};
use crate::validator;

/// Security and resource limits for opening a `.dfpkg` archive.
/// Fields set to `0` fall back to the corresponding `DEFAULT_*` constant.
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    pub max_expansion_ratio: usize,
    pub ratio_threshold: u64,
    pub max_files: usize,
    pub max_documents: usize,
    pub max_tree_depth: usize,
    pub max_asset_bytes: u64,
    pub max_file_bytes: u64,
    pub max_kdoc_json_bytes: u64,
    pub max_drawing_schema_bytes: u64,
    pub max_drawing_svg_bytes: u64,
    pub max_drawing_png_bytes: u64,
    pub max_metadata_bytes: u64,
}

impl ReadOptions {
    fn normalized(opts: Option<&Self>) -> Self {
        let mut cfg = opts.cloned().unwrap_or_default();
        if cfg.max_expansion_ratio == 0 {
            cfg.max_expansion_ratio = DEFAULT_MAX_EXPANSION_RATIO;
        }
        if cfg.ratio_threshold == 0 {
            cfg.ratio_threshold = ZIP_BOMB_RATIO_THRESHOLD;
        }
        if cfg.max_files == 0 {
            cfg.max_files = DEFAULT_MAX_FILES;
        }
        if cfg.max_documents == 0 {
            cfg.max_documents = DEFAULT_MAX_DOCUMENTS;
        }
        if cfg.max_tree_depth == 0 {
            cfg.max_tree_depth = DEFAULT_MAX_TREE_DEPTH;
        }
        if cfg.max_asset_bytes == 0 {
            cfg.max_asset_bytes = DEFAULT_MAX_ASSET_BYTES;
        }
        if cfg.max_file_bytes == 0 {
            cfg.max_file_bytes = DEFAULT_MAX_FILE_BYTES;
        }
        if cfg.max_kdoc_json_bytes == 0 {
            cfg.max_kdoc_json_bytes = DEFAULT_MAX_KDOC_JSON_BYTES;
        }
        if cfg.max_drawing_schema_bytes == 0 {
            cfg.max_drawing_schema_bytes = DEFAULT_MAX_DRAWING_SCHEMA_BYTES;
        }
        if cfg.max_drawing_svg_bytes == 0 {
            cfg.max_drawing_svg_bytes = DEFAULT_MAX_DRAWING_SVG_BYTES;
        }
        if cfg.max_drawing_png_bytes == 0 {
            cfg.max_drawing_png_bytes = DEFAULT_MAX_DRAWING_PNG_BYTES;
        }
        if cfg.max_metadata_bytes == 0 {
            cfg.max_metadata_bytes = DEFAULT_MAX_METADATA_BYTES;
        }
        cfg
    }
}

/// Verified `.dfpkg` archive supporting lazy streaming blob extraction.
pub struct Archive<R: Read + Seek> {
    pub manifest: Manifest,
    pub space: Option<SpaceSnapshot>,
    pub documents: Vec<DocumentBundle>,
    pub assets: Vec<AssetEntry>,
    pub drawings: Vec<DrawingEntry>,
    pub snippets: Vec<SnippetEntry>,
    pub files: Vec<FileDocumentEntry>,
    pub boards: Vec<BoardDocumentEntry>,

    zip: ZipArchive<R>,
    opts: ReadOptions,
    zip_indices: HashMap<String, usize>,
    blob_entries: HashMap<String, FileEntry>,
    blob_max_bytes: HashMap<String, u64>,
    docs_by_id: HashMap<String, usize>,
    files_by_doc_id: HashMap<String, usize>,
    boards_by_doc_id: HashMap<String, usize>,
}

impl<R: Read + Seek> Archive<R> {
    pub fn document_by_id(&self, doc_id: &str) -> Option<&DocumentBundle> {
        self.docs_by_id.get(doc_id).map(|&i| &self.documents[i])
    }

    pub fn file_for_document(&self, doc_id: &str) -> Option<&FileDocumentEntry> {
        self.files_by_doc_id.get(doc_id).map(|&i| &self.files[i])
    }

    pub fn board_for_document(&self, doc_id: &str) -> Option<&BoardDocumentEntry> {
        self.boards_by_doc_id.get(doc_id).map(|&i| &self.boards[i])
    }

    /// Streams a verified blob to `dst` using the category-specific maximum cap
    /// (`blob_max_bytes`, up to `max_file_bytes` 100 MiB for V2 file documents).
    pub fn copy_blob<W: Write>(&mut self, dst: &mut W, sha256_hex: &str) -> Result<u64, PackageError> {
        if !is_valid_sha256_hex(sha256_hex) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "",
                format!("invalid blob sha256 {sha256_hex:?}"),
            ));
        }
        let blob_path = format!("blobs/{sha256_hex}");
        let entry = self
            .blob_entries
            .get(&blob_path)
            .cloned()
            .ok_or_else(|| {
                PackageError::new(
                    ErrorCode::IntegrityFailed,
                    &blob_path,
                    "blob missing from archive",
                )
            })?;
        let &zip_idx = self.zip_indices.get(&blob_path).ok_or_else(|| {
            PackageError::new(
                ErrorCode::IntegrityFailed,
                &blob_path,
                "blob missing from zip directory",
            )
        })?;
        let max_bytes = self
            .blob_max_bytes
            .get(&blob_path)
            .copied()
            .unwrap_or(self.opts.max_asset_bytes);
        let mut zf = self
            .zip
            .by_index(zip_idx)
            .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, &blob_path, e.to_string()))?;
        let mut tee = Sha256TeeWriter {
            inner: dst,
            hasher: Sha256::new(),
        };
        let written = copy_zip_entry_bounded(
            &mut tee,
            &mut zf,
            Some(max_bytes),
            self.opts.max_expansion_ratio,
            self.opts.ratio_threshold,
        )
        .map_err(|e| classify_zip_read_err(&blob_path, e, true))?;
        let actual_sha = hex_lower(&tee.hasher.finalize());
        if written != entry.bytes || actual_sha != entry.sha256 || actual_sha != sha256_hex {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                &blob_path,
                "blob sha256 or byte size mismatch",
            ));
        }
        Ok(written)
    }

    /// Reads a blob into heap memory, strictly capped at `opts.max_asset_bytes`
    /// (default 8 MiB) so large V2 file blobs cannot exhaust memory.
    pub fn read_blob_bytes(&mut self, sha256_hex: &str) -> Result<Vec<u8>, PackageError> {
        if !is_valid_sha256_hex(sha256_hex) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                "",
                format!("invalid blob sha256 {sha256_hex:?}"),
            ));
        }
        let blob_path = format!("blobs/{sha256_hex}");
        let entry = self
            .blob_entries
            .get(&blob_path)
            .cloned()
            .ok_or_else(|| {
                PackageError::new(
                    ErrorCode::IntegrityFailed,
                    &blob_path,
                    "blob missing from archive",
                )
            })?;
        let &zip_idx = self.zip_indices.get(&blob_path).ok_or_else(|| {
            PackageError::new(
                ErrorCode::IntegrityFailed,
                &blob_path,
                "blob missing from zip directory",
            )
        })?;
        let mut zf = self
            .zip
            .by_index(zip_idx)
            .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, &blob_path, e.to_string()))?;
        let data = read_zip_entry_bounded(
            &mut zf,
            self.opts.max_asset_bytes,
            self.opts.max_expansion_ratio,
            self.opts.ratio_threshold,
        )
        .map_err(|e| classify_zip_read_err(&blob_path, e, true))?;
        let actual_sha = hex_sha256(&data);
        if (data.len() as u64) != entry.bytes
            || actual_sha != entry.sha256
            || actual_sha != sha256_hex
        {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                &blob_path,
                "blob sha256 or byte size mismatch",
            ));
        }
        Ok(data)
    }
}

/// Opens and fully validates a `.dfpkg` archive from an owned byte buffer.
pub fn open_archive_bytes(
    data: Vec<u8>,
    opts: Option<&ReadOptions>,
) -> Result<Archive<Cursor<Vec<u8>>>, PackageError> {
    open_archive(Cursor::new(data), opts)
}

/// Opens and fully validates a `.dfpkg` archive from a borrowed byte slice.
pub fn open_archive_slice<'a>(
    data: &'a [u8],
    opts: Option<&ReadOptions>,
) -> Result<Archive<Cursor<&'a [u8]>>, PackageError> {
    open_archive(Cursor::new(data), opts)
}

/// Opens and fully validates a `.dfpkg` archive from a filesystem path (native only).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_archive_file(
    path: &std::path::Path,
    opts: Option<&ReadOptions>,
) -> Result<Archive<std::fs::File>, PackageError> {
    let file = std::fs::File::open(path)?;
    open_archive(file, opts)
}

/// Opens and executes the full fail-closed 7-stage verification pipeline on a
/// `.dfpkg` V1/V2 archive.
pub fn open_archive<R: Read + Seek>(
    mut reader: R,
    opts: Option<&ReadOptions>,
) -> Result<Archive<R>, PackageError> {
    let cfg = ReadOptions::normalized(opts);
    // Reject shadowed duplicate entries and oversized entry counts before
    // `ZipArchive::new` collapses duplicate central-directory names.
    check_zip_central_directory_duplicates(&mut reader, cfg.max_files)?;
    let mut zip = ZipArchive::new(reader)
        .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, "", format!("open zip: {e}")))?;

    // Stage 1: ZIP structural scan (file count, directories, symlinks, safe paths, duplicates).
    if zip.len() > cfg.max_files {
        return Err(PackageError::new(
            ErrorCode::TransferLimit,
            "",
            format!("archive file count {} exceeds max {}", zip.len(), cfg.max_files),
        ));
    }
    let mut zip_indices: HashMap<String, usize> = HashMap::with_capacity(zip.len());
    for i in 0..zip.len() {
        let entry = zip
            .by_index_raw(i)
            .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, "", e.to_string()))?;
        let name = entry.name().to_string();
        if entry.is_dir() || name.ends_with('/') {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &name,
                "directory entry is forbidden in .dfpkg",
            ));
        }
        if is_zip_symlink(&entry) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &name,
                "symlink entry is forbidden in .dfpkg",
            ));
        }
        if !is_safe_archive_path(&name) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &name,
                format!("unsafe archive path {name:?}"),
            ));
        }
        if zip_indices.contains_key(&name) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &name,
                "duplicate zip entry",
            ));
        }
        zip_indices.insert(name, i);
    }

    // Stage 2: Read manifest.json, fast format/version gate, schema validate, single-pass decode.
    let &manifest_idx = zip_indices.get("manifest.json").ok_or_else(|| {
        PackageError::new(
            ErrorCode::InvalidStructure,
            "manifest.json",
            "missing manifest.json",
        )
    })?;
    let manifest_bytes = {
        let mut zf = zip.by_index(manifest_idx).map_err(|e| {
            PackageError::new(ErrorCode::InvalidStructure, "manifest.json", e.to_string())
        })?;
        read_zip_entry_bounded(
            &mut zf,
            cfg.max_metadata_bytes,
            cfg.max_expansion_ratio,
            cfg.ratio_threshold,
        )
        .map_err(|e| classify_zip_read_err("manifest.json", e, false))?
    };
    let manifest_val: Value = serde_json::from_slice(&manifest_bytes).map_err(|e| {
        PackageError::new(
            ErrorCode::InvalidStructure,
            "manifest.json",
            format!("invalid manifest JSON: {e}"),
        )
    })?;
    let Some(manifest_obj) = manifest_val.as_object() else {
        return Err(PackageError::new(
            ErrorCode::InvalidStructure,
            "manifest.json",
            "manifest.json must be a JSON object",
        ));
    };

    if let Some(fmt_str) = manifest_obj.get("format").and_then(Value::as_str)
        && fmt_str != FORMAT_NAME
    {
        return Err(PackageError::new(
            ErrorCode::InvalidStructure,
            "manifest.json",
            format!("unsupported format {fmt_str:?}"),
        ));
    }
    if let Some(fv) = manifest_obj
        .get("formatVersion")
        .and_then(json_value_as_whole_i64)
        && !(SUPPORTED_FORMAT_VERSION..=2).contains(&fv)
    {
        return Err(PackageError::new(
            ErrorCode::UnsupportedVersion,
            "manifest.json",
            format!("unsupported formatVersion {fv}"),
        ));
    }
    if let Some(kv) = manifest_obj
        .get("kdocSchemaVersion")
        .and_then(json_value_as_whole_i64)
        && kv > SUPPORTED_KDOC_VERSION
    {
        return Err(PackageError::new(
            ErrorCode::UnsupportedVersion,
            "manifest.json",
            format!("unsupported kdocSchemaVersion {kv}"),
        ));
    }

    let manifest_res = validator::validate("manifest", &manifest_val)
        .map_err(|e| PackageError::new(ErrorCode::ValidationFailed, "manifest.json", e))?;
    if manifest_res.verdict != Verdict::Valid {
        let is_structure = manifest_res.issues.iter().any(|iss| {
            matches!(
                iss.code.as_str(),
                "unsafe_path" | "reserved_path" | "duplicate_path"
            )
        });
        let code = if is_structure {
            ErrorCode::InvalidStructure
        } else {
            ErrorCode::ValidationFailed
        };
        let msg = manifest_res
            .issues
            .first()
            .map(|i| i.message.clone())
            .unwrap_or_else(|| "manifest schema validation failed".to_string());
        return Err(PackageError::with_issues(
            code,
            "manifest.json",
            msg,
            manifest_res.issues,
        ));
    }
    // Validate optional forward-compat `templateMeta` strictly if present.
    if let Some(tm_val) = manifest_obj.get("templateMeta")
        && !tm_val.is_null()
    {
        serde_json::from_value::<TemplateMeta>(tm_val.clone()).map_err(|e| {
            PackageError::new(
                ErrorCode::InvalidStructure,
                "manifest.json",
                format!("malformed templateMeta: {e}"),
            )
        })?;
    }
    let manifest: Manifest = decode_from_value("manifest.json", manifest_val)?;

    // Stage 3: Allowlist check and exact 1:1 ZIP <-> manifest.files[] reconciliation.
    let mut declared_files: HashMap<&str, &FileEntry> = HashMap::with_capacity(manifest.files.len());
    for fe in &manifest.files {
        classify_package_path(&fe.path)?;
        if !zip_indices.contains_key(fe.path.as_str()) {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                &fe.path,
                "declared file missing from zip",
            ));
        }
        declared_files.insert(fe.path.as_str(), fe);
    }
    for name in zip_indices.keys() {
        if name == "manifest.json" {
            continue;
        }
        if !declared_files.contains_key(name.as_str()) {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                name,
                "undeclared extra file in zip",
            ));
        }
    }

    // Stage 3a: Read and hash-verify all non-blob JSON entries; defer blobs to Stage 3b.
    let mut json_payloads: HashMap<String, Vec<u8>> = HashMap::new();
    let mut blob_entries: HashMap<String, FileEntry> = HashMap::new();
    let mut doc_json_paths: BTreeMap<String, String> = BTreeMap::new();
    let mut variant_paths: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

    for fe in &manifest.files {
        let kind = classify_package_path(&fe.path)?;
        if manifest.format_version == FORMAT_VERSION_V1
            && matches!(kind, PathKind::Files | PathKind::Boards)
        {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                &fe.path,
                "V1 packages cannot contain resources/files.json or resources/boards.json",
            ));
        }
        if matches!(kind, PathKind::Blob) {
            blob_entries.insert(fe.path.clone(), fe.clone());
            continue;
        }
        let max_bytes = if matches!(kind, PathKind::Variant { .. }) {
            cfg.max_kdoc_json_bytes
        } else {
            cfg.max_metadata_bytes
        };
        let zip_idx = zip_indices[fe.path.as_str()];
        let raw = {
            let mut zf = zip.by_index(zip_idx).map_err(|e| {
                PackageError::new(ErrorCode::InvalidStructure, &fe.path, e.to_string())
            })?;
            read_zip_entry_bounded(
                &mut zf,
                max_bytes,
                cfg.max_expansion_ratio,
                cfg.ratio_threshold,
            )
            .map_err(|e| classify_zip_read_err(&fe.path, e, false))?
        };
        let actual_sha = hex_sha256(&raw);
        if (raw.len() as u64) != fe.bytes || actual_sha != fe.sha256 {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                &fe.path,
                "file sha256 or byte size mismatch",
            ));
        }
        match kind {
            PathKind::Document { doc_id } => {
                doc_json_paths.insert(doc_id.to_string(), fe.path.clone());
            }
            PathKind::Variant { doc_id, locale } => {
                variant_paths
                    .entry(doc_id.to_string())
                    .or_default()
                    .insert(locale.to_string(), fe.path.clone());
            }
            _ => {}
        }
        json_payloads.insert(fe.path.clone(), raw);
    }

    // Stage 4: Validate & single-pass decode JSON entries + cross-file invariants.
    let space: Option<SpaceSnapshot> = match manifest.kind {
        PackageKind::Space => {
            let raw = json_payloads.remove("space.json").ok_or_else(|| {
                PackageError::new(
                    ErrorCode::InvalidStructure,
                    "space.json",
                    "kind=space package requires space.json",
                )
            })?;
            let val = parse_and_validate_json("space", "space.json", &raw)?;
            // Strict check: every SpaceNode.labels value must be a string (even on document nodes).
            if let Some(nodes) = val.get("nodes").and_then(Value::as_array) {
                for (i, n) in nodes.iter().enumerate() {
                    if let Some(labels) = n.get("labels").and_then(Value::as_object) {
                        for (k, lv) in labels {
                            if !lv.is_string() {
                                return Err(PackageError::new(
                                    ErrorCode::InvalidStructure,
                                    "space.json",
                                    format!("node[{i}].labels[{k:?}] must be a string"),
                                ));
                            }
                        }
                    }
                }
            }
            let sp: SpaceSnapshot = decode_from_value("space.json", val)?;
            validate_space_tree(&sp.nodes, cfg.max_tree_depth)?;
            Some(sp)
        }
        PackageKind::Document => {
            if json_payloads.contains_key("space.json") {
                return Err(PackageError::new(
                    ErrorCode::InvalidStructure,
                    "space.json",
                    "space.json is forbidden in kind=document packages",
                ));
            }
            None
        }
    };

    for doc_id in variant_paths.keys() {
        if !doc_json_paths.contains_key(doc_id) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                format!("documents/{doc_id}"),
                "variant exists without corresponding document.json",
            ));
        }
    }
    if doc_json_paths.len() > cfg.max_documents {
        return Err(PackageError::new(
            ErrorCode::TransferLimit,
            "",
            format!(
                "document count {} exceeds max {}",
                doc_json_paths.len(),
                cfg.max_documents
            ),
        ));
    }
    if manifest.kind == PackageKind::Document && doc_json_paths.len() != 1 {
        return Err(PackageError::new(
            ErrorCode::InvalidStructure,
            "",
            "kind=document package must contain exactly one document",
        ));
    }

    let manifest_locales: HashSet<&str> = manifest.locales.iter().map(String::as_str).collect();
    let mut documents: Vec<DocumentBundle> = Vec::with_capacity(doc_json_paths.len());
    let mut docs_by_id: HashMap<String, usize> = HashMap::with_capacity(doc_json_paths.len());
    let mut doc_kinds: HashMap<String, DocumentKind> = HashMap::with_capacity(doc_json_paths.len());
    let mut variant_count = 0usize;

    for (doc_id, doc_path) in &doc_json_paths {
        let raw = json_payloads.remove(doc_path).expect("present");
        let val = parse_and_validate_json("document", doc_path, &raw)?;
        let doc_meta: DocumentMetadata = decode_from_value(doc_path, val)?;
        if doc_meta.original_id != *doc_id {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                doc_path,
                format!(
                    "document originalId {:?} does not match path id {doc_id:?}",
                    doc_meta.original_id
                ),
            ));
        }
        let eff_kind = doc_meta.effective_kind();
        if manifest.format_version == FORMAT_VERSION_V1 && eff_kind != DocumentKind::Kdoc {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                doc_path,
                "V1 packages support only kdoc documents",
            ));
        }
        let loc_map = variant_paths.remove(doc_id).unwrap_or_default();
        if eff_kind != DocumentKind::Kdoc {
            if !loc_map.is_empty() {
                return Err(PackageError::new(
                    ErrorCode::InvalidStructure,
                    format!("documents/{doc_id}"),
                    format!("{} document cannot have locale variants", eff_kind.as_str()),
                ));
            }
        } else if loc_map.is_empty() {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                format!("documents/{doc_id}"),
                "kdoc document must contain at least one variant",
            ));
        }

        let mut variants: Vec<Variant> = Vec::with_capacity(loc_map.len());
        for (loc, vpath) in loc_map {
            let vraw = json_payloads.remove(&vpath).expect("present");
            let vval = parse_and_validate_json("variant", &vpath, &vraw)?;
            let var: Variant = decode_from_value(&vpath, vval)?;
            if var.locale != loc {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    &vpath,
                    format!("variant locale {:?} does not match path locale {loc:?}", var.locale),
                ));
            }
            if !manifest_locales.contains(loc.as_str()) {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    &vpath,
                    format!("variant locale {loc:?} missing from manifest.locales"),
                ));
            }
            variant_count += 1;
            variants.push(var);
        }

        doc_kinds.insert(doc_id.clone(), eff_kind);
        let idx = documents.len();
        docs_by_id.insert(doc_id.clone(), idx);
        documents.push(DocumentBundle {
            document: doc_meta,
            variants,
        });
    }

    // Space tree <-> documents cross-check.
    let mut folder_count = 0usize;
    if let Some(sp) = &space {
        let mut space_doc_ids = HashSet::new();
        for n in &sp.nodes {
            match n.kind {
                SpaceNodeKind::Folder => folder_count += 1,
                SpaceNodeKind::Document => {
                    if let Some(doc_id) = n.document_id.as_deref() {
                        space_doc_ids.insert(doc_id);
                        let Some(&doc_kind) = doc_kinds.get(doc_id) else {
                            return Err(PackageError::new(
                                ErrorCode::InvalidStructure,
                                "space.json",
                                format!("space node references missing document {doc_id:?}"),
                            ));
                        };
                        let space_kind = n.document_kind.unwrap_or(DocumentKind::Kdoc);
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
                }
            }
        }
        if space_doc_ids.len() != doc_kinds.len() {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "space.json",
                "space document nodes do not match documents/* entries",
            ));
        }
    }

    // Resource manifests: assets, drawings, snippets are mandatory.
    let assets: Vec<AssetEntry> =
        read_required_resource(&mut json_payloads, "assets", "resources/assets.json")?;
    let drawings: Vec<DrawingEntry> =
        read_required_resource(&mut json_payloads, "drawings", "resources/drawings.json")?;
    let snippets: Vec<SnippetEntry> =
        read_required_resource(&mut json_payloads, "snippets", "resources/snippets.json")?;
    let files: Vec<FileDocumentEntry> =
        read_optional_resource(&mut json_payloads, "files", "resources/files.json")?;
    let boards: Vec<BoardDocumentEntry> =
        read_optional_resource(&mut json_payloads, "boards", "resources/boards.json")?;

    // Compute per-blob max streaming allowance and verify declared entity limits.
    let mut blob_max_bytes: HashMap<String, u64> = HashMap::new();
    let mut raise_cap = |blob_path: &str, limit: u64| {
        blob_max_bytes
            .entry(blob_path.to_string())
            .and_modify(|cur| *cur = (*cur).max(limit))
            .or_insert(limit);
    };

    let mut asset_ids = HashSet::with_capacity(assets.len());
    for (i, a) in assets.iter().enumerate() {
        if a.byte_size > cfg.max_asset_bytes {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                format!("resources/assets.json/{i}"),
                format!(
                    "asset {:?} size {} exceeds limit {}",
                    a.original_id, a.byte_size, cfg.max_asset_bytes
                ),
            ));
        }
        raise_cap(&a.blob_path, cfg.max_asset_bytes);
        asset_ids.insert(a.original_id.as_str());
    }
    for (i, d) in drawings.iter().enumerate() {
        check_vector_declared_limits(
            "resources/drawings.json",
            i,
            d.schema_bytes,
            &d.schema_blob_path,
            d.svg_bytes,
            &d.svg_blob_path,
            d.png_bytes,
            d.png_blob_path.as_deref(),
            &cfg,
            &mut raise_cap,
        )?;
    }

    let mut files_by_doc_id = HashMap::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        if doc_kinds.get(&f.document_id).copied() != Some(DocumentKind::File) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                format!("resources/files.json/{i}"),
                format!("file entry {:?} does not match a file document", f.document_id),
            ));
        }
        if f.byte_size > cfg.max_file_bytes {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                format!("resources/files.json/{i}"),
                format!(
                    "file {:?} size {} exceeds limit {}",
                    f.document_id, f.byte_size, cfg.max_file_bytes
                ),
            ));
        }
        raise_cap(&f.blob_path, cfg.max_file_bytes);
        files_by_doc_id.insert(f.document_id.clone(), i);
    }

    let mut boards_by_doc_id = HashMap::with_capacity(boards.len());
    for (i, b) in boards.iter().enumerate() {
        if doc_kinds.get(&b.document_id).copied() != Some(DocumentKind::Board) {
            return Err(PackageError::new(
                ErrorCode::ValidationFailed,
                format!("resources/boards.json/{i}"),
                format!("board entry {:?} does not match a board document", b.document_id),
            ));
        }
        check_vector_declared_limits(
            "resources/boards.json",
            i,
            b.schema_bytes,
            &b.schema_blob_path,
            b.svg_bytes,
            &b.svg_blob_path,
            b.png_bytes,
            b.png_blob_path.as_deref(),
            &cfg,
            &mut raise_cap,
        )?;
        boards_by_doc_id.insert(b.document_id.clone(), i);
    }

    for (doc_id, &kind) in &doc_kinds {
        if kind == DocumentKind::File && !files_by_doc_id.contains_key(doc_id) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/files.json",
                format!("file document {doc_id:?} missing entry in resources/files.json"),
            ));
        }
        if kind == DocumentKind::Board && !boards_by_doc_id.contains_key(doc_id) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                "resources/boards.json",
                format!("board document {doc_id:?} missing entry in resources/boards.json"),
            ));
        }
    }

    // Stage 3b: Zero-buffer streaming integrity verification for all blobs.
    for (blob_path, fe) in &blob_entries {
        let Some(&cap_bytes) = blob_max_bytes.get(blob_path) else {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                blob_path,
                "unreferenced orphan blob in archive",
            ));
        };
        let zip_idx = zip_indices[blob_path.as_str()];
        let mut zf = zip
            .by_index(zip_idx)
            .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, blob_path, e.to_string()))?;
        let mut sink = Sha256Sink(Sha256::new());
        let written = copy_zip_entry_bounded(
            &mut sink,
            &mut zf,
            Some(cap_bytes),
            cfg.max_expansion_ratio,
            cfg.ratio_threshold,
        )
        .map_err(|e| classify_zip_read_err(blob_path, e, true))?;
        let actual_sha = hex_lower(&sink.0.finalize());
        let path_sha = blob_path.strip_prefix("blobs/").unwrap_or("");
        if written != fe.bytes || actual_sha != fe.sha256 || actual_sha != path_sha {
            return Err(PackageError::new(
                ErrorCode::IntegrityFailed,
                blob_path,
                "blob sha256 or byte size mismatch",
            ));
        }
    }

    // Stage 7: Verify every resource reference matches blob_entries, cover asset, orphan check, stats.
    let mut referenced_blobs: HashSet<&str> = HashSet::new();
    for a in &assets {
        verify_blob_entry_match(&blob_entries, &a.blob_path, &a.sha256, a.byte_size)?;
        referenced_blobs.insert(a.blob_path.as_str());
    }
    for d in &drawings {
        verify_blob_entry_match(
            &blob_entries,
            &d.schema_blob_path,
            &d.schema_sha256,
            d.schema_bytes,
        )?;
        verify_blob_entry_match(&blob_entries, &d.svg_blob_path, &d.svg_sha256, d.svg_bytes)?;
        referenced_blobs.insert(d.schema_blob_path.as_str());
        referenced_blobs.insert(d.svg_blob_path.as_str());
        if let (Some(ps), Some(pb), Some(pp)) = (
            d.png_sha256.as_deref(),
            d.png_bytes,
            d.png_blob_path.as_deref(),
        ) {
            verify_blob_entry_match(&blob_entries, pp, ps, pb)?;
            referenced_blobs.insert(pp);
        }
    }
    for f in &files {
        verify_blob_entry_match(&blob_entries, &f.blob_path, &f.sha256, f.byte_size)?;
        referenced_blobs.insert(f.blob_path.as_str());
    }
    for b in &boards {
        verify_blob_entry_match(
            &blob_entries,
            &b.schema_blob_path,
            &b.schema_sha256,
            b.schema_bytes,
        )?;
        verify_blob_entry_match(&blob_entries, &b.svg_blob_path, &b.svg_sha256, b.svg_bytes)?;
        referenced_blobs.insert(b.schema_blob_path.as_str());
        referenced_blobs.insert(b.svg_blob_path.as_str());
        if let (Some(ps), Some(pb), Some(pp)) = (
            b.png_sha256.as_deref(),
            b.png_bytes,
            b.png_blob_path.as_deref(),
        ) {
            verify_blob_entry_match(&blob_entries, pp, ps, pb)?;
            referenced_blobs.insert(pp);
        }
    }

    if let Some(sp) = &space
        && let Some(cover_id) = sp.space.cover_image_asset_id.as_deref()
        && !asset_ids.contains(cover_id)
    {
        return Err(PackageError::new(
            ErrorCode::ValidationFailed,
            "space.json",
            format!("coverImageAssetId {cover_id:?} not found in assets.json"),
        ));
    }
    for bp in blob_entries.keys() {
        if !referenced_blobs.contains(bp.as_str()) {
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                bp,
                "unreferenced orphan blob in archive",
            ));
        }
    }

    let st = &manifest.stats;
    if st.document_count != documents.len()
        || st.variant_count != variant_count
        || st.folder_count != folder_count
        || st.asset_count != assets.len()
        || st.drawing_count != drawings.len()
        || st.snippet_count != snippets.len()
        || st.blob_count != blob_entries.len()
        || st.file_count != files.len()
        || st.board_count != boards.len()
    {
        return Err(PackageError::new(
            ErrorCode::IntegrityFailed,
            "manifest.json",
            "manifest.stats does not match actual archive contents",
        ));
    }

    Ok(Archive {
        manifest,
        space,
        documents,
        assets,
        drawings,
        snippets,
        files,
        boards,
        zip,
        opts: cfg,
        zip_indices,
        blob_entries,
        blob_max_bytes,
        docs_by_id,
        files_by_doc_id,
        boards_by_doc_id,
    })
}

enum PathKind<'a> {
    Space,
    Assets,
    Drawings,
    Snippets,
    Files,
    Boards,
    Blob,
    Document { doc_id: &'a str },
    Variant { doc_id: &'a str, locale: &'a str },
}

fn check_zip_central_directory_duplicates<R: Read + Seek>(
    reader: &mut R,
    max_files: usize,
) -> Result<(), PackageError> {
    const EOCD_MIN_LEN: usize = 22;
    const EOCD_MAX_SEARCH: u64 = 65_557;
    const CD_HEADER_LEN: usize = 46;

    let file_len = reader
        .seek(SeekFrom::End(0))
        .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, "", format!("seek zip: {e}")))?;
    if file_len < EOCD_MIN_LEN as u64 {
        let _ = reader.seek(SeekFrom::Start(0));
        return Ok(());
    }

    let tail_len = file_len.min(EOCD_MAX_SEARCH) as usize;
    let tail_start = file_len - tail_len as u64;
    reader
        .seek(SeekFrom::Start(tail_start))
        .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, "", format!("seek zip: {e}")))?;
    let mut tail = vec![0u8; tail_len];
    if reader.read_exact(&mut tail).is_err() {
        let _ = reader.seek(SeekFrom::Start(0));
        return Ok(());
    }

    let mut eocd_rel: Option<usize> = None;
    for i in (0..=(tail.len() - EOCD_MIN_LEN)).rev() {
        if tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment_len = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if comment_len == tail.len() - (i + EOCD_MIN_LEN) {
                eocd_rel = Some(i);
                break;
            }
        }
    }
    let Some(i) = eocd_rel else {
        let _ = reader.seek(SeekFrom::Start(0));
        return Ok(());
    };

    let eocd_pos = tail_start + i as u64;
    let entries_16 = u16::from_le_bytes([tail[i + 10], tail[i + 11]]);
    let cd_size_32 = u32::from_le_bytes([tail[i + 12], tail[i + 13], tail[i + 14], tail[i + 15]]);
    let cd_off_32 = u32::from_le_bytes([tail[i + 16], tail[i + 17], tail[i + 18], tail[i + 19]]);

    let (cd_entries, cd_off) =
        if entries_16 == u16::MAX || cd_size_32 == u32::MAX || cd_off_32 == u32::MAX {
            if eocd_pos < 20 {
                let _ = reader.seek(SeekFrom::Start(0));
                return Ok(());
            }
            reader.seek(SeekFrom::Start(eocd_pos - 20)).map_err(|e| {
                PackageError::new(ErrorCode::InvalidStructure, "", format!("seek zip64: {e}"))
            })?;
            let mut loc = [0u8; 20];
            if reader.read_exact(&mut loc).is_err() || loc[0..4] != [0x50, 0x4b, 0x06, 0x07] {
                let _ = reader.seek(SeekFrom::Start(0));
                return Ok(());
            }
            let eocd64_off = u64::from_le_bytes(loc[8..16].try_into().expect("8 bytes"));
            if reader.seek(SeekFrom::Start(eocd64_off)).is_err() {
                let _ = reader.seek(SeekFrom::Start(0));
                return Ok(());
            }
            let mut eocd64 = [0u8; 56];
            if reader.read_exact(&mut eocd64).is_err() || eocd64[0..4] != [0x50, 0x4b, 0x06, 0x06]
            {
                let _ = reader.seek(SeekFrom::Start(0));
                return Ok(());
            }
            let entries = u64::from_le_bytes(eocd64[32..40].try_into().expect("8 bytes"));
            let off = u64::from_le_bytes(eocd64[48..56].try_into().expect("8 bytes"));
            (entries, off)
        } else {
            (u64::from(entries_16), u64::from(cd_off_32))
        };

    if cd_entries > max_files as u64 {
        return Err(PackageError::new(
            ErrorCode::TransferLimit,
            "",
            format!("archive file count {cd_entries} exceeds max {max_files}"),
        ));
    }

    if reader.seek(SeekFrom::Start(cd_off)).is_err() {
        let _ = reader.seek(SeekFrom::Start(0));
        return Ok(());
    }
    let mut header = [0u8; CD_HEADER_LEN];
    let mut seen: HashSet<Vec<u8>> = HashSet::with_capacity(cd_entries.min(4096) as usize);
    for _ in 0..cd_entries {
        if reader.read_exact(&mut header).is_err() || header[0..4] != [0x50, 0x4b, 0x01, 0x02] {
            let _ = reader.seek(SeekFrom::Start(0));
            return Ok(());
        }
        let name_len = u16::from_le_bytes([header[28], header[29]]) as usize;
        let extra_len = u16::from_le_bytes([header[30], header[31]]) as u64;
        let comment_len = u16::from_le_bytes([header[32], header[33]]) as u64;
        let mut name_buf = vec![0u8; name_len];
        if reader.read_exact(&mut name_buf).is_err() {
            let _ = reader.seek(SeekFrom::Start(0));
            return Ok(());
        }
        if !seen.insert(name_buf.clone()) {
            let dup_name = String::from_utf8_lossy(&name_buf).into_owned();
            return Err(PackageError::new(
                ErrorCode::InvalidStructure,
                dup_name,
                "duplicate zip entry",
            ));
        }
        let skip = extra_len.saturating_add(comment_len);
        if skip > 0 && reader.seek(SeekFrom::Current(skip as i64)).is_err() {
            let _ = reader.seek(SeekFrom::Start(0));
            return Ok(());
        }
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| PackageError::new(ErrorCode::InvalidStructure, "", format!("seek zip: {e}")))?;
    Ok(())
}

fn classify_package_path(path: &str) -> Result<PathKind<'_>, PackageError> {
    match path {
        "space.json" => return Ok(PathKind::Space),
        "resources/assets.json" => return Ok(PathKind::Assets),
        "resources/drawings.json" => return Ok(PathKind::Drawings),
        "resources/snippets.json" => return Ok(PathKind::Snippets),
        "resources/files.json" => return Ok(PathKind::Files),
        "resources/boards.json" => return Ok(PathKind::Boards),
        _ => {}
    }
    if let Some(sha) = path.strip_prefix("blobs/") {
        if is_valid_sha256_hex(sha) {
            return Ok(PathKind::Blob);
        }
        return Err(PackageError::new(
            ErrorCode::InvalidStructure,
            path,
            "invalid blob path",
        ));
    }
    if let Some(rest) = path.strip_prefix("documents/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 && is_valid_id(parts[0]) && parts[1] == "document.json" {
            return Ok(PathKind::Document { doc_id: parts[0] });
        }
        if parts.len() == 3
            && is_valid_id(parts[0])
            && parts[1] == "variants"
            && let Some(locale) = parts[2].strip_suffix(".json")
            && is_valid_locale(locale)
        {
            return Ok(PathKind::Variant {
                doc_id: parts[0],
                locale,
            });
        }
    }
    Err(PackageError::new(
        ErrorCode::InvalidStructure,
        path,
        format!("disallowed package path {path:?}"),
    ))
}

fn classify_zip_read_err(entry_path: &str, err: TransferError, is_asset: bool) -> PackageError {
    match err {
        TransferError::ZipExpansionTooLarge { .. } => {
            PackageError::new(ErrorCode::TransferLimit, entry_path, err.to_string())
        }
        TransferError::ZipEntryTooLarge { .. } => {
            let code = if is_asset {
                ErrorCode::AssetTooLarge
            } else {
                ErrorCode::ValidationFailed
            };
            PackageError::new(code, entry_path, err.to_string())
        }
        other => PackageError::new(ErrorCode::InvalidStructure, entry_path, other.to_string()),
    }
}

fn parse_and_validate_json(target: &str, path: &str, raw: &[u8]) -> Result<Value, PackageError> {
    let val: Value = serde_json::from_slice(raw).map_err(|e| {
        PackageError::new(
            ErrorCode::InvalidStructure,
            path,
            format!("invalid JSON: {e}"),
        )
    })?;
    let res = validator::validate(target, &val)
        .map_err(|e| PackageError::new(ErrorCode::ValidationFailed, path, e))?;
    if res.verdict != Verdict::Valid {
        let msg = res
            .issues
            .first()
            .map(|i| i.message.clone())
            .unwrap_or_else(|| format!("{target} failed schema validation"));
        return Err(PackageError::with_issues(
            ErrorCode::ValidationFailed,
            path,
            msg,
            res.issues,
        ));
    }
    Ok(val)
}

fn decode_from_value<T: DeserializeOwned>(path: &str, value: Value) -> Result<T, PackageError> {
    serde_json::from_value(value).map_err(|e| {
        PackageError::new(
            ErrorCode::InvalidStructure,
            path,
            format!("failed to decode JSON: {e}"),
        )
    })
}

fn read_required_resource<T: DeserializeOwned>(
    payloads: &mut HashMap<String, Vec<u8>>,
    target: &str,
    path: &str,
) -> Result<T, PackageError> {
    let raw = payloads.remove(path).ok_or_else(|| {
        PackageError::new(
            ErrorCode::InvalidStructure,
            path,
            format!("missing required {path}"),
        )
    })?;
    let val = parse_and_validate_json(target, path, &raw)?;
    decode_from_value(path, val)
}

fn read_optional_resource<T: DeserializeOwned + Default>(
    payloads: &mut HashMap<String, Vec<u8>>,
    target: &str,
    path: &str,
) -> Result<T, PackageError> {
    let Some(raw) = payloads.remove(path) else {
        return Ok(T::default());
    };
    let val = parse_and_validate_json(target, path, &raw)?;
    decode_from_value(path, val)
}

#[allow(clippy::too_many_arguments)]
fn check_vector_declared_limits(
    res_path: &str,
    idx: usize,
    schema_bytes: u64,
    schema_blob_path: &str,
    svg_bytes: u64,
    svg_blob_path: &str,
    png_bytes: Option<u64>,
    png_blob_path: Option<&str>,
    cfg: &ReadOptions,
    raise_cap: &mut impl FnMut(&str, u64),
) -> Result<(), PackageError> {
    if schema_bytes > cfg.max_drawing_schema_bytes {
        return Err(PackageError::new(
            ErrorCode::AssetTooLarge,
            format!("{res_path}/{idx}"),
            format!("schema size {schema_bytes} exceeds limit {}", cfg.max_drawing_schema_bytes),
        ));
    }
    if svg_bytes > cfg.max_drawing_svg_bytes {
        return Err(PackageError::new(
            ErrorCode::AssetTooLarge,
            format!("{res_path}/{idx}"),
            format!("svg size {svg_bytes} exceeds limit {}", cfg.max_drawing_svg_bytes),
        ));
    }
    raise_cap(schema_blob_path, cfg.max_drawing_schema_bytes);
    raise_cap(svg_blob_path, cfg.max_drawing_svg_bytes);
    if let (Some(pb), Some(pp)) = (png_bytes, png_blob_path) {
        if pb > cfg.max_drawing_png_bytes {
            return Err(PackageError::new(
                ErrorCode::AssetTooLarge,
                format!("{res_path}/{idx}"),
                format!("png size {pb} exceeds limit {}", cfg.max_drawing_png_bytes),
            ));
        }
        raise_cap(pp, cfg.max_drawing_png_bytes);
    }
    Ok(())
}

fn verify_blob_entry_match(
    blob_entries: &HashMap<String, FileEntry>,
    blob_path: &str,
    expected_sha: &str,
    expected_bytes: u64,
) -> Result<(), PackageError> {
    let Some(entry) = blob_entries.get(blob_path) else {
        return Err(PackageError::new(
            ErrorCode::IntegrityFailed,
            blob_path,
            "referenced blob missing from archive",
        ));
    };
    if entry.sha256 != expected_sha || entry.bytes != expected_bytes {
        return Err(PackageError::new(
            ErrorCode::IntegrityFailed,
            blob_path,
            "referenced blob metadata mismatch",
        ));
    }
    Ok(())
}

struct Sha256Sink(Sha256);

impl Write for Sha256Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Sha256TeeWriter<'a, W: Write> {
    inner: &'a mut W,
    hasher: Sha256,
}

impl<W: Write> Write for Sha256TeeWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
