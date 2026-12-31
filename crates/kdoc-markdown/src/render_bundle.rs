//! Bundle-backed Markdown rendering mirroring `transfer/markdown/export.go`
//! `RenderDocument` (supports relative ZIP paths, resolved assets/drawings,
//! drawing metadata comments, snippets, documentRefs, apiRefs, mentions,
//! merged-cell warnings, and cross-document links).

use std::collections::HashSet;

use serde_json::{Map, Value};

use kdoc_transfer::{
    ExportBundle, ExportWarningCode, HeadingTracker, ResolvedBlock, ResolvedInline, ResolvedMark,
    effective_drawing_title, effective_image_alt_text, github_heading_slug,
    heading_numbering_config, is_valid_kdoc_id,
};

use crate::render::{
    RenderOptions, code_fence_for, escape_bracket_text, escape_html_tags_in_text,
    escape_inline_code_text, escape_inline_plain, escape_link_dest, escape_table_cell_pipes,
    indent_list_item_body, int_attr, int_attr_ok, is_safe_href, mark_order,
    normalize_table_cell_text, prefix_lines, sanitize_fence_lang, wrap_inline_code,
};

fn callout_alert_tag(kind: &str) -> &'static str {
    match kind {
        "info" => "NOTE",
        "tip" => "TIP",
        "warning" => "WARNING",
        "danger" => "CAUTION",
        _ => "NOTE",
    }
}

/// Serializes one resolved document inside `bundle` into deterministic GFM Markdown.
pub fn render_document(
    bundle: &mut ExportBundle,
    doc_index: usize,
    opts: &RenderOptions,
) -> String {
    let Some(doc) = bundle.ordered_docs.get(doc_index).cloned() else {
        return String::new();
    };
    let current_path = doc.file_path(".md");
    let filter_set: HashSet<String> = opts
        .block_id_filter
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let mut ctx = BundleRenderCtx {
        bundle,
        doc_index,
        current_path,
        opts,
        filter_set,
        heading_tracker: HeadingTracker::new(),
        in_table_cell: false,
    };

    let body = ctx.render_root_blocks(&doc.resolved_blocks);
    if ctx.filter_set.is_empty()
        && opts.prepend_title_if_missing
        && !doc.title.is_empty()
        && !starts_with_h1(&doc.resolved_blocks)
    {
        let title_line = format!("# {}", escape_inline_plain(&doc.title));
        return if body.is_empty() {
            format!("{title_line}\n")
        } else {
            format!("{title_line}\n\n{body}\n")
        };
    }
    if body.is_empty() {
        String::new()
    } else {
        format!("{body}\n")
    }
}

fn starts_with_h1(blocks: &[ResolvedBlock]) -> bool {
    blocks.first().is_some_and(|b| {
        b.block_type == "heading" && int_attr(Some(&b.attrs), "level", 2) == 1
    })
}

struct BundleRenderCtx<'a> {
    bundle: &'a mut ExportBundle,
    doc_index: usize,
    current_path: String,
    opts: &'a RenderOptions,
    filter_set: HashSet<String>,
    heading_tracker: HeadingTracker,
    in_table_cell: bool,
}

