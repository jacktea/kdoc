//! Markdown -> KDoc V1 parser built on `pulldown-cmark` 0.13 and custom
//! block/inline extensions, aligned 1:1 with `transfer/markdown/parse.go`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use percent_encoding::percent_decode_str;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value};

use kdoc_core::{Validator, Verdict};

use crate::nesting_normalize::{normalize_kdoc_arrays, normalize_kdoc_nesting};
use crate::preprocess::{
    CustomBlockToken, PreprocessedMarkdown, extract_yaml_frontmatter, normalize_markdown_newlines,
    preprocess_custom_blocks,
};
use crate::types::{
    BlockIdAllocator, ImportImageKind, ImportImageRef, ImportLinkStats, ImportWarningCode,
    ImportedDrawing, MAX_DRAWING_TITLE_RUNES, MAX_IMPORT_IMAGES, MarkdownError, ParseOptions,
    ParsedDocument, clamp_title, clamp_trimmed_string, deterministic_placeholder_asset_id,
    deterministic_placeholder_drawing_id, github_heading_slug, is_safe_kdoc_link_href,
    is_supported_import_image_media_type, is_valid_kdoc_code_language, is_valid_kdoc_id,
    sha256_hex, title_from_filename, truncate_chars,
};

const KDOC_URI_SCHEME_PREFIX: &str = "kdoc://";
const KDOC_DOC_URI_PREFIX: &str = "kdoc://doc/";
const KDOC_ASSET_URI_PREFIX: &str = "kdoc://asset/";
const DOCFABRIC_URI_SCHEME: &str = "docfabric://";
const DOCFABRIC_ASSET_URI_PREFIX: &str = "docfabric://asset/";

fn html_comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap())
}

fn html_script_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?is)<\s*script\b[^>]*>.*?<\s*/\s*script\s*>|<\s*style\b[^>]*>.*?<\s*/\s*style\s*>|<\s*iframe\b[^>]*>.*?<\s*/\s*iframe\s*>|<\s*object\b[^>]*>.*?<\s*/\s*object\s*>|<\s*embed\b[^>]*>.*?<\s*/\s*embed\s*>",
        )
        .unwrap()
    })
}

fn html_tag_strip_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<[^>]*>").unwrap())
}

fn br_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^<\s*br\s*/?\s*>$").unwrap())
}

fn alert_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\](?:\s+|$)").unwrap())
}

fn heading_number_prefix_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d+(?:\.\d+)*\s+").unwrap())
}

fn block_id_comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?s)^\s*<!--\s*id=([A-Za-z0-9][A-Za-z0-9_-]{0,127})\s*-->\s*$").unwrap()
    })
}

fn drawing_comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)^\s*<!--\s*docfabric:drawing\s+(\{.*\})\s*-->\s*$").unwrap())
}

fn heading_comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)^\s*<!--\s*docfabric:heading\s+(\{.*\})\s*-->\s*$").unwrap())
}

fn kdoc_heading_comment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)^\s*<!--\s*kdoc:heading\s+(.*?)\s*-->\s*$").unwrap())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DrawingCommentMeta {
    #[serde(default)]
    title: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    align: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeadingCommentMeta {
    #[serde(default)]
    numbering: bool,
    #[serde(default)]
    numbering_start: i64,
}

#[derive(Debug, Clone)]
struct InlineMark {
    mark_type: String,
    attrs: Option<Map<String, Value>>,
}

#[derive(Debug, Clone)]
enum FlowPiece {
    Block(Value),
    Inline(Value),
}

#[derive(Debug)]
struct ParsedTableCell {
    id: String,
    blocks: Vec<Value>,
    align: Option<Alignment>,
}

#[derive(Debug)]
struct ParsedTableRow {
    is_header: bool,
    row_id: String,
    cells: Vec<ParsedTableCell>,
}

#[derive(Debug)]
enum Frame {
    Root {
        blocks: Vec<Value>,
    },
    Columns {
        prefix_id: String,
        gap: Option<i64>,
        blocks: Vec<Value>,
    },
    Column {
        prefix_id: String,
        width: Option<i64>,
        blocks: Vec<Value>,
    },
    BlockQuote {
        prefix_id: String,
        blocks: Vec<Value>,
    },
    List {
        prefix_id: String,
        ordered_start: Option<u64>,
        items: Vec<(Option<bool>, Vec<Value>, String)>,
    },
    ListItem {
        task_checked: Option<bool>,
        id: String,
        blocks: Vec<Value>,
        inline_pieces: Vec<FlowPiece>,
        text_buf: String,
    },
    Table {
        prefix_id: String,
        alignments: Vec<Alignment>,
        rows: Vec<ParsedTableRow>,
    },
    TableRow {
        is_header: bool,
        cells: Vec<ParsedTableCell>,
    },
    TableCell {
        col_idx: usize,
        pieces: Vec<FlowPiece>,
        text_buf: String,
    },
    Heading {
        prefix_id: String,
        level: u8,
        pieces: Vec<FlowPiece>,
        text_buf: String,
    },
    Paragraph {
        prefix_id: String,
        pieces: Vec<FlowPiece>,
        text_buf: String,
    },
    CodeBlock {
        prefix_id: String,
        lang: String,
        buf: String,
    },
    HtmlBlock {
        buf: String,
    },
}

struct KDocBuilder<'a, 'b> {
    opts: &'a ParseOptions<'a>,
    pre: &'b PreprocessedMarkdown<'b>,
    doc: ParsedDocument,
    ids: BlockIdAllocator,
    seen_img_by_key: HashSet<String>,
    seen_drawing_by_key: HashSet<String>,
    heading_slug_seen: HashMap<String, usize>,
    seen_top_level_heading: bool,
    top_level_h1_count: usize,
    leading_top_level_h1: String,
    pending_drawing_meta: Option<DrawingCommentMeta>,
    pending_heading_meta: Option<HeadingCommentMeta>,
    pending_block_id: String,
    pending_inline_block_id: String,
    stack: Vec<Frame>,
    mark_stack: Vec<Option<InlineMark>>,
    image_stack: Vec<(String, String)>,
    table_cell_depth: usize,
}

/// Parses UTF-8 Markdown into a validated KDoc V1 document and import metadata.
pub fn parse_markdown(raw: &[u8], opts: &ParseOptions<'_>) -> Result<ParsedDocument, MarkdownError> {
    let text = std::str::from_utf8(raw).map_err(|_| MarkdownError::InvalidUtf8)?;
    let mut doc = ParsedDocument {
        suggested_title: String::new(),
        explicit_title: String::new(),
        document: Value::Null,
        images: Vec::new(),
        image_bytes: HashMap::new(),
        drawings: Vec::new(),
        warnings: Vec::new(),
        link_stats: ImportLinkStats::default(),
        heading_slug_to_block: BTreeMap::new(),
        source_sha256: sha256_hex(raw),
        byte_size: raw.len(),
    };

    let normalized = normalize_markdown_newlines(text);
    let (fm_title, body_src, had_fm) = extract_yaml_frontmatter(&normalized);
    if had_fm {
        doc.add_warning(
            ImportWarningCode::FrontMatterRemoved,
            "YAML frontmatter was removed during import",
            &opts.entry_path,
        );
    }

    let preprocessed = preprocess_custom_blocks(body_src);
    let md_opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH;
    let parser = Parser::new_ext(&preprocessed.text, md_opts);

    let mut builder = KDocBuilder {
        opts,
        pre: &preprocessed,
        doc,
        ids: BlockIdAllocator::new(),
        seen_img_by_key: HashSet::new(),
        seen_drawing_by_key: HashSet::new(),
        heading_slug_seen: HashMap::new(),
        seen_top_level_heading: false,
        top_level_h1_count: 0,
        leading_top_level_h1: String::new(),
        pending_drawing_meta: None,
        pending_heading_meta: None,
        pending_block_id: String::new(),
        pending_inline_block_id: String::new(),
        stack: vec![Frame::Root { blocks: Vec::new() }],
        mark_stack: Vec::new(),
        image_stack: Vec::new(),
        table_cell_depth: 0,
    };

    for event in parser {
        builder.handle_event(event);
    }

    // Flush any remaining open frames gracefully.
    while builder.stack.len() > 1 {
        let frame = builder.stack.pop().unwrap();
        builder.finish_frame(frame);
    }
    let blocks = match builder.stack.pop() {
        Some(Frame::Root { blocks }) => blocks,
        _ => Vec::new(),
    };

    let mut res = builder.doc;
    let mut ids = builder.ids;
    let mut root_map = Map::new();
    root_map.insert("schema".to_string(), Value::String("kdoc".to_string()));
    root_map.insert("version".to_string(), Value::Number(1.into()));
    root_map.insert("type".to_string(), Value::String("document".to_string()));
    root_map.insert("content".to_string(), Value::Array(blocks));
    res.document = Value::Object(root_map);

    let norm_stats = normalize_kdoc_nesting(&mut res.document, &mut ids);
    if norm_stats.flattened_nested_tables > 0 {
        res.add_warning(
            ImportWarningCode::TableMergedCellsFlattened,
            "nested table was flattened to satisfy KDoc nesting rules",
            &opts.entry_path,
        );
    }
    if norm_stats.flattened_nested_tabs > 0
        || norm_stats.flattened_nested_columns > 0
        || norm_stats.flattened_columns_in_table > 0
        || norm_stats.flattened_over_depth > 0
    {
        res.add_warning(
            ImportWarningCode::StyleIgnored,
            "overly deep nested containers were flattened to satisfy KDoc nesting rules",
            &opts.entry_path,
        );
    }
    normalize_kdoc_arrays(&mut res.document);
    ensure_contiguous_document_link_occurrences(&mut res.document, &mut ids);

    if !opts.defer_links {
        resolve_single_doc_links(&mut res, &opts.entry_path);
        let validation = Validator::formal().validate(&res.document);
        if validation.verdict != Verdict::Valid {
            let msg = validation
                .issues
                .first()
                .map(|iss| format!("{} ({}: {})", iss.path, iss.code, iss.message))
                .unwrap_or_else(|| "validation failed".to_string());
            return Err(MarkdownError::InvalidKDoc(msg));
        }
    }

    let mut explicit_title = fm_title.trim().to_string();
    if explicit_title.is_empty()
        && builder.top_level_h1_count == 1
        && !builder.leading_top_level_h1.is_empty()
    {
        explicit_title = builder.leading_top_level_h1;
    }
    if !explicit_title.is_empty() {
        res.explicit_title = clamp_title(&explicit_title, "");
    }
    let title = if !res.explicit_title.is_empty() {
        res.explicit_title.clone()
    } else if !opts.file_name.is_empty() {
        title_from_filename(&opts.file_name)
    } else {
        String::new()
    };
    res.suggested_title = clamp_title(&title, "Untitled Document");

    Ok(res)
}

