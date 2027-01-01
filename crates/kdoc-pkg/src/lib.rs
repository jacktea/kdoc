//! Zero-IO, WASM-compatible Rust validator and V1/V2 streaming container codec
//! for DocFabric Native Package (`.dfpkg`).

#[cfg(feature = "container")]
pub mod model;
#[cfg(feature = "container")]
pub mod reader;
#[cfg(feature = "container")]
pub mod remap;
#[cfg(feature = "container")]
pub mod slug;
pub mod validator;
#[cfg(feature = "container")]
pub mod writer;

#[cfg(not(target_arch = "wasm32"))]
pub mod matrix {
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    use kdoc_core::{Issue, Verdict};

    use crate::validator::validate;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct MatrixEntry {
        id: String,
        target: String,
        expect: Verdict,
        #[serde(default)]
        expected_issue_codes: Vec<String>,
        input: Value,
    }

    #[derive(Debug, Deserialize)]
    struct MatrixManifest {
        entries: Vec<MatrixEntry>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct EntryResult {
        pub id: String,
        pub target: String,
        pub verdict: Verdict,
        pub issues: Vec<Issue>,
        pub matches: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct MatrixReport {
        pub ok: bool,
        pub results: Vec<EntryResult>,
    }

    /// Runs `schema/dfpkg/fixtures/cases.json` and fails closed on unregistered files or duplicate IDs.
    pub fn run_matrix(cases_path: &Path) -> Result<MatrixReport, String> {
        let dir = cases_path
            .parent()
            .ok_or_else(|| "cases path has no parent directory".to_string())?;
        for entry in fs::read_dir(dir).map_err(|e| format!("read_dir: {e}"))? {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name != "cases.json" {
                    return Err(format!(
                        "pkgschema: unregistered fixture file in fixtures/: {name}"
                    ));
                }
            }
        }
        let raw = fs::read_to_string(cases_path).map_err(|e| format!("read cases.json: {e}"))?;
        let manifest: MatrixManifest =
            serde_json::from_str(&raw).map_err(|e| format!("pkgschema cases.json: {e}"))?;

        let mut seen_ids = HashSet::with_capacity(manifest.entries.len());
        let mut results = Vec::with_capacity(manifest.entries.len());
        let mut ok = true;
        for entry in manifest.entries {
            if !seen_ids.insert(entry.id.clone()) {
                return Err(format!("pkgschema: duplicate case id \"{}\"", entry.id));
            }
            let res = validate(&entry.target, &entry.input)
                .map_err(|e| format!("case {}: {e}", entry.id))?;
            let matches_verdict = res.verdict == entry.expect;
            let mut matches_codes = true;
            if entry.expect == Verdict::Invalid && !entry.expected_issue_codes.is_empty() {
                let got: HashSet<&str> = res.issues.iter().map(|i| i.code.as_str()).collect();
                for want in &entry.expected_issue_codes {
                    if !got.contains(want.as_str()) {
                        matches_codes = false;
                        break;
                    }
                }
            }
            let matches = matches_verdict && matches_codes;
            if !matches {
                ok = false;
            }
            results.push(EntryResult {
                id: entry.id,
                target: entry.target,
                verdict: res.verdict,
                issues: res.issues,
                matches,
            });
        }

        Ok(MatrixReport { ok, results })
    }
}

#[cfg(feature = "container")]
pub use model::{
    AssetEntry, BlobRef, BoardDocumentEntry, DEFAULT_EXPORTED_AT, DEFAULT_MAX_ASSET_BYTES,
    DEFAULT_MAX_DOCUMENTS, DEFAULT_MAX_DRAWING_PNG_BYTES, DEFAULT_MAX_DRAWING_SCHEMA_BYTES,
    DEFAULT_MAX_DRAWING_SVG_BYTES, DEFAULT_MAX_EXPANSION_RATIO, DEFAULT_MAX_FILE_BYTES,
    DEFAULT_MAX_FILES, DEFAULT_MAX_KDOC_JSON_BYTES, DEFAULT_MAX_METADATA_BYTES,
    DEFAULT_MAX_TREE_DEPTH, DocumentBundle, DocumentKind, DocumentMetadata, DrawingEntry,
    ErrorCode, FILE_EXTENSION, FORMAT_NAME, FORMAT_VERSION_V1, FORMAT_VERSION_V2,
    FileDocumentEntry, FileEntry, MAX_SUPPORTED_FORMAT_VERSION, MIME_TYPE, Manifest,
    ManifestSource, ManifestStats, PackageContentMode, PackageError, PackageKind, PackageScope,
    SUPPORTED_FORMAT_VERSION, SUPPORTED_KDOC_VERSION, SnippetEntry, SnippetVariant,
    SpaceMetadata, SpaceNode, SpaceNodeKind, SpaceSnapshot, TemplateMeta, Variant,
    canonical_json_sha256, is_safe_archive_path, is_valid_id, is_valid_locale, is_valid_sha256_hex,
};
#[cfg(feature = "container")]
pub use reader::{Archive, ReadOptions, open_archive, open_archive_bytes, open_archive_slice};
#[cfg(all(feature = "container", not(target_arch = "wasm32")))]
pub use reader::open_archive_file;
#[cfg(feature = "container")]
pub use remap::{
    DrawingRef, KDocReferences, RemapOptions, RemapResult, RemapWarning, SnippetRef,
    inspect_references, remap_kdoc_body, remap_space_cover_asset,
};
#[cfg(feature = "container")]
pub use slug::{SlugRegistry, disambiguate_slug};
pub use validator::{
    DOCUMENT_SCHEMA_ID, MANIFEST_SCHEMA_ID, RESOURCES_SCHEMA_ID, SPACE_SCHEMA_ID,
    VARIANT_SCHEMA_ID, validate,
};
#[cfg(feature = "container")]
pub use writer::{BlobStreamOpener, PackageInput, StreamWriter, WriterConfig, write_package, write_package_bytes};
