//! OOXML `.docx` -> validated KDoc V1 parser mirroring `transfer/docx/parse.go`.

pub mod blocks;
pub mod inlines;
pub mod roundtrip_events;
pub mod tables;

use std::collections::{HashMap, HashSet};

use kdoc_transfer::{
    BlockIdAllocator, ImportImageRef, ImportWarning, ImportWarningCode, MAX_IMPORT_WARNINGS,
    clamp_title, new_import_warning, normalize_kdoc_arrays, normalize_kdoc_nesting, sha256_hex,
    title_from_filename, validate_kdoc_body,
};
use serde_json::{Value, json};

use crate::DocxError;
use crate::parse::roundtrip_events::{
    extract_docx_core_description, extract_docx_core_title, merge_round_trip_comments,
    parse_comments_xml, parse_custom_props_xml, reindex_round_trip_data,
};
use crate::styles_parse::{
    NumberingCatalog, RelsMap, StyleSheet, parse_numbering_xml, parse_rels_xml, parse_styles_xml,
};
use crate::xml_dom::parse_xml_tree;
use crate::zip_pkg::{lookup_zip_entry, read_docx_entries};

pub use blocks::strip_heading_number_prefix;
pub use roundtrip_events::{
    RoundTripBlockMeta, RoundTripBookmarkSpan, RoundTripComment, RoundTripParseData,
    RoundTripTrackedChange,
};

pub const DEFAULT_MAX_DOCX_BYTES: u64 = 20 * 1024 * 1024;
pub const DEFAULT_MAX_DOCX_UNCOMPRESSED_BYTES: u64 = 100 * 1024 * 1024;
pub const DEFAULT_MAX_DOCX_ENTRIES: usize = 1000;
pub const DEFAULT_MAX_DOCX_EXPANSION_RATIO: usize = 20;

pub(crate) const WML_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const STRICT_WML_NS: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
pub(crate) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const STRICT_REL_NS: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships";

/// Opt-in hooks for Word round-trip parsing. Leaving `ParseOptions::round_trip`
/// as `None` keeps standard import parsing behavior unchanged.
#[derive(Debug, Clone, Default)]
pub struct RoundTripParseOptions {
    pub strip_heading_numbers: bool,
    pub relaxed_code_block_detection: bool,
    pub prefer_edited_image_caption: bool,
}

/// Configuration for `parse_docx`.
#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    pub file_name: String,
    pub entry_path: String,
    pub max_compressed_bytes: u64,
    pub max_uncompressed_bytes: u64,
    pub max_entries: usize,
    pub max_expansion_ratio: usize,
    pub round_trip: Option<RoundTripParseOptions>,
}

impl ParseOptions {
    fn with_defaults(&self) -> Self {
        let mut o = self.clone();
        if o.max_compressed_bytes == 0 {
            o.max_compressed_bytes = DEFAULT_MAX_DOCX_BYTES;
        }
        if o.max_uncompressed_bytes == 0 {
            o.max_uncompressed_bytes = DEFAULT_MAX_DOCX_UNCOMPRESSED_BYTES;
        }
        if o.max_entries == 0 {
            o.max_entries = DEFAULT_MAX_DOCX_ENTRIES;
        }
        if o.max_expansion_ratio == 0 {
            o.max_expansion_ratio = DEFAULT_MAX_DOCX_EXPANSION_RATIO;
        }
        o
    }
}

/// Parsed KDoc V1 body, extracted media bytes, structured warnings, and
/// optional round-trip anchor/comment metadata.
#[derive(Debug, Clone, Default)]
pub struct ParsedDocument {
    pub suggested_title: String,
    pub body: Value,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub warnings: Vec<ImportWarning>,
    pub source_sha256: String,
    pub byte_size: usize,
    pub round_trip: Option<RoundTripParseData>,
}

pub(crate) struct DocxParser<'a> {
    pub entries: &'a HashMap<String, Vec<u8>>,
    pub styles: &'a StyleSheet,
    pub numbering: &'a mut NumberingCatalog,
    pub rels: &'a RelsMap,
    pub doc: &'a mut ParsedDocument,
    pub ids: BlockIdAllocator,
    pub seen_img_by_key: HashMap<String, usize>,
    pub warned_codes: HashSet<String>,
    pub entry_path: &'a str,
    pub first_heading_title: String,
    pub rt_opts: Option<&'a RoundTripParseOptions>,
    pub expected_h1: i32,
    pub heading_counters: [i32; 6],
}