/// Parses a Markdown fragment into normalized, uniquely-ID'd KDoc blocks.
pub fn parse_blocks(src: &str) -> Result<Vec<Value>, MarkdownError> {
    let parsed = parse_markdown(src.as_bytes(), &ParseOptions::default())?;
    Ok(parsed
        .document
        .get("content")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

impl KDocBuilder<'_, '_> {
    fn in_table_cell(&self) -> bool {
        self.table_cell_depth > 0
    }

    fn current_marks(&self) -> Vec<InlineMark> {
        let mut out: Vec<InlineMark> = Vec::new();
        for opt in &self.mark_stack {
            let Some(mk) = opt else {
                continue;
            };
            if mk.mark_type == "link"
                || mk.mark_type == "__pendingLink"
                || mk.mark_type == "documentLink"
            {
                if out.iter().any(|m| {
                    m.mark_type == "link"
                        || m.mark_type == "__pendingLink"
                        || m.mark_type == "documentLink"
                }) {
                    continue;
                }
                out.push(mk.clone());
            } else if !out.iter().any(|m| m.mark_type == mk.mark_type) {
                out.push(mk.clone());
            }
        }
        out
    }

    fn take_pending_block_id(&mut self) -> String {
        std::mem::take(&mut self.pending_block_id)
    }

    fn allocate_block_id(&mut self, preferred: &[&str]) -> String {
        for cand in preferred {
            if !cand.is_empty() {
                return self.ids.claim_block_id(cand);
            }
        }
        self.ids.next_block_id()
    }

    fn empty_paragraph(&mut self) -> Value {
        make_block("paragraph", self.ids.next_block_id(), None, Some(Vec::new()))
    }

    fn push_blocks_to_parent(&mut self, blocks: Vec<Value>) {
        if blocks.is_empty() {
            return;
        }
        let Some(parent) = self.stack.last_mut() else {
            return;
        };
        match parent {
            Frame::Root { blocks: dst }
            | Frame::Columns { blocks: dst, .. }
            | Frame::Column { blocks: dst, .. }
            | Frame::BlockQuote { blocks: dst, .. }
            | Frame::ListItem { blocks: dst, .. } => dst.extend(blocks),
            _ => {}
        }
    }

    fn push_inline_piece(&mut self, piece: FlowPiece) {
        let Some(top) = self.stack.last_mut() else {
            return;
        };
        match top {
            Frame::Paragraph { pieces, .. }
            | Frame::Heading { pieces, .. }
            | Frame::TableCell { pieces, .. }
            | Frame::ListItem {
                inline_pieces: pieces,
                ..
            } => pieces.push(piece),
            _ => {}
        }
    }

    fn flush_text_buf(&mut self) {
        let raw = match self.stack.last_mut() {
            Some(
                Frame::Paragraph { text_buf, .. }
                | Frame::Heading { text_buf, .. }
                | Frame::TableCell { text_buf, .. }
                | Frame::ListItem { text_buf, .. },
            ) => {
                if text_buf.is_empty() {
                    return;
                }
                std::mem::take(text_buf)
            }
            _ => return,
        };
        let in_cell = self.in_table_cell();
        let text = if in_cell {
            raw.replace(r"\|", "|")
        } else {
            raw
        };
        let marks = if self.mark_stack.is_empty() {
            Vec::new()
        } else {
            self.current_marks()
        };
        let has_link = marks.iter().any(|m| {
            m.mark_type == "link"
                || m.mark_type == "__pendingLink"
                || m.mark_type == "documentLink"
        });
        let enable_autolink = !has_link;
        if !text.contains("==")
            && (!enable_autolink || (!text.contains("http://") && !text.contains("https://")))
        {
            self.push_inline_piece(FlowPiece::Inline(make_text_inline_owned(text, &marks)));
            return;
        }
        let pieces = self.expand_text_extensions(&text, &marks, enable_autolink);
        for pc in pieces {
            self.push_inline_piece(pc);
        }
    }

    fn expand_text_extensions(
        &mut self,
        text: &str,
        marks: &[InlineMark],
        enable_autolink: bool,
    ) -> Vec<FlowPiece> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find("==") {
            if start > 0 {
                self.push_plain_or_autolink(&rest[..start], marks, enable_autolink, &mut out);
            }
            let after_open = &rest[start + 2..];
            let Some(end) = after_open.find("==") else {
                // Unclosed `==`: emit literally and stop.
                self.push_plain_or_autolink(&rest[start..], marks, enable_autolink, &mut out);
                return out;
            };
            let inner = &after_open[..end];
            if end == 0 || inner.trim().is_empty() {
                self.push_plain_or_autolink("==", marks, enable_autolink, &mut out);
                rest = after_open;
                continue;
            }
            let mut hl_marks = marks.to_vec();
            if !hl_marks.iter().any(|m| m.mark_type == "highlight") {
                hl_marks.push(InlineMark {
                    mark_type: "highlight".to_string(),
                    attrs: None,
                });
            }
            out.push(FlowPiece::Inline(make_text_inline(inner, &hl_marks)));
            rest = &after_open[end + 2..];
        }
        if !rest.is_empty() {
            self.push_plain_or_autolink(rest, marks, enable_autolink, &mut out);
        }
        out
    }

    fn push_plain_or_autolink(
        &mut self,
        text: &str,
        marks: &[InlineMark],
        enable_autolink: bool,
        out: &mut Vec<FlowPiece>,
    ) {
        if !enable_autolink || (!text.contains("http://") && !text.contains("https://")) {
            if !text.is_empty() {
                out.push(FlowPiece::Inline(make_text_inline(text, marks)));
            }
            return;
        }
        let mut cursor = 0usize;
        let bytes = text.as_bytes();
        while cursor < bytes.len() {
            let rel = text[cursor..]
                .find("http://")
                .into_iter()
                .chain(text[cursor..].find("https://"))
                .min();
            let Some(offset) = rel else {
                out.push(FlowPiece::Inline(make_text_inline(&text[cursor..], marks)));
                break;
            };
            let url_start = cursor + offset;
            // Require start of string or whitespace / opening paren before bare URL.
            if url_start > 0 {
                let prev = text[..url_start].chars().next_back().unwrap_or(' ');
                if !prev.is_whitespace() && !matches!(prev, '(' | '[' | '<') {
                    let skip = if text[url_start..].starts_with("https://") {
                        8
                    } else {
                        7
                    };
                    out.push(FlowPiece::Inline(make_text_inline(
                        &text[cursor..url_start + skip],
                        marks,
                    )));
                    cursor = url_start + skip;
                    continue;
                }
            }
            if url_start > cursor {
                out.push(FlowPiece::Inline(make_text_inline(
                    &text[cursor..url_start],
                    marks,
                )));
            }
            let mut url_end = url_start;
            while url_end < bytes.len() {
                let ch = text[url_end..].chars().next().unwrap();
                if ch.is_whitespace() || matches!(ch, '<' | '>' | '"') {
                    break;
                }
                url_end += ch.len_utf8();
            }
            let trimmed_end = trim_autolink_trailing(&text[url_start..url_end]);
            let url_end = url_start + trimmed_end.len();
            if is_safe_kdoc_link_href(trimmed_end) {
                self.doc.link_stats.external += 1;
                let mut lm = marks.to_vec();
                let mut attrs = Map::new();
                attrs.insert("href".to_string(), Value::String(trimmed_end.to_string()));
                lm.push(InlineMark {
                    mark_type: "link".to_string(),
                    attrs: Some(attrs),
                });
                out.push(FlowPiece::Inline(make_text_inline(trimmed_end, &lm)));
            } else {
                out.push(FlowPiece::Inline(make_text_inline(trimmed_end, marks)));
            }
            cursor = url_end;
        }
    }

    fn flush_list_item_inline_pieces(&mut self) {
        self.flush_text_buf();
        let pieces = match self.stack.last_mut() {
            Some(Frame::ListItem { inline_pieces, .. }) if !inline_pieces.is_empty() => {
                std::mem::take(inline_pieces)
            }
            _ => return,
        };
        let blocks = self.pieces_to_blocks(pieces, "", "");
        self.push_blocks_to_parent(blocks);
    }

    fn clear_pending_meta_before_block(&mut self, tag: &Tag<'_>) {
        if !matches!(tag, Tag::HtmlBlock | Tag::Paragraph) {
            self.pending_drawing_meta = None;
        }
        if !matches!(tag, Tag::HtmlBlock | Tag::Heading { .. }) {
            self.pending_heading_meta = None;
        }
    }

    fn handle_event(&mut self, event: Event<'_>) {
        // Inside an image tag, only collect plain text for `alt`.
        if !self.image_stack.is_empty() {
            match event {
                Event::Text(t) | Event::Code(t) => {
                    if let Some((_, alt)) = self.image_stack.last_mut() {
                        alt.push_str(&t);
                    }
                }
                Event::SoftBreak | Event::HardBreak => {
                    if let Some((_, alt)) = self.image_stack.last_mut() {
                        alt.push(' ');
                    }
                }
                Event::End(TagEnd::Image) => {
                    if let Some((dest, mut alt)) = self.image_stack.pop() {
                        alt = alt.trim().to_string();
                        if self.in_table_cell() {
                            alt = alt.replace(r"\|", "|");
                        }
                        let blk = self.handle_image(&dest, &alt);
                        self.push_inline_piece(FlowPiece::Block(blk));
                    }
                }
                _ => {}
            }
            return;
        }

        match event {
            Event::Start(tag) => {
                if !matches!(
                    tag,
                    Tag::Emphasis
                        | Tag::Strong
                        | Tag::Strikethrough
                        | Tag::Link { .. }
                        | Tag::Image { .. }
                        | Tag::Superscript
                        | Tag::Subscript
                ) {
                    // Close any pending inline text in a tight list item before a nested block starts.
                    self.flush_list_item_inline_pieces();
                    self.clear_pending_meta_before_block(&tag);
                } else {
                    self.flush_text_buf();
                }

                match tag {
                    Tag::Paragraph => {
                        let prefix_id = self.take_pending_block_id();
                        self.pending_inline_block_id.clear();
                        self.stack.push(Frame::Paragraph {
                            prefix_id,
                            pieces: Vec::new(),
                            text_buf: String::new(),
                        });
                    }
                    Tag::Heading { level, .. } => {
                        let prefix_id = self.take_pending_block_id();
                        self.pending_inline_block_id.clear();
                        self.stack.push(Frame::Heading {
                            prefix_id,
                            level: level as u8,
                            pieces: Vec::new(),
                            text_buf: String::new(),
                        });
                    }
                    Tag::BlockQuote(_) => {
                        let prefix_id = self.take_pending_block_id();
                        self.stack.push(Frame::BlockQuote {
                            prefix_id,
                            blocks: Vec::new(),
                        });
                    }
                    Tag::CodeBlock(kind) => {
                        let prefix_id = self.take_pending_block_id();
                        let lang = match kind {
                            CodeBlockKind::Fenced(info) => {
                                info.split_whitespace().next().unwrap_or("").to_string()
                            }
                            CodeBlockKind::Indented => String::new(),
                        };
                        self.stack.push(Frame::CodeBlock {
                            prefix_id,
                            lang,
                            buf: String::new(),
                        });
                    }
                    Tag::HtmlBlock => {
                        self.stack.push(Frame::HtmlBlock { buf: String::new() });
                    }
                    Tag::List(start) => {
                        let prefix_id = self.take_pending_block_id();
                        self.stack.push(Frame::List {
                            prefix_id,
                            ordered_start: start,
                            items: Vec::new(),
                        });
                    }
                    Tag::Item => {
                        self.stack.push(Frame::ListItem {
                            task_checked: None,
                            id: String::new(),
                            blocks: Vec::new(),
                            inline_pieces: Vec::new(),
                            text_buf: String::new(),
                        });
                    }
                    Tag::Table(alignments) => {
                        let prefix_id = self.take_pending_block_id();
                        self.stack.push(Frame::Table {
                            prefix_id,
                            alignments,
                            rows: Vec::new(),
                        });
                    }
                    Tag::TableHead => {
                        self.stack.push(Frame::TableRow {
                            is_header: true,
                            cells: Vec::new(),
                        });
                    }
                    Tag::TableRow => {
                        self.stack.push(Frame::TableRow {
                            is_header: false,
                            cells: Vec::new(),
                        });
                    }
                    Tag::TableCell => {
                        let col_idx = match self.stack.last() {
                            Some(Frame::TableRow { cells, .. }) => cells.len(),
                            _ => 0,
                        };
                        self.table_cell_depth += 1;
                        self.stack.push(Frame::TableCell {
                            col_idx,
                            pieces: Vec::new(),
                            text_buf: String::new(),
                        });
                    }
                    Tag::Emphasis => {
                        self.mark_stack.push(Some(InlineMark {
                            mark_type: "italic".to_string(),
                            attrs: None,
                        }));
                    }
                    Tag::Strong => {
                        self.mark_stack.push(Some(InlineMark {
                            mark_type: "bold".to_string(),
                            attrs: None,
                        }));
                    }
                    Tag::Strikethrough => {
                        self.mark_stack.push(Some(InlineMark {
                            mark_type: "strike".to_string(),
                            attrs: None,
                        }));
                    }
                    Tag::Link {
                        link_type,
                        dest_url,
                        ..
                    } => {
                        let mark = self.resolve_link_mark(link_type, dest_url.trim());
                        self.mark_stack.push(mark);
                    }
                    Tag::Image { dest_url, .. } => {
                        self.image_stack
                            .push((dest_url.trim().to_string(), String::new()));
                    }
                    Tag::Superscript | Tag::Subscript | Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) | Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
                        self.mark_stack.push(None);
                    }
                }
            }
            Event::End(end) => match end {
                TagEnd::Emphasis
                | TagEnd::Strong
                | TagEnd::Strikethrough
                | TagEnd::Link
                | TagEnd::Superscript
                | TagEnd::Subscript => {
                    self.flush_text_buf();
                    self.mark_stack.pop();
                }
                TagEnd::Image => {}
                TagEnd::FootnoteDefinition
                | TagEnd::MetadataBlock(_)
                | TagEnd::DefinitionList
                | TagEnd::DefinitionListTitle
                | TagEnd::DefinitionListDefinition => {
                    self.flush_text_buf();
                    self.mark_stack.pop();
                }
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell => {
                    self.flush_text_buf();
                    if let Some(frame) = self.stack.pop() {
                        self.finish_frame(frame);
                    }
                }
            },
            Event::Text(t) => {
                if let Some(top) = self.stack.last_mut() {
                    match top {
                        Frame::CodeBlock { buf, .. } | Frame::HtmlBlock { buf } => {
                            buf.push_str(&t);
                        }
                        Frame::Paragraph { text_buf, .. }
                        | Frame::Heading { text_buf, .. }
                        | Frame::TableCell { text_buf, .. }
                        | Frame::ListItem { text_buf, .. } => {
                            text_buf.push_str(&t);
                        }
                        _ => {}
                    }
                }
            }
            Event::Code(code) => {
                self.flush_text_buf();
                if !code.is_empty() {
                    let mut marks = self.current_marks();
                    if !marks.iter().any(|m| m.mark_type == "code") {
                        marks.push(InlineMark {
                            mark_type: "code".to_string(),
                            attrs: None,
                        });
                    }
                    self.push_inline_piece(FlowPiece::Inline(make_text_inline(&code, &marks)));
                }
            }
            Event::InlineMath(latex) => {
                self.flush_text_buf();
                let mut trimmed = latex.trim().to_string();
                if self.in_table_cell() {
                    trimmed = trimmed.replace(r"\|", "|");
                }
                if !trimmed.is_empty() {
                    let mut attrs = Map::new();
                    attrs.insert("latex".to_string(), Value::String(trimmed));
                    let mut node = Map::new();
                    node.insert("type".to_string(), Value::String("inlineMath".to_string()));
                    node.insert("attrs".to_string(), Value::Object(attrs));
                    self.push_inline_piece(FlowPiece::Inline(Value::Object(node)));
                }
            }
            Event::DisplayMath(latex) => {
                self.flush_text_buf();
                let raw = format!("$${latex}$$");
                let marks = self.current_marks();
                self.push_inline_piece(FlowPiece::Inline(make_text_inline(&raw, &marks)));
            }
            Event::SoftBreak => {
                self.flush_text_buf();
                if let Some(Frame::CodeBlock { buf, .. } | Frame::HtmlBlock { buf }) =
                    self.stack.last_mut()
                {
                    buf.push('\n');
                } else {
                    let marks = self.current_marks();
                    self.push_inline_piece(FlowPiece::Inline(make_text_inline(" ", &marks)));
                }
            }
            Event::HardBreak => {
                self.flush_text_buf();
                self.push_inline_piece(FlowPiece::Inline(make_hard_break()));
            }
            Event::Rule => {
                self.flush_list_item_inline_pieces();
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                let prefix_id = self.take_pending_block_id();
                let id = self.allocate_block_id(&[&prefix_id]);
                self.push_blocks_to_parent(vec![make_block("divider", id, None, None)]);
            }
            Event::TaskListMarker(checked) => {
                if let Some(Frame::ListItem { task_checked, .. }) = self.stack.last_mut() {
                    *task_checked = Some(checked);
                }
            }
            Event::Html(raw) => {
                if let Some(Frame::HtmlBlock { buf }) = self.stack.last_mut() {
                    buf.push_str(&raw);
                } else {
                    self.handle_inline_html(&raw);
                }
            }
            Event::InlineHtml(raw) => {
                self.handle_inline_html(&raw);
            }
            Event::FootnoteReference(label) => {
                self.flush_text_buf();
                let marks = self.current_marks();
                self.push_inline_piece(FlowPiece::Inline(make_text_inline(
                    &format!("[^{label}]"),
                    &marks,
                )));
            }
        }
    }

    fn resolve_link_mark(&mut self, link_type: LinkType, dest: &str) -> Option<InlineMark> {
        let mut raw_url = dest.to_string();
        if link_type == LinkType::Email
            && !raw_url.to_ascii_lowercase().starts_with("mailto:")
        {
            raw_url = format!("mailto:{raw_url}");
        }
        let (doc_id, block_id, is_kdoc, valid) = parse_kdoc_doc_uri(&raw_url);
        if is_kdoc {
            if valid {
                let occ_id = self.ids.next_occurrence_id();
                let mut attrs = Map::new();
                attrs.insert("occurrenceId".to_string(), Value::String(occ_id));
                attrs.insert("documentId".to_string(), Value::String(doc_id));
                if !block_id.is_empty() {
                    attrs.insert("blockId".to_string(), Value::String(block_id));
                }
                return Some(InlineMark {
                    mark_type: "documentLink".to_string(),
                    attrs: Some(attrs),
                });
            }
            self.doc.add_warning(
                ImportWarningCode::LinkTargetUnresolved,
                &format!("invalid kdoc link \"{raw_url}\" degraded to plain text"),
                &self.opts.entry_path,
            );
            return None;
        }

        let lower = raw_url.to_ascii_lowercase();
        if matches!(link_type, LinkType::Autolink | LinkType::Email) {
            if is_safe_kdoc_link_href(&raw_url) {
                self.doc.link_stats.external += 1;
                let mut attrs = Map::new();
                attrs.insert("href".to_string(), Value::String(raw_url));
                return Some(InlineMark {
                    mark_type: "link".to_string(),
                    attrs: Some(attrs),
                });
            }
            self.doc.add_warning(
                ImportWarningCode::LinkTargetUnresolved,
                &format!("unsafe auto-link \"{raw_url}\" degraded to plain text"),
                &self.opts.entry_path,
            );
            return None;
        }

        if lower.starts_with("javascript:")
            || lower.starts_with("data:")
            || lower.starts_with("vbscript:")
        {
            self.doc.add_warning(
                ImportWarningCode::HtmlStripped,
                &format!("unsafe link scheme in \"{raw_url}\" stripped to plain text"),
                &self.opts.entry_path,
            );
            return None;
        }
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:")
        {
            if is_safe_kdoc_link_href(&raw_url) {
                self.doc.link_stats.external += 1;
                let mut attrs = Map::new();
                attrs.insert("href".to_string(), Value::String(raw_url));
                return Some(InlineMark {
                    mark_type: "link".to_string(),
                    attrs: Some(attrs),
                });
            }
            self.doc.add_warning(
                ImportWarningCode::LinkTargetUnresolved,
                &format!(
                    "external link \"{raw_url}\" contains invalid characters and degraded to plain text"
                ),
                &self.opts.entry_path,
            );
            return None;
        }

        let occ_id = self.ids.next_occurrence_id();
        let mut attrs = Map::new();
        attrs.insert("occurrenceId".to_string(), Value::String(occ_id));
        attrs.insert("rawHref".to_string(), Value::String(raw_url));
        Some(InlineMark {
            mark_type: "__pendingLink".to_string(),
            attrs: Some(attrs),
        })
    }

    fn handle_inline_html(&mut self, raw: &str) {
        self.flush_text_buf();
        if let Some(block_id) = parse_block_id_comment(raw) {
            self.pending_inline_block_id = block_id;
            // Strip a single trailing space from the preceding text node.
            let pieces = match self.stack.last_mut() {
                Some(
                    Frame::Paragraph { pieces, .. }
                    | Frame::Heading { pieces, .. }
                    | Frame::TableCell { pieces, .. }
                    | Frame::ListItem {
                        inline_pieces: pieces,
                        ..
                    },
                ) => Some(pieces),
                _ => None,
            };
            if let Some(pieces) = pieces
                && let Some(FlowPiece::Inline(val)) = pieces.last_mut()
                && val.get("type").and_then(Value::as_str) == Some("text")
                && let Some(trimmed) = val
                    .get("text")
                    .and_then(Value::as_str)
                    .and_then(|txt| txt.strip_suffix(' '))
                    .map(str::to_string)
            {
                if trimmed.is_empty() {
                    pieces.pop();
                } else if let Some(obj) = val.as_object_mut() {
                    obj.insert("text".to_string(), Value::String(trimmed));
                }
            }
            return;
        }
        if let Some(meta) = parse_docfabric_drawing_comment(raw) {
            self.pending_drawing_meta = Some(meta);
            return;
        }
        if br_tag_re().is_match(raw.trim()) {
            self.push_inline_piece(FlowPiece::Inline(make_hard_break()));
            return;
        }
        if let Some((src, mut alt)) = extract_whitelisted_html_image_inline(raw) {
            if self.in_table_cell() {
                alt = alt.replace(r"\|", "|");
            }
            let img_block = self.handle_image(&src, &alt);
            self.push_inline_piece(FlowPiece::Block(img_block));
            return;
        }
        self.doc.add_warning(
            ImportWarningCode::HtmlStripped,
            "inline raw HTML tag was stripped",
            &self.opts.entry_path,
        );
        let plain = strip_html_to_plain_text(raw);
        if !plain.is_empty() {
            let marks = self.current_marks();
            self.push_inline_piece(FlowPiece::Inline(make_text_inline(&plain, &marks)));
        }
    }

    fn finish_frame(&mut self, frame: Frame) {
        match frame {
            Frame::Root { .. } => {}
            Frame::HtmlBlock { buf } => {
                if let Some(tok) = self.pre.parse_sentinel(&buf).cloned() {
                    self.handle_custom_token(tok);
                    return;
                }
                let blocks = self.handle_html_block(&buf);
                self.push_blocks_to_parent(blocks);
            }
            Frame::Columns {
                prefix_id,
                gap,
                blocks,
            } => {
                let id = self.allocate_block_id(&[&prefix_id]);
                let mut blk = Map::new();
                blk.insert("type".to_string(), Value::String("columns".to_string()));
                blk.insert("id".to_string(), Value::String(id));
                blk.insert("content".to_string(), Value::Array(blocks));
                if let Some(g) = gap {
                    let mut attrs = Map::new();
                    attrs.insert("gap".to_string(), Value::Number(g.into()));
                    blk.insert("attrs".to_string(), Value::Object(attrs));
                }
                self.push_blocks_to_parent(vec![Value::Object(blk)]);
            }
            Frame::Column {
                prefix_id,
                width,
                mut blocks,
            } => {
                if blocks.is_empty() {
                    blocks.push(self.empty_paragraph());
                }
                let id = self.allocate_block_id(&[&prefix_id]);
                let mut blk = Map::new();
                blk.insert("type".to_string(), Value::String("column".to_string()));
                blk.insert("id".to_string(), Value::String(id));
                blk.insert("content".to_string(), Value::Array(blocks));
                if let Some(w) = width {
                    let mut attrs = Map::new();
                    attrs.insert("width".to_string(), Value::Number(w.into()));
                    blk.insert("attrs".to_string(), Value::Object(attrs));
                }
                self.push_blocks_to_parent(vec![Value::Object(blk)]);
            }
            Frame::Heading {
                prefix_id,
                level,
                pieces,
                ..
            } => {
                let mut inlines = Vec::new();
                let mut trailing_imgs = Vec::new();
                for pc in pieces {
                    match pc {
                        FlowPiece::Block(b) => trailing_imgs.push(b),
                        FlowPiece::Inline(inl) => inlines.push(inl),
                    }
                }
                inlines = trim_whitespace_inlines(inlines);
                let inline_id = std::mem::take(&mut self.pending_inline_block_id);
                let clamped_level = level.clamp(1, 6);
                let mut attrs = Map::new();
                attrs.insert("level".to_string(), Value::Number(clamped_level.into()));
                if let Some(h_meta) = self.pending_heading_meta.take()
                    && h_meta.numbering
                {
                    attrs.insert("numbering".to_string(), Value::Bool(true));
                    if h_meta.numbering_start >= 1 {
                        attrs.insert(
                            "numberingStart".to_string(),
                            Value::Number(h_meta.numbering_start.into()),
                        );
                    }
                    inlines = strip_leading_heading_number(inlines);
                }
                let id = self.allocate_block_id(&[&inline_id, &prefix_id]);
                let plain = plain_text_from_kdoc_inlines(&inlines);
                if matches!(self.stack.last(), Some(Frame::Root { .. })) {
                    let trimmed = plain.trim();
                    if clamped_level == 1 {
                        self.top_level_h1_count += 1;
                        if !self.seen_top_level_heading && !trimmed.is_empty() {
                            self.leading_top_level_h1 = trimmed.to_string();
                        }
                    }
                    if !trimmed.is_empty() {
                        self.seen_top_level_heading = true;
                    }
                }
                self.register_heading_anchor(&id, &plain);
                let mut out = Vec::with_capacity(1 + trailing_imgs.len());
                out.push(make_block("heading", id, Some(attrs), Some(inlines)));
                out.extend(trailing_imgs);
                self.push_blocks_to_parent(out);
            }
            Frame::Paragraph {
                prefix_id, pieces, ..
            } => {
                let inline_id = std::mem::take(&mut self.pending_inline_block_id);
                self.pending_drawing_meta = None;
                let blocks = self.pieces_to_blocks(pieces, &inline_id, &prefix_id);
                self.push_blocks_to_parent(blocks);
            }
            Frame::BlockQuote {
                prefix_id,
                mut blocks,
            } => {
                if let Some((kind, updated)) = blocks
                    .first()
                    .filter(|first| first.get("type").and_then(Value::as_str) == Some("paragraph"))
                    .and_then(detect_and_strip_gfm_alert)
                {
                    match updated {
                        Some(p) => blocks[0] = p,
                        None => {
                            blocks.remove(0);
                        }
                    }
                    if blocks.is_empty() {
                        blocks.push(self.empty_paragraph());
                    }
                    let id = self.allocate_block_id(&[&prefix_id]);
                    let mut attrs = Map::new();
                    attrs.insert("kind".to_string(), Value::String(kind.to_string()));
                    self.push_blocks_to_parent(vec![make_block(
                        "callout",
                        id,
                        Some(attrs),
                        Some(blocks),
                    )]);
                    return;
                }
                if blocks.is_empty() {
                    blocks.push(self.empty_paragraph());
                }
                let id = self.allocate_block_id(&[&prefix_id]);
                self.push_blocks_to_parent(vec![make_block("blockquote", id, None, Some(blocks))]);
            }
            Frame::CodeBlock {
                prefix_id,
                lang,
                buf,
            } => {
                let code = buf.strip_suffix('\n').unwrap_or(&buf);
                let blk = if lang.eq_ignore_ascii_case("mermaid") {
                    let id = self.allocate_block_id(&[&prefix_id]);
                    let mut attrs = Map::new();
                    attrs.insert("code".to_string(), Value::String(code.to_string()));
                    make_block("mermaidBlock", id, Some(attrs), None)
                } else {
                    let mut attrs = Map::new();
                    if is_valid_kdoc_code_language(&lang) {
                        attrs.insert("language".to_string(), Value::String(lang));
                    }
                    let content = if code.is_empty() {
                        Vec::new()
                    } else {
                        vec![make_simple_text(code.to_string())]
                    };
                    let id = self.allocate_block_id(&[&prefix_id]);
                    make_block("codeBlock", id, Some(attrs), Some(content))
                };
                self.push_blocks_to_parent(vec![blk]);
            }
            Frame::ListItem {
                task_checked,
                mut id,
                mut blocks,
                inline_pieces,
                ..
            } => {
                if !inline_pieces.is_empty() {
                    blocks.extend(self.pieces_to_blocks(inline_pieces, "", ""));
                }
                if id.is_empty() {
                    id = self.ids.next_block_id();
                }
                if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                    items.push((task_checked, blocks, id));
                }
            }
            Frame::List {
                prefix_id,
                ordered_start,
                items,
            } => {
                let is_task = items.iter().any(|(checked, _, _)| checked.is_some());
                if is_task {
                    let mut task_items = Vec::with_capacity(items.len());
                    for (checked, mut content, id) in items {
                        if content.is_empty() {
                            content.push(self.empty_paragraph());
                        }
                        let mut attrs = Map::new();
                        attrs.insert("checked".to_string(), Value::Bool(checked.unwrap_or(false)));
                        task_items.push(make_block("taskItem", id, Some(attrs), Some(content)));
                    }
                    if task_items.is_empty() {
                        return;
                    }
                    let id = self.allocate_block_id(&[&prefix_id]);
                    self.push_blocks_to_parent(vec![make_block(
                        "taskList",
                        id,
                        None,
                        Some(task_items),
                    )]);
                } else {
                    let mut list_items = Vec::with_capacity(items.len());
                    for (_, mut content, id) in items {
                        if content.is_empty() {
                            content.push(self.empty_paragraph());
                        }
                        list_items.push(make_block("listItem", id, None, Some(content)));
                    }
                    if list_items.is_empty() {
                        return;
                    }
                    let id = self.allocate_block_id(&[&prefix_id]);
                    if let Some(start) = ordered_start {
                        let start = start.max(1);
                        let mut attrs = Map::new();
                        attrs.insert("start".to_string(), Value::Number(start.into()));
                        self.push_blocks_to_parent(vec![make_block(
                            "orderedList",
                            id,
                            Some(attrs),
                            Some(list_items),
                        )]);
                    } else {
                        self.push_blocks_to_parent(vec![make_block(
                            "bulletList",
                            id,
                            None,
                            Some(list_items),
                        )]);
                    }
                }
            }
            Frame::TableCell {
                col_idx, pieces, ..
            } => {
                self.table_cell_depth = self.table_cell_depth.saturating_sub(1);
                let mut cell_blocks = self.pieces_to_blocks(pieces, "", "");
                if cell_blocks.is_empty() {
                    cell_blocks.push(self.empty_paragraph());
                }
                let cell_id = self.ids.next_block_id();
                let align = self.stack.iter().rev().find_map(|f| match f {
                    Frame::Table { alignments, .. } => alignments.get(col_idx).copied(),
                    _ => None,
                });
                if let Some(Frame::TableRow { cells, .. }) = self.stack.last_mut() {
                    cells.push(ParsedTableCell {
                        id: cell_id,
                        blocks: cell_blocks,
                        align,
                    });
                }
            }
            Frame::TableRow { is_header, cells } => {
                let row_id = if cells.is_empty() {
                    String::new()
                } else {
                    self.ids.next_block_id()
                };
                if let Some(Frame::Table { rows, .. }) = self.stack.last_mut() {
                    rows.push(ParsedTableRow {
                        is_header,
                        row_id,
                        cells,
                    });
                }
            }
            Frame::Table {
                prefix_id, rows, ..
            } => {
                let mut table_rows = Vec::with_capacity(rows.len());
                for ParsedTableRow {
                    is_header,
                    row_id,
                    cells,
                } in rows
                {
                    if cells.is_empty() {
                        continue;
                    }
                    let cell_type = if is_header { "tableHeader" } else { "tableCell" };
                    let mut out_cells = Vec::with_capacity(cells.len());
                    for ParsedTableCell {
                        id: cell_id,
                        blocks: cell_blocks,
                        align,
                    } in cells
                    {
                        let mut cell_obj = Map::new();
                        cell_obj.insert("type".to_string(), Value::String(cell_type.to_string()));
                        cell_obj.insert("id".to_string(), Value::String(cell_id));
                        cell_obj.insert("content".to_string(), Value::Array(cell_blocks));
                        let align_str = match align {
                            Some(Alignment::Left) => Some("left"),
                            Some(Alignment::Center) => Some("center"),
                            Some(Alignment::Right) => Some("right"),
                            _ => None,
                        };
                        if let Some(a) = align_str {
                            let mut attrs = Map::new();
                            attrs.insert("align".to_string(), Value::String(a.to_string()));
                            cell_obj.insert("attrs".to_string(), Value::Object(attrs));
                        }
                        out_cells.push(Value::Object(cell_obj));
                    }
                    table_rows.push(make_block("tableRow", row_id, None, Some(out_cells)));
                }
                if table_rows.is_empty() {
                    return;
                }
                let id = self.allocate_block_id(&[&prefix_id]);
                self.push_blocks_to_parent(vec![make_block("table", id, None, Some(table_rows))]);
            }
        }
    }

    fn handle_custom_token(&mut self, tok: CustomBlockToken) {
        match tok {
            CustomBlockToken::MathBlock { latex } => {
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                let prefix_id = self.take_pending_block_id();
                let id = self.allocate_block_id(&[&prefix_id]);
                let mut attrs = Map::new();
                attrs.insert("latex".to_string(), Value::String(latex));
                self.push_blocks_to_parent(vec![make_block("mathBlock", id, Some(attrs), None)]);
            }
            CustomBlockToken::ColumnsOpen { gap } => {
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                let prefix_id = self.take_pending_block_id();
                self.stack.push(Frame::Columns {
                    prefix_id,
                    gap,
                    blocks: Vec::new(),
                });
            }
            CustomBlockToken::ColumnOpen { width } => {
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                let prefix_id = self.take_pending_block_id();
                self.stack.push(Frame::Column {
                    prefix_id,
                    width,
                    blocks: Vec::new(),
                });
            }
            CustomBlockToken::ColumnsClose => {
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                while matches!(self.stack.last(), Some(Frame::Column { .. })) {
                    let frame = self.stack.pop().unwrap();
                    self.finish_frame(frame);
                }
                if matches!(self.stack.last(), Some(Frame::Columns { .. })) {
                    let frame = self.stack.pop().unwrap();
                    self.finish_frame(frame);
                }
            }
            CustomBlockToken::ColumnClose => {
                self.pending_drawing_meta = None;
                self.pending_heading_meta = None;
                if matches!(self.stack.last(), Some(Frame::Column { .. })) {
                    let frame = self.stack.pop().unwrap();
                    self.finish_frame(frame);
                }
            }
        }
    }

    fn pieces_to_blocks(
        &mut self,
        pieces: Vec<FlowPiece>,
        inline_id: &str,
        prefix_id: &str,
    ) -> Vec<Value> {
        if pieces.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut used_prefix = false;
        let mut cur_inlines = Vec::new();

        let consume_preferred = |used: &mut bool| -> String {
            if *used {
                return String::new();
            }
            *used = true;
            if !inline_id.is_empty() {
                inline_id.to_string()
            } else {
                prefix_id.to_string()
            }
        };

        for pc in pieces {
            match pc {
                FlowPiece::Block(mut blk) => {
                    let trimmed = trim_whitespace_inlines(std::mem::take(&mut cur_inlines));
                    if !trimmed.is_empty() {
                        let pref = consume_preferred(&mut used_prefix);
                        let id = self.allocate_block_id(&[&pref]);
                        out.push(make_block("paragraph", id, None, Some(trimmed)));
                    }
                    if !used_prefix
                        && !prefix_id.is_empty()
                        && inline_id.is_empty()
                        && let Some(blk_map) = blk.as_object_mut()
                        && blk_map
                            .get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                    {
                        let claimed = self.ids.claim_block_id(prefix_id);
                        blk_map.insert("id".to_string(), Value::String(claimed));
                        used_prefix = true;
                    }
                    out.push(blk);
                }
                FlowPiece::Inline(inl) => cur_inlines.push(inl),
            }
        }

        let trimmed = trim_whitespace_inlines(cur_inlines);
        if !trimmed.is_empty() {
            let pref = consume_preferred(&mut used_prefix);
            let id = self.allocate_block_id(&[&pref]);
            out.push(make_block("paragraph", id, None, Some(trimmed)));
        }
        out
    }

    fn handle_html_block(&mut self, raw_html: &str) -> Vec<Value> {
        if let Some(block_id) = parse_block_id_comment(raw_html) {
            self.pending_block_id = block_id;
            return Vec::new();
        }
        if let Some(meta) = parse_docfabric_drawing_comment(raw_html) {
            self.pending_drawing_meta = Some(meta);
            self.pending_heading_meta = None;
            return Vec::new();
        }
        if let Some(h_meta) = parse_docfabric_heading_comment(raw_html) {
            self.pending_heading_meta = Some(h_meta);
            self.pending_drawing_meta = None;
            return Vec::new();
        }
        if let Some((src, alt)) = extract_whitelisted_html_image_block(raw_html) {
            let prefix_id = self.take_pending_block_id();
            self.pending_heading_meta = None;
            let mut blk = self.handle_image(&src, &alt);
            if !prefix_id.is_empty()
                && let Some(obj) = blk.as_object_mut()
            {
                let claimed = self.ids.claim_block_id(&prefix_id);
                obj.insert("id".to_string(), Value::String(claimed));
            }
            return vec![blk];
        }
        let prefix_id = self.take_pending_block_id();
        self.pending_drawing_meta = None;
        self.pending_heading_meta = None;
        self.doc.add_warning(
            ImportWarningCode::HtmlStripped,
            "raw HTML block was stripped or converted to plain text",
            &self.opts.entry_path,
        );
        let plain = strip_html_to_plain_text(raw_html);
        if plain.is_empty() {
            return Vec::new();
        }
        let id = self.allocate_block_id(&[&prefix_id]);
        vec![make_block(
            "paragraph",
            id,
            None,
            Some(vec![make_simple_text(plain)]),
        )]
    }

    fn handle_image(&mut self, dest: &str, alt: &str) -> Value {
        let meta = self.pending_drawing_meta.take();
        let dest = dest.trim();
        if !is_safe_html_image_src(dest) {
            self.doc.add_warning(
                ImportWarningCode::ImageUnavailable,
                "unsupported or empty image source degraded to text",
                &self.opts.entry_path,
            );
            return self.unavailable_image_paragraph(alt);
        }

        let lower = dest.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            if dest.len() > 2048 {
                self.doc.add_warning(
                    ImportWarningCode::ImageUnavailable,
                    "external image URL exceeds maximum length",
                    &self.opts.entry_path,
                );
                return self.unavailable_image_paragraph(alt);
            }
            let placeholder =
                self.record_image_ref(ImportImageKind::External, dest, alt, "", None, None);
            return self.make_image_block(&placeholder, alt);
        }

        if lower.starts_with(KDOC_ASSET_URI_PREFIX) || lower.starts_with(DOCFABRIC_ASSET_URI_PREFIX)
        {
            let prefix = if lower.starts_with(KDOC_ASSET_URI_PREFIX) {
                KDOC_ASSET_URI_PREFIX
            } else {
                DOCFABRIC_ASSET_URI_PREFIX
            };
            let asset_id = dest[prefix.len()..].trim();
            if !is_valid_kdoc_id(asset_id) {
                self.doc.add_warning(
                    ImportWarningCode::ImageUnavailable,
                    &format!("invalid asset reference \"{dest}\" degraded to text"),
                    &self.opts.entry_path,
                );
                return self.unavailable_image_paragraph(alt);
            }
            let canonical_ref = format!("{prefix}{asset_id}");
            self.record_direct_asset_ref(&canonical_ref, asset_id, alt);
            return self.make_image_block(asset_id, alt);
        }
        if lower.starts_with(KDOC_URI_SCHEME_PREFIX) || lower.starts_with(DOCFABRIC_URI_SCHEME) {
            self.doc.add_warning(
                ImportWarningCode::ImageUnavailable,
                &format!("unsupported asset URI \"{dest}\" degraded to text"),
                &self.opts.entry_path,
            );
            return self.unavailable_image_paragraph(alt);
        }

        let unescaped = unescape_local_image_path(dest);

        if let Some(resolve_drw) = self.opts.resolve_local_drawing {
            if let Some(drw) = resolve_drw(dest) {
                return self.handle_resolved_drawing(drw, alt, meta.as_ref());
            }
            if let Some(ref u) = unescaped
                && let Some(drw) = resolve_drw(u)
            {
                return self.handle_resolved_drawing(drw, alt, meta.as_ref());
            }
        }

        if let Some(resolve_meta) = self.opts.resolve_local_image_meta {
            let resolved = resolve_meta(dest)
                .or_else(|| unescaped.as_deref().and_then(resolve_meta));
            match resolved {
                Some(m)
                    if is_supported_import_image_media_type(&m.media_type) && m.byte_size > 0 =>
                {
                    let placeholder = self.record_image_ref(
                        ImportImageKind::Local,
                        &m.resolved_source_ref,
                        alt,
                        &m.media_type,
                        Some(m.byte_size),
                        None,
                    );
                    return self.make_image_block(&placeholder, alt);
                }
                _ => {
                    self.doc.add_warning(
                        ImportWarningCode::ImageUnavailable,
                        &format!("referenced local image \"{dest}\" was missing or unsupported"),
                        &self.opts.entry_path,
                    );
                    return self.unavailable_image_paragraph(alt);
                }
            }
        }

        if let Some(resolve_img) = self.opts.resolve_local_image {
            let resolved = resolve_img(dest)
                .or_else(|| unescaped.as_deref().and_then(resolve_img));
            match resolved {
                Some(img)
                    if is_supported_import_image_media_type(&img.media_type)
                        && !img.data.is_empty() =>
                {
                    let size = img.data.len();
                    let placeholder = self.record_image_ref(
                        ImportImageKind::Local,
                        &img.resolved_source_ref,
                        alt,
                        &img.media_type,
                        Some(size),
                        Some(img.data),
                    );
                    return self.make_image_block(&placeholder, alt);
                }
                _ => {
                    self.doc.add_warning(
                        ImportWarningCode::ImageUnavailable,
                        &format!("referenced local image \"{dest}\" was missing or unsupported"),
                        &self.opts.entry_path,
                    );
                    return self.unavailable_image_paragraph(alt);
                }
            }
        }

        let source_ref = unescaped.as_deref().unwrap_or(dest);
        self.doc.add_warning(
            ImportWarningCode::ImageUnavailable,
            &format!(
                "local relative image \"{source_ref}\" has no file bytes in single-file Markdown upload"
            ),
            &self.opts.entry_path,
        );
        let placeholder =
            self.record_image_ref(ImportImageKind::Local, source_ref, alt, "", None, None);
        self.make_image_block(&placeholder, alt)
    }

    fn handle_resolved_drawing(
        &mut self,
        drw: crate::types::ResolvedLocalDrawing,
        alt: &str,
        meta: Option<&DrawingCommentMeta>,
    ) -> Value {
        if !drw.valid {
            let reason = if drw.reason.trim().is_empty() {
                "paired drawing resource failed validation and was degraded"
            } else {
                drw.reason.trim()
            };
            self.doc.add_warning(
                ImportWarningCode::ImageUnavailable,
                reason,
                &self.opts.entry_path,
            );
            let mut label = alt.trim().to_string();
            if label.is_empty()
                && let Some(m) = meta
            {
                label = m.title.trim().to_string();
            }
            let text = if label.is_empty() {
                "[画板不可用]".to_string()
            } else {
                format!("[画板不可用: {label}]")
            };
            return make_block(
                "paragraph",
                self.ids.next_block_id(),
                None,
                Some(vec![make_simple_text(text)]),
            );
        }

        let mut title = alt.trim().to_string();
        if title.is_empty()
            && let Some(m) = meta
        {
            title = m.title.trim().to_string();
        }
        if title.is_empty() {
            title = drw.title.trim().to_string();
        }
        if title.chars().count() > MAX_DRAWING_TITLE_RUNES {
            title = truncate_chars(&title, MAX_DRAWING_TITLE_RUNES)
                .trim()
                .to_string();
        }

        let placeholder_id = deterministic_placeholder_drawing_id(&drw.source_svg_path);
        if self.seen_drawing_by_key.insert(placeholder_id.clone()) {
            self.doc.drawings.push(ImportedDrawing {
                placeholder_drawing_id: placeholder_id.clone(),
                source_svg_path: drw.source_svg_path,
                source_schema_path: drw.source_schema_path,
                title: title.clone(),
                width_px: drw.width_px,
                height_px: drw.height_px,
                svg_bytes: drw.svg_bytes,
                schema_bytes: drw.schema_bytes,
            });
        }

        let mut attrs = Map::new();
        attrs.insert("drawingId".to_string(), Value::String(placeholder_id));
        attrs.insert("version".to_string(), Value::Number(1.into()));
        if !title.is_empty() {
            attrs.insert("title".to_string(), Value::String(title));
        }
        if let Some(m) = meta {
            if (1..=2000).contains(&m.width) {
                attrs.insert("width".to_string(), Value::Number(m.width.into()));
            }
            if matches!(m.align.as_str(), "left" | "center" | "right") {
                attrs.insert("align".to_string(), Value::String(m.align.clone()));
            }
        }
        make_block("drawingBlock", self.ids.next_block_id(), Some(attrs), None)
    }

    fn record_image_ref(
        &mut self,
        kind: ImportImageKind,
        source_ref: &str,
        alt_text: &str,
        media_type: &str,
        byte_size: Option<usize>,
        data: Option<Vec<u8>>,
    ) -> String {
        let placeholder_id = deterministic_placeholder_asset_id(kind, source_ref);
        if self.doc.images.len() >= MAX_IMPORT_IMAGES {
            return placeholder_id;
        }
        if !self.seen_img_by_key.insert(placeholder_id.clone()) {
            return placeholder_id;
        }
        let img_ref = ImportImageRef {
            kind,
            source_ref: source_ref.to_string(),
            placeholder_asset_id: placeholder_id.clone(),
            alt_text: clamp_trimmed_string(alt_text, 2000),
            media_type: clamp_trimmed_string(media_type, 255),
            byte_size: byte_size.filter(|&s| s > 0),
            resolved_asset_id: String::new(),
        };
        self.doc.images.push(img_ref);
        if let Some(bytes) = data
            && !bytes.is_empty()
        {
            self.doc.image_bytes.insert(placeholder_id.clone(), bytes);
        }
        placeholder_id
    }

    fn record_direct_asset_ref(&mut self, source_ref: &str, asset_id: &str, alt_text: &str) {
        if self.doc.images.len() >= MAX_IMPORT_IMAGES {
            return;
        }
        if !self.seen_img_by_key.insert(asset_id.to_string()) {
            return;
        }
        self.doc.images.push(ImportImageRef {
            kind: ImportImageKind::Local,
            source_ref: source_ref.to_string(),
            placeholder_asset_id: asset_id.to_string(),
            alt_text: clamp_trimmed_string(alt_text, 2000),
            media_type: String::new(),
            byte_size: None,
            resolved_asset_id: String::new(),
        });
    }

    fn make_image_block(&mut self, placeholder_asset_id: &str, alt_text: &str) -> Value {
        let mut attrs = Map::new();
        attrs.insert(
            "assetId".to_string(),
            Value::String(placeholder_asset_id.to_string()),
        );
        if !alt_text.is_empty() {
            attrs.insert("altText".to_string(), Value::String(alt_text.to_string()));
        }
        make_block("image", self.ids.next_block_id(), Some(attrs), None)
    }

    fn unavailable_image_paragraph(&mut self, alt: &str) -> Value {
        let label = alt.trim();
        let text = if label.is_empty() {
            "[图片不可用]".to_string()
        } else {
            format!("[图片不可用: {label}]")
        };
        make_block(
            "paragraph",
            self.ids.next_block_id(),
            None,
            Some(vec![make_simple_text(text)]),
        )
    }

    fn register_heading_anchor(&mut self, block_id: &str, plain: &str) {
        if block_id.is_empty() {
            return;
        }
        self.doc
            .heading_slug_to_block
            .insert(block_id.to_string(), block_id.to_string());
        let slug = github_heading_slug(plain);
        if slug.is_empty() {
            return;
        }
        let count = self.heading_slug_seen.get(&slug).copied().unwrap_or(0);
        self.heading_slug_seen.insert(slug.clone(), count + 1);
        if count == 0 {
            self.doc
                .heading_slug_to_block
                .insert(slug, block_id.to_string());
        } else {
            self.doc
                .heading_slug_to_block
                .insert(format!("{slug}-{count}"), block_id.to_string());
        }
    }
}

