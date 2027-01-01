//! Confluence Storage Format -> KDoc V1 converter mirroring
//! `transfer/confluence/parse.go`.

use std::collections::HashMap;

use kdoc_transfer::{
    BlockIdAllocator, ImportImageKind, ImportImageRef, ImportLinkStats, ImportWarning,
    ImportWarningCode, MAX_IMPORT_TITLE_RUNES, MAX_IMPORT_WARNINGS, clamp_title,
    deterministic_placeholder_asset_id, inherit_block_ids, is_safe_kdoc_link_href,
    is_valid_kdoc_code_language, is_valid_kdoc_hex6, is_valid_kdoc_id, new_import_warning,
    normalize_kdoc_arrays, normalize_kdoc_nesting, sha256_hex, sniff_import_image_media_type,
    title_from_filename, truncate_chars, validate_kdoc_body,
};
use serde_json::{Map, Value, json};

use super::xml_fragment::{CElem, CNode, parse_fragment_xml};
use super::{
    ConfluenceError, DEFAULT_MAX_INPUT_BYTES, DEFAULT_MAX_TOKENS, DEFAULT_MAX_XML_DEPTH,
    ParseOptions, ParsedDocument,
};

pub fn parse(raw: &[u8], opts: &ParseOptions<'_>) -> Result<ParsedDocument, ConfluenceError> {
    let max_bytes = if opts.max_input_bytes == 0 {
        DEFAULT_MAX_INPUT_BYTES
    } else {
        opts.max_input_bytes
    };
    let max_depth = if opts.max_xml_depth == 0 {
        DEFAULT_MAX_XML_DEPTH
    } else {
        opts.max_xml_depth
    };
    let max_tokens = if opts.max_tokens == 0 {
        DEFAULT_MAX_TOKENS
    } else {
        opts.max_tokens
    };

    let root = parse_fragment_xml(raw, max_bytes, max_depth, max_tokens)?;
    let mut conv = Conv {
        opts,
        alloc: BlockIdAllocator::new(),
        images: Vec::new(),
        image_bytes: HashMap::new(),
        seen_images: HashMap::new(),
        warnings: Vec::new(),
        link_stats: ImportLinkStats::default(),
    };

    let mut blocks = Vec::new();
    let mut pending = Vec::new();
    conv.convert_block_children(&root.children, &mut blocks, &mut pending);
    conv.flush_pending(&mut blocks, &mut pending);
    if blocks.is_empty() {
        blocks.push(conv.empty_paragraph());
    }

    let mut body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": blocks
    });
    let stats = normalize_kdoc_nesting(&mut body, &mut conv.alloc);
    if stats.flattened_nested_tables > 0
        || stats.flattened_nested_tabs > 0
        || stats.flattened_nested_columns > 0
        || stats.flattened_columns_in_table > 0
        || stats.flattened_over_depth > 0
    {
        conv.warn(
            ImportWarningCode::TableMergedCellsFlattened,
            "nested layout containers were flattened to satisfy KDoc nesting rules",
        );
    }
    normalize_kdoc_arrays(&mut body);
    if let Some(prev) = opts.previous_body {
        body = inherit_block_ids(prev, &body);
    }
    validate_kdoc_body(&body).map_err(|e| ConfluenceError::InvalidInput(e.to_string()))?;

    let explicit_title = extract_first_h1(&body);
    let suggested_title = if !explicit_title.is_empty() {
        clamp_title(&explicit_title, "Untitled Document")
    } else if !opts.file_name.trim().is_empty() {
        title_from_filename(&opts.file_name)
    } else {
        "Untitled Document".to_string()
    };

    Ok(ParsedDocument {
        suggested_title,
        explicit_title,
        body,
        images: conv.images,
        image_bytes: conv.image_bytes,
        warnings: conv.warnings,
        link_stats: conv.link_stats,
        source_sha256: sha256_hex(raw),
        byte_size: raw.len(),
    })
}

#[derive(Clone, Default)]
struct InlineState {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    sub: bool,
    sup: bool,
    color: Option<String>,
    bg_color: Option<String>,
    font_size: Option<i64>,
    link_href: Option<String>,
}

struct Conv<'a> {
    opts: &'a ParseOptions<'a>,
    alloc: BlockIdAllocator,
    images: Vec<ImportImageRef>,
    image_bytes: HashMap<String, Vec<u8>>,
    seen_images: HashMap<(String, String), String>,
    warnings: Vec<ImportWarning>,
    link_stats: ImportLinkStats,
}

impl<'a> Conv<'a> {
    fn warn(&mut self, code: ImportWarningCode, msg: &str) {
        if self.warnings.len() >= MAX_IMPORT_WARNINGS {
            return;
        }
        self.warnings
            .push(new_import_warning(code, msg, &self.opts.entry_path));
    }

    fn audit_event_attrs(&mut self, el: &CElem) {
        for key in el.attrs.keys() {
            if key.starts_with("on") && key.len() > 2 {
                self.warn(
                    ImportWarningCode::HtmlStripped,
                    &format!("stripped inline event handler attribute {key:?}"),
                );
            }
        }
    }