impl DocxParser<'_> {
    pub fn warn_once(&mut self, code: ImportWarningCode, message: &str, part_path: &str) {
        let key = format!("{}|{part_path}", code.as_str());
        if !self.warned_codes.insert(key) {
            return;
        }
        if self.doc.warnings.len() >= MAX_IMPORT_WARNINGS {
            return;
        }
        let path = if part_path.is_empty() {
            self.entry_path
        } else {
            part_path
        };
        self.doc
            .warnings
            .push(new_import_warning(code, message, path));
    }

    pub fn detect_package_unsupported_parts(&mut self) {
        let mut has_header_footer = false;
        let mut has_macro = false;
        let mut has_comments = false;
        let mut chart_paths = Vec::new();

        for name in self.entries.keys() {
            let lower = name.to_ascii_lowercase();
            if lower == "word/comments.xml" || lower.starts_with("word/comments") {
                has_comments = true;
            } else if lower == "word/vbaproject.bin"
                || lower == "word/vbadata.xml"
                || lower.ends_with(".bin")
            {
                has_macro = true;
            } else if lower.starts_with("word/header") || lower.starts_with("word/footer") {
                has_header_footer = true;
            } else if lower.starts_with("word/charts/") || lower.starts_with("word/diagrams/") {
                chart_paths.push(name.clone());
            }
        }
        chart_paths.sort();
        for cp in chart_paths {
            self.warn_once(
                ImportWarningCode::StyleIgnored,
                "embedded Word chart or diagram is not supported in KDoc and was skipped",
                &cp,
            );
        }
        if has_comments && self.rt_opts.is_none() {
            self.warn_once(
                ImportWarningCode::CommentRemoved,
                "Word comments were removed during import",
                "word/comments.xml",
            );
        }
        if has_macro {
            self.warn_once(
                ImportWarningCode::MacroIgnored,
                "Word VBA macros were ignored for security",
                "word/vbaProject.bin",
            );
        }
        if has_header_footer {
            self.warn_once(
                ImportWarningCode::HeaderFooterIgnored,
                "Word page headers and footers were ignored during import",
                "word/header1.xml",
            );
        }
    }
}

