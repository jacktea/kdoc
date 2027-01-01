//! Shared transfer domain types mirroring `transfer/types.go`.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Three-state optional value (unspecified, explicit null, or present value)
/// mirroring Go `transfer.Optional[T]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TriState<T> {
    #[default]
    Unspecified,
    Null,
    Value(T),
}

impl<T> TriState<T> {
    pub fn is_specified(&self) -> bool {
        !matches!(self, Self::Unspecified)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn has_value(&self) -> bool {
        matches!(self, Self::Value(_))
    }

    pub fn get(&self) -> Option<&T> {
        match self {
            Self::Value(v) => Some(v),
            _ => None,
        }
    }
}

/// Space node kind mirroring `space_nodes.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Folder,
    Document,
}

/// Whole-scope revision selection mode for exports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentMode {
    Approved,
    #[default]
    LatestDraft,
}

/// Structured export degradation reason codes mirroring `transfer.ExportWarningCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportWarningCode {
    AttachmentMetadataOnly,
    DocumentRefUnavailable,
    FilenameNormalized,
    ImageUnavailable,
    LinkTargetOutsideScope,
    MathDegraded,
    MermaidDegraded,
    MissingLocale,
    NoApprovedRevision,
    NonKdocSkipped,
    RenderBlockDegraded,
    RenderDocumentDegraded,
    SnippetUnavailable,
    TableMergedCellsFlattened,
}

impl ExportWarningCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AttachmentMetadataOnly => "attachment_metadata_only",
            Self::DocumentRefUnavailable => "document_ref_unavailable",
            Self::FilenameNormalized => "filename_normalized",
            Self::ImageUnavailable => "image_unavailable",
            Self::LinkTargetOutsideScope => "link_target_outside_scope",
            Self::MathDegraded => "math_degraded",
            Self::MermaidDegraded => "mermaid_degraded",
            Self::MissingLocale => "missing_locale",
            Self::NoApprovedRevision => "no_approved_revision",
            Self::NonKdocSkipped => "non_kdoc_skipped",
            Self::RenderBlockDegraded => "render_block_degraded",
            Self::RenderDocumentDegraded => "render_document_degraded",
            Self::SnippetUnavailable => "snippet_unavailable",
            Self::TableMergedCellsFlattened => "table_merged_cells_flattened",
        }
    }
}

/// One structured export warning and its affected document IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportWarning {
    pub code: ExportWarningCode,
    pub message: String,
    pub document_ids: Vec<String>,
}

/// Structured import degradation reason codes mirroring `transfer.ImportWarningCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportWarningCode {
    CommentRemoved,
    DanglingDocumentLinkFlattened,
    EmptyFolderSkipped,
    ExternalImageFetchFailed,
    ExternalImageSkipped,
    FrontMatterRemoved,
    HtmlStripped,
    HeaderFooterIgnored,
    ImageDeduplicated,
    ImageUnavailable,
    LinkTargetOutsideArchive,
    LinkTargetUnresolved,
    MacroIgnored,
    MathDegraded,
    PathNormalized,
    SlugDisambiguated,
    SnippetInlineExpanded,
    StyleIgnored,
    SystemFileIgnored,
    TableMergedCellsFlattened,
    TextBoxFlattened,
    TrackedChangesFlattened,
    UnresolvedApiRef,
    UnresolvedDocumentRef,
    UnresolvedMention,
    UnresolvedOwnerCleared,
}

impl ImportWarningCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CommentRemoved => "comment_removed",
            Self::DanglingDocumentLinkFlattened => "dangling_document_link_flattened",
            Self::EmptyFolderSkipped => "empty_folder_skipped",
            Self::ExternalImageFetchFailed => "external_image_fetch_failed",
            Self::ExternalImageSkipped => "external_image_skipped",
            Self::FrontMatterRemoved => "front_matter_removed",
            Self::HtmlStripped => "html_stripped",
            Self::HeaderFooterIgnored => "header_footer_ignored",
            Self::ImageDeduplicated => "image_deduplicated",
            Self::ImageUnavailable => "image_unavailable",
            Self::LinkTargetOutsideArchive => "link_target_outside_archive",
            Self::LinkTargetUnresolved => "link_target_unresolved",
            Self::MacroIgnored => "macro_ignored",
            Self::MathDegraded => "math_degraded",
            Self::PathNormalized => "path_normalized",
            Self::SlugDisambiguated => "slug_disambiguated",
            Self::SnippetInlineExpanded => "snippet_inline_expanded",
            Self::StyleIgnored => "style_ignored",
            Self::SystemFileIgnored => "system_file_ignored",
            Self::TableMergedCellsFlattened => "table_merged_cells_flattened",
            Self::TextBoxFlattened => "text_box_flattened",
            Self::TrackedChangesFlattened => "tracked_changes_flattened",
            Self::UnresolvedApiRef => "unresolved_api_ref",
            Self::UnresolvedDocumentRef => "unresolved_document_ref",
            Self::UnresolvedMention => "unresolved_mention",
            Self::UnresolvedOwnerCleared => "unresolved_owner_cleared",
        }
    }
}

