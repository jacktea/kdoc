//! Zero-IO, WASM-compatible EPUB 3.3 (+ EPUB 2 NCX) book generator over
//! `kdoc_transfer::ExportBundle`, with a pure-Rust LaTeX-to-MathML converter.

pub mod mathml;
pub mod writer;
pub mod xhtml;

use std::fmt;
use std::io::Write;
use std::io::Seek;

use kdoc_transfer::{
    EpubOptions, ExportAsset, ExportBundle, ExportResolver, TransferError,
    build_single_document_bundle, resolve_cover_image_asset_id, resolve_optional_cover_asset,
};

pub use mathml::latex_to_mathml;

/// EPUB container MIME media type.
pub const MEDIA_TYPE: &str = "application/epub+zip";

/// Deterministic UTC timestamp used when `Options::modified_utc` is omitted.
pub const DEFAULT_MODIFIED_UTC: &str = "2026-01-01T00:00:00Z";

/// Progress callback reporting `(completed_docs, total_docs)`.
pub type ProgressFn<'a> = dyn FnMut(usize, usize) + 'a;

/// Errors returned by EPUB export and MathML conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpubError {
    UnsupportedLaTeX,
    UnsafeZipPath(String),
    Zip(String),
    Io(String),
    Transfer(TransferError),
}

impl fmt::Display for EpubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedLaTeX => write!(
                f,
                "transfer/epub: latex formula exceeds supported MathML subset"
            ),
            Self::UnsafeZipPath(p) => write!(f, "transfer/epub: unsafe zip entry path {p:?}"),
            Self::Zip(msg) => write!(f, "transfer/epub: zip error: {msg}"),
            Self::Io(msg) => write!(f, "transfer/epub: io error: {msg}"),
            Self::Transfer(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for EpubError {}

impl From<TransferError> for EpubError {
    fn from(err: TransferError) -> Self {
        Self::Transfer(err)
    }
}

impl From<std::io::Error> for EpubError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<zip::result::ZipError> for EpubError {
    fn from(err: zip::result::ZipError) -> Self {
        Self::Zip(err.to_string())
    }
}

/// Controls EPUB 3 space export generation.
#[derive(Default)]
pub struct Options<'a> {
    pub book_title: String,
    pub subtitle: String,
    /// Deterministic RFC 3339 UTC timestamp (e.g. `"2026-01-01T00:00:00Z"`).
    /// Defaults to `DEFAULT_MODIFIED_UTC` so native and WASM builds stay reproducible.
    pub modified_utc: Option<String>,
    pub epub_options: Option<&'a EpubOptions>,
    pub cover_logo_asset: Option<ExportAsset>,
    pub cover_image_asset: Option<ExportAsset>,
    pub on_progress: Option<&'a mut ProgressFn<'a>>,
}

/// Serialized `.epub` bytes and HTTP metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub data: Vec<u8>,
    pub media_type: String,
    pub filename: String,
}

/// Builds a single-document `ExportBundle` and serializes it into an EPUB 3 archive.
pub fn export_single_document(
    doc: &kdoc_transfer::DocumentContent,
    resolver: &dyn ExportResolver,
    mut opts: Options<'_>,
) -> Result<ExportResult, EpubError> {
    let mut bundle = build_single_document_bundle(doc, resolver)?;
    if opts.book_title.trim().is_empty() {
        opts.book_title = doc.title.clone();
    }
    export_space_with_resolver(&mut bundle, opts, resolver)
}

/// Resolves optional cover logo/image assets (including Space cover inheritance
/// via `CoverImageMode`) and generates the EPUB 3 book.
pub fn export_space_with_resolver(
    bundle: &mut ExportBundle,
    mut opts: Options<'_>,
    resolver: &dyn ExportResolver,
) -> Result<ExportResult, EpubError> {
    if bundle.document_count == 0 || bundle.ordered_docs.is_empty() {
        return Err(EpubError::Transfer(TransferError::EmptyScope));
    }
    let include_cover = opts
        .epub_options
        .and_then(|o| o.include_cover)
        .unwrap_or(true);
    if include_cover {
        let cover_mode = opts.epub_options.and_then(|o| o.cover_image_mode);
        let default_unspecified = kdoc_transfer::TriState::Unspecified;
        let explicit_cover_id = opts
            .epub_options
            .map(|o| &o.cover_image_asset_id)
            .unwrap_or(&default_unspecified);
        let explicit_logo_id = opts
            .epub_options
            .map(|o| &o.cover_logo_asset_id)
            .unwrap_or(&default_unspecified);

        if opts.cover_logo_asset.is_none()
            && let Some(logo_id) = explicit_logo_id.get()
        {
            opts.cover_logo_asset =
                resolve_optional_cover_asset(resolver, logo_id, "cover logo", bundle);
        }
        if opts.cover_image_asset.is_none() {
            let cover_id = resolve_cover_image_asset_id(
                cover_mode,
                explicit_cover_id,
                &bundle.space_cover_image_asset_id,
                true,
            );
            if !cover_id.is_empty() {
                opts.cover_image_asset =
                    resolve_optional_cover_asset(resolver, &cover_id, "cover image", bundle);
            }
        }
    }
    export_space(bundle, opts)
}

/// Serializes a pruned, permission-trimmed `ExportBundle` into a valid EPUB 3.3
/// (+ EPUB 2 NCX compatibility) archive in memory.
pub fn export_space(
    bundle: &mut ExportBundle,
    opts: Options<'_>,
) -> Result<ExportResult, EpubError> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let filename = export_space_to_writer(bundle, opts, &mut buf)?;
    Ok(ExportResult {
        data: buf.into_inner(),
        media_type: MEDIA_TYPE.to_string(),
        filename,
    })
}

/// Streaming variant writing the EPUB archive into any `Write + Seek` sink and
/// returning the sanitized `.epub` filename.
pub fn export_space_to_writer<W: Write + Seek>(
    bundle: &mut ExportBundle,
    opts: Options<'_>,
    writer: W,
) -> Result<String, EpubError> {
    writer::export_space_to_writer(bundle, opts, writer)
}
