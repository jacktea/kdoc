//! Data model, constants, structured errors, and path/tree helpers for
//! DocFabric Native Package (`.dfpkg` V1/V2), mirroring `transfer/nativepkg/types.go`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io;
use std::sync::OnceLock;

use kdoc_core::Issue;
use kdoc_transfer::MAX_SPACE_TREE_DEPTH;
use kdoc_transfer::roundtrip::is_zero_usize;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const FORMAT_NAME: &str = "docfabric.package";
pub const FORMAT_VERSION_V1: i64 = 1;
pub const FORMAT_VERSION_V2: i64 = 2;
pub const SUPPORTED_FORMAT_VERSION: i64 = 1;
pub const MAX_SUPPORTED_FORMAT_VERSION: i64 = 2;
pub const SUPPORTED_KDOC_VERSION: i64 = 1;

pub const MIME_TYPE: &str = "application/vnd.docfabric.package+zip";
pub const FILE_EXTENSION: &str = ".dfpkg";

/// Deterministic RFC 3339 timestamp used when callers omit `WriterConfig::exported_at`.
pub const DEFAULT_EXPORTED_AT: &str = "2026-01-01T00:00:00Z";

pub const DEFAULT_MAX_EXPANSION_RATIO: usize = 20;
pub const DEFAULT_MAX_FILES: usize = 80_000;
pub const DEFAULT_MAX_DOCUMENTS: usize = 10_000;
pub const DEFAULT_MAX_TREE_DEPTH: usize = MAX_SPACE_TREE_DEPTH;
pub const DEFAULT_MAX_ASSET_BYTES: u64 = 8 << 20;
pub const DEFAULT_MAX_FILE_BYTES: u64 = 100 << 20;
pub const DEFAULT_MAX_KDOC_JSON_BYTES: u64 = 20 << 20;
pub const DEFAULT_MAX_DRAWING_SCHEMA_BYTES: u64 = 4 << 20;
pub const DEFAULT_MAX_DRAWING_SVG_BYTES: u64 = 4 << 20;
pub const DEFAULT_MAX_DRAWING_PNG_BYTES: u64 = 8 << 20;
pub const DEFAULT_MAX_METADATA_BYTES: u64 = 20 << 20;

/// Maps `.dfpkg` rejection reasons to OpenAPI `ImportBlockingCode` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorCode {
    #[serde(rename = "PACKAGE_INTEGRITY_FAILED")]
    IntegrityFailed,
    #[serde(rename = "INVALID_PACKAGE_STRUCTURE")]
    InvalidStructure,
    #[serde(rename = "UNSUPPORTED_PACKAGE_VERSION")]
    UnsupportedVersion,
    #[serde(rename = "TRANSFER_LIMIT_EXCEEDED")]
    TransferLimit,
    #[serde(rename = "ASSET_TOO_LARGE")]
    AssetTooLarge,
    #[serde(rename = "VALIDATION_FAILED")]
    ValidationFailed,
    #[serde(rename = "IO_ERROR")]
    Io,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IntegrityFailed => "PACKAGE_INTEGRITY_FAILED",
            Self::InvalidStructure => "INVALID_PACKAGE_STRUCTURE",
            Self::UnsupportedVersion => "UNSUPPORTED_PACKAGE_VERSION",
            Self::TransferLimit => "TRANSFER_LIMIT_EXCEEDED",
            Self::AssetTooLarge => "ASSET_TOO_LARGE",
            Self::ValidationFailed => "VALIDATION_FAILED",
            Self::Io => "IO_ERROR",
        }
    }
}

/// Structured error returned by the `.dfpkg` reader, writer, and remapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageError {
    pub code: ErrorCode,
    pub path: String,
    pub message: String,
    pub issues: Vec<Issue>,
    pub io_cause: Option<io::ErrorKind>,
}

impl PackageError {
    pub fn new(code: ErrorCode, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
            issues: Vec::new(),
            io_cause: None,
        }
    }

    pub fn with_issues(
        code: ErrorCode,
        path: impl Into<String>,
        message: impl Into<String>,
        issues: Vec<Issue>,
    ) -> Self {
        Self {
            code,
            path: path.into(),
            message: message.into(),
            issues,
            io_cause: None,
        }
    }

    pub fn io(path: impl Into<String>, err: io::Error) -> Self {
        Self {
            code: ErrorCode::Io,
            path: path.into(),
            message: err.to_string(),
            issues: Vec::new(),
            io_cause: Some(err.kind()),
        }
    }
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code.as_str())?;
        if !self.path.is_empty() {
            write!(f, " ({})", self.path)?;
        }
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for PackageError {}

impl From<io::Error> for PackageError {
    fn from(err: io::Error) -> Self {
        Self::io("", err)
    }
}

/// Top-level granularity of a `.dfpkg` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageKind {
    Space,
    Document,
}

