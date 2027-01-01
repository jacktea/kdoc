//! Shared zero-IO, WASM-compatible transfer domain model, block ID
//! inheritance, drawing validator, image fingerprinting, and optional
//! ZIP-bomb guard for KDoc codecs.

pub mod bundle;
pub mod cover;
pub mod drawing;
pub mod filename;
pub mod heading_numbering;
pub mod id_inherit;
pub mod imgfp;
pub mod import_model;
pub mod labels;
pub mod nesting_normalize;
pub mod roundtrip;
pub mod types;
#[cfg(feature = "zip")]
pub mod zipbomb;

pub use bundle::{
    ApiRefInfo, AssetStreamOpener, DocumentContent, DocumentRefContent, ExportAsset, ExportBundle,
    ExportDrawing, ExportNode, ExportResolver, ExportTreeItem, LinkTarget, MAX_DOCUMENT_REF_DEPTH,
    MAX_SNIPPET_DEPTH, MemoryResolver, MermaidDiagramRef, MermaidRender, NoopResolver,
    ResolvedBlock, ResolvedInline, ResolvedMark, SnippetContent, SpaceBundleInput, TreeNodeInput,
    build_single_document_bundle, build_space_bundle, canonical_mermaid_code,
    collect_unique_mermaid_diagrams, effective_image_alt_text, has_exportable_body,
    mermaid_code_sha256, plain_text_from_inlines,
};
pub use cover::{resolve_cover_image_asset_id, resolve_optional_cover_asset};
pub use drawing::{
    MAX_DRAWING_DIMENSION_PX, MAX_DRAWING_EXTRACTED_TEXT_RUNES, MAX_DRAWING_PNG_BYTES,
    MAX_DRAWING_SCHEMA_BYTES, MAX_DRAWING_SVG_BYTES, MAX_DRAWING_TITLE_RUNES, drawing_key,
    drawing_zip_schema_path, drawing_zip_svg_path, effective_drawing_title, extract_drawing_text,
    extract_svg_dimensions, is_well_formed_svg, validate_drawing_schema, validate_drawing_svg,
};
pub use filename::{
    MAX_FILENAME_RUNES, NameDeduplicator, posix_path_base, posix_path_ext, sanitize_asset_filename,
    sanitize_filename,
};
pub use heading_numbering::{
    HeadingTracker, compute_heading_numbers, format_ordered_marker, heading_numbering_config,
    normalize_heading_level,
};
pub use id_inherit::{
    IndexPair, InheritBlockIdOptions, bigram_dice_similarity, block_readable_text,
    canonical_block_signature, canonical_block_signature_value, canonicalize_kdoc_node,
    inherit_block_ids, inherit_block_ids_with_options, longest_increasing_index_pairs,
};
pub use imgfp::{
    DHashVersion, ImageRasterizer, MAX_DECODE_DIMENSION, MAX_DECODE_PIXELS, MAX_SVG_RASTER_EDGE,
    NoopRasterizer, ParsedDHash, RasterizedPng, RgbaImage, compute_dhash_v1_gray,
    compute_dhash_v1_premultiplied_rgba, compute_dhash_v1_straight_rgba, dhash_hamming_distance,
    format_dhash, parse_dhash, within_decode_limits,
};
pub use import_model::{
    BlockIdAllocator, MAX_IMPORT_IMAGES, MAX_IMPORT_TITLE_RUNES, MAX_IMPORT_WARNING_MESSAGE_RUNES,
    MAX_IMPORT_WARNING_PATH_RUNES, MAX_IMPORT_WARNINGS, MAX_SPACE_TREE_DEPTH, clamp_title,
    clamp_trimmed_string, deterministic_doc_placeholder_id, deterministic_placeholder_asset_id,
    deterministic_placeholder_drawing_id, github_heading_slug, is_safe_kdoc_link_href,
    is_supported_import_image_media_type, is_valid_kdoc_code_language, is_valid_kdoc_hex6,
    is_valid_kdoc_id, is_valid_tree_node_path, new_import_blocking_error, new_import_warning,
    normalize_kdoc_arrays, sha256_hex, sha256_prefix_hex, sniff_import_image_media_type,
    title_from_filename, truncate_chars, validate_kdoc_body,
};
pub use labels::{callout_label, is_chinese_locale, is_known_callout_label, primary_language_subtag};
pub use nesting_normalize::{NestingNormalizeStats, normalize_kdoc_nesting};
pub use roundtrip::{
    ApplyAction, ApplyDecision, ApplyItemResult, ApplyValidationResult, AssetFingerprint,
    BlockDiffSummary, CODE_PINNED_SOURCE_READONLY, ChangeKind, CommentDelta, ExportScopeFilter,
    FingerprintSource, ImportReportSummary, IncludeMode, MatchMethod, PROTOCOL_VERSION,
    PermissionViolation, RoleKind, SectionMeta, SourceScope, assign_fresh_section_ids,
    collect_all_doc_ids, compute_asset_fingerprint, convert_core_permission_violations,
    dhash_distance, first_non_empty, is_section_pinned_in_scopes, is_zero_f64, is_zero_i32,
    is_zero_i64, is_zero_usize, match_asset_fingerprint, match_asset_fingerprint_with_dim_delta,
    nullable_id,
};
pub use types::{
    ArchiveImportPreview, ContentMode, CoverImageMode, EpubOptions, ExportWarning,
    ExportWarningCode, ImportArchiveState, ImportBlockingCode, ImportBlockingError,
    ImportImageKind, ImportImageRef, ImportLinkStats, ImportTreeNode, ImportWarning,
    ImportWarningCode, NodeKind, PdfOptions, PdfPaperSize, PdfTemplate, TransferError, TriState,
};
#[cfg(feature = "zip")]
pub use zipbomb::{
    ZIP_BOMB_RATIO_THRESHOLD, copy_zip_entry_bounded, deterministic_zip_options, is_zip_symlink,
    read_zip_entry_bounded,
};
