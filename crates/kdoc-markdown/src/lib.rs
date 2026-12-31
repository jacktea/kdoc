//! Zero-IO, WASM-compatible bidirectional Markdown codec for KDoc V1 documents.

#[cfg(feature = "archive")]
pub mod archive;
pub mod heading_numbering;
pub mod nesting_normalize;
pub mod parser;
pub mod preprocess;
pub mod render;
pub mod render_bundle;
pub mod types;

#[cfg(feature = "archive")]
pub use archive::{
    ArchiveParseOptions, ExportResult, ParsedArchive, ParsedArchiveDocument, ParsedArchiveNode,
    SpaceZipOptions, export_single_document, export_space_zip, export_space_zip_to_writer,
    parse_archive, parse_archive_reader, parse_archive_shared,
};
pub use heading_numbering::{HeadingTracker, heading_numbering_config, normalize_heading_level};
pub use nesting_normalize::{NestingNormalizeStats, normalize_kdoc_arrays, normalize_kdoc_nesting};
pub use parser::{parse_blocks, parse_markdown};
pub use render::{RenderOptions, render_annotated_markdown, render_kdoc};
pub use render_bundle::render_document;
pub use types::{
    BlockIdAllocator, ImportImageKind, ImportImageRef, ImportLinkStats, ImportWarning,
    ImportWarningCode, ImportedDrawing, LocalDrawingResolver, LocalImageMetaResolver,
    LocalImageResolver, MarkdownError, ParseOptions, ParsedDocument, ResolvedLocalDrawing,
    ResolvedLocalImage, ResolvedLocalImageMeta, clamp_title, clamp_trimmed_string,
    deterministic_placeholder_asset_id, deterministic_placeholder_drawing_id, github_heading_slug,
    is_safe_kdoc_link_href, is_supported_import_image_media_type, is_valid_kdoc_code_language,
    is_valid_kdoc_id, sha256_hex, title_from_filename, truncate_chars,
};