impl PackageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Space => "space",
            Self::Document => "document",
        }
    }
}

/// Exported subtree scope of a `.dfpkg` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageScope {
    Full,
    Subtree,
    Document,
}

impl PackageScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Subtree => "subtree",
            Self::Document => "document",
        }
    }
}

/// Whether working copies or approved revisions were packaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageContentMode {
    WorkingCopy,
    Approved,
}

impl PackageContentMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WorkingCopy => "working_copy",
            Self::Approved => "approved",
        }
    }
}

/// Tree node kind inside `space.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpaceNodeKind {
    Folder,
    Document,
}

impl SpaceNodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Document => "document",
        }
    }
}

/// Document type carried in a `.dfpkg` V1/V2 archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    Kdoc,
    File,
    Board,
}

impl DocumentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Kdoc => "kdoc",
            Self::File => "file",
            Self::Board => "board",
        }
    }
}

/// Optional forward-compatible metadata attached when a `.dfpkg` document package
/// represents a document template. Does not bump `formatVersion`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateMeta {
    pub name: String,
    pub description: String,
    pub category: String,
    pub title_pattern: String,
}

/// Models `manifest.json` in `.dfpkg` V1/V2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: String,
    pub format_version: i64,
    pub kind: PackageKind,
    pub scope: PackageScope,
    #[serde(rename = "kdocSchemaVersion")]
    pub kdoc_schema_version: i64,
    pub exported_at: String,
    pub content_mode: PackageContentMode,
    pub locales: Vec<String>,
    pub source: ManifestSource,
    pub stats: ManifestStats,
    pub files: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_meta: Option<TemplateMeta>,
}

/// Optional source environment provenance identifiers inside `manifest.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_document_id: Option<String>,
}

/// Exact entity and blob counts in the package.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestStats {
    pub document_count: usize,
    pub variant_count: usize,
    pub folder_count: usize,
    pub asset_count: usize,
    pub drawing_count: usize,
    pub snippet_count: usize,
    pub blob_count: usize,
    pub skipped_unapproved_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub file_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub board_count: usize,
}

/// SHA-256 and byte length of every archive member except `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// Models `space.json` for `kind="space"` packages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSnapshot {
    pub space: SpaceMetadata,
    pub nodes: Vec<SpaceNode>,
}

/// Space metadata inside `space.json`.
/// `default_locale` is intentionally serialized even when `None` (as `null`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceMetadata {
    pub original_id: String,
    pub name: String,
    pub slug: String,
    pub description: String,
    pub default_audience: String,
    pub default_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_image_asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_team_id: Option<String>,
}

/// One pre-order node inside `space.json`.
/// `parent_original_id` is intentionally serialized even when `None` (as `null`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceNode {
    pub original_id: String,
    pub kind: SpaceNodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_kind: Option<DocumentKind>,
    pub parent_original_id: Option<String>,
    pub position: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
}

/// Models `documents/<docId>/document.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentMetadata {
    pub original_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_kind: Option<DocumentKind>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiration_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

impl DocumentMetadata {
    /// Returns the normalized `DocumentKind` (omitted defaults to `Kdoc`).
    pub fn effective_kind(&self) -> DocumentKind {
        self.document_kind.unwrap_or(DocumentKind::Kdoc)
    }
}

/// Models `documents/<docId>/variants/<locale>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variant {
    pub locale: String,
    pub title: String,
    pub audience: String,
    pub source_state: PackageContentMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_revision_no: Option<i64>,
    pub body: Value,
}

/// Groups one document's metadata and all packaged locale variants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentBundle {
    pub document: DocumentMetadata,
    pub variants: Vec<Variant>,
}

/// Models one item in `resources/assets.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetEntry {
    pub original_id: String,
    pub name: String,
    pub media_type: String,
    pub byte_size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_alt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_name: Option<String>,
    pub blob_path: String,
}

/// Models one item in `resources/drawings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawingEntry {
    pub original_id: String,
    pub version: i64,
    pub title: String,
    pub width_px: i64,
    pub height_px: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_text: Option<String>,
    pub schema_sha256: String,
    pub schema_bytes: u64,
    pub schema_blob_path: String,
    pub svg_sha256: String,
    pub svg_bytes: u64,
    pub svg_blob_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_blob_path: Option<String>,
}

/// Models one localized body inside `SnippetEntry`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetVariant {
    pub locale: String,
    pub body_sha256: String,
    pub body: Value,
}

/// Models one item in `resources/snippets.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetEntry {
    pub original_id: String,
    pub name: String,
    pub revision: i64,
    pub variants: Vec<SnippetVariant>,
}

/// Models one item in `resources/files.json` (`.dfpkg` V2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDocumentEntry {
    pub document_id: String,
    pub title: String,
    pub original_filename: String,
    pub extension: String,
    pub declared_media_type: String,
    pub media_type: String,
    pub byte_size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub blob_path: String,
    pub source_state: PackageContentMode,
    pub source_version: i64,
}