impl BundleRenderCtx<'_> {
    fn doc_id(&self) -> &str {
        &self.bundle.ordered_docs[self.doc_index].document_id
    }

    fn render_root_blocks(&mut self, blocks: &[ResolvedBlock]) -> String {
        if self.filter_set.is_empty() {
            return self.render_blocks(blocks);
        }
        let mut parts = Vec::new();
        self.collect_filtered_blocks(blocks, &mut parts);
        parts.join("\n\n")
    }

    fn collect_filtered_blocks(&mut self, blocks: &[ResolvedBlock], parts: &mut Vec<String>) {
        for blk in blocks {
            if !blk.id.is_empty() && self.filter_set.contains(&blk.id) {
                let rendered = self.render_block(blk);
                if !rendered.is_empty() {
                    parts.push(rendered);
                }
                continue;
            }
            if blk.block_type == "heading" {
                self.heading_tracker.next_for_resolved_block(blk);
            }
            if !blk.content.is_empty() {
                self.collect_filtered_blocks(&blk.content, parts);
            }
            if !blk.snippet_blocks.is_empty() {
                self.collect_filtered_blocks(&blk.snippet_blocks, parts);
            }
            if !blk.document_ref_blocks.is_empty() {
                self.collect_filtered_blocks(&blk.document_ref_blocks, parts);
            }
        }
    }

    fn render_blocks(&mut self, blocks: &[ResolvedBlock]) -> String {
        if blocks.is_empty() {
            return String::new();
        }
        let mut parts = Vec::with_capacity(blocks.len());
        for blk in blocks {
            let rendered = self.render_block(blk);
            if !rendered.is_empty() {
                parts.push(rendered);
            }
        }
        parts.join("\n\n")
    }

    fn render_block(&mut self, blk: &ResolvedBlock) -> String {
        let id = blk.id.as_str();
        let attrs = Some(&blk.attrs);
        match blk.block_type.as_str() {
            "heading" => {
                let num_label = self.heading_tracker.next_for_resolved_block(blk);
                let level = int_attr(attrs, "level", 2).clamp(1, 6) as usize;
                let text = self.render_inlines(&blk.inlines, false);
                let hashes = "#".repeat(level);
                if !num_label.is_empty() {
                    let (_, _, start) = heading_numbering_config(attrs);
                    let mut meta = Map::new();
                    meta.insert("numbering".to_string(), Value::Bool(true));
                    if let Some(s) = start {
                        meta.insert("numberingStart".to_string(), Value::Number(s.into()));
                    }
                    let encoded =
                        serde_json::to_string(&meta).unwrap_or_else(|_| "{}".to_string());
                    return format!(
                        "<!-- docfabric:heading {encoded} -->\n{hashes} {num_label} {text}{}",
                        self.block_id_suffix(id)
                    );
                }
                format!("{hashes} {text}{}", self.block_id_suffix(id))
            }
            "paragraph" => format!(
                "{}{}",
                self.render_inlines(&blk.inlines, false),
                self.block_id_suffix(id)
            ),
            "blockquote" => {
                let inner = self.render_blocks(&blk.content);
                if inner.is_empty() {
                    format!("{}>", self.block_id_prefix(id))
                } else {
                    format!("{}{}", self.block_id_prefix(id), prefix_lines(&inner, "> "))
                }
            }
            "codeBlock" => {
                let lang = sanitize_fence_lang(
                    blk.attrs
                        .get("language")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                let lines: Vec<&str> = blk
                    .inlines
                    .iter()
                    .filter(|inl| !inl.text.is_empty())
                    .map(|inl| inl.text.as_str())
                    .collect();
                let code = lines.join("\n");
                let fence = code_fence_for(&code);
                format!(
                    "{}{fence}{lang}\n{code}\n{fence}",
                    self.block_id_prefix(id)
                )
            }
            "divider" => format!("{}---", self.block_id_prefix(id)),
            "bulletList" => {
                let lines: Vec<String> = blk
                    .content
                    .iter()
                    .map(|item| {
                        let body = self.render_blocks(&item.content);
                        indent_list_item_body(&body, "- ", "  ")
                    })
                    .collect();
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "orderedList" => {
                let start = int_attr(attrs, "start", 1).max(1);
                let lines: Vec<String> = blk
                    .content
                    .iter()
                    .enumerate()
                    .map(|(idx, item)| {
                        let marker = format!("{}. ", start + idx as i64);
                        let cont = " ".repeat(marker.len());
                        let body = self.render_blocks(&item.content);
                        indent_list_item_body(&body, &marker, &cont)
                    })
                    .collect();
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "taskList" => {
                let lines: Vec<String> = blk
                    .content
                    .iter()
                    .map(|item| {
                        let checked = item
                            .attrs
                            .get("checked")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let marker = if checked { "- [x] " } else { "- [ ] " };
                        let body = self.render_blocks(&item.content);
                        indent_list_item_body(&body, marker, "  ")
                    })
                    .collect();
                format!("{}{}", self.block_id_prefix(id), lines.join("\n"))
            }
            "drawingBlock" => {
                let title = effective_drawing_title(blk);
                let Some(dr) = blk
                    .drawing
                    .as_ref()
                    .filter(|d| !blk.unavailable && (d.metadata_only || !d.svg_data.is_empty()))
                else {
                    let doc_id = self.doc_id().to_string();
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        "drawing block unavailable during markdown export",
                        &doc_id,
                    );
                    return if !title.trim().is_empty() {
                        format!(
                            "{}[画板不可用: {}]",
                            self.block_id_prefix(id),
                            escape_bracket_text(&title)
                        )
                    } else {
                        format!("{}[画板不可用]", self.block_id_prefix(id))
                    };
                };
                let rel_svg = self.relative_zip_path(&dr.zip_svg_path);
                let img_line = format!("![{}]({rel_svg})", escape_bracket_text(&title));
                if !self.opts.include_drawing_metadata {
                    return format!("{}{img_line}", self.block_id_prefix(id));
                }
                let mut meta = Map::new();
                meta.insert(
                    "drawingId".to_string(),
                    Value::String(dr.drawing_id.clone()),
                );
                meta.insert("version".to_string(), Value::Number(dr.version.into()));
                if !title.is_empty() {
                    meta.insert("title".to_string(), Value::String(title));
                }
                let w = int_attr(attrs, "width", 0);
                if w > 0 {
                    meta.insert("width".to_string(), Value::Number(w.into()));
                }
                if let Some(align) = blk.attrs.get("align").and_then(Value::as_str)
                    && matches!(align, "left" | "center" | "right")
                {
                    meta.insert("align".to_string(), Value::String(align.to_string()));
                }
                let encoded = match serde_json::to_string(&meta) {
                    Ok(s) => s,
                    Err(_) => return format!("{}{img_line}", self.block_id_prefix(id)),
                };
                format!(
                    "{}<!-- docfabric:drawing {encoded} -->\n{img_line}",
                    self.block_id_prefix(id)
                )
            }
            "image" => {
                let alt = effective_image_alt_text(blk);
                if self.opts.use_kdoc_uris
                    && let Some(asset_id) = blk.attrs.get("assetId").and_then(Value::as_str)
                    && is_valid_kdoc_id(asset_id)
                {
                    return format!(
                        "{}![{}](kdoc://asset/{asset_id})",
                        self.block_id_prefix(id),
                        escape_bracket_text(&alt)
                    );
                }
                if blk.unavailable || blk.asset.is_none() {
                    let label = if alt.trim().is_empty() {
                        "图片不可用"
                    } else {
                        alt.as_str()
                    };
                    return format!(
                        "{}[图片不可用: {}]",
                        self.block_id_prefix(id),
                        escape_bracket_text(label)
                    );
                }
                let asset = blk.asset.as_ref().expect("checked Some");
                let rel_asset = self.relative_zip_path(&asset.zip_path);
                format!(
                    "{}![{}]({rel_asset})",
                    self.block_id_prefix(id),
                    escape_bracket_text(&alt)
                )
            }
            "attachment" => {
                if blk.unavailable || blk.asset.is_none() {
                    return format!("{}> **附件**: 附件不可用", self.block_id_prefix(id));
                }
                let asset = blk.asset.as_ref().expect("checked Some");
                format!(
                    "{}> **附件**: `{}` ({})",
                    self.block_id_prefix(id),
                    escape_inline_code_text(&asset.filename),
                    format_byte_size(asset.byte_size)
                )
            }
            "table" => format!("{}{}", self.block_id_prefix(id), self.render_table(blk)),
            "callout" => {
                let kind = blk
                    .attrs
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("info");
                let header = format!("> [!{}]", callout_alert_tag(kind));
                let inner = self.render_blocks(&blk.content);
                if inner.is_empty() {
                    return format!("{}{header}", self.block_id_prefix(id));
                }
                if blk
                    .content
                    .first()
                    .is_some_and(|c| c.block_type != "paragraph")
                {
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
                let lines: Vec<String> = blk
                    .content
                    .iter()
                    .enumerate()
                    .map(|(idx, step)| {
                        let marker = format!("{}. ", idx + 1);
                        let cont = " ".repeat(marker.len());
                        let mut body = self.render_blocks(&step.content);
                        if body.is_empty() {
                            body = format!("**步骤 {}**", idx + 1);
                        }
                        indent_list_item_body(&body, &marker, &cont)
                    })
                    .collect();
                format!("{}{}", self.block_id_prefix(id), lines.join("\n\n"))
            }
            "tabs" => {
                let sections: Vec<String> = blk
                    .content
                    .iter()
                    .map(|tab| {
                        let label = tab
                            .attrs
                            .get("label")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or("Tab");
                        let header = format!("#### [Tab: {}]", escape_inline_plain(label));
                        let body = self.render_blocks(&tab.content);
                        if body.is_empty() {
                            header
                        } else {
                            format!("{header}\n\n{body}")
                        }
                    })
                    .collect();
                format!("{}{}", self.block_id_prefix(id), sections.join("\n\n"))
            }
            "details" => {
                let summary = blk
                    .attrs
                    .get("summary")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("详情");
                let header = format!("> **摘要**: {}", escape_inline_plain(summary));
                let body = self.render_blocks(&blk.content);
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
            "snippetRef" => {
                if blk.unavailable {
                    "> [引用片段不可用]".to_string()
                } else {
                    self.render_blocks(&blk.snippet_blocks)
                }
            }
            "documentRef" => {
                if blk.unavailable {
                    return "> [引用内容不可用]".to_string();
                }
                let inner = self.render_blocks(&blk.document_ref_blocks);
                if inner.is_empty() {
                    return "> [引用内容不可用]".to_string();
                }
                if !blk.document_ref_title.is_empty() {
                    format!(
                        "> **引用: {}**\n>\n{}",
                        escape_inline_plain(&blk.document_ref_title),
                        prefix_lines(&inner, "> ")
                    )
                } else {
                    prefix_lines(&inner, "> ")
                }
            }
            "apiRef" => {
                let api_id = blk
                    .attrs
                    .get("apiDefinitionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let op_id = blk
                    .attrs
                    .get("operationId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if let Some(info) = &blk.api_info {
                    let title = if info.title.is_empty() {
                        api_id
                    } else {
                        info.title.as_str()
                    };
                    let summary_suffix = if info.summary.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", escape_inline_plain(info.summary.trim()))
                    };
                    if !info.method.is_empty() && !info.path.is_empty() {
                        return format!(
                            "{}> **API 引用**: {} (`{} {}`){summary_suffix}",
                            self.block_id_prefix(id),
                            escape_inline_plain(title),
                            info.method,
                            info.path
                        );
                    }
                    if !op_id.is_empty() {
                        return format!(
                            "{}> **API 引用**: {} (`{}`){summary_suffix}",
                            self.block_id_prefix(id),
                            escape_inline_plain(title),
                            escape_inline_code_text(op_id)
                        );
                    }
                    return format!(
                        "{}> **API 引用**: {}{summary_suffix}",
                        self.block_id_prefix(id),
                        escape_inline_plain(title)
                    );
                }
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
                let provider = blk
                    .attrs
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let res_id = blk
                    .attrs
                    .get("resourceId")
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
                let latex = blk
                    .attrs
                    .get("latex")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_end_matches('\n');
                if latex.is_empty() {
                    format!("{}$$\n$$", self.block_id_prefix(id))
                } else {
                    format!("{}$$\n{latex}\n$$", self.block_id_prefix(id))
                }
            }
            "mermaidBlock" => {
                let body = blk
                    .attrs
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_end_matches('\n');
                let fence = code_fence_for(body);
                format!("{}{fence}mermaid\n{body}\n{fence}", self.block_id_prefix(id))
            }
            "columns" => {
                let cols: Vec<&ResolvedBlock> = blk
                    .content
                    .iter()
                    .filter(|c| c.block_type == "column")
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
                    match int_attr_ok(Some(&col.attrs), "width") {
                        Some(w) if (10..=90).contains(&w) => {
                            out.push_str(&format!(":::column{{width={w}}}\n"));
                        }
                        _ => out.push_str(":::column\n"),
                    }
                    let body = self.render_blocks(&col.content);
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
                if !blk.content.is_empty() {
                    self.render_blocks(&blk.content)
                } else {
                    String::new()
                }
            }
        }
    }

    fn render_table(&mut self, blk: &ResolvedBlock) -> String {
        let rows = &blk.content;
        if rows.is_empty() {
            return "| |\n| --- |".to_string();
        }
        let mut grid: Vec<Vec<String>> = Vec::new();
        let mut occupied = HashSet::new();
        let mut has_merged = false;
        let mut max_cols = 0usize;

        for (r_idx, row) in rows.iter().enumerate() {
            while grid.len() <= r_idx {
                grid.push(Vec::new());
            }
            let mut c_idx = 0usize;
            for cell in &row.content {
                while occupied.contains(&(r_idx, c_idx)) {
                    c_idx += 1;
                }
                let colspan = int_attr(Some(&cell.attrs), "colspan", 1).max(1) as usize;
                let rowspan = int_attr(Some(&cell.attrs), "rowspan", 1).max(1) as usize;
                if colspan > 1 || rowspan > 1 {
                    has_merged = true;
                }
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

        if has_merged {
            let doc_id = self.doc_id().to_string();
            self.bundle.add_warning(
                ExportWarningCode::TableMergedCellsFlattened,
                "table with merged cells was flattened for Markdown GFM compatibility",
                &doc_id,
            );
        }

        let max_cols = max_cols.max(1);
        let format_row = |cells: &[String]| -> String {
            let mut padded = Vec::with_capacity(max_cols);
            for i in 0..max_cols {
                padded.push(cells.get(i).map(String::as_str).unwrap_or(""));
            }
            format!("| {} |", padded.join(" | "))
        };

        let mut col_aligns: Vec<&str> = vec![""; max_cols];
        let mut c_idx = 0usize;
        for cell in &rows[0].content {
            let colspan = int_attr(Some(&cell.attrs), "colspan", 1).max(1) as usize;
            let align = cell.attrs.get("align").and_then(Value::as_str).unwrap_or("");
            for dc in 0..colspan {
                if c_idx + dc < max_cols && col_aligns[c_idx + dc].is_empty() {
                    col_aligns[c_idx + dc] = align;
                }
            }
            c_idx += colspan;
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

        let mut out = Vec::with_capacity(grid.len() + 1);
        out.push(format_row(&grid[0]));
        out.push(format!("| {} |", seps.join(" | ")));
        for row in &grid[1..] {
            out.push(format_row(row));
        }
        out.join("\n")
    }

    fn render_table_cell(&mut self, cell: &ResolvedBlock) -> String {
        let prev = self.in_table_cell;
        self.in_table_cell = true;
        let mut parts = Vec::with_capacity(cell.content.len());
        for child in &cell.content {
            match child.block_type.as_str() {
                "paragraph" | "heading" => {
                    let rendered = self.render_inlines(&child.inlines, true);
                    parts.push(normalize_table_cell_text(&rendered, false));
                }
                "codeBlock" => {
                    let mut code_parts = Vec::new();
                    for inl in &child.inlines {
                        if inl.text.is_empty() {
                            continue;
                        }
                        for line in inl.text.replace("\r\n", "\n").split('\n') {
                            if !line.is_empty() {
                                code_parts.push(wrap_inline_code(&escape_table_cell_pipes(line)));
                            }
                        }
                    }
                    if code_parts.is_empty() {
                        code_parts.push("``".to_string());
                    }
                    parts.push(code_parts.join("<br>"));
                }
                "mathBlock" => {
                    let latex = child
                        .attrs
                        .get("latex")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !latex.is_empty() {
                        parts.push(format!("${}$", normalize_table_cell_text(latex, true)));
                    }
                }
                "drawingBlock" => {
                    let md = self.render_block(child);
                    if md.starts_with("<!-- docfabric:drawing ")
                        && let Some(nl) = md.find('\n')
                    {
                        let comment = md[..nl].replace('|', r"\u007c");
                        let rest = normalize_table_cell_text(&md[nl + 1..], true);
                        parts.push(format!("{comment}<br>{rest}"));
                        continue;
                    }
                    parts.push(normalize_table_cell_text(&md, true));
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

    fn render_inlines(&self, inlines: &[ResolvedInline], in_table_cell: bool) -> String {
        let mut out = String::new();
        for inl in inlines {
            match inl.inline_type.as_str() {
                "hardBreak" => out.push_str(if in_table_cell { "<br>" } else { "  \n" }),
                "mention" => {
                    let name = if inl.display_name.is_empty() {
                        &inl.user_id
                    } else {
                        &inl.display_name
                    };
                    out.push('@');
                    let escaped = escape_inline_plain(name);
                    if in_table_cell {
                        out.push_str(&escape_table_cell_pipes(&escaped));
                    } else {
                        out.push_str(&escaped);
                    }
                }
                "inlineMath" => {
                    out.push('$');
                    if in_table_cell {
                        out.push_str(&escape_table_cell_pipes(&inl.latex));
                    } else {
                        out.push_str(&inl.latex);
                    }
                    out.push('$');
                }
                "text" => {
                    if inl.text.is_empty() {
                        continue;
                    }
                    let mut marks: Vec<&ResolvedMark> = inl.marks.iter().collect();
                    marks.sort_by(|a, b| {
                        mark_order(&a.mark_type)
                            .cmp(&mark_order(&b.mark_type))
                            .then_with(|| a.mark_type.cmp(&b.mark_type))
                    });
                    let has_code = marks.iter().any(|m| m.mark_type == "code");
                    let mut text = if has_code {
                        inl.text.clone()
                    } else {
                        escape_html_tags_in_text(&inl.text)
                    };
                    if in_table_cell {
                        text = text.replace('|', r"\|");
                    }
                    for m in marks {
                        text = self.apply_mark(text, m);
                    }
                    out.push_str(&text);
                }
                _ => {}
            }
        }
        out
    }

    fn apply_mark(&self, text: String, mark: &ResolvedMark) -> String {
        let doc = &self.bundle.ordered_docs[self.doc_index];
        match mark.mark_type.as_str() {
            "code" => wrap_inline_code(&text),
            "bold" | "strong" => format!("**{text}**"),
            "italic" | "em" => format!("*{text}*"),
            "strike" => format!("~~{text}~~"),
            "underline" | "textStyle" | "sub" | "sup" => text,
            "highlight" => format!("=={text}=="),
            "link" => {
                let href = mark
                    .attrs
                    .get("href")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !is_safe_href(href) {
                    return text;
                }
                let trimmed = href.trim();
                if let Some(target_id) = trimmed.strip_prefix('#') {
                    let resolved = match doc.heading_anchors.get(target_id) {
                        Some(heading_text) if !heading_text.is_empty() => {
                            format!("#{}", github_heading_slug(heading_text))
                        }
                        _ => trimmed.to_string(),
                    };
                    return format!(
                        "[{}]({})",
                        escape_bracket_text(&text),
                        escape_link_dest(&resolved)
                    );
                }
                format!(
                    "[{}]({})",
                    escape_bracket_text(&text),
                    escape_link_dest(href)
                )
            }
            "documentLink" => {
                if self.opts.use_kdoc_uris {
                    let doc_id = mark
                        .attrs
                        .get("documentId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !is_valid_kdoc_id(doc_id) {
                        return text;
                    }
                    let mut uri = format!("kdoc://doc/{doc_id}");
                    if let Some(block_id) = mark.attrs.get("blockId").and_then(Value::as_str)
                        && is_valid_kdoc_id(block_id)
                    {
                        uri.push('#');
                        uri.push_str(block_id);
                    }
                    return format!("[{}]({uri})", escape_bracket_text(&text));
                }
                let Some(target) = doc.lookup_link_target(&mark.attrs) else {
                    return text;
                };
                if !target.in_scope {
                    return text;
                }
                let Some(target_idx) = target.target_doc_index else {
                    return text;
                };
                let target_node = &self.bundle.ordered_docs[target_idx];
                let anchor = if !target.block_id.is_empty() {
                    match target_node.heading_anchors.get(&target.block_id) {
                        Some(h) if !h.is_empty() => format!("#{}", github_heading_slug(h)),
                        _ => format!("#{}", target.block_id),
                    }
                } else {
                    String::new()
                };
                if target_node.document_id == doc.document_id {
                    let a = if anchor.is_empty() { "#" } else { anchor.as_str() };
                    return format!("[{}]({a})", escape_bracket_text(&text));
                }
                let rel = self.relative_zip_path(&target_node.file_path(".md"));
                format!("[{}]({rel}{anchor})", escape_bracket_text(&text))
            }
            _ => text,
        }
    }

    fn relative_zip_path(&self, target_zip_path: &str) -> String {
        if target_zip_path.is_empty() {
            return String::new();
        }
        let from_dir = posix_path_dir(&self.current_path);
        if from_dir.is_empty() {
            return if target_zip_path.starts_with("./") {
                target_zip_path.to_string()
            } else {
                format!("./{target_zip_path}")
            };
        }
        let rel = relative_posix_path(from_dir, target_zip_path);
        if !rel.starts_with('.') && !rel.starts_with('/') {
            format!("./{rel}")
        } else {
            rel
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

pub(crate) fn posix_path_dir(p: &str) -> &str {
    match p.rfind('/') {
        Some(idx) => &p[..idx],
        None => "",
    }
}

fn relative_posix_path(from_dir: &str, target: &str) -> String {
    let from_parts = split_clean_path(from_dir);
    let to_parts = split_clean_path(target);
    let mut common = 0usize;
    while common < from_parts.len()
        && common < to_parts.len()
        && from_parts[common] == to_parts[common]
    {
        common += 1;
    }
    let ups = from_parts.len() - common;
    let mut parts = Vec::with_capacity(ups + to_parts.len() - common);
    parts.resize(ups, "..");
    parts.extend(to_parts[common..].iter().copied());
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn split_clean_path(p: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            out.pop();
        } else {
            out.push(seg);
        }
    }
    out
}

fn format_byte_size(n: i64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", (n as f64) / 1024.0)
    } else {
        format!("{:.1} MB", (n as f64) / (1024.0 * 1024.0))
    }
}
