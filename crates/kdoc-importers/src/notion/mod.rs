//! Notion Markdown & nested ZIP archive importer mirroring
//! `transfer/notion/{parse.go,archive.go}`.

#[cfg(feature = "notion-archive")]
mod archive;
mod parse;

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use kdoc_markdown::LocalImageResolver;
use kdoc_transfer::{ImportImageRef, ImportLinkStats, ImportWarning};
use serde_json::Value;

#[cfg(feature = "notion-archive")]
pub use archive::{
    ArchiveParseOptions, DEFAULT_MAX_ARCHIVE_DOCUMENTS, DEFAULT_MAX_ARCHIVE_FILES,
    DEFAULT_MAX_EXPANSION_RATIO, DEFAULT_MAX_IMAGE_ENTRY_BYTES, DEFAULT_MAX_MARKDOWN_ENTRY_BYTES,
    DEFAULT_MAX_NESTED_ZIP_BYTES, DEFAULT_MAX_NESTED_ZIP_DEPTH, ParsedArchive,
    ParsedArchiveDocument, ParsedArchiveNode, parse_archive,
};
pub use parse::{parse_markdown, strip_notion_id};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotionError {
    InvalidUtf8,
    InvalidInput(String),
    InvalidArchive(String),
}

impl fmt::Display for NotionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8 => write!(f, "notion: input is not valid UTF-8"),
            Self::InvalidInput(msg) => write!(f, "notion: invalid input: {msg}"),
            Self::InvalidArchive(msg) => write!(f, "notion: invalid archive: {msg}"),
        }
    }
}

impl std::error::Error for NotionError {}

#[derive(Default)]
pub struct ParseOptions<'a> {
    pub file_name: String,
    pub entry_path: String,
    pub previous_body: Option<&'a Value>,
    pub resolve_local_image: Option<&'a LocalImageResolver<'a>>,
    pub defer_links: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedDocument {
    pub suggested_title: String,
    pub explicit_title: String,
    pub notion_page_id: String,
    pub properties: HashMap<String, String>,
    pub body: Value,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub warnings: Vec<ImportWarning>,
    pub link_stats: ImportLinkStats,
    pub heading_slug_to_block: BTreeMap<String, String>,
    pub source_sha256: String,
    pub byte_size: usize,
}