    fn flush_pending(&mut self, blocks: &mut Vec<Value>, pending: &mut Vec<Value>) {
        if pending.is_empty() {
            return;
        }
        let coalesced = coalesce_inlines(std::mem::take(pending));
        if coalesced.is_empty() {
            return;
        }
        let only_ws = coalesced.iter().all(|n| {
            n.get("type").and_then(Value::as_str) == Some("text")
                && n.get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.trim().is_empty())
        });
        if only_ws {
            return;
        }
        blocks.push(json!({
            "type": "paragraph",
            "id": self.alloc.next_block_id(),
            "content": coalesced
        }));
    }

    fn convert_block_children(
        &mut self,
        children: &[CNode],
        blocks: &mut Vec<Value>,
        pending: &mut Vec<Value>,
    ) {
        for ch in children {
            match ch {
                CNode::Text(t) => {
                    if !t.trim().is_empty() || !pending.is_empty() {
                        pending.push(json!({ "type": "text", "text": t }));
                    }
                }
                CNode::Elem(e) => {
                    self.audit_event_attrs(e);
                    match e.name.as_str() {
                        "script" | "style" | "iframe" | "object" | "embed" => {
                            self.warn(
                                ImportWarningCode::HtmlStripped,
                                &format!("stripped unsafe element <{}>", e.name),
                            );
                        }
                        "div" | "section" | "article" | "main" | "body" | "html" => {
                            self.flush_pending(blocks, pending);
                            self.convert_block_children(&e.children, blocks, pending);
                            self.flush_pending(blocks, pending);
                        }
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                            self.flush_pending(blocks, pending);
                            let level = e.name[1..].parse::<i64>().unwrap_or(2).clamp(1, 6);
                            let mut inlines = Vec::new();
                            self.collect_inlines_children(
                                &e.children,
                                &InlineState::default(),
                                &mut inlines,
                            );
                            let mut attrs = Map::new();
                            attrs.insert("level".to_string(), json!(level));
                            apply_block_style_attrs(e.attr("style"), &mut attrs);
                            blocks.push(json!({
                                "type": "heading",
                                "id": self.alloc.next_block_id(),
                                "attrs": attrs,
                                "content": coalesce_inlines(inlines)
                            }));
                        }
                        "p" => {
                            self.flush_pending(blocks, pending);
                            self.convert_mixed_paragraph(e, blocks);
                        }
                        "blockquote" => {
                            self.flush_pending(blocks, pending);
                            let mut inner = Vec::new();
                            let mut p = Vec::new();
                            self.convert_block_children(&e.children, &mut inner, &mut p);
                            self.flush_pending(&mut inner, &mut p);
                            if inner.is_empty() {
                                inner.push(self.empty_paragraph());
                            }
                            blocks.push(json!({
                                "type": "blockquote",
                                "id": self.alloc.next_block_id(),
                                "content": inner
                            }));
                        }
                        "hr" => {
                            self.flush_pending(blocks, pending);
                            blocks.push(json!({
                                "type": "divider",
                                "id": self.alloc.next_block_id()
                            }));
                        }
                        "pre" => {
                            self.flush_pending(blocks, pending);
                            let text = e
                                .plain_text()
                                .replace("\r\n", "\n")
                                .trim_end_matches('\n')
                                .to_string();
                            let content = if text.is_empty() {
                                vec![]
                            } else {
                                vec![json!({ "type": "text", "text": text })]
                            };
                            blocks.push(json!({
                                "type": "codeBlock",
                                "id": self.alloc.next_block_id(),
                                "attrs": {},
                                "content": content
                            }));
                        }
                        "ul" | "ol" => {
                            self.flush_pending(blocks, pending);
                            let is_ol = e.name == "ol";
                            let mut items = Vec::new();
                            for li in e.children_named("li") {
                                self.audit_event_attrs(li);
                                let mut inner = Vec::new();
                                let mut p = Vec::new();
                                self.convert_block_children(&li.children, &mut inner, &mut p);
                                self.flush_pending(&mut inner, &mut p);
                                if inner.is_empty() {
                                    inner.push(self.empty_paragraph());
                                }
                                items.push(json!({
                                    "type": "listItem",
                                    "id": self.alloc.next_block_id(),
                                    "content": inner
                                }));
                            }
                            if !items.is_empty() {
                                if is_ol {
                                    let start = e
                                        .attr("start")
                                        .trim()
                                        .parse::<i64>()
                                        .ok()
                                        .filter(|s| *s >= 1)
                                        .unwrap_or(1);
                                    blocks.push(json!({
                                        "type": "orderedList",
                                        "id": self.alloc.next_block_id(),
                                        "attrs": { "start": start },
                                        "content": items
                                    }));
                                } else {
                                    blocks.push(json!({
                                        "type": "bulletList",
                                        "id": self.alloc.next_block_id(),
                                        "content": items
                                    }));
                                }
                            }
                        }
                        "ac:task-list" => {
                            self.flush_pending(blocks, pending);
                            let mut items = Vec::new();
                            for task in e.children_named("ac:task") {
                                let checked = task
                                    .child("ac:task-status")
                                    .map(|s| s.plain_text().trim().eq_ignore_ascii_case("complete"))
                                    .unwrap_or(false);
                                let mut inlines = Vec::new();
                                if let Some(tb) = task.child("ac:task-body") {
                                    self.collect_inlines_children(
                                        &tb.children,
                                        &InlineState::default(),
                                        &mut inlines,
                                    );
                                }
                                let p = json!({
                                    "type": "paragraph",
                                    "id": self.alloc.next_block_id(),
                                    "content": coalesce_inlines(inlines)
                                });
                                items.push(json!({
                                    "type": "taskItem",
                                    "id": self.alloc.next_block_id(),
                                    "attrs": { "checked": checked },
                                    "content": [p]
                                }));
                            }
                            if !items.is_empty() {
                                blocks.push(json!({
                                    "type": "taskList",
                                    "id": self.alloc.next_block_id(),
                                    "content": items
                                }));
                            }
                        }
                        "table" => {
                            self.flush_pending(blocks, pending);
                            let mut rows = Vec::new();
                            self.collect_table_rows(e, &mut rows);
                            if !rows.is_empty() {
                                blocks.push(json!({
                                    "type": "table",
                                    "id": self.alloc.next_block_id(),
                                    "content": rows
                                }));
                            }
                        }
                        "ac:structured-macro" => {
                            let mname = e.attr("ac:name").to_ascii_lowercase();
                            if mname == "status" {
                                self.collect_status_inline(e, &InlineState::default(), pending);
                            } else {
                                self.flush_pending(blocks, pending);
                                self.convert_macro(e, blocks);
                            }
                        }
                        "ac:layout" => {
                            self.flush_pending(blocks, pending);
                            self.convert_layout(e, blocks);
                        }
                        "ac:image" => {
                            self.flush_pending(blocks, pending);
                            if let Some(img_blk) = self.convert_ac_image(e) {
                                blocks.push(img_blk);
                            }
                        }
                        "img" => {
                            self.flush_pending(blocks, pending);
                            if let Some(img_blk) = self.convert_html_img(e) {
                                blocks.push(img_blk);
                            }
                        }
                        _ => {
                            self.collect_inlines_elem(e, &InlineState::default(), pending);
                        }
                    }
                }
            }
        }
    }

    fn convert_mixed_paragraph(&mut self, p: &CElem, blocks: &mut Vec<Value>) {
        let mut attrs = Map::new();
        apply_block_style_attrs(p.attr("style"), &mut attrs);
        let mut inlines = Vec::new();
        let mut produced = false;

        let flush_para = |this: &mut Self,
                          inlines: &mut Vec<Value>,
                          blocks: &mut Vec<Value>,
                          attrs: &Map<String, Value>| {
            let coalesced = coalesce_inlines(std::mem::take(inlines));
            if !coalesced.is_empty() {
                let mut node = json!({
                    "type": "paragraph",
                    "id": this.alloc.next_block_id(),
                    "content": coalesced
                });
                if !attrs.is_empty() {
                    node.as_object_mut()
                        .expect("object")
                        .insert("attrs".to_string(), Value::Object(attrs.clone()));
                }
                blocks.push(node);
                return true;
            }
            false
        };

        for ch in &p.children {
            match ch {
                CNode::Text(t) => {
                    if !t.is_empty() {
                        inlines.push(json!({ "type": "text", "text": t }));
                    }
                }
                CNode::Elem(e) => {
                    self.audit_event_attrs(e);
                    match e.name.as_str() {
                        "ac:image" => {
                            flush_para(self, &mut inlines, blocks, &attrs);
                            if let Some(b) = self.convert_ac_image(e) {
                                blocks.push(b);
                                produced = true;
                            }
                        }
                        "img" => {
                            flush_para(self, &mut inlines, blocks, &attrs);
                            if let Some(b) = self.convert_html_img(e) {
                                blocks.push(b);
                                produced = true;
                            }
                        }
                        "table" => {
                            flush_para(self, &mut inlines, blocks, &attrs);
                            let mut rows = Vec::new();
                            self.collect_table_rows(e, &mut rows);
                            if !rows.is_empty() {
                                blocks.push(json!({
                                    "type": "table",
                                    "id": self.alloc.next_block_id(),
                                    "content": rows
                                }));
                                produced = true;
                            }
                        }
                        "ac:structured-macro"
                            if !e.attr("ac:name").eq_ignore_ascii_case("status") =>
                        {
                            flush_para(self, &mut inlines, blocks, &attrs);
                            self.convert_macro(e, blocks);
                            produced = true;
                        }
                        _ => {
                            self.collect_inlines_elem(e, &InlineState::default(), &mut inlines);
                        }
                    }
                }
            }
        }
        let coalesced = coalesce_inlines(inlines);
        if !coalesced.is_empty() || !produced {
            let mut node = json!({
                "type": "paragraph",
                "id": self.alloc.next_block_id(),
                "content": coalesced
            });
            if !attrs.is_empty() {
                node.as_object_mut()
                    .expect("object")
                    .insert("attrs".to_string(), Value::Object(attrs));
            }
            blocks.push(node);
        }
    }

    fn collect_table_rows(&mut self, el: &CElem, rows: &mut Vec<Value>) {
        for ch in &el.children {
            if let CNode::Elem(child) = ch {
                self.audit_event_attrs(child);
                match child.name.as_str() {
                    "thead" | "tbody" | "tfoot" => self.collect_table_rows(child, rows),
                    "tr" => {
                        let mut cells = Vec::new();
                        for cell_node in &child.children {
                            if let CNode::Elem(ce) = cell_node
                                && matches!(ce.name.as_str(), "th" | "td")
                            {
                                self.audit_event_attrs(ce);
                                let mut c_blocks = Vec::new();
                                let mut c_pending = Vec::new();
                                self.convert_block_children(
                                    &ce.children,
                                    &mut c_blocks,
                                    &mut c_pending,
                                );
                                self.flush_pending(&mut c_blocks, &mut c_pending);
                                if c_blocks.is_empty() {
                                    c_blocks.push(self.empty_paragraph());
                                }
                                let mut attrs = Map::new();
                                if let Ok(cs) = ce.attr("colspan").trim().parse::<i64>()
                                    && (2..=1000).contains(&cs)
                                {
                                    attrs.insert("colspan".to_string(), json!(cs));
                                }
                                if let Ok(rs) = ce.attr("rowspan").trim().parse::<i64>()
                                    && (2..=1000).contains(&rs)
                                {
                                    attrs.insert("rowspan".to_string(), json!(rs));
                                }
                                apply_cell_style_attrs(ce, &mut attrs);
                                let typ = if ce.name == "th" {
                                    "tableHeader"
                                } else {
                                    "tableCell"
                                };
                                let mut cell = json!({
                                    "type": typ,
                                    "id": self.alloc.next_block_id(),
                                    "content": c_blocks
                                });
                                if !attrs.is_empty() {
                                    cell.as_object_mut()
                                        .expect("object")
                                        .insert("attrs".to_string(), Value::Object(attrs));
                                }
                                cells.push(cell);
                            }
                        }
                        if !cells.is_empty() {
                            rows.push(json!({
                                "type": "tableRow",
                                "id": self.alloc.next_block_id(),
                                "content": cells
                            }));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn convert_macro(&mut self, el: &CElem, blocks: &mut Vec<Value>) {
        let name = el.attr("ac:name").to_ascii_lowercase();
        let params = macro_params(el);
        match name.as_str() {
            "code" => {
                let code_raw = el
                    .child("ac:plain-text-body")
                    .or_else(|| el.child("ac:rich-text-body"))
                    .map(|b| b.plain_text().replace("\r\n", "\n"))
                    .unwrap_or_default();
                let mut attrs = Map::new();
                if let Some(lang) = params.get("language") {
                    let l = lang.trim();
                    if is_valid_kdoc_code_language(l) {
                        attrs.insert("language".to_string(), Value::String(l.to_string()));
                    }
                }
                if let Some(title) = params.get("title") {
                    let t = truncate_chars(title.trim(), MAX_IMPORT_TITLE_RUNES);
                    if !t.is_empty() {
                        attrs.insert("title".to_string(), Value::String(t));
                    }
                }
                if params.get("collapse").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                    attrs.insert("collapsed".to_string(), Value::Bool(true));
                }
                if params.get("linenumbers").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
                    attrs.insert("showLineNumbers".to_string(), Value::Bool(true));
                }
                let content = if code_raw.is_empty() {
                    vec![]
                } else {
                    vec![json!({ "type": "text", "text": code_raw })]
                };
                blocks.push(json!({
                    "type": "codeBlock",
                    "id": self.alloc.next_block_id(),
                    "attrs": attrs,
                    "content": content
                }));
            }
            "info" | "note" | "tip" | "warning" | "panel" => {
                let kind = match name.as_str() {
                    "note" | "warning" => "warning",
                    "tip" => "tip",
                    _ => "info",
                };
                let mut inner = Vec::new();
                if let Some(title) = params.get("title").map(|s| s.trim()).filter(|s| !s.is_empty())
                {
                    inner.push(json!({
                        "type": "paragraph",
                        "id": self.alloc.next_block_id(),
                        "content": [{ "type": "text", "text": title, "marks": [{ "type": "bold" }] }]
                    }));
                }
                if let Some(rb) = el.child("ac:rich-text-body") {
                    let mut p = Vec::new();
                    self.convert_block_children(&rb.children, &mut inner, &mut p);
                    self.flush_pending(&mut inner, &mut p);
                }
                if inner.is_empty() {
                    inner.push(self.empty_paragraph());
                }
                blocks.push(json!({
                    "type": "callout",
                    "id": self.alloc.next_block_id(),
                    "attrs": { "kind": kind },
                    "content": inner
                }));
            }
            "expand" => {
                let summary = params
                    .get("title")
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Details");
                let mut inner = Vec::new();
                if let Some(rb) = el.child("ac:rich-text-body") {
                    let mut p = Vec::new();
                    self.convert_block_children(&rb.children, &mut inner, &mut p);
                    self.flush_pending(&mut inner, &mut p);
                }
                if inner.is_empty() {
                    inner.push(self.empty_paragraph());
                }
                blocks.push(json!({
                    "type": "details",
                    "id": self.alloc.next_block_id(),
                    "attrs": { "summary": summary },
                    "content": inner
                }));
            }
            "toc" => {
                self.warn(
                    ImportWarningCode::MacroIgnored,
                    "Confluence toc macro ignored",
                );
            }
            other => {
                self.warn(
                    ImportWarningCode::MacroIgnored,
                    &format!("unsupported Confluence macro {other:?} degraded"),
                );
                if let Some(rb) = el.child("ac:rich-text-body") {
                    let mut p = Vec::new();
                    self.convert_block_children(&rb.children, blocks, &mut p);
                    self.flush_pending(blocks, &mut p);
                } else if let Some(pb) = el.child("ac:plain-text-body") {
                    let text = pb.plain_text();
                    if !text.trim().is_empty() {
                        blocks.push(json!({
                            "type": "paragraph",
                            "id": self.alloc.next_block_id(),
                            "content": [{ "type": "text", "text": text }]
                        }));
                    }
                }
            }
        }
    }

    fn convert_layout(&mut self, el: &CElem, blocks: &mut Vec<Value>) {
        for sec in el.children_named("ac:layout-section") {
            let cells: Vec<&CElem> = sec.children_named("ac:layout-cell").collect();
            if cells.is_empty() {
                continue;
            }
            if cells.len() == 1 {
                let mut p = Vec::new();
                self.convert_block_children(&cells[0].children, blocks, &mut p);
                self.flush_pending(blocks, &mut p);
                continue;
            }
            if cells.len() > 6 {
                self.warn(
                    ImportWarningCode::TableMergedCellsFlattened,
                    "Confluence layout with >6 columns flattened sequentially",
                );
                for cell in cells {
                    let mut p = Vec::new();
                    self.convert_block_children(&cell.children, blocks, &mut p);
                    self.flush_pending(blocks, &mut p);
                }
                continue;
            }
            let mut cols = Vec::with_capacity(cells.len());
            for cell in cells {
                let mut inner = Vec::new();
                let mut p = Vec::new();
                self.convert_block_children(&cell.children, &mut inner, &mut p);
                self.flush_pending(&mut inner, &mut p);
                if inner.is_empty() {
                    inner.push(self.empty_paragraph());
                }
                cols.push(json!({
                    "type": "column",
                    "id": self.alloc.next_block_id(),
                    "content": inner
                }));
            }
            blocks.push(json!({
                "type": "columns",
                "id": self.alloc.next_block_id(),
                "content": cols
            }));
        }
    }

    fn convert_ac_image(&mut self, el: &CElem) -> Option<Value> {
        let alt = el.attr("ac:alt").trim();
        let mut attrs = Map::new();
        if let Ok(w) = el.attr("ac:width").trim().parse::<i64>()
            && (1..=2000).contains(&w)
        {
            attrs.insert("width".to_string(), json!(w));
        }
        if let Ok(h) = el.attr("ac:height").trim().parse::<i64>()
            && (1..=2000).contains(&h)
        {
            attrs.insert("height".to_string(), json!(h));
        }
        let align = el.attr("ac:align").trim();
        if matches!(align, "left" | "center" | "right") {
            attrs.insert("align".to_string(), Value::String(align.to_string()));
        }

        if let Some(att) = el.child("ri:attachment") {
            let fname = att.attr("ri:filename").trim();
            if fname.is_empty() {
                return None;
            }
            let key = ("local".to_string(), fname.to_string());
            let asset_id = if let Some(existing) = self.seen_images.get(&key) {
                existing.clone()
            } else if let Some(res) = self.opts.resolve_attachment.and_then(|cb| cb(fname)) {
                let id = if is_valid_kdoc_id(&res.asset_id) {
                    res.asset_id.clone()
                } else {
                    deterministic_placeholder_asset_id(ImportImageKind::Local, fname)
                };
                let media_type = if !res.media_type.trim().is_empty() {
                    res.media_type.clone()
                } else {
                    sniff_import_image_media_type(&res.data, fname)
                        .unwrap_or("image/png")
                        .to_string()
                };
                self.images.push(ImportImageRef {
                    kind: ImportImageKind::Local,
                    source_ref: fname.to_string(),
                    placeholder_asset_id: id.clone(),
                    alt_text: if !alt.is_empty() {
                        alt.to_string()
                    } else {
                        res.alt_text.clone()
                    },
                    media_type,
                    byte_size: Some(res.data.len()),
                    resolved_asset_id: res.asset_id,
                });
                self.image_bytes.insert(id.clone(), res.data);
                self.seen_images.insert(key, id.clone());
                id
            } else {
                let id = deterministic_placeholder_asset_id(ImportImageKind::Local, fname);
                self.warn(
                    ImportWarningCode::ImageUnavailable,
                    &format!("Confluence attachment {fname:?} could not be resolved"),
                );
                self.images.push(ImportImageRef {
                    kind: ImportImageKind::Local,
                    source_ref: fname.to_string(),
                    placeholder_asset_id: id.clone(),
                    alt_text: alt.to_string(),
                    media_type: String::new(),
                    byte_size: None,
                    resolved_asset_id: String::new(),
                });
                self.seen_images.insert(key, id.clone());
                id
            };
            attrs.insert("assetId".to_string(), Value::String(asset_id));
            if !alt.is_empty() {
                attrs.insert("altText".to_string(), Value::String(alt.to_string()));
            }
            return Some(json!({
                "type": "image",
                "id": self.alloc.next_block_id(),
                "attrs": attrs
            }));
        }

        if let Some(url_el) = el.child("ri:url") {
            let src = url_el.attr("ri:value").trim();
            return self.convert_external_image(src, alt, attrs);
        }
        None
    }

    fn convert_html_img(&mut self, el: &CElem) -> Option<Value> {
        let src = el.attr("src").trim();
        let alt = el.attr("alt").trim();
        let mut attrs = Map::new();
        if let Ok(w) = el.attr("width").trim().parse::<i64>()
            && (1..=2000).contains(&w)
        {
            attrs.insert("width".to_string(), json!(w));
        }
        if let Ok(h) = el.attr("height").trim().parse::<i64>()
            && (1..=2000).contains(&h)
        {
            attrs.insert("height".to_string(), json!(h));
        }
        self.convert_external_image(src, alt, attrs)
    }

    fn convert_external_image(
        &mut self,
        src: &str,
        alt: &str,
        mut attrs: Map<String, Value>,
    ) -> Option<Value> {
        let lower = src.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://"))
            || !is_safe_kdoc_link_href(src)
        {
            self.warn(
                ImportWarningCode::HtmlStripped,
                &format!("unsafe image source blocked: {src:?}"),
            );
            return None;
        }
        let key = ("external".to_string(), src.to_string());
        let id = if let Some(existing) = self.seen_images.get(&key) {
            existing.clone()
        } else {
            let id = deterministic_placeholder_asset_id(ImportImageKind::External, src);
            self.warn(
                ImportWarningCode::ExternalImageSkipped,
                &format!("external image skipped: {src}"),
            );
            self.images.push(ImportImageRef {
                kind: ImportImageKind::External,
                source_ref: src.to_string(),
                placeholder_asset_id: id.clone(),
                alt_text: alt.to_string(),
                media_type: String::new(),
                byte_size: None,
                resolved_asset_id: String::new(),
            });
            self.seen_images.insert(key, id.clone());
            id
        };
        attrs.insert("assetId".to_string(), Value::String(id));
        if !alt.is_empty() {
            attrs.insert("altText".to_string(), Value::String(alt.to_string()));
        }
        Some(json!({
            "type": "image",
            "id": self.alloc.next_block_id(),
            "attrs": attrs
        }))
    }

    fn collect_inlines_children(
        &mut self,
        children: &[CNode],
        st: &InlineState,
        out: &mut Vec<Value>,
    ) {
        for ch in children {
            match ch {
                CNode::Text(t) => {
                    if !t.is_empty() {
                        out.push(build_text_node(t, st));
                    }
                }
                CNode::Elem(e) => self.collect_inlines_elem(e, st, out),
            }
        }
    }

    fn collect_inlines_elem(&mut self, e: &CElem, parent: &InlineState, out: &mut Vec<Value>) {
        self.audit_event_attrs(e);
        let mut st = parent.clone();
        match e.name.as_str() {
            "script" | "style" | "iframe" | "object" | "embed" => {
                self.warn(
                    ImportWarningCode::HtmlStripped,
                    &format!("stripped unsafe inline element <{}>", e.name),
                );
                return;
            }
            "br" => {
                out.push(json!({ "type": "hardBreak" }));
                return;
            }
            "strong" | "b" => st.bold = true,
            "em" | "i" => st.italic = true,
            "u" | "ins" => st.underline = true,
            "s" | "del" | "strike" => st.strike = true,
            "code" => st.code = true,
            "sub" => st.sub = true,
            "sup" => st.sup = true,
            "span" => apply_inline_style(e.attr("style"), &mut st),
            "a" => {
                let href = e.attr("href").trim();
                if is_safe_kdoc_link_href(href) {
                    st.link_href = Some(href.to_string());
                    self.link_stats.external += 1;
                } else if !href.is_empty() {
                    self.warn(
                        ImportWarningCode::HtmlStripped,
                        &format!("stripped unsafe link href {href:?}"),
                    );
                }
            }
            "ac:structured-macro" => {
                if e.attr("ac:name").eq_ignore_ascii_case("status") {
                    self.collect_status_inline(e, &st, out);
                } else {
                    self.warn(
                        ImportWarningCode::MacroIgnored,
                        &format!("inline macro {:?} ignored", e.attr("ac:name")),
                    );
                }
                return;
            }
            "ac:link" => {
                if let Some(u) = e.child("ri:user") {
                    let uid = ["ri:account-id", "ri:userkey", "ri:username"]
                        .iter()
                        .map(|k| u.attr(k).trim())
                        .find(|s| !s.is_empty())
                        .unwrap_or("");
                    if !uid.is_empty() && is_valid_kdoc_id(uid) {
                        out.push(json!({ "type": "mention", "attrs": { "userId": uid } }));
                    } else {
                        self.warn(
                            ImportWarningCode::UnresolvedMention,
                            "Confluence ri:user could not be resolved to valid KDoc userId",
                        );
                        out.push(build_text_node("@user", &st));
                    }
                    return;
                }
                if let Some(pg) = e.child("ri:page") {
                    let space_key = pg.attr("ri:space-key").trim();
                    let title = pg.attr("ri:content-title").trim();
                    let link_text = e
                        .child("ac:plain-text-link-body")
                        .or_else(|| e.child("ac:link-body"))
                        .map(|n| n.plain_text())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| title.to_string());
                    if link_text.trim().is_empty() {
                        return;
                    }
                    self.link_stats.relative_total += 1;
                    if let Some((doc_id, blk_id)) = self
                        .opts
                        .resolve_page_link
                        .and_then(|cb| cb(space_key, title))
                        && is_valid_kdoc_id(&doc_id)
                    {
                        self.link_stats.resolved += 1;
                        let mut dl_attrs = Map::new();
                        dl_attrs.insert(
                            "occurrenceId".to_string(),
                            Value::String(self.alloc.next_occurrence_id()),
                        );
                        dl_attrs.insert("documentId".to_string(), Value::String(doc_id));
                        if !blk_id.is_empty() && is_valid_kdoc_id(&blk_id) {
                            dl_attrs.insert("blockId".to_string(), Value::String(blk_id));
                        }
                        let mut node = build_text_node(&link_text, &st);
                        let marks = node
                            .as_object_mut()
                            .expect("obj")
                            .entry("marks")
                            .or_insert_with(|| Value::Array(Vec::new()))
                            .as_array_mut()
                            .expect("array");
                        marks.retain(|m| m.get("type").and_then(Value::as_str) != Some("link"));
                        marks.push(json!({ "type": "documentLink", "attrs": dl_attrs }));
                        out.push(node);
                    } else {
                        self.link_stats.unresolved += 1;
                        self.warn(
                            ImportWarningCode::LinkTargetUnresolved,
                            &format!("unresolved Confluence page link {space_key}:{title}"),
                        );
                        out.push(build_text_node(&link_text, &st));
                    }
                    return;
                }
            }
            _ => {}
        }
        self.collect_inlines_children(&e.children, &st, out);
    }

    fn collect_status_inline(&mut self, el: &CElem, parent: &InlineState, out: &mut Vec<Value>) {
        let params = macro_params(el);
        let Some(title) = params.get("title").map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return;
        };
        let mut st = parent.clone();
        st.bold = true;
        let bg = match params
            .get("colour")
            .or_else(|| params.get("color"))
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("green") => "#d1fae5",
            Some("yellow") => "#fef3c7",
            Some("red") => "#fee2e2",
            _ => "#dbeafe",
        };
        st.bg_color = Some(bg.to_string());
        out.push(build_text_node(title, &st));
    }

    fn empty_paragraph(&mut self) -> Value {
        json!({
            "type": "paragraph",
            "id": self.alloc.next_block_id(),
            "content": []
        })
    }
}