/// One bounded import warning. Empty `path` denotes a package-wide warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportWarning {
    pub code: ImportWarningCode,
    pub message: String,
    pub path: String,
}

impl ImportWarning {
    pub fn new(code: ImportWarningCode, message: &str, entry_path: &str) -> Self {
        crate::import_model::new_import_warning(code, message, entry_path)
    }
}

/// Blocking import refusal codes mirroring `transfer.ImportBlockingCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ImportBlockingCode {
    #[serde(rename = "IMPORT_ARCHIVE_UNSAFE")]
    ImportArchiveUnsafe,
    #[serde(rename = "INVALID_PACKAGE_KIND")]
    InvalidPackageKind,
    #[serde(rename = "INVALID_PACKAGE_STRUCTURE")]
    InvalidPackageStructure,
    #[serde(rename = "PACKAGE_INTEGRITY_FAILED")]
    PackageIntegrityFailed,
    #[serde(rename = "IMPORT_PAYLOAD_TOO_LARGE")]
    ImportPayloadTooLarge,
    #[serde(rename = "IMPORT_PREVIEW_EXPIRED")]
    ImportPreviewExpired,
    #[serde(rename = "SNIPPET_APPROVAL_FORBIDDEN")]
    SnippetApprovalForbidden,
    #[serde(rename = "TRANSFER_LIMIT_EXCEEDED")]
    TransferLimitExceeded,
    #[serde(rename = "IMPORT_TREE_DEPTH_EXCEEDED")]
    ImportTreeDepthExceeded,
    #[serde(rename = "IMPORT_UNSUPPORTED_FORMAT")]
    ImportUnsupportedFormat,
    #[serde(rename = "UNSUPPORTED_PACKAGE_VERSION")]
    UnsupportedPackageVersion,
}

impl ImportBlockingCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ImportArchiveUnsafe => "IMPORT_ARCHIVE_UNSAFE",
            Self::InvalidPackageKind => "INVALID_PACKAGE_KIND",
            Self::InvalidPackageStructure => "INVALID_PACKAGE_STRUCTURE",
            Self::PackageIntegrityFailed => "PACKAGE_INTEGRITY_FAILED",
            Self::ImportPayloadTooLarge => "IMPORT_PAYLOAD_TOO_LARGE",
            Self::ImportPreviewExpired => "IMPORT_PREVIEW_EXPIRED",
            Self::SnippetApprovalForbidden => "SNIPPET_APPROVAL_FORBIDDEN",
            Self::TransferLimitExceeded => "TRANSFER_LIMIT_EXCEEDED",
            Self::ImportTreeDepthExceeded => "IMPORT_TREE_DEPTH_EXCEEDED",
            Self::ImportUnsupportedFormat => "IMPORT_UNSUPPORTED_FORMAT",
            Self::UnsupportedPackageVersion => "UNSUPPORTED_PACKAGE_VERSION",
        }
    }
}

/// One blocking import refusal. Empty `path` denotes a package-wide error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBlockingError {
    pub code: ImportBlockingCode,
    pub message: String,
    pub path: String,
}

/// Origin category for an imported image reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportImageKind {
    Embedded,
    External,
    Local,
}

impl ImportImageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::External => "external",
            Self::Local => "local",
        }
    }
}

/// One discovered image reference inside an imported document body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportImageRef {
    pub kind: ImportImageKind,
    pub source_ref: String,
    pub placeholder_asset_id: String,
    pub alt_text: String,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_size: Option<usize>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub resolved_asset_id: String,
}

/// Summary of link resolution outcomes inside an imported document or archive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportLinkStats {
    pub external: usize,
    pub relative_total: usize,
    pub resolved: usize,
    pub unresolved: usize,
}

/// Indicates whether an imported archive can be committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportArchiveState {
    Ready,
    Blocked,
}

