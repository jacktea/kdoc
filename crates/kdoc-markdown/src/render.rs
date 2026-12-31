//! Standalone deterministic KDoc V1 -> Markdown serializer mirroring
//! `transfer/markdown/export.go` (without `ExportBundle` / host resolver).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use kdoc_core::{Validator, Verdict};

use crate::heading_numbering::{HeadingTracker, heading_numbering_config};
use crate::types::{MarkdownError, github_heading_slug, is_valid_kdoc_id};

/// Options controlling standalone KDoc -> Markdown rendering.
#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    pub include_block_ids: bool,
    pub block_id_filter: Vec<String>,
    pub use_kdoc_uris: bool,
    pub prepend_title_if_missing: bool,
    pub include_drawing_metadata: bool,
    pub title: Option<String>,
}

fn html_tag_like_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<([A-Za-z!/][^\s>]*)").unwrap())
}

pub(crate) fn mark_order(mark_type: &str) -> u8 {
    match mark_type {
        "code" => 1,
        "bold" | "strong" => 2,
        "italic" | "em" => 3,
        "strike" => 4,
        "underline" => 5,
        "highlight" => 6,
        "textStyle" => 7,
        "link" => 8,
        "documentLink" => 9,
        _ => 99,
    }
}

pub(crate) fn callout_alert_tag(kind: &str) -> &'static str {
    match kind {
        "info" => "NOTE",
        "tip" => "TIP",
        "warning" => "WARNING",
        "danger" => "CAUTION",
        _ => "NOTE",
    }
}

/// Serializes a standalone KDoc V1 document into deterministic GFM Markdown.
/// An empty `content` array yields `Ok("")`.
pub fn render_kdoc(doc: &Value, opts: &RenderOptions) -> Result<String, MarkdownError> {
    let Some(map) = doc.as_object() else {
        return Err(MarkdownError::InvalidKDoc(
            "document must be a JSON object".to_string(),
        ));
    };
    if map.contains_key("schema") {
        let res = Validator::formal().validate_integrity(doc);
        if res.verdict != Verdict::Valid {
            let msg = res
                .issues
                .first()
                .map(|iss| format!("{} ({}: {})", iss.path, iss.code, iss.message))
                .unwrap_or_else(|| "integrity validation failed".to_string());
            return Err(MarkdownError::InvalidKDoc(msg));
        }
    }
    let Some(blocks) = map.get("content").and_then(Value::as_array) else {
        return Ok(String::new());
    };
    if blocks.is_empty() {
        return Ok(String::new());
    }

    let mut heading_anchors = HashMap::new();
    collect_heading_anchors(blocks, &mut heading_anchors);

    let filter_set: HashSet<String> = opts
        .block_id_filter
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let mut ctx = RenderCtx {
        opts,
        filter_set,
        heading_anchors,
        heading_tracker: HeadingTracker::new(),
        in_table_cell: false,
    };

    let body = ctx.render_root_blocks(blocks);
    if ctx.filter_set.is_empty()
        && opts.prepend_title_if_missing
        && let Some(title) = opts.title.as_deref().filter(|t| !t.is_empty())
        && !starts_with_h1(blocks)
    {
        let title_line = format!("# {}", escape_inline_plain(title));
        return if body.is_empty() {
            Ok(format!("{title_line}\n"))
        } else {
            Ok(format!("{title_line}\n\n{body}\n"))
        };
    }
    if body.is_empty() {
        Ok(String::new())
    } else {
        Ok(format!("{body}\n"))
    }
}

/// Serializes a standalone KDoc V1 document with `<!-- id=... -->` anchors
/// and canonical `kdoc://doc|asset` URIs enabled.
pub fn render_annotated_markdown(
    doc: &Value,
    opts: &RenderOptions,
) -> Result<String, MarkdownError> {
    let mut annotated = opts.clone();
    annotated.include_block_ids = true;
    annotated.use_kdoc_uris = true;
    render_kdoc(doc, &annotated)
}

