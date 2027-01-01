//! Optional Markdown ZIP archive export and 5-defense symmetric import
//! mirroring `transfer/markdown/zip.go` and `transfer/markdown/zip_parse.go`.

pub mod export;
pub mod parse;

pub use export::{
    ExportResult, SpaceZipOptions, export_single_document, export_space_zip,
    export_space_zip_to_writer,
};
pub use parse::{
    ArchiveParseOptions, DEFAULT_MAX_ZIP_DOCUMENTS, DEFAULT_MAX_ZIP_EXPANSION_RATIO,
    DEFAULT_MAX_ZIP_FILES, DEFAULT_MAX_ZIP_MARKDOWN_ENTRY_BYTES, ParsedArchive,
    ParsedArchiveDocument, ParsedArchiveNode, parse_archive, parse_archive_reader,
    parse_archive_shared,
};