fn macro_params(el: &CElem) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for p in el.children_named("ac:parameter") {
        let key = p.attr("ac:name").trim().to_ascii_lowercase();
        if !key.is_empty() {
            map.insert(key, p.plain_text());
        }
    }
    map
}

fn build_text_node(text: &str, st: &InlineState) -> Value {
    let mut marks = Vec::new();
    if st.code {
        marks.push(json!({ "type": "code" }));
    }
    if st.bold {
        marks.push(json!({ "type": "bold" }));
    }
    if st.italic {
        marks.push(json!({ "type": "italic" }));
    }
    if st.underline {
        marks.push(json!({ "type": "underline" }));
    }
    if st.strike {
        marks.push(json!({ "type": "strike" }));
    }
    if st.sub {
        marks.push(json!({ "type": "sub" }));
    } else if st.sup {
        marks.push(json!({ "type": "sup" }));
    }
    if let Some(bg) = &st.bg_color {
        marks.push(json!({ "type": "highlight", "attrs": { "color": bg } }));
    }
    if st.color.is_some() || st.font_size.is_some() {
        let mut attrs = Map::new();
        if let Some(col) = &st.color {
            attrs.insert("color".to_string(), Value::String(col.clone()));
        }
        if let Some(sz) = st.font_size {
            attrs.insert("fontSize".to_string(), json!(sz));
        }
        marks.push(json!({ "type": "textStyle", "attrs": attrs }));
    }
    if let Some(href) = &st.link_href {
        marks.push(json!({ "type": "link", "attrs": { "href": href } }));
    }
    if marks.is_empty() {
        json!({ "type": "text", "text": text })
    } else {
        json!({ "type": "text", "text": text, "marks": marks })
    }
}

