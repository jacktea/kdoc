//! Single-document Confluence Storage Format (XHTML + `ac:`/`ri:` macros)
//! importer mirroring `transfer/confluence/parse.go`.

mod convert;
mod xml_fragment;

use std::collections::HashMap;
use std::fmt;

use kdoc_transfer::{ImportImageRef, ImportLinkStats, ImportWarning};
use serde_json::Value;

pub use convert::parse;

pub const DEFAULT_MAX_INPUT_BYTES: usize = 16 << 20;
pub const DEFAULT_MAX_XML_DEPTH: usize = 128;
pub const DEFAULT_MAX_TOKENS: usize = 250_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfluenceError {
    InvalidInput(String),
}

impl fmt::Display for ConfluenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "confluence: invalid input: {msg}"),
        }
    }
}

impl std::error::Error for ConfluenceError {}

#[derive(Debug, Clone, Default)]
pub struct ResolvedAttachment {
    pub asset_id: String,
    pub data: Vec<u8>,
    pub media_type: String,
    pub alt_text: String,
}

pub type AttachmentResolverFn<'a> = dyn Fn(&str) -> Option<ResolvedAttachment> + 'a;
pub type PageLinkResolverFn<'a> = dyn Fn(&str, &str) -> Option<(String, String)> + 'a;

#[derive(Default)]
pub struct ParseOptions<'a> {
    pub file_name: String,
    pub entry_path: String,
    pub max_input_bytes: usize,
    pub max_xml_depth: usize,
    pub max_tokens: usize,
    pub resolve_attachment: Option<&'a AttachmentResolverFn<'a>>,
    pub resolve_page_link: Option<&'a PageLinkResolverFn<'a>>,
    pub previous_body: Option<&'a Value>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedDocument {
    pub suggested_title: String,
    pub explicit_title: String,
    pub body: Value,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub warnings: Vec<ImportWarning>,
    pub link_stats: ImportLinkStats,
    pub source_sha256: String,
    pub byte_size: usize,
}
