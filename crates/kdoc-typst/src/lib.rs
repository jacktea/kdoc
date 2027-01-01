//! Zero-CLI, zero-IO, WASM-compatible Typst source and theme generator
//! for KDoc V1 documents (mirroring `transfer/typst/{theme,math,generator}.go`).

use std::fmt;

use kdoc_transfer::TransferError;

pub mod escape;
pub mod generator;
pub mod math;
pub mod media;
pub mod normalize;
pub mod theme;
#[cfg(feature = "embed-compiler")]
pub mod compiler;

/// Byte-identical copy of `transfer/typst/template.typ`.
pub const EMBEDDED_TEMPLATE: &str = include_str!("template.typ");

/// Pure-Typst math helper prelude for native Rust `mitex::convert_math` output.
#[cfg(feature = "native-mitex")]
pub const EMBEDDED_MITEX_PRELUDE: &str = include_str!("mitex_prelude.typ");

pub use escape::{
    blend_hex_on_white, block_label, doc_label, escape_leading_ordered_list,
    escape_linebreak_ordered_lists, escape_typst_markup, folder_label, format_byte_size,
    has_trailing_odd_backslashes, is_safe_external_href, is_safe_hex_color, normalize_hex_color,
    sanitize_label_part, sanitize_lang, typst_string, wrap_code_lines, write_bracket_block,
};
pub use generator::{
    BlockLineRange, DocFile, MathMode, Options, SourceFile, SourcePackage, generate,
    render_degraded_document_plain_text, render_doc_file_with_degraded_blocks,
};
pub use math::is_supported_mitex_latex;
#[cfg(feature = "native-mitex")]
pub use math::translate_latex_to_typst_math;
pub use media::{
    attachment_fallback_ext, ext_for_asset, prepare_sandbox_asset, replace_ext,
    sanitize_typst_mime_type,
};
pub use normalize::normalize_resolved_blocks_for_export;
pub use theme::{
    CoverMetaItem, CustomTemplate, Theme, parse_theme_json, parse_theme_yaml, render_theme_dict,
};
#[cfg(feature = "embed-compiler")]
pub use compiler::{
    CompileLimits, CompileOptions, CompileResult, DegradationDiagnostic, FontCollection,
    StructuredDiagnostic, compile_bundle_to_pdf, compile_source_package, compile_typst_source,
};
#[cfg(all(feature = "embed-compiler", not(target_arch = "wasm32")))]
pub use compiler::TypstCompilePool;

/// Errors produced by `kdoc-typst` validation and source generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypstError {
    InvalidTheme(String),
    InvalidTemplate(String),
    LimitExceeded(String),
    CompileFailed(String),
    CompileTimeout,
    PoolBusy,
    Transfer(TransferError),
}

impl fmt::Display for TypstError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTheme(msg) => write!(f, "invalid theme: {msg}"),
            Self::InvalidTemplate(msg) => write!(f, "invalid custom template: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "compile limit exceeded: {msg}"),
            Self::CompileFailed(msg) => write!(f, "typst compile failed: {msg}"),
            Self::CompileTimeout => write!(f, "typst compile timed out"),
            Self::PoolBusy => write!(f, "typst compile pool saturated"),
            Self::Transfer(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for TypstError {}

impl From<TransferError> for TypstError {
    fn from(err: TransferError) -> Self {
        Self::Transfer(err)
    }
}