/// Parses an OOXML `.docx` byte slice into a validated KDoc V1 document.
pub fn parse_docx(docx_bytes: &[u8], opts: &ParseOptions) -> Result<ParsedDocument, DocxError> {
    let opts = opts.with_defaults();
    let entries = read_docx_entries(
        docx_bytes,
        opts.max_compressed_bytes,
        opts.max_uncompressed_bytes,
        opts.max_entries,
        opts.max_expansion_ratio,
    )?;

    let doc_xml = lookup_zip_entry(&entries, "word/document.xml")
        .ok_or_else(|| DocxError::InvalidDocx("missing word/document.xml".to_string()))?;
    let doc_root = parse_xml_tree(doc_xml)
        .map_err(|e| DocxError::InvalidDocx(format!("invalid word/document.xml: {e}")))?
        .ok_or_else(|| DocxError::InvalidDocx("empty word/document.xml".to_string()))?;

    let styles = match lookup_zip_entry(&entries, "word/styles.xml") {
        Some(b) => parse_styles_xml(b)
            .map_err(|e| DocxError::InvalidDocx(format!("invalid word/styles.xml: {e}")))?,
        None => parse_styles_xml(&[])?,
    };
    let mut numbering = match lookup_zip_entry(&entries, "word/numbering.xml") {
        Some(b) => parse_numbering_xml(b)
            .map_err(|e| DocxError::InvalidDocx(format!("invalid word/numbering.xml: {e}")))?,
        None => NumberingCatalog::default(),
    };
    let rels = match lookup_zip_entry(&entries, "word/_rels/document.xml.rels") {
        Some(b) => parse_rels_xml(b).map_err(|e| {
            DocxError::InvalidDocx(format!("invalid word/_rels/document.xml.rels: {e}"))
        })?,
        None => RelsMap::new(),
    };

    let mut res = ParsedDocument {
        source_sha256: sha256_hex(docx_bytes),
        byte_size: docx_bytes.len(),
        ..ParsedDocument::default()
    };

    let raw_comments = if opts.round_trip.is_some() {
        let core_xml = lookup_zip_entry(&entries, "docProps/core.xml");
        let custom_xml = lookup_zip_entry(&entries, "docProps/custom.xml");
        let comments_xml = lookup_zip_entry(&entries, "word/comments.xml");
        res.round_trip = Some(RoundTripParseData {
            custom_properties: parse_custom_props_xml(custom_xml),
            core_description: extract_docx_core_description(core_xml),
            ..RoundTripParseData::default()
        });
        parse_comments_xml(comments_xml)
    } else {
        Vec::new()
    };

    let body_node = doc_root
        .child("body")
        .ok_or_else(|| DocxError::InvalidDocx("word/document.xml missing w:body".to_string()))?;

    let (blocks, tracker, first_heading_title) = {
        let mut p = DocxParser {
            entries: &entries,
            styles: &styles,
            numbering: &mut numbering,
            rels: &rels,
            doc: &mut res,
            ids: BlockIdAllocator::new(),
            seen_img_by_key: HashMap::new(),
            warned_codes: HashSet::new(),
            entry_path: &opts.entry_path,
            first_heading_title: String::new(),
            rt_opts: opts.round_trip.as_ref(),
            expected_h1: 0,
            heading_counters: [0; 6],
        };
        p.detect_package_unsupported_parts();

        let (blks, trk) = if opts.round_trip.is_some() {
            let (items, trailing_evs, trailing_trk) =
                p.parse_container_nodes_with_events(&body_node.children, true);
            p.assemble_blocks_with_tracker(items, &trailing_evs, &trailing_trk)
        } else {
            (p.parse_container_nodes(&body_node.children), None)
        };
        (blks, trk, p.first_heading_title)
    };

    if let Some(rt_data) = res.round_trip.as_mut()
        && let Some(tr) = tracker
    {
        rt_data.bookmarks = tr.bookmarks;
        rt_data.block_meta = tr.block_meta;
        rt_data.tracked_changes = tr.tracked_changes;
        rt_data.comments = merge_round_trip_comments(raw_comments, &tr.comment_spans, &tr.comment_refs);
    }

    res.body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": blocks
    });

    let mut norm_ids = BlockIdAllocator::new();
    // Advance norm_ids past IDs already emitted during parsing to guarantee zero collision.
    advance_allocator_past(&mut norm_ids, &res.body);
    let norm_stats = normalize_kdoc_nesting(&mut res.body, &mut norm_ids);
    let mut extra_warned = HashSet::new();
    let mut emit_norm_warn = |code: ImportWarningCode, msg: &str| {
        let key = format!("{}|word/document.xml", code.as_str());
        if extra_warned.insert(key) && res.warnings.len() < MAX_IMPORT_WARNINGS {
            res.warnings
                .push(new_import_warning(code, msg, "word/document.xml"));
        }
    };
    if norm_stats.flattened_nested_tables > 0 {
        emit_norm_warn(
            ImportWarningCode::TableMergedCellsFlattened,
            "nested Word table was flattened into enclosing cell content",
        );
    }
    if norm_stats.flattened_nested_tabs > 0
        || norm_stats.flattened_nested_columns > 0
        || norm_stats.flattened_columns_in_table > 0
        || norm_stats.flattened_over_depth > 0
    {
        emit_norm_warn(
            ImportWarningCode::StyleIgnored,
            "overly deep nested containers were flattened to satisfy KDoc nesting limits",
        );
    }

    if let Some(rt_data) = res.round_trip.as_mut()
        && let Some(arr) = res.body.get("content").and_then(Value::as_array)
    {
        reindex_round_trip_data(rt_data, arr);
    }

    normalize_kdoc_arrays(&mut res.body);
    validate_kdoc_body(&res.body)?;

    let core_xml = lookup_zip_entry(&entries, "docProps/core.xml");
    let mut title = extract_docx_core_title(core_xml);
    if title.is_empty() {
        title = first_heading_title;
    }
    if title.is_empty() && !opts.file_name.is_empty() {
        title = title_from_filename(&opts.file_name);
    }
    res.suggested_title = clamp_title(&title, "Untitled Document");

    Ok(res)
}

fn advance_allocator_past(alloc: &mut BlockIdAllocator, node: &Value) {
    match node {
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str)
                && let Some(rest) = id.strip_prefix("blk-")
                && let Ok(n) = rest.parse::<u64>()
            {
                let mut tmp = alloc.next_block_id();
                while tmp
                    .strip_prefix("blk-")
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|cur| cur <= n)
                {
                    tmp = alloc.next_block_id();
                }
            }
            if let Some(ch) = map.get("content") {
                advance_allocator_past(alloc, ch);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                advance_allocator_past(alloc, item);
            }
        }
        _ => {}
    }
}