fn coalesce_inlines(inlines: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(inlines.len());
    for node in inlines {
        if node.get("type").and_then(Value::as_str) == Some("text") {
            let text = node.get("text").and_then(Value::as_str).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            if let Some(last) = out.last_mut()
                && last.get("type").and_then(Value::as_str) == Some("text")
                && last.get("marks") == node.get("marks")
            {
                let mut merged = last
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                merged.push_str(text);
                last.as_object_mut()
                    .expect("object")
                    .insert("text".to_string(), Value::String(merged));
                continue;
            }
        }
        out.push(node);
    }
    out
}

fn apply_block_style_attrs(style: &str, attrs: &mut Map<String, Value>) {
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let prop = k.trim().to_ascii_lowercase();
        let val = v.trim().to_ascii_lowercase();
        match prop.as_str() {
            "text-align" if matches!(val.as_str(), "left" | "center" | "right" | "justify") => {
                attrs.insert("align".to_string(), Value::String(val));
            }
            "margin-left" | "padding-left" => {
                if let Some(num) = val.strip_suffix("px")
                    && let Ok(px) = num.trim().parse::<f64>()
                    && px >= 20.0
                {
                    let indent = (px / 30.0).round().clamp(1.0, 6.0) as i64;
                    attrs.insert("indent".to_string(), json!(indent));
                }
            }
            _ => {}
        }
    }
}

