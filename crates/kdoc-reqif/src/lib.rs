//! Zero-IO, WASM-compatible OMG ReqIF 1.2 data model, strict XML codec,
//! deterministic `.reqif`/`.reqifz` packager, XHTML 1.1 ↔ KDoc V1 bridge,
//! mapping profiles, and three-way round-trip diff engine.

pub mod date;
pub mod diff;
pub mod mapping;
pub mod model;
pub mod package_zip;
pub mod xhtml_kdoc;
pub mod xml_decode;
pub mod xml_encode;

use std::fmt;

pub use date::normalize_date_utc;
pub use kdoc_transfer::roundtrip::{
    ApplyAction, ApplyDecision, ApplyItemResult, ApplyValidationResult, AssetFingerprint,
    BlockDiffSummary, CODE_PINNED_SOURCE_READONLY, ChangeKind, CommentDelta, ExportScopeFilter,
    FingerprintSource, ImportReportSummary, IncludeMode, MatchMethod, PROTOCOL_VERSION,
    PermissionViolation, RoleKind, SectionMeta, SourceScope, compute_asset_fingerprint,
    dhash_distance,
};
pub use model::{
    AttributeDefinition, AttributeValue, Content, ConversionWarning, DOORS_REQIF_NAMESPACE,
    DatatypeDefinition, DatatypeKind, Document, EnumValue, Header, POLARION_REQIF_NAMESPACE,
    REQIF_NAMESPACE, RawXmlFragment, RelationGroup, SpecHierarchy, SpecObject, SpecRelation,
    SpecType, SpecTypeKind, Specification, ValidationWarning, XHTML_NAMESPACE,
};
pub use package_zip::{
    DEFAULT_MAX_PACKAGE_COMPRESSED_BYTES, DEFAULT_MAX_PACKAGE_ENTRIES,
    DEFAULT_MAX_PACKAGE_EXPANSION_RATIO, DEFAULT_MAX_PACKAGE_UNCOMPRESSED_BYTES, Package,
    ReadPackageOptions, is_zip_archive, read_package, resolve_media_path, sanitize_media_filename,
    write_reqif, write_reqifz,
};
pub use xml_decode::{
    DEFAULT_MAX_XML_BYTES, DEFAULT_MAX_XML_DEPTH, DEFAULT_MAX_XML_TOKENS, DecodeOptions,
    decode_xml,
};
pub use xml_encode::{EncodeOptions, encode_xml};

/// Unified error type returned by `kdoc-reqif` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReqIFError {
    InvalidReqIF(String),
    UnsafeXml(String),
    UnsafeArchivePath(String),
    UnsafeMediaPath(String),
    ZipBomb(String),
    InvalidInput(String),
    Transfer(kdoc_transfer::TransferError),
    Io(String),
}

impl fmt::Display for ReqIFError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidReqIF(msg) => write!(f, "transfer/reqif: invalid ReqIF document: {msg}"),
            Self::UnsafeXml(msg) => write!(f, "transfer/reqif: unsafe XML rejected: {msg}"),
            Self::UnsafeArchivePath(msg) => {
                write!(f, "transfer/reqif: unsafe archive entry path: {msg}")
            }
            Self::UnsafeMediaPath(msg) => write!(f, "transfer/reqif: unsafe media path: {msg}"),
            Self::ZipBomb(msg) => {
                write!(
                    f,
                    "transfer/reqif: archive exceeds decompression safety limits: {msg}"
                )
            }
            Self::InvalidInput(msg) => write!(f, "transfer/reqif: invalid input: {msg}"),
            Self::Transfer(err) => write!(f, "{err}"),
            Self::Io(msg) => write!(f, "transfer/reqif: io error: {msg}"),
        }
    }
}

impl std::error::Error for ReqIFError {}

impl From<kdoc_transfer::TransferError> for ReqIFError {
    fn from(err: kdoc_transfer::TransferError) -> Self {
        Self::Transfer(err)
    }
}

impl From<std::io::Error> for ReqIFError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<zip::result::ZipError> for ReqIFError {
    fn from(err: zip::result::ZipError) -> Self {
        Self::InvalidReqIF(format!("invalid zip archive: {err}"))
    }
}
