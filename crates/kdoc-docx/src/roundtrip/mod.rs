//! Word round-trip export, anchor reconstruction, three-way diffing,
//! versioned perceptual dHash matching, and two-step permission gate.

pub mod align_diff;
pub mod export;
pub mod fingerprint;
pub mod model;
pub mod normalize;
pub mod permissions;
pub mod reconstruct;

pub use align_diff::{AnalyzeOptions, IsSourceWritableFn, analyze_roundtrip, compute_comment_dedupe_hash};
pub use export::{DF_REQ_TITLE_STYLE_XML, ExportOutput, ExportRequest, export_roundtrip};
pub use fingerprint::{compute_asset_fingerprint, dhash_distance, match_asset_fingerprint};
pub use model::{
    ApplyAction, ApplyDecision, AssetFingerprint, BOOKMARK_PREFIX_BLOCK, BOOKMARK_PREFIX_SECTION,
    BlockDiffSummary, BookmarkTarget, CODE_PINNED_SOURCE_READONLY, CODE_REVIEW_MODE_READONLY,
    ChangeKind, CommentDelta, DEFAULT_READONLY_MARKER, DEFAULT_REVIEW_BANNER_TEXT, ExportMode,
    ExportScopeFilter, ExportSnapshot, FingerprintSource, ImportReport, ImportReportSummary,
    IncludeMode, ItemDiff, MAX_BOOKMARK_LENGTH, MatchMethod, PROTOCOL_VERSION,
    PermissionViolation, RoleKind, STYLE_ID_READONLY_HINT, STYLE_ID_REQ_TITLE, ScopeType,
    SectionMeta, SourceScope, extract_core_fallback, format_core_fallback,
};
pub use normalize::{
    NormalizeOptions, canonical_section_content_signature, normalize_section_for_compare,
    restore_image_asset_ids, strip_readonly_markers,
};
pub use permissions::{
    ApplyItemResult, ApplyOptions, ApplyValidationResult, build_and_validate_next_document,
};
pub use reconstruct::{ExtractSectionKeyFn, default_extract_section_key};