fn apply_cell_style_attrs(ce: &CElem, attrs: &mut Map<String, Value>) {
    let mut style_align = false;
    for decl in ce.attr("style").split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let prop = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match prop.as_str() {
            "text-align" => {
                let lower = val.to_ascii_lowercase();
                if matches!(lower.as_str(), "left" | "center" | "right") {
                    attrs.insert("align".to_string(), Value::String(lower));
                    style_align = true;
                }
            }
            "background-color" | "background" => {
                if let Some(hex) = parse_css_color(val) {
                    attrs.insert("backgroundColor".to_string(), Value::String(hex));
                }
            }
            _ => {}
        }
    }
    if !style_align {
        let align = ce.attr("align").trim().to_ascii_lowercase();
        if matches!(align.as_str(), "left" | "center" | "right") {
            attrs.insert("align".to_string(), Value::String(align));
        }
    }
    let hl = ce.attr("data-highlight-colour").trim();
    if let Some(hex) = parse_css_color(hl) {
        attrs.insert("backgroundColor".to_string(), Value::String(hex));
    }
}

fn apply_inline_style(style: &str, st: &mut InlineState) {
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let prop = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match prop.as_str() {
            "color" => {
                if let Some(hex) = parse_css_color(val) {
                    st.color = Some(hex);
                }
            }
            "background-color" => {
                if let Some(hex) = parse_css_color(val) {
                    st.bg_color = Some(hex);
                }
            }
            "font-size" => {
                if let Some(num) = val.to_ascii_lowercase().strip_suffix("px")
                    && let Ok(f) = num.trim().parse::<f64>()
                {
                    let px = f.round() as i64;
                    if (10..=72).contains(&px) {
                        st.font_size = Some(px);
                    }
                }
            }
            "text-decoration" => {
                let lower = val.to_ascii_lowercase();
                if lower.contains("underline") {
                    st.underline = true;
                }
                if lower.contains("line-through") {
                    st.strike = true;
                }
            }
            _ => {}
        }
    }
}

