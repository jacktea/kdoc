//! Zero-IO, WASM-compatible OOXML (`.docx`) bidirectional codec and
//! round-trip three-way diff engine for KDoc V1 documents.
//! Built solely on `zip` + `quick-xml` (zero `docx-rs`, zero `MPL-2.0`).

use std::fmt;

use kdoc_transfer::TransferError;

pub mod omml;
pub mod parse;
pub mod roundtrip;
pub mod space;
pub mod styles;
pub mod styles_parse;
pub mod writer;
pub mod xml_dom;
pub mod zip_pkg;

pub use omml::{extract_omml, latex_to_omml, latex_to_omml_aligned, omml_node_to_latex};
pub use parse::{
    DEFAULT_MAX_DOCX_BYTES, DEFAULT_MAX_DOCX_ENTRIES, DEFAULT_MAX_DOCX_EXPANSION_RATIO,
    DEFAULT_MAX_DOCX_UNCOMPRESSED_BYTES, ParseOptions, ParsedDocument, RoundTripBlockMeta,
    RoundTripBookmarkSpan, RoundTripComment, RoundTripParseData, RoundTripParseOptions,
    RoundTripTrackedChange, parse_docx, strip_heading_number_prefix,
};
pub use space::{
    ExportResult, MEDIA_TYPE_DOCX, export_single_document, export_space_single_document,
    export_space_single_document_to_writer, export_space_zip, export_space_zip_to_writer,
};
pub use styles::{
    CoreProperties, CustomProperty, DocProperties, MAX_CONTENT_WIDTH_EMU, MAX_CONTENT_WIDTH_TWIPS,
};
pub use writer::{RenderOptions, RoundTripRenderOptions, SectionDecoration, render_document};

/// Errors produced by `kdoc-docx` encoding, parsing, OMML conversion, and round-trip engines.
#[derive(Debug)]
pub enum DocxError {
    InvalidDocx(String),
    UnsupportedLaTeX,
    Transfer(TransferError),
    RoundTrip(String),
    Io(String),
}

impl fmt::Display for DocxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDocx(msg) => write!(f, "invalid docx: {msg}"),
            Self::UnsupportedLaTeX => write!(f, "unsupported LaTeX expression"),
            Self::Transfer(err) => write!(f, "{err}"),
            Self::RoundTrip(msg) => write!(f, "docx round-trip error: {msg}"),
            Self::Io(msg) => write!(f, "io error: {msg}"),
        }
    }
}

impl std::error::Error for DocxError {}

impl From<TransferError> for DocxError {
    fn from(err: TransferError) -> Self {
        Self::Transfer(err)
    }
}

impl From<std::io::Error> for DocxError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
