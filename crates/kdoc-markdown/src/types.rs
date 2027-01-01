//! Shared Markdown codec types; common transfer primitives are re-exported
//! from `kdoc-transfer` so Stage 1 public APIs remain 100% compatible.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use serde_json::Value;

pub use kdoc_transfer::{
    BlockIdAllocator, ImportImageKind, ImportImageRef, ImportLinkStats, ImportWarning,
    ImportWarningCode, MAX_DRAWING_TITLE_RUNES, MAX_IMPORT_IMAGES, MAX_IMPORT_TITLE_RUNES,
    MAX_IMPORT_WARNING_MESSAGE_RUNES, MAX_IMPORT_WARNING_PATH_RUNES, MAX_IMPORT_WARNINGS,
    clamp_title, clamp_trimmed_string, deterministic_placeholder_asset_id,
    deterministic_placeholder_drawing_id, github_heading_slug, is_safe_kdoc_link_href,
    is_supported_import_image_media_type, is_valid_kdoc_code_language, is_valid_kdoc_id,
    sha256_hex, title_from_filename, truncate_chars,
};

/// Errors returned by `parse_markdown`, `parse_blocks`, and Markdown rendering/archiving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownError {
    InvalidUtf8,
    InvalidKDoc(String),
    InvalidArchive(String),
    EmptyScope,
}

impl fmt::Display for MarkdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8 => write!(f, "kdoc-markdown: input is not valid UTF-8"),
            Self::InvalidKDoc(msg) => write!(f, "kdoc-markdown: invalid kdoc: {msg}"),
            Self::InvalidArchive(msg) => write!(f, "kdoc-markdown: invalid archive: {msg}"),
            Self::EmptyScope => write!(
                f,
                "transfer: export scope contains no exportable documents"
            ),
        }
    }
}

impl std::error::Error for MarkdownError {}

/// Resolved paired `.svg` + `.drawing.json` resource returned by a host callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalDrawing {
    pub valid: bool,
    pub reason: String,
    pub source_svg_path: String,
    pub source_schema_path: String,
    pub title: String,
    pub width_px: i32,
    pub height_px: i32,
    pub svg_bytes: Vec<u8>,
    pub schema_bytes: Vec<u8>,
}

/// One paired drawing artifact collected during parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedDrawing {
    pub placeholder_drawing_id: String,
    pub source_svg_path: String,
    pub source_schema_path: String,
    pub title: String,
    pub width_px: i32,
    pub height_px: i32,
    pub svg_bytes: Vec<u8>,
    pub schema_bytes: Vec<u8>,
}

/// Local image bytes resolved by a host callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalImage {
    pub resolved_source_ref: String,
    pub data: Vec<u8>,
    pub media_type: String,
}

/// Local image metadata resolved by a host callback (streaming/preflight mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalImageMeta {
    pub resolved_source_ref: String,
    pub byte_size: usize,
    pub media_type: String,
}

pub type LocalDrawingResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalDrawing> + 'a;
pub type LocalImageResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalImage> + 'a;
pub type LocalImageMetaResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalImageMeta> + 'a;

/// Configuration for `parse_markdown`.
#[derive(Default)]
pub struct ParseOptions<'a> {
    pub file_name: String,
    pub entry_path: String,
    pub defer_links: bool,
    pub resolve_local_drawing: Option<&'a LocalDrawingResolver<'a>>,
    pub resolve_local_image: Option<&'a LocalImageResolver<'a>>,
    pub resolve_local_image_meta: Option<&'a LocalImageMetaResolver<'a>>,
}

impl fmt::Debug for ParseOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParseOptions")
            .field("file_name", &self.file_name)
            .field("entry_path", &self.entry_path)
            .field("defer_links", &self.defer_links)
            .field("resolve_local_drawing", &self.resolve_local_drawing.is_some())
            .field("resolve_local_image", &self.resolve_local_image.is_some())
            .field(
                "resolve_local_image_meta",
                &self.resolve_local_image_meta.is_some(),
            )
            .finish()
    }
}

/// Output of parsing a single Markdown document into KDoc V1.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDocument {
    pub suggested_title: String,
    pub explicit_title: String,
    pub document: Value,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub drawings: Vec<ImportedDrawing>,
    pub warnings: Vec<ImportWarning>,
    pub link_stats: ImportLinkStats,
    pub heading_slug_to_block: BTreeMap<String, String>,
    pub source_sha256: String,
    pub byte_size: usize,
}

impl ParsedDocument {
    pub(crate) fn add_warning(&mut self, code: ImportWarningCode, message: &str, entry_path: &str) {
        if self.warnings.len() >= MAX_IMPORT_WARNINGS {
            return;
        }
        self.warnings
            .push(ImportWarning::new(code, message, entry_path));
    }
}