fn parse_css_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Some(hex) = trimmed.strip_prefix('#') {
        let expanded = if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let b = hex.as_bytes();
            format!(
                "#{}{}{}{}{}{}",
                b[0] as char, b[0] as char, b[1] as char, b[1] as char, b[2] as char, b[2] as char
            )
        } else {
            format!("#{hex}")
        };
        return is_valid_kdoc_hex6(&expanded).then_some(expanded);
    }
    if let Some(inner) = trimmed.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() == 3
            && let (Ok(r), Ok(g), Ok(b)) = (
                parts[0].trim().parse::<u8>(),
                parts[1].trim().parse::<u8>(),
                parts[2].trim().parse::<u8>(),
            )
        {
            return Some(format!("#{r:02x}{g:02x}{b:02x}"));
        }
    }
    None
}

fn extract_first_h1(body: &Value) -> String {
    let Some(first) = body
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
    else {
        return String::new();
    };
    if first.get("type").and_then(Value::as_str) != Some("heading")
        || first
            .get("attrs")
            .and_then(|a| a.get("level"))
            .and_then(Value::as_i64)
            != Some(1)
    {
        return String::new();
    }
    let mut text = String::new();
    if let Some(inlines) = first.get("content").and_then(Value::as_array) {
        for n in inlines {
            if let Some(t) = n.get("text").and_then(Value::as_str) {
                text.push_str(t);
            }
        }
    }
    text.trim().to_string()
}