fn starts_with_h1(blocks: &[Value]) -> bool {
    let Some(first) = blocks.first().and_then(Value::as_object) else {
        return false;
    };
    if first.get("type").and_then(Value::as_str) != Some("heading") {
        return false;
    }
    int_attr(block_attrs(first), "level", 2) == 1
}

fn collect_heading_anchors(blocks: &[Value], out: &mut HashMap<String, String>) {
    for raw in blocks {
        let Some(blk) = raw.as_object() else {
            continue;
        };
        let typ = blk.get("type").and_then(Value::as_str).unwrap_or("");
        if typ == "heading" {
            if let Some(id) = blk
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let inlines = block_content(blk);
                out.insert(id.to_string(), plain_text_from_inlines(inlines));
            }
            continue;
        }
        if matches!(typ, "paragraph" | "codeBlock") {
            continue;
        }
        let children = block_content(blk);
        if !children.is_empty() {
            collect_heading_anchors(children, out);
        }
    }
}

fn plain_text_from_inlines(inlines: &[Value]) -> String {
    let mut out = String::new();
    for raw in inlines {
        let Some(inl) = raw.as_object() else {
            continue;
        };
        match inl.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = inl.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            Some("hardBreak") => out.push(' '),
            Some("mention") => {
                out.push('@');
                let name = inl
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("userId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                out.push_str(name);
            }
            Some("inlineMath") => {
                if let Some(l) = inl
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

struct RenderCtx<'a> {
    opts: &'a RenderOptions,
    filter_set: HashSet<String>,
    heading_anchors: HashMap<String, String>,
    heading_tracker: HeadingTracker,
    in_table_cell: bool,
}

impl RenderCtx<'_> {
    fn render_root_blocks(&mut self, blocks: &[Value]) -> String {
        if self.filter_set.is_empty() {
            return self.render_blocks(blocks);
        }
        let mut parts = Vec::new();
        self.collect_filtered_blocks(blocks, &mut parts);
        parts.join("\n\n")
    }

    fn collect_filtered_blocks(&mut self, blocks: &[Value], parts: &mut Vec<String>) {
        for raw in blocks {
            let Some(blk) = raw.as_object() else {
                continue;
            };
            let id = blk.get("id").and_then(Value::as_str).unwrap_or("");
            if !id.is_empty() && self.filter_set.contains(id) {
                let rendered = self.render_block(blk);
                if !rendered.is_empty() {
                    parts.push(rendered);
                }
                continue;
            }
            let typ = blk.get("type").and_then(Value::as_str).unwrap_or("");
            if typ == "heading" {
                self.heading_tracker.next_for_block(blk);
                continue;
            }
            if matches!(typ, "paragraph" | "codeBlock") {
                continue;
            }
            let children = block_content(blk);
            if !children.is_empty() {
                self.collect_filtered_blocks(children, parts);
            }
        }
    }

    fn render_blocks(&mut self, blocks: &[Value]) -> String {
        if blocks.is_empty() {
            return String::new();
        }
        let mut parts = Vec::with_capacity(blocks.len());
        for raw in blocks {
            let Some(blk) = raw.as_object() else {
                continue;
            };
            let rendered = self.render_block(blk);
            if !rendered.is_empty() {
                parts.push(rendered);
            }
        }
        parts.join("\n\n")
    }

    fn render_block(&mut self, blk: &Map<String, Value>) -> String {
        let typ = blk.get("type").and_then(Value::as_str).unwrap_or("");
        let id = blk.get("id").and_then(Value::as_str).unwrap_or("");
        let attrs = block_attrs(blk);
        let content = block_content(blk);

        match typ {
            "heading" => {
                let num_label = self.heading_tracker.next_for_block(blk);
                let level = int_attr(attrs, "level", 2).clamp(1, 6) as usize;
                let text = self.render_inlines(content, false);
                let hashes = "#".repeat(level);
                if !num_label.is_empty() {
                    let (_, _, start) = heading_numbering_config(attrs);
                    let meta = match start {
                        Some(s) => json!({ "numbering": true, "numberingStart": s }),
                        None => json!({ "numbering": true }),
                    };
                    return format!(
                        "<!-- docfabric:heading {} -->\n{} {} {}{}",
                        serde_json::to_string(&meta).unwrap_or_else(|_| "{}".to_string()),
                        hashes,
                        num_label,
                        text,
                        self.block_id_suffix(id)
                    );
                }
                format!("{hashes} {text}{}", self.block_id_suffix(id))
            }
            "paragraph" => {
                let text = self.render_inlines(content, false);
                format!("{text}{}", self.block_id_suffix(id))
            }
            "blockquote" => {
                let inner = self.render_blocks(content);
                if inner.is_empty() {
                    format!("{}>", self.block_id_prefix(id))
                } else {
                    format!("{}{}", self.block_id_prefix(id), prefix_lines(&inner, "> "))
                }
            }
            "codeBlock" => {
                let raw_lang = attrs
                    .and_then(|a| a.get("language"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let lang = sanitize_fence_lang(raw_lang);
                let mut lines = Vec::new();
                for raw_inl in content {
                    if let Some(inl) = raw_inl.as_object()
                        && let Some(t) = inl.get("text").and_then(Value::as_str)
                        && !t.is_empty()
                    {
                        lines.push(t);
                    }
                }
                let code = lines.join("\n");
                let fence = code_fence_for(&code);
                format!(
                    "{}{fence}{lang}\n{code}\n{fence}",
                    self.block_id_prefix(id)
                )
            }
            "divider" => format!("{}---", self.block_id_prefix(id)),
            "bulletList" => {
                let mut lines = Vec::with_capacity(content.len());
                for item_val in content {
                    let Some(item) = item_val.as_object() else {
                        continue;
                    };
                    let body = self.render_blocks(block_content(item));
                    lines.push(indent_list_item_body(&body, "- ", "  "));
                }
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "orderedList" => {
                let start = int_attr(attrs, "start", 1).max(1);
                let mut lines = Vec::with_capacity(content.len());
                for (idx, item_val) in content.iter().enumerate() {
                    let Some(item) = item_val.as_object() else {
                        continue;
                    };
                    let marker = format!("{}. ", start + idx as i64);
                    let cont_indent = " ".repeat(marker.len());
                    let body = self.render_blocks(block_content(item));
                    lines.push(indent_list_item_body(&body, &marker, &cont_indent));
                }
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "taskList" => {
                let mut lines = Vec::with_capacity(content.len());
                for item_val in content {
                    let Some(item) = item_val.as_object() else {
                        continue;
                    };
                    let checked = block_attrs(item)
                        .and_then(|a| a.get("checked"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let marker = if checked { "- [x] " } else { "- [ ] " };
                    let body = self.render_blocks(block_content(item));
                    lines.push(indent_list_item_body(&body, marker, "  "));
                }
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "drawingBlock" => {
                let title = attrs
                    .and_then(|a| a.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !title.trim().is_empty() {
                    format!(
                        "{}[画板不可用: {}]",
                        self.block_id_prefix(id),
                        escape_bracket_text(title)
                    )
                } else {
                    format!("{}[画板不可用]", self.block_id_prefix(id))
                }
            }
            "image" => {
                let alt = attrs
                    .and_then(|a| a.get("altText"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if self.opts.use_kdoc_uris {
                    let asset_id = attrs
                        .and_then(|a| a.get("assetId"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if is_valid_kdoc_id(asset_id) {
                        return format!(
                            "{}![{}](kdoc://asset/{asset_id})",
                            self.block_id_prefix(id),
                            escape_bracket_text(alt)
                        );
                    }
                }
                let label = if alt.trim().is_empty() {
                    "图片不可用"
                } else {
                    alt
                };
                format!(
                    "{}[图片不可用: {}]",
                    self.block_id_prefix(id),
                    escape_bracket_text(label)
                )
            }
            "attachment" => format!("{}> **附件**: 附件不可用", self.block_id_prefix(id)),
            "table" => format!("{}{}", self.block_id_prefix(id), self.render_table(content)),
            "callout" => {
                let kind = attrs
                    .and_then(|a| a.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("info");
                let header = format!("> [!{}]", callout_alert_tag(kind));
                let inner = self.render_blocks(content);
                if inner.is_empty() {
                    return format!("{}{header}", self.block_id_prefix(id));
                }
                let first_type = content
                    .first()
                    .and_then(Value::as_object)
                    .and_then(|o| o.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !content.is_empty() && first_type != "paragraph" {
                    format!(
                        "{}{header}\n>\n{}",
                        self.block_id_prefix(id),
                        prefix_lines(&inner, "> ")
                    )
                } else {
                    format!(
                        "{}{header}\n{}",
                        self.block_id_prefix(id),
                        prefix_lines(&inner, "> ")
                    )
                }
            }
            "steps" => {
                let mut lines = Vec::with_capacity(content.len());
                for (idx, step_val) in content.iter().enumerate() {
                    let Some(step) = step_val.as_object() else {
                        continue;
                    };
                    let marker = format!("{}. ", idx + 1);
                    let cont_indent = " ".repeat(marker.len());
                    let mut body = self.render_blocks(block_content(step));
                    if body.is_empty() {
                        body = format!("**步骤 {}**", idx + 1);
                    }
                    lines.push(indent_list_item_body(&body, &marker, &cont_indent));
                }
                format!("{}{}", self.block_id_prefix(id), lines.join("\n\n"))
            }
            "tabs" => {
                let mut sections = Vec::with_capacity(content.len());
                for tab_val in content {
                    let Some(tab) = tab_val.as_object() else {
                        continue;
                    };
                    let raw_label = block_attrs(tab)
                        .and_then(|a| a.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let label = if raw_label.trim().is_empty() {
                        "Tab"
                    } else {
                        raw_label
                    };
                    let header = format!("#### [Tab: {}]", escape_inline_plain(label));
                    let body = self.render_blocks(block_content(tab));
                    if !body.is_empty() {
                        sections.push(format!("{header}\n\n{body}"));
                    } else {
                        sections.push(header);
                    }
                }
                format!("{}{}", self.block_id_prefix(id), sections.join("\n\n"))
            }
            "details" => {
                let raw_summary = attrs
                    .and_then(|a| a.get("summary"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let summary = if raw_summary.trim().is_empty() {
                    "详情"
                } else {
                    raw_summary
                };
                let header = format!("> **摘要**: {}", escape_inline_plain(summary));
                let body = self.render_blocks(content);
                if body.is_empty() {
                    format!("{}{header}", self.block_id_prefix(id))
                } else {
                    format!(
                        "{}{header}\n>\n{}",
                        self.block_id_prefix(id),
                        prefix_lines(&body, "> ")
                    )
                }
            }
            "snippetRef" => "> [引用片段不可用]".to_string(),
            "documentRef" => "> [引用内容不可用]".to_string(),
            "apiRef" => {
                let api_id = attrs
                    .and_then(|a| a.get("apiDefinitionId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let op_id = attrs
                    .and_then(|a| a.get("operationId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !op_id.is_empty() {
                    format!(
                        "{}> **API 引用**: `{}#{}`",
                        self.block_id_prefix(id),
                        escape_inline_code_text(api_id),
                        escape_inline_code_text(op_id)
                    )
                } else {
                    format!(
                        "{}> **API 引用**: `{}`",
                        self.block_id_prefix(id),
                        escape_inline_code_text(api_id)
                    )
                }
            }
            "embed" => {
                let provider = attrs
                    .and_then(|a| a.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let res_id = attrs
                    .and_then(|a| a.get("resourceId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let link = match provider {
                    "youtube" => format!("[YouTube 视频](https://www.youtube.com/watch?v={res_id})"),
                    "vimeo" => format!("[Vimeo 视频](https://vimeo.com/{res_id})"),
                    "figma" => format!("[Figma 设计](https://www.figma.com/{res_id})"),
                    "bilibili" => format!("[Bilibili 视频](https://www.bilibili.com/video/{res_id})"),
                    "codesandbox" => format!("[CodeSandbox 示例](https://codesandbox.io/s/{res_id})"),
                    _ => "[嵌入内容不可用]".to_string(),
                };
                format!("{}{link}", self.block_id_prefix(id))
            }
            "mathBlock" => {
                let latex = attrs
                    .and_then(|a| a.get("latex"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let body = latex.trim_end_matches('\n');
                if body.is_empty() {
                    format!("{}$$\n$$", self.block_id_prefix(id))
                } else {
                    format!("{}$$\n{body}\n$$", self.block_id_prefix(id))
                }
            }
            "mermaidBlock" => {
                let code = attrs
                    .and_then(|a| a.get("code"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let body = code.trim_end_matches('\n');
                let fence = code_fence_for(body);
                format!(
                    "{}{fence}mermaid\n{body}\n{fence}",
                    self.block_id_prefix(id)
                )
            }
            "columns" => {
                let cols: Vec<&Map<String, Value>> = content
                    .iter()
                    .filter_map(Value::as_object)
                    .filter(|c| c.get("type").and_then(Value::as_str) == Some("column"))
                    .collect();
                if cols.is_empty() {
                    return String::new();
                }
                let mut out = String::new();
                out.push_str(&self.block_id_prefix(id));
                match int_attr_ok(attrs, "gap") {
                    Some(g) if (0..=64).contains(&g) => {
                        out.push_str(&format!(":::columns{{gap={g}}}\n"));
                    }
                    _ => out.push_str(":::columns\n"),
                }
                for col in cols {
                    match int_attr_ok(block_attrs(col), "width") {
                        Some(w) if (10..=90).contains(&w) => {
                            out.push_str(&format!(":::column{{width={w}}}\n"));
                        }
                        _ => out.push_str(":::column\n"),
                    }
                    let body = self.render_blocks(block_content(col));
                    if !body.is_empty() {
                        out.push_str(&body);
                        out.push('\n');
                    }
                    out.push_str(":::\n");
                }
                out.push_str(":::");
                out
            }
            _ => {
                if !content.is_empty() {
                    self.render_blocks(content)
                } else {
                    String::new()
                }
            }
        }
    }

    fn render_table(&mut self, rows: &[Value]) -> String {
        if rows.is_empty() {
            return "| |\n| --- |".to_string();
        }
        let mut grid: Vec<Vec<String>> = Vec::new();
        let mut occupied: HashSet<(usize, usize)> = HashSet::new();
        let mut max_cols = 0usize;

        for (r_idx, row_val) in rows.iter().enumerate() {
            let Some(row) = row_val.as_object() else {
                continue;
            };
            while grid.len() <= r_idx {
                grid.push(Vec::new());
            }
            let mut c_idx = 0usize;
            for cell_val in block_content(row) {
                let Some(cell) = cell_val.as_object() else {
                    continue;
                };
                while occupied.contains(&(r_idx, c_idx)) {
                    c_idx += 1;
                }
                let cell_attrs = block_attrs(cell);
                let colspan = int_attr(cell_attrs, "colspan", 1).max(1) as usize;
                let rowspan = int_attr(cell_attrs, "rowspan", 1).max(1) as usize;
                let cell_text = self.render_table_cell(cell);
                for dr in 0..rowspan {
                    let rr = r_idx + dr;
                    while grid.len() <= rr {
                        grid.push(Vec::new());
                    }
                    for dc in 0..colspan {
                        let cc = c_idx + dc;
                        occupied.insert((rr, cc));
                        while grid[rr].len() <= cc {
                            grid[rr].push(String::new());
                        }
                        if dr == 0 && dc == 0 {
                            grid[rr][cc] = cell_text.clone();
                        }
                    }
                }
                max_cols = max_cols.max(c_idx + colspan);
                c_idx += colspan;
            }
        }

        if max_cols < 1 {
            max_cols = 1;
        }
        let format_row = |cells: &[String]| {
            let padded: Vec<&str> = (0..max_cols)
                .map(|i| cells.get(i).map(String::as_str).unwrap_or(""))
                .collect();
            format!("| {} |", padded.join(" | "))
        };

        let mut out = Vec::with_capacity(grid.len() + 1);
        out.push(format_row(&grid[0]));

        let mut col_aligns: Vec<&str> = vec![""; max_cols];
        if let Some(first_row) = rows.first().and_then(Value::as_object) {
            let mut c_idx = 0usize;
            for cell_val in block_content(first_row) {
                let Some(cell) = cell_val.as_object() else {
                    continue;
                };
                let cell_attrs = block_attrs(cell);
                let colspan = int_attr(cell_attrs, "colspan", 1).max(1) as usize;
                let align = cell_attrs
                    .and_then(|a| a.get("align"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                for dc in 0..colspan {
                    if c_idx + dc < max_cols && col_aligns[c_idx + dc].is_empty() {
                        col_aligns[c_idx + dc] = align;
                    }
                }
                c_idx += colspan;
            }
        }
        let seps: Vec<&str> = col_aligns
            .into_iter()
            .map(|a| match a {
                "left" => ":---",
                "center" => ":---:",
                "right" => "---:",
                _ => "---",
            })
            .collect();
        out.push(format!("| {} |", seps.join(" | ")));
        for row in &grid[1..] {
            out.push(format_row(row));
        }
        out.join("\n")
    }

    fn render_table_cell(&mut self, cell: &Map<String, Value>) -> String {
        let prev = self.in_table_cell;
        self.in_table_cell = true;
        let children = block_content(cell);
        let mut parts = Vec::with_capacity(children.len());
        for child_val in children {
            let Some(child) = child_val.as_object() else {
                continue;
            };
            let typ = child.get("type").and_then(Value::as_str).unwrap_or("");
            match typ {
                "paragraph" | "heading" => {
                    let rendered = self.render_inlines(block_content(child), true);
                    parts.push(normalize_table_cell_text(&rendered, false));
                }
                "codeBlock" => {
                    let mut code_parts = Vec::new();
                    for raw_inl in block_content(child) {
                        if let Some(inl) = raw_inl.as_object()
                            && let Some(t) = inl.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            for line in t.replace("\r\n", "\n").split('\n') {
                                if !line.is_empty() {
                                    code_parts.push(wrap_inline_code(&escape_table_cell_pipes(line)));
                                }
                            }
                        }
                    }
                    if code_parts.is_empty() {
                        code_parts.push("``".to_string());
                    }
                    parts.push(code_parts.join("<br>"));
                }
                "mathBlock" => {
                    let latex = block_attrs(child)
                        .and_then(|a| a.get("latex"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !latex.is_empty() {
                        parts.push(format!("${}$", normalize_table_cell_text(latex, true)));
                    }
                }
                _ => {
                    let md = self.render_block(child);
                    parts.push(normalize_table_cell_text(&md, true));
                }
            }
        }
        self.in_table_cell = prev;
        parts.join("<br>").trim().to_string()
    }

    fn render_inlines(&self, inlines: &[Value], in_table_cell: bool) -> String {
        if inlines.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for raw in inlines {
            let Some(inl) = raw.as_object() else {
                continue;
            };
            match inl.get("type").and_then(Value::as_str) {
                Some("hardBreak") => {
                    if in_table_cell {
                        out.push_str("<br>");
                    } else {
                        out.push_str("  \n");
                    }
                }
                Some("mention") => {
                    let user_id = block_attrs(inl)
                        .and_then(|a| a.get("userId"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    out.push('@');
                    let mut name = escape_inline_plain(user_id);
                    if in_table_cell {
                        name = escape_table_cell_pipes(&name);
                    }
                    out.push_str(&name);
                }
                Some("inlineMath") => {
                    let latex = block_attrs(inl)
                        .and_then(|a| a.get("latex"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    out.push('$');
                    if in_table_cell {
                        out.push_str(&escape_table_cell_pipes(latex));
                    } else {
                        out.push_str(latex);
                    }
                    out.push('$');
                }
                Some("text") => {
                    let txt = inl.get("text").and_then(Value::as_str).unwrap_or("");
                    if txt.is_empty() {
                        continue;
                    }
                    let mut marks: Vec<&Map<String, Value>> = inl
                        .get("marks")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().filter_map(Value::as_object).collect())
                        .unwrap_or_default();
                    marks.sort_by(|a, b| {
                        let ta = a.get("type").and_then(Value::as_str).unwrap_or("");
                        let tb = b.get("type").and_then(Value::as_str).unwrap_or("");
                        mark_order(ta).cmp(&mark_order(tb)).then_with(|| ta.cmp(tb))
                    });
                    let has_code = marks
                        .iter()
                        .any(|m| m.get("type").and_then(Value::as_str) == Some("code"));
                    let mut run = if has_code {
                        txt.to_string()
                    } else {
                        escape_html_tags_in_text(txt)
                    };
                    if in_table_cell {
                        run = run.replace('|', r"\|");
                    }
                    for mk in marks {
                        run = self.apply_mark(run, mk);
                    }
                    out.push_str(&run);
                }
                _ => {}
            }
        }
        out
    }

    fn apply_mark(&self, text: String, mark: &Map<String, Value>) -> String {
        let typ = mark.get("type").and_then(Value::as_str).unwrap_or("");
        let attrs = block_attrs(mark);
        match typ {
            "code" => wrap_inline_code(&text),
            "bold" | "strong" => format!("**{text}**"),
            "italic" | "em" => format!("*{text}*"),
            "strike" => format!("~~{text}~~"),
            "underline" | "textStyle" | "sub" | "sup" => text,
            "highlight" => format!("=={text}=="),
            "link" => {
                let href = attrs
                    .and_then(|a| a.get("href"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !is_safe_href(href) {
                    return text;
                }
                let trimmed = href.trim();
                if let Some(target_id) = trimmed.strip_prefix('#') {
                    let dest = match self.heading_anchors.get(target_id) {
                        Some(heading_text) if !heading_text.is_empty() => {
                            format!("#{}", github_heading_slug(heading_text))
                        }
                        _ => trimmed.to_string(),
                    };
                    return format!(
                        "[{}]({})",
                        escape_bracket_text(&text),
                        escape_link_dest(&dest)
                    );
                }
                format!(
                    "[{}]({})",
                    escape_bracket_text(&text),
                    escape_link_dest(href)
                )
            }
            "documentLink" => {
                if !self.opts.use_kdoc_uris {
                    return text;
                }
                let doc_id = attrs
                    .and_then(|a| a.get("documentId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !is_valid_kdoc_id(doc_id) {
                    return text;
                }
                let mut uri = format!("kdoc://doc/{doc_id}");
                if let Some(block_id) = attrs
                    .and_then(|a| a.get("blockId"))
                    .and_then(Value::as_str)
                    && is_valid_kdoc_id(block_id)
                {
                    uri.push('#');
                    uri.push_str(block_id);
                }
                format!("[{}]({uri})", escape_bracket_text(&text))
            }
            _ => text,
        }
    }

    fn block_id_suffix(&self, id: &str) -> String {
        if !self.opts.include_block_ids || self.in_table_cell || id.is_empty() {
            String::new()
        } else {
            format!(" <!-- id={id} -->")
        }
    }

    fn block_id_prefix(&self, id: &str) -> String {
        if !self.opts.include_block_ids || self.in_table_cell || id.is_empty() {
            String::new()
        } else {
            format!("<!-- id={id} -->\n")
        }
    }
}

fn block_attrs(blk: &Map<String, Value>) -> Option<&Map<String, Value>> {
    blk.get("attrs").and_then(Value::as_object)
}

fn block_content(blk: &Map<String, Value>) -> &[Value] {
    blk.get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub(crate) fn int_attr_ok(attrs: Option<&Map<String, Value>>, key: &str) -> Option<i64> {
    let val = attrs?.get(key)?;
    if let Some(i) = val.as_i64() {
        Some(i)
    } else if let Some(u) = val.as_u64() {
        Some(u as i64)
    } else if let Some(f) = val.as_f64() {
        let iv = f as i64;
        ((iv as f64) == f).then_some(iv)
    } else {
        None
    }
}

pub(crate) fn int_attr(attrs: Option<&Map<String, Value>>, key: &str, def: i64) -> i64 {
    let Some(val) = attrs.and_then(|a| a.get(key)) else {
        return def;
    };
    if let Some(i) = val.as_i64() {
        i
    } else if let Some(u) = val.as_u64() {
        u as i64
    } else if let Some(f) = val.as_f64() {
        f as i64
    } else {
        def
    }
}

pub(crate) fn normalize_table_cell_text(s: &str, escape_pipes: bool) -> String {
    let norm = s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "<br>");
    if escape_pipes {
        escape_table_cell_pipes(&norm)
    } else {
        norm
    }
}

pub(crate) fn escape_table_cell_pipes(s: &str) -> String {
    if !s.contains('|') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 4);
    for (i, ch) in s.char_indices() {
        if ch == '|' && (i == 0 || bytes[i - 1] != b'\\') {
            out.push_str(r"\|");
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn wrap_inline_code(text: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in text.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat(max_run + 1);
    if max_run > 0 || text.starts_with('`') || text.ends_with('`') {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

pub(crate) fn code_fence_for(code: &str) -> String {
    let mut max_run = 2usize;
    let mut cur = 0usize;
    for ch in code.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    "`".repeat(max_run + 1)
}

pub(crate) fn sanitize_fence_lang(lang: &str) -> String {
    lang.trim().replace(['`', '\n', '\r'], "")
}

pub(crate) fn prefix_lines(text: &str, prefix: &str) -> String {
    let trimmed_prefix = prefix.trim_end_matches(' ');
    text.split('\n')
        .map(|l| {
            if l.is_empty() {
                trimmed_prefix.to_string()
            } else {
                format!("{prefix}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn indent_continuation_lines(text: &str, first_prefix: &str, cont_indent: &str) -> String {
    text.split('\n')
        .enumerate()
        .map(|(i, l)| {
            if i == 0 {
                format!("{first_prefix}{l}")
            } else if l.is_empty() {
                String::new()
            } else {
                format!("{cont_indent}{l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn indent_list_item_body(text: &str, first_prefix: &str, cont_indent: &str) -> String {
    let trimmed = text.trim_start_matches(' ');
    if trimmed.starts_with('|')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || trimmed.starts_with("$$")
        || trimmed.starts_with("---")
        || trimmed.starts_with("<!--")
    {
        let mut out = Vec::new();
        out.push(first_prefix.trim_end_matches(' ').to_string());
        for l in text.split('\n') {
            if l.is_empty() {
                out.push(String::new());
            } else {
                out.push(format!("{cont_indent}{l}"));
            }
        }
        return out.join("\n");
    }
    indent_continuation_lines(text, first_prefix, cont_indent)
}

pub(crate) fn escape_bracket_text(s: &str) -> String {
    s.replace('[', r"\[").replace(']', r"\]")
}

pub(crate) fn escape_inline_code_text(s: &str) -> String {
    s.replace('`', "'")
}

pub(crate) fn escape_inline_plain(s: &str) -> String {
    escape_html_tags_in_text(s)
}

pub(crate) fn escape_html_tags_in_text(s: &str) -> String {
    html_tag_like_re().replace_all(s, r"\<$1").into_owned()
}

pub(crate) fn is_safe_href(href: &str) -> bool {
    if href.is_empty() {
        return false;
    }
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
}

pub(crate) fn escape_link_dest(href: &str) -> String {
    href.replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
}