fn trim_autolink_trailing(url: &str) -> &str {
    let mut s = url;
    loop {
        if let Some(stripped) = s.strip_suffix(['.', ',', ';', ':', '!', '?']) {
            s = stripped;
            continue;
        }
        if s.ends_with(')') {
            let opens = s.bytes().filter(|&b| b == b'(').count();
            let closes = s.bytes().filter(|&b| b == b')').count();
            if closes > opens {
                s = &s[..s.len() - 1];
                continue;
            }
        }
        break;
    }
    s
}

fn parse_block_id_comment(raw: &str) -> Option<String> {
    let caps = block_id_comment_re().captures(raw)?;
    let id = caps.get(1)?.as_str().trim();
    is_valid_kdoc_id(id).then(|| id.to_string())
}

fn parse_docfabric_drawing_comment(raw: &str) -> Option<DrawingCommentMeta> {
    let caps = drawing_comment_re().captures(raw)?;
    serde_json::from_str(caps.get(1)?.as_str()).ok()
}

fn parse_docfabric_heading_comment(raw: &str) -> Option<HeadingCommentMeta> {
    if let Some(caps) = heading_comment_re().captures(raw)
        && let Ok(meta) = serde_json::from_str::<HeadingCommentMeta>(caps.get(1)?.as_str())
    {
        return Some(meta);
    }
    if let Some(caps) = kdoc_heading_comment_re().captures(raw) {
        let mut meta = HeadingCommentMeta::default();
        let mut matched = false;
        for tok in caps.get(1)?.as_str().split_whitespace() {
            let Some((k, v)) = tok.split_once('=') else {
                continue;
            };
            match k.to_ascii_lowercase().as_str() {
                "numbering" if v == "true" => {
                    meta.numbering = true;
                    matched = true;
                }
                "start" => {
                    if let Ok(n) = v.parse::<i64>()
                        && n >= 1
                    {
                        meta.numbering_start = n;
                        matched = true;
                    }
                }
                _ => {}
            }
        }
        if matched {
            return Some(meta);
        }
    }
    None
}