/// One folder or document entry in an archive import preview tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTreeNode {
    pub path: String,
    pub kind: NodeKind,
    pub title: String,
    pub depth: usize,
    pub directory_folded: bool,
    pub entry_path: String,
    pub document_count: usize,
    pub byte_size: usize,
    pub children: Vec<ImportTreeNode>,
}

/// Domain-level summary of a parsed archive import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveImportPreview {
    pub state: ImportArchiveState,
    pub mode: String,
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub document_count: usize,
    pub folder_count: usize,
    pub image_count: usize,
    pub byte_size: usize,
    pub source_sha256: String,
    pub link_stats: ImportLinkStats,
    pub tree: Vec<ImportTreeNode>,
    pub warnings: Vec<ImportWarning>,
    pub blocking_errors: Vec<ImportBlockingError>,
}

/// Controls how cover hero imagery is resolved during export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverImageMode {
    Custom,
    Inherit,
    None,
}

/// Built-in Typst PDF template presets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfTemplate {
    CompactPrint,
    ExecutiveReport,
    #[default]
    TechnicalHandbook,
}

impl PdfTemplate {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CompactPrint => "compact_print",
            Self::ExecutiveReport => "executive_report",
            Self::TechnicalHandbook => "technical_handbook",
        }
    }

    pub fn is_valid(self) -> bool {
        true
    }

    pub fn parse_strict(s: &str) -> Option<Self> {
        match s {
            "compact_print" => Some(Self::CompactPrint),
            "executive_report" => Some(Self::ExecutiveReport),
            "technical_handbook" => Some(Self::TechnicalHandbook),
            _ => None,
        }
    }
}

/// Paper size presets for Typst PDF export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PdfPaperSize {
    #[default]
    A4,
    Letter,
}

/// Presentation overrides for Typst PDF export.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfOptions {
    pub accent_color: TriState<String>,
    pub cover_footer_text: TriState<String>,
    pub cover_image_asset_id: TriState<String>,
    pub cover_image_mode: Option<CoverImageMode>,
    pub cover_logo_asset_id: TriState<String>,
    pub cover_subtitle: TriState<String>,
    pub cover_title: TriState<String>,
    pub footer_text: TriState<String>,
    pub header_text: TriState<String>,
    pub include_cover: Option<bool>,
    pub include_toc: Option<bool>,
    pub number_sections: Option<bool>,
    pub page_break_per_document: Option<bool>,
    pub paper_size: Option<PdfPaperSize>,
    pub template: Option<PdfTemplate>,
    pub toc_depth: Option<i32>,
}

/// Cover and presentation overrides for EPUB 3 export.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpubOptions {
    pub cover_footer_text: TriState<String>,
    pub cover_image_asset_id: TriState<String>,
    pub cover_image_mode: Option<CoverImageMode>,
    pub cover_logo_asset_id: TriState<String>,
    pub cover_subtitle: TriState<String>,
    pub cover_title: TriState<String>,
    pub include_cover: Option<bool>,
}

/// Unified error type returned by `kdoc-transfer` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    EmptyScope,
    InvalidKDoc(String),
    DrawingSchemaInvalid,
    DrawingSvgUnsafe,
    ZipEntryTooLarge { entry: String },
    ZipExpansionTooLarge { entry: String },
    NilZipEntry,
    UnsupportedRasterizer(String),
    ImageDecode(String),
    Io(String),
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyScope => write!(
                f,
                "transfer: export scope contains no exportable documents"
            ),
            Self::InvalidKDoc(msg) => write!(f, "transfer: invalid kdoc body: {msg}"),
            Self::DrawingSchemaInvalid => write!(f, "transfer: invalid drawing ViewSchema"),
            Self::DrawingSvgUnsafe => write!(f, "transfer: unsafe or malformed drawing SVG"),
            Self::ZipEntryTooLarge { entry } => {
                write!(
                    f,
                    "transfer: zip entry exceeds uncompressed size limit: entry {entry:?}"
                )
            }
            Self::ZipExpansionTooLarge { entry } => {
                write!(
                    f,
                    "transfer: zip entry exceeds max expansion ratio: entry {entry:?}"
                )
            }
            Self::NilZipEntry => write!(f, "transfer: nil zip entry"),
            Self::UnsupportedRasterizer(msg) => {
                write!(f, "transfer: image rasterizer unavailable: {msg}")
            }
            Self::ImageDecode(msg) => write!(f, "transfer: image decode failed: {msg}"),
            Self::Io(msg) => write!(f, "transfer: io error: {msg}"),
        }
    }
}

impl std::error::Error for TransferError {}

impl From<std::io::Error> for TransferError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