/// Models one item in `resources/boards.json` (`.dfpkg` V2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDocumentEntry {
    pub document_id: String,
    pub title: String,
    pub source_state: PackageContentMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub width_px: i64,
    pub height_px: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extracted_text: Option<String>,
    pub schema_sha256: String,
    pub schema_bytes: u64,
    pub schema_blob_path: String,
    pub svg_sha256: String,
    pub svg_bytes: u64,
    pub svg_blob_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_blob_path: Option<String>,
}

/// Describes a content-addressed blob stored in `blobs/<sha256>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRef {
    pub sha256: String,
    pub bytes: u64,
    pub path: String,
}

pub fn sha256_hex_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9a-f]{64}$").unwrap())
}

pub fn safe_segment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._-]+$").unwrap())
}

pub fn id_pattern_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$").unwrap())
}

pub fn locale_pattern_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$").unwrap())
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    sha256_hex_re().is_match(s)
}

pub fn is_valid_id(s: &str) -> bool {
    id_pattern_re().is_match(s)
}

pub fn is_valid_locale(s: &str) -> bool {
    locale_pattern_re().is_match(s)
}

/// Checks whether a relative archive entry path is safe (no leading/trailing `/`,
/// no `\`, no control chars, no empty/`.`/`..` segments, safe ASCII chars only).
pub fn is_safe_archive_path(p: &str) -> bool {
    if p.is_empty() || p.starts_with('/') || p.ends_with('/') || p.contains('\\') {
        return false;
    }
    if p.chars().any(|c| (c as u32) < 0x20 || (c as u32) == 0x7f) {
        return false;
    }
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || !safe_segment_re().is_match(seg) {
            return false;
        }
    }
    true
}

/// Computes lowercase hex SHA-256 over the compact `serde_json::to_vec` encoding.
pub fn canonical_json_sha256(value: &Value) -> Result<String, PackageError> {
    let raw = serde_json::to_vec(value)
        .map_err(|e| PackageError::new(ErrorCode::ValidationFailed, "", format!("marshal canonical json: {e}")))?;
    Ok(hex_sha256(&raw))
}

pub(crate) fn hex_sha256(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Validates space tree pre-order invariants, parent kind constraints, and max depth.
/// Root nodes have depth `1`.
pub(crate) fn validate_space_tree(nodes: &[SpaceNode], max_depth: usize) -> Result<(), PackageError> {
    let mut depths: HashMap<&str, usize> = HashMap::with_capacity(nodes.len());
    let mut kinds: HashMap<&str, SpaceNodeKind> = HashMap::with_capacity(nodes.len());
    let mut doc_kinds: HashMap<&str, DocumentKind> = HashMap::with_capacity(nodes.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(nodes.len());

    for n in nodes {
        let mut depth = 1usize;
        if let Some(parent_id) = n.parent_original_id.as_deref() {
            if !seen.contains(parent_id) {
                return Err(PackageError::new(
                    ErrorCode::ValidationFailed,
                    "space.json",
                    format!("parent node {parent_id:?} must precede child {:?}", n.original_id),
                ));
            }
            if let Some(&pk) = kinds.get(parent_id)
                && pk == SpaceNodeKind::Document
            {
                if let Some(&pdk) = doc_kinds.get(parent_id)
                    && matches!(pdk, DocumentKind::File | DocumentKind::Board)
                {
                    return Err(PackageError::new(
                        ErrorCode::ValidationFailed,
                        "space.json",
                        format!("leaf {} document {:?} cannot have child nodes", pdk.as_str(), parent_id),
                    ));
                }
                if n.kind == SpaceNodeKind::Folder {
                    return Err(PackageError::new(
                        ErrorCode::ValidationFailed,
                        "space.json",
                        format!("folder {:?} cannot be nested under document {:?}", n.original_id, parent_id),
                    ));
                }
            }
            depth = depths[parent_id] + 1;
        }
        if depth > max_depth {
            return Err(PackageError::new(
                ErrorCode::TransferLimit,
                "space.json",
                format!("space tree depth {depth} exceeds limit {max_depth}"),
            ));
        }
        seen.insert(n.original_id.as_str());
        depths.insert(n.original_id.as_str(), depth);
        kinds.insert(n.original_id.as_str(), n.kind);
        if n.kind == SpaceNodeKind::Document {
            doc_kinds.insert(
                n.original_id.as_str(),
                n.document_kind.unwrap_or(DocumentKind::Kdoc),
            );
        }
    }
    Ok(())
}

pub(crate) fn json_value_as_whole_i64(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).ok();
    }
    let f = v.as_f64()?;
    if f.is_finite() && f == (f as i64 as f64) && f >= (i64::MIN as f64) && f <= (i64::MAX as f64) {
        Some(f as i64)
    } else {
        None
    }
}