fn strip_leading_heading_number(inlines: Vec<Value>) -> Vec<Value> {
    let Some(first) = inlines.first() else {
        return inlines;
    };
    let Some(first_map) = first.as_object() else {
        return inlines;
    };
    if first_map.get("type").and_then(Value::as_str) != Some("text") {
        return inlines;
    }
    let Some(txt) = first_map.get("text").and_then(Value::as_str) else {
        return inlines;
    };
    let Some(mat) = heading_number_prefix_re().find(txt) else {
        return inlines;
    };
    let rest = &txt[mat.end()..];
    let mut out = Vec::with_capacity(inlines.len());
    if !rest.is_empty() {
        let mut cloned = first_map.clone();
        cloned.insert("text".to_string(), Value::String(rest.to_string()));
        out.push(Value::Object(cloned));
    }
    out.extend(inlines.into_iter().skip(1));
    out
}

fn detect_and_strip_gfm_alert(para: &Value) -> Option<(&'static str, Option<Value>)> {
    let map = para.as_object()?;
    let inlines = map.get("content")?.as_array()?;
    let first = inlines.first()?.as_object()?;
    if first.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    let txt = first.get("text")?.as_str()?;
    let caps = alert_prefix_re().captures(txt)?;
    let full_end = caps.get(0)?.end();
    let tag = caps.get(1)?.as_str().to_ascii_uppercase();
    let kind = match tag.as_str() {
        "NOTE" | "IMPORTANT" => "info",
        "TIP" => "tip",
        "WARNING" => "warning",
        "CAUTION" => "danger",
        _ => return None,
    };
    let rest_text = &txt[full_end..];
    let mut new_inlines = Vec::with_capacity(inlines.len());
    if !rest_text.is_empty() {
        let mut cloned_first = first.clone();
        cloned_first.insert("text".to_string(), Value::String(rest_text.to_string()));
        new_inlines.push(Value::Object(cloned_first));
    }
    let mut start_idx = 1usize;
    if rest_text.is_empty()
        && inlines.len() > 1
        && inlines[1].get("type").and_then(Value::as_str) == Some("hardBreak")
    {
        start_idx = 2;
    }
    new_inlines.extend(inlines[start_idx..].iter().cloned());
    if new_inlines.is_empty() {
        return Some((kind, None));
    }
    let mut cloned_para = map.clone();
    cloned_para.insert("content".to_string(), Value::Array(new_inlines));
    Some((kind, Some(Value::Object(cloned_para))))
}

fn parse_kdoc_doc_uri(dest: &str) -> (String, String, bool, bool) {
    let trimmed = dest.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with(KDOC_URI_SCHEME_PREFIX) {
        return (String::new(), String::new(), false, false);
    }
    if !lower.starts_with(KDOC_DOC_URI_PREFIX) {
        return (String::new(), String::new(), true, false);
    }
    let rest = &trimmed[KDOC_DOC_URI_PREFIX.len()..];
    if let Some((raw_doc_id, raw_block_id)) = rest.split_once('#') {
        if !is_valid_kdoc_id(raw_doc_id)
            || raw_block_id.is_empty()
            || !is_valid_kdoc_id(raw_block_id)
        {
            return (String::new(), String::new(), true, false);
        }
        return (raw_doc_id.to_string(), raw_block_id.to_string(), true, true);
    }
    if is_valid_kdoc_id(rest) {
        (rest.to_string(), String::new(), true, true)
    } else {
        (String::new(), String::new(), true, false)
    }
}

fn extract_whitelisted_html_image_block(raw_html: &str) -> Option<(String, String)> {
    let bytes = raw_html.as_bytes();
    let mut i = 0usize;
    let mut seen: Option<(String, String)> = None;
    while i < bytes.len() {
        while i < raw_html.len() {
            let ch = raw_html[i..].chars().next().unwrap();
            if !ch.is_whitespace() {
                break;
            }
            i += ch.len_utf8();
        }
        if i >= raw_html.len() {
            break;
        }
        if bytes[i] != b'<' {
            return None;
        }
        let tag_end = scan_html_tag_end(raw_html, i)?;
        let tag = &raw_html[i..tag_end];
        i = tag_end;
        if br_tag_re().is_match(tag) {
            continue;
        }
        let img = parse_single_img_tag(tag)?;
        if seen.is_some() {
            return None;
        }
        seen = Some(img);
    }
    seen
}

fn extract_whitelisted_html_image_inline(raw_html: &str) -> Option<(String, String)> {
    let trimmed = raw_html.trim();
    if trimmed.len() < 5 || !trimmed.starts_with('<') {
        return None;
    }
    let tag_end = scan_html_tag_end(trimmed, 0)?;
    if tag_end != trimmed.len() {
        return None;
    }
    parse_single_img_tag(trimmed)
}

fn scan_html_tag_end(s: &str, start: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    if start >= bytes.len() || bytes[start] != b'<' {
        return None;
    }
    let mut quote = 0u8;
    for (offset, &ch) in bytes[start + 1..].iter().enumerate() {
        let i = start + 1 + offset;
        if quote != 0 {
            if ch == quote {
                quote = 0;
            }
            continue;
        }
        match ch {
            b'"' | b'\'' => quote = ch,
            b'<' => return None,
            b'>' => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn is_html_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

fn parse_single_img_tag(raw_tag: &str) -> Option<(String, String)> {
    let trimmed = raw_tag.trim();
    if trimmed.len() < 5 || !trimmed.starts_with('<') || !trimmed.ends_with('>') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    if inner.len() < 3 || !inner[..3].eq_ignore_ascii_case("img") {
        return None;
    }
    let bytes = inner.as_bytes();
    let mut i = 3usize;
    if i < bytes.len() && !is_html_space(bytes[i]) && bytes[i] != b'/' {
        return None;
    }

    let mut has_src = false;
    let mut has_alt = false;
    let mut src = String::new();
    let mut alt = String::new();

    while i < bytes.len() {
        while i < bytes.len() && is_html_space(bytes[i]) {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'/' {
            i += 1;
            while i < bytes.len() && is_html_space(bytes[i]) {
                i += 1;
            }
            if i != bytes.len() {
                return None;
            }
            break;
        }

        let name_start = i;
        while i < bytes.len() && !is_html_space(bytes[i]) && bytes[i] != b'=' && bytes[i] != b'/' {
            if matches!(bytes[i], b'"' | b'\'' | b'<') {
                return None;
            }
            i += 1;
        }
        let attr_name = inner[name_start..i].to_ascii_lowercase();
        if attr_name.is_empty() {
            return None;
        }

        while i < bytes.len() && is_html_space(bytes[i]) {
            i += 1;
        }

        let attr_val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && is_html_space(bytes[i]) {
                i += 1;
            }
            if i >= bytes.len() {
                return None;
            }
            match bytes[i] {
                b'"' | b'\'' => {
                    let q = bytes[i];
                    i += 1;
                    let val_start = i;
                    while i < bytes.len() && bytes[i] != q {
                        i += 1;
                    }
                    if i >= bytes.len() {
                        return None;
                    }
                    let v = &inner[val_start..i];
                    i += 1;
                    v
                }
                _ => {
                    let val_start = i;
                    while i < bytes.len() && !is_html_space(bytes[i]) {
                        if matches!(bytes[i], b'"' | b'\'' | b'=' | b'<' | b'`') {
                            return None;
                        }
                        i += 1;
                    }
                    let v = &inner[val_start..i];
                    if v.is_empty() {
                        return None;
                    }
                    v
                }
            }
        } else {
            ""
        };

        if attr_name == "src" && !has_src {
            src = html_escape::decode_html_entities(attr_val)
                .trim()
                .to_string();
            has_src = true;
        } else if attr_name == "alt" && !has_alt {
            alt = html_escape::decode_html_entities(attr_val)
                .trim()
                .to_string();
            has_alt = true;
        }
    }

    if !has_src || !is_safe_html_image_src(&src) {
        return None;
    }
    Some((src, alt))
}

fn is_safe_html_image_src(src: &str) -> bool {
    if src.is_empty() || src.contains('\0') {
        return false;
    }
    let norm: String = src
        .chars()
        .filter(|&c| (c as u32) > 0x20 && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if norm.is_empty() {
        return false;
    }
    !norm.starts_with("javascript:")
        && !norm.starts_with("data:")
        && !norm.starts_with("vbscript:")
}

fn unescape_local_image_path(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    if decoded.is_empty() || decoded == raw {
        None
    } else {
        Some(decoded.into_owned())
    }
}

fn ensure_contiguous_document_link_occurrences(body: &mut Value, ids: &mut BlockIdAllocator) {
    let mut seen: HashSet<String> = HashSet::new();

    fn walk(node: &mut Value, ids: &mut BlockIdAllocator, seen: &mut HashSet<String>) {
        let Some(content) = node
            .as_object_mut()
            .and_then(|m| m.get_mut("content"))
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let mut prev_occ = String::new();
        let mut prev_target = String::new();

        for item in content.iter_mut() {
            let Some(child) = item.as_object_mut() else {
                prev_occ.clear();
                prev_target.clear();
                continue;
            };
            if child.get("type").and_then(Value::as_str) == Some("text") {
                let mut active_occ = String::new();
                let mut active_target = String::new();
                if let Some(marks) = child.get_mut("marks").and_then(Value::as_array_mut) {
                    for rm in marks.iter_mut() {
                        let Some(mm) = rm.as_object_mut() else {
                            continue;
                        };
                        if mm.get("type").and_then(Value::as_str) != Some("documentLink") {
                            continue;
                        }
                        let Some(attrs) = mm.get_mut("attrs").and_then(Value::as_object_mut) else {
                            continue;
                        };
                        let mut occ = attrs
                            .get("occurrenceId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let doc_id = attrs
                            .get("documentId")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let blk_id = attrs.get("blockId").and_then(Value::as_str).unwrap_or("");
                        let target = format!("{doc_id}#{blk_id}");
                        if occ.is_empty()
                            || (seen.contains(&occ) && (prev_occ != occ || prev_target != target))
                        {
                            occ = ids.next_occurrence_id();
                            attrs.insert("occurrenceId".to_string(), Value::String(occ.clone()));
                        }
                        seen.insert(occ.clone());
                        active_occ = occ;
                        active_target = target;
                    }
                }
                prev_occ = active_occ;
                prev_target = active_target;
                continue;
            }
            prev_occ.clear();
            prev_target.clear();
            walk(item, ids, seen);
        }
    }

    walk(body, ids, &mut seen);
}

fn resolve_single_doc_links(doc: &mut ParsedDocument, entry_path: &str) {
    let slug_map = &doc.heading_slug_to_block;
    let mut warnings: Vec<(ImportWarningCode, String)> = Vec::new();
    let mut rel_total = 0usize;
    let mut unresolved = 0usize;

    walk_pending_links(&mut doc.document, &mut |raw_href, _occ_id| {
        if let Some(frag) = raw_href.strip_prefix('#') {
            if let Some(target_id) = resolve_anchor_slug(slug_map, frag) {
                return Some(make_link_mark(format!("#{target_id}")));
            }
            if is_safe_kdoc_link_href(raw_href) {
                return Some(make_link_mark(raw_href.to_string()));
            }
            warnings.push((
                ImportWarningCode::LinkTargetUnresolved,
                format!("anchor link \"{raw_href}\" could not be resolved"),
            ));
            return None;
        }
        rel_total += 1;
        unresolved += 1;
        warnings.push((
            ImportWarningCode::LinkTargetUnresolved,
            format!("relative link \"{raw_href}\" cannot be resolved in single-file upload"),
        ));
        None
    });

    doc.link_stats.relative_total += rel_total;
    doc.link_stats.unresolved += unresolved;
    for (code, msg) in warnings {
        doc.add_warning(code, &msg, entry_path);
    }
}

pub(crate) fn walk_pending_links(
    node: &mut Value,
    resolve: &mut impl FnMut(&str, &str) -> Option<Value>,
) {
    let Some(content) = node
        .as_object_mut()
        .and_then(|m| m.get_mut("content"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for item in content.iter_mut() {
        let Some(child) = item.as_object_mut() else {
            continue;
        };
        if child.get("type").and_then(Value::as_str) == Some("text") {
            let Some(raw_marks) = child.get_mut("marks").and_then(Value::as_array_mut) else {
                continue;
            };
            let taken = std::mem::take(raw_marks);
            let mut new_marks = Vec::with_capacity(taken.len());
            for rm in taken {
                if rm.get("type").and_then(Value::as_str) == Some("__pendingLink") {
                    let attrs = rm.get("attrs").and_then(Value::as_object);
                    let raw_href = attrs
                        .and_then(|a| a.get("rawHref"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let occ_id = attrs
                        .and_then(|a| a.get("occurrenceId"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if let Some(replacement) = resolve(raw_href, occ_id) {
                        new_marks.push(replacement);
                    }
                    continue;
                }
                new_marks.push(rm);
            }
            if new_marks.is_empty() {
                child.remove("marks");
            } else {
                child.insert("marks".to_string(), Value::Array(new_marks));
            }
            continue;
        }
        walk_pending_links(item, resolve);
    }
}

pub(crate) fn resolve_anchor_slug<'a>(
    slug_map: &'a BTreeMap<String, String>,
    raw_frag: &str,
) -> Option<&'a str> {
    if raw_frag.is_empty() || slug_map.is_empty() {
        return None;
    }
    if let Some(id) = slug_map.get(raw_frag) {
        return Some(id.as_str());
    }
    if let Ok(unescaped) = percent_decode_str(raw_frag).decode_utf8()
        && !unescaped.is_empty()
    {
        if let Some(id) = slug_map.get(unescaped.as_ref()) {
            return Some(id.as_str());
        }
        let lower = unescaped.to_lowercase();
        if let Some(id) = slug_map.get(&lower) {
            return Some(id.as_str());
        }
    }
    let lower = raw_frag.to_lowercase();
    slug_map.get(&lower).map(String::as_str)
}

fn make_block(
    block_type: &str,
    id: String,
    attrs: Option<Map<String, Value>>,
    content: Option<Vec<Value>>,
) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), Value::String(block_type.to_string()));
    obj.insert("id".to_string(), Value::String(id));
    if let Some(a) = attrs {
        obj.insert("attrs".to_string(), Value::Object(a));
    }
    if let Some(c) = content {
        obj.insert("content".to_string(), Value::Array(c));
    }
    Value::Object(obj)
}

fn make_simple_text(text: String) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), Value::String("text".to_string()));
    obj.insert("text".to_string(), Value::String(text));
    Value::Object(obj)
}

fn make_hard_break() -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), Value::String("hardBreak".to_string()));
    Value::Object(obj)
}

fn make_link_mark(href: String) -> Value {
    let mut attrs = Map::new();
    attrs.insert("href".to_string(), Value::String(href));
    let mut mark = Map::new();
    mark.insert("type".to_string(), Value::String("link".to_string()));
    mark.insert("attrs".to_string(), Value::Object(attrs));
    Value::Object(mark)
}

fn make_text_inline(txt: &str, marks: &[InlineMark]) -> Value {
    make_text_inline_owned(txt.to_string(), marks)
}

fn make_text_inline_owned(txt: String, marks: &[InlineMark]) -> Value {
    let mut m = Map::new();
    m.insert("type".to_string(), Value::String("text".to_string()));
    m.insert("text".to_string(), Value::String(txt));
    if !marks.is_empty() {
        let arr: Vec<Value> = marks
            .iter()
            .map(|mk| {
                let mut item = Map::new();
                item.insert("type".to_string(), Value::String(mk.mark_type.clone()));
                if let Some(ref attrs) = mk.attrs
                    && !attrs.is_empty()
                {
                    item.insert("attrs".to_string(), Value::Object(attrs.clone()));
                }
                Value::Object(item)
            })
            .collect();
        m.insert("marks".to_string(), Value::Array(arr));
    }
    Value::Object(m)
}

fn trim_whitespace_inlines(inlines: Vec<Value>) -> Vec<Value> {
    if inlines.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Value> = Vec::with_capacity(inlines.len());
    for item in inlines {
        if item.get("type").and_then(Value::as_str) == Some("text") {
            let t = item.get("text").and_then(Value::as_str).unwrap_or("");
            if t.is_empty() {
                continue;
            }
            if let Some(prev) = out.last_mut()
                && prev.get("type").and_then(Value::as_str) == Some("text")
                && marks_equal(prev.get("marks"), item.get("marks"))
                && let Some(prev_obj) = prev.as_object_mut()
                && let Some(Value::String(prev_text)) = prev_obj.get_mut("text")
            {
                prev_text.push_str(t);
                continue;
            }
        }
        out.push(item);
    }
    out
}

fn marks_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(Value::Array(ma)), Some(Value::Array(mb))) => {
            ma.len() == mb.len() && ma.iter().zip(mb.iter()).all(|(x, y)| x == y)
        }
        _ => false,
    }
}

fn plain_text_from_kdoc_inlines(inlines: &[Value]) -> String {
    let mut out = String::new();
    for item in inlines {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            Some("hardBreak") => out.push(' '),
            Some("inlineMath") => {
                if let Some(l) = item
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("latex"))
                    .and_then(Value::as_str)
                {
                    out.push_str(l);
                }
            }
            _ => {}
        }
    }
    out
}

fn strip_html_to_plain_text(raw: &str) -> String {
    let s = html_comment_re().replace_all(raw, "");
    let s = html_script_block_re().replace_all(&s, "");
    let s = html_tag_strip_re().replace_all(&s, "");
    s.trim().to_string()
}
