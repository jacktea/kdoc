//! EPUB 3 XHTML chapter, section, inline, mark, and block rendering
//! mirroring `transfer/epub/xhtml.go`.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use kdoc_transfer::{
    ExportNode, ExportTreeItem, ExportWarningCode, HeadingTracker, LinkTarget, ResolvedBlock,
    ResolvedInline, ResolvedMark, callout_label, drawing_key, effective_drawing_title,
    effective_image_alt_text, plain_text_from_inlines,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::{Map, Value};

use crate::mathml::latex_to_mathml;

/// RFC 3986 path-segment safe characters (mirrors Go `url.PathEscape` for segments).
const PATH_ESCAPE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) struct TocHeading {
    pub(crate) title: String,
    pub(crate) id: String,
}

pub(crate) struct ChapterOutput {
    pub(crate) xhtml: Vec<u8>,
    pub(crate) used_mathml: bool,
    pub(crate) headings: Vec<TocHeading>,
    pub(crate) warnings: Vec<(ExportWarningCode, String, String)>,
}

#[derive(Clone, Copy)]
struct RenderCtx {
    heading_offset: usize,
    allow_ids: bool,
    in_table_cell: bool,
}

struct ChapterContext<'a> {
    doc: &'a ExportNode,
    ordered_docs: &'a [ExportNode],
    chapter_files: &'a HashMap<String, String>,
    asset_paths: &'a HashMap<String, String>,
    drawing_paths: &'a HashMap<String, String>,
    mermaid_paths: &'a HashMap<String, String>,
    direct_blocks: &'a HashMap<String, HashSet<String>>,
    used_ids: HashSet<String>,
    used_mathml: bool,
    headings: Vec<TocHeading>,
    warnings: Vec<(ExportWarningCode, String, String)>,
    heading_tracker: HeadingTracker,
    locale: &'a str,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_chapter_xhtml(
    doc: &ExportNode,
    ordered_docs: &[ExportNode],
    heading_depth: usize,
    chapter_files: &HashMap<String, String>,
    asset_paths: &HashMap<String, String>,
    drawing_paths: &HashMap<String, String>,
    mermaid_paths: &HashMap<String, String>,
    direct_blocks: &HashMap<String, HashSet<String>>,
    locale: &str,
) -> ChapterOutput {
    let mut ctx = ChapterContext {
        doc,
        ordered_docs,
        chapter_files,
        asset_paths,
        drawing_paths,
        mermaid_paths,
        direct_blocks,
        used_ids: HashSet::new(),
        used_mathml: false,
        headings: Vec::new(),
        warnings: Vec::new(),
        heading_tracker: HeadingTracker::new(),
        locale,
    };

    let title = doc_display_title(doc);
    let mut body = String::new();

    let mut blocks: &[ResolvedBlock] = &doc.resolved_blocks;
    let mut skipped_first_h1 = false;
    let mut first_num = String::new();
    if let Some(first) = blocks.first()
        && first.block_type == "heading"
        && int_attr(&first.attrs, "level", 2) == 1
        && plain_text_from_inlines(&first.inlines).trim() == title.trim()
    {
        first_num = ctx.heading_tracker.next_for_resolved_block(first);
        skipped_first_h1 = true;
    }

    let doc_anchor = ctx.claim_id("doc-top");
    if !first_num.is_empty() {
        let _ = writeln!(
            body,
            r#"<h1 id="{}"><span class="df-heading-number">{}</span> {}</h1>"#,
            xml_escape_attr(&doc_anchor),
            xml_escape_text(&first_num),
            xml_escape_text(&title)
        );
    } else {
        let _ = writeln!(
            body,
            r#"<h1 id="{}">{}</h1>"#,
            xml_escape_attr(&doc_anchor),
            xml_escape_text(&title)
        );
    }

    if skipped_first_h1 {
        if !blocks[0].id.is_empty() {
            let blk_id = ctx.claim_block_id(&blocks[0].id);
            if !blk_id.is_empty() {
                let _ = writeln!(body, r#"<div id="{}"></div>"#, xml_escape_attr(&blk_id));
            }
        }
        blocks = &blocks[1..];
    }

    ctx.write_blocks(
        &mut body,
        blocks,
        RenderCtx {
            heading_offset: heading_depth,
            allow_ids: true,
            in_table_cell: false,
        },
    );

    let xhtml = wrap_xhtml_document(&title, locale, "../styles/book.css", &body);
    ChapterOutput {
        xhtml: xhtml.into_bytes(),
        used_mathml: ctx.used_mathml,
        headings: ctx.headings,
        warnings: ctx.warnings,
    }
}

pub(crate) fn render_section_xhtml(
    title: &str,
    locale: &str,
    children: &[ExportTreeItem],
    ordered_docs: &[ExportNode],
    section_files: &HashMap<String, String>,
    chapter_files: &HashMap<String, String>,
) -> Vec<u8> {
    let mut body = String::new();
    let _ = writeln!(
        body,
        "<section class=\"df-section-intro\">\n<h1>{}</h1>",
        xml_escape_text(title)
    );
    if !children.is_empty() {
        body.push_str("<ul class=\"df-section-links\">\n");
        for child in children {
            let (href, label) = match child {
                ExportTreeItem::Folder {
                    id, title, slug, ..
                } => (
                    section_files.get(id).map(String::as_str).unwrap_or(""),
                    folder_display_title(title, slug),
                ),
                ExportTreeItem::Document { doc_index, .. } => {
                    let Some(doc) = ordered_docs.get(*doc_index) else {
                        continue;
                    };
                    (
                        chapter_files
                            .get(&doc.document_id)
                            .map(String::as_str)
                            .unwrap_or(""),
                        doc_display_title(doc),
                    )
                }
            };
            if href.is_empty() {
                continue;
            }
            let _ = writeln!(
                body,
                r#"  <li><a href="{}">{}</a></li>"#,
                xml_escape_attr(href),
                xml_escape_text(&label)
            );
        }
        body.push_str("</ul>\n");
    }
    body.push_str("</section>\n");
    wrap_xhtml_document(title, locale, "../styles/book.css", &body).into_bytes()
}

pub(crate) fn wrap_xhtml_document(title: &str, lang: &str, css_href: &str, body_inner: &str) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE html>\n");
    let _ = writeln!(
        out,
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{0}" lang="{0}">"#,
        xml_escape_attr(lang)
    );
    out.push_str("<head>\n");
    out.push_str("  <meta charset=\"utf-8\"/>\n");
    let _ = writeln!(out, "  <title>{}</title>", xml_escape_text(title));
    if !css_href.is_empty() {
        let _ = writeln!(
            out,
            r#"  <link rel="stylesheet" type="text/css" href="{}"/>"#,
            xml_escape_attr(css_href)
        );
    }
    out.push_str("</head>\n<body>\n");
    out.push_str(body_inner);
    out.push_str("</body>\n</html>\n");
    out
}

pub(crate) fn collect_direct_block_ids(blocks: &[ResolvedBlock], set: &mut HashSet<String>) {
    for blk in blocks {
        if !blk.id.is_empty() && is_labelled_block_type(&blk.block_type) {
            set.insert(blk.id.clone());
        }
        if matches!(blk.block_type.as_str(), "snippetRef" | "documentRef") {
            continue;
        }
        if !blk.content.is_empty() {
            collect_direct_block_ids(&blk.content, set);
        }
    }
}

fn is_labelled_block_type(block_type: &str) -> bool {
    matches!(
        block_type,
        "heading"
            | "paragraph"
            | "blockquote"
            | "codeBlock"
            | "divider"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "image"
            | "attachment"
            | "table"
            | "callout"
            | "steps"
            | "tabs"
            | "details"
            | "snippetRef"
            | "documentRef"
            | "apiRef"
            | "embed"
            | "mathBlock"
            | "mermaidBlock"
            | "drawingBlock"
    )
}

impl<'a> ChapterContext<'a> {
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self
            .locale
            .trim()
            .to_ascii_lowercase()
            .starts_with("zh")
        {
            zh
        } else {
            en
        }
    }

    fn warn(&mut self, code: ExportWarningCode, msg: &str) {
        self.warnings
            .push((code, msg.to_string(), self.doc.document_id.clone()));
    }

    fn claim_id(&mut self, candidate: &str) -> String {
        let mut id = valid_xml_id(candidate);
        if id.is_empty() {
            id = "id-x".to_string();
        }
        if self.used_ids.insert(id.clone()) {
            return id;
        }
        let mut i = 2usize;
        loop {
            let next = format!("{id}-{i}");
            if self.used_ids.insert(next.clone()) {
                return next;
            }
            i += 1;
        }
    }

    fn claim_block_id(&mut self, block_id: &str) -> String {
        if block_id.is_empty() {
            return String::new();
        }
        let cand = block_anchor_id(block_id);
        if self.used_ids.insert(cand.clone()) {
            cand
        } else {
            String::new()
        }
    }

    fn id_attr(&mut self, block_id: &str, allow_ids: bool) -> String {
        if !allow_ids || block_id.is_empty() {
            return String::new();
        }
        let id = self.claim_block_id(block_id);
        if id.is_empty() {
            String::new()
        } else {
            format!(r#" id="{}""#, xml_escape_attr(&id))
        }
    }

    fn write_blocks(&mut self, b: &mut String, blocks: &[ResolvedBlock], ctx: RenderCtx) {
        for blk in blocks {
            self.write_block(b, blk, ctx);
        }
    }

    fn write_block(&mut self, b: &mut String, blk: &ResolvedBlock, ctx: RenderCtx) {
        match blk.block_type.as_str() {
            "heading" => {
                let num_label = self.heading_tracker.next_for_resolved_block(blk);
                let kdoc_level = int_attr(&blk.attrs, "level", 2).clamp(1, 6);
                let effective = ((ctx.heading_offset as i64) + kdoc_level).clamp(1, 6);
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let style = block_align_indent_style(&blk.attrs);
                let mut inner = self.render_inlines(&blk.inlines);
                if !num_label.is_empty() {
                    inner = format!(
                        r#"<span class="df-heading-number">{}</span> {inner}"#,
                        xml_escape_text(&num_label)
                    );
                }
                if inner.is_empty() {
                    inner = "&#160;".to_string();
                }
                if ctx.in_table_cell {
                    let _ = writeln!(
                        b,
                        r#"<p class="df-cell-heading df-cell-h{kdoc_level}"{id_str}{style}><strong>{inner}</strong></p>"#
                    );
                    return;
                }
                let _ = writeln!(b, "<h{effective}{id_str}{style}>{inner}</h{effective}>");
                if ctx.allow_ids && !blk.id.is_empty() && effective <= 3 {
                    let mut plain = plain_text_from_inlines(&blk.inlines).trim().to_string();
                    if !num_label.is_empty() && !plain.is_empty() {
                        plain = format!("{num_label} {plain}");
                    }
                    if !plain.is_empty() {
                        self.headings.push(TocHeading {
                            title: plain,
                            id: block_anchor_id(&blk.id),
                        });
                    }
                }
            }
            "paragraph" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let style = block_align_indent_style(&blk.attrs);
                let inner = self.render_inlines(&blk.inlines);
                if inner.is_empty() {
                    let _ = writeln!(b, "<p{id_str}{style}>&#160;</p>");
                } else {
                    let _ = writeln!(b, "<p{id_str}{style}>{inner}</p>");
                }
            }
            "blockquote" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<blockquote class="df-quote"{id_str}>"#);
                self.write_blocks(b, &blk.content, ctx);
                b.push_str("</blockquote>\n");
            }
            "codeBlock" => {
                let lang = blk
                    .attrs
                    .get("language")
                    .and_then(Value::as_str)
                    .map(sanitize_lang)
                    .unwrap_or_default();
                let mut lines = Vec::new();
                for inl in &blk.inlines {
                    if !inl.text.is_empty() {
                        lines.push(inl.text.as_str());
                    }
                }
                let code = lines.join("\n");
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<div class="df-codeblock"{id_str}>"#);
                if !lang.is_empty() {
                    let _ = writeln!(
                        b,
                        r#"  <div class="df-codeblock-header">{}</div>"#,
                        xml_escape_text(&lang)
                    );
                }
                let _ = writeln!(b, "  <pre><code>{}</code></pre>", xml_escape_text(&code));
                b.push_str("</div>\n");
            }
            "divider" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<hr class="df-divider"{id_str}/>"#);
            }
            "bulletList" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, "<ul{id_str}>");
                for item in &blk.content {
                    b.push_str("  <li>\n");
                    self.write_blocks(b, &item.content, ctx);
                    b.push_str("  </li>\n");
                }
                b.push_str("</ul>\n");
            }
            "orderedList" => {
                let start = int_attr(&blk.attrs, "start", 1).max(1);
                let start_attr = if start != 1 {
                    format!(r#" start="{start}""#)
                } else {
                    String::new()
                };
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, "<ol{start_attr}{id_str}>");
                for item in &blk.content {
                    b.push_str("  <li>\n");
                    self.write_blocks(b, &item.content, ctx);
                    b.push_str("  </li>\n");
                }
                b.push_str("</ol>\n");
            }
            "taskList" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<ul class="df-task-list"{id_str}>"#);
                for item in &blk.content {
                    let checked = item
                        .attrs
                        .get("checked")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let sym = if checked { "☑" } else { "☐" };
                    b.push_str("  <li>\n");
                    let _ = writeln!(b, r#"    <span class="df-task-box">{sym}</span>"#);
                    self.write_blocks(b, &item.content, ctx);
                    b.push_str("  </li>\n");
                }
                b.push_str("</ul>\n");
            }
            "drawingBlock" => self.write_drawing_block(b, blk, ctx.allow_ids),
            "image" => self.write_image(b, blk, ctx.allow_ids),
            "attachment" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let title = self.t("附件", "Attachment");
                if blk.unavailable || blk.asset.is_none() {
                    let _ = writeln!(
                        b,
                        r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                        xml_escape_text(title),
                        xml_escape_text(self.t("附件不可用", "Attachment unavailable"))
                    );
                    return;
                }
                let asset = blk.asset.as_ref().expect("checked Some");
                let _ = writeln!(
                    b,
                    r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p><code class="df-inline-code">{}</code> ({}, {})</p></div>"#,
                    xml_escape_text(title),
                    xml_escape_text(&asset.filename),
                    xml_escape_text(&asset.media_type),
                    xml_escape_text(&format_byte_size(asset.byte_size))
                );
            }
            "table" => self.write_table(b, blk, ctx),
            "callout" => {
                let raw_kind = blk.attrs.get("kind").and_then(Value::as_str).unwrap_or("");
                let kind = match raw_kind {
                    "info" | "tip" | "warning" | "danger" => raw_kind,
                    _ => "info",
                };
                let title = callout_label(kind, self.locale);
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<div class="df-callout df-callout-{kind}"{id_str}>"#);
                let _ = writeln!(
                    b,
                    r#"  <div class="df-callout-title">{}</div>"#,
                    xml_escape_text(title)
                );
                self.write_blocks(b, &blk.content, ctx);
                b.push_str("</div>\n");
            }
            "steps" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<div class="df-steps"{id_str}>"#);
                for (idx, step) in blk.content.iter().enumerate() {
                    let badge = if self.locale.trim().to_ascii_lowercase().starts_with("zh") {
                        format!("步骤 {}", idx + 1)
                    } else {
                        format!("Step {}", idx + 1)
                    };
                    b.push_str("  <div class=\"df-step\">\n");
                    let _ = writeln!(
                        b,
                        r#"    <div class="df-step-badge">{}</div>"#,
                        xml_escape_text(&badge)
                    );
                    self.write_blocks(b, &step.content, ctx);
                    b.push_str("  </div>\n");
                }
                b.push_str("</div>\n");
            }
            "tabs" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<div class="df-tabs"{id_str}>"#);
                for tab in &blk.content {
                    let label = tab
                        .attrs
                        .get("label")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Tab");
                    b.push_str("  <div class=\"df-tab\">\n");
                    let _ = writeln!(
                        b,
                        r#"    <div class="df-tab-label">{}</div>"#,
                        xml_escape_text(label)
                    );
                    self.write_blocks(b, &tab.content, ctx);
                    b.push_str("  </div>\n");
                }
                b.push_str("</div>\n");
            }
            "details" => {
                let summary = blk
                    .attrs
                    .get("summary")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| self.t("详情", "Details"));
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(b, r#"<div class="df-details"{id_str}>"#);
                let _ = writeln!(
                    b,
                    r#"  <div class="df-details-summary">{}</div>"#,
                    xml_escape_text(summary)
                );
                self.write_blocks(b, &blk.content, ctx);
                b.push_str("</div>\n");
            }
            "snippetRef" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                if blk.unavailable {
                    let _ = writeln!(
                        b,
                        r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                        xml_escape_text(self.t("引用片段", "Snippet")),
                        xml_escape_text(self.t("引用片段不可用", "Snippet unavailable"))
                    );
                    return;
                }
                let snip_ctx = RenderCtx {
                    allow_ids: false,
                    ..ctx
                };
                if !id_str.is_empty() {
                    let _ = writeln!(b, "<div{id_str}>");
                    self.write_blocks(b, &blk.snippet_blocks, snip_ctx);
                    b.push_str("</div>\n");
                } else {
                    self.write_blocks(b, &blk.snippet_blocks, snip_ctx);
                }
            }
            "documentRef" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                if blk.unavailable || blk.document_ref_blocks.is_empty() {
                    let _ = writeln!(
                        b,
                        r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                        xml_escape_text(self.t("文档引用", "Document Reference")),
                        xml_escape_text(
                            self.t("引用内容不可用", "Referenced content unavailable")
                        )
                    );
                    return;
                }
                let title = if !blk.document_ref_title.is_empty() {
                    format!("{}{}", self.t("引用: ", "Reference: "), blk.document_ref_title)
                } else {
                    self.t("文档引用", "Document Reference").to_string()
                };
                let ref_ctx = RenderCtx {
                    allow_ids: false,
                    ..ctx
                };
                let _ = writeln!(b, r#"<div class="df-card"{id_str}>"#);
                let _ = writeln!(
                    b,
                    r#"  <div class="df-card-title">{}</div>"#,
                    xml_escape_text(&title)
                );
                self.write_blocks(b, &blk.document_ref_blocks, ref_ctx);
                b.push_str("</div>\n");
            }
            "apiRef" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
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
                let desc_html = if let Some(info) = &blk.api_info {
                    let title = if info.title.is_empty() {
                        api_id
                    } else {
                        info.title.as_str()
                    };
                    let summary_suffix = if !info.summary.trim().is_empty() {
                        format!(" — {}", xml_escape_text(info.summary.trim()))
                    } else {
                        String::new()
                    };
                    if !info.method.is_empty() && !info.path.is_empty() {
                        format!(
                            r#"{} (<code class="df-inline-code">{}</code>){summary_suffix}"#,
                            xml_escape_text(title),
                            xml_escape_text(&format!("{} {}", info.method, info.path))
                        )
                    } else if !op_id.is_empty() {
                        format!(
                            r#"{} (<code class="df-inline-code">{}</code>){summary_suffix}"#,
                            xml_escape_text(title),
                            xml_escape_text(op_id)
                        )
                    } else {
                        format!("{}{summary_suffix}", xml_escape_text(title))
                    }
                } else if !op_id.is_empty() {
                    format!(
                        r#"<code class="df-inline-code">{}</code>"#,
                        xml_escape_text(&format!("{api_id}#{op_id}"))
                    )
                } else {
                    format!(
                        r#"<code class="df-inline-code">{}</code>"#,
                        xml_escape_text(api_id)
                    )
                };
                let _ = writeln!(
                    b,
                    r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{desc_html}</p></div>"#,
                    xml_escape_text(self.t("API 引用", "API Reference"))
                );
            }
            "embed" => self.write_embed(b, blk, ctx.allow_ids),
            "mathBlock" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let latex = blk.attrs.get("latex").and_then(Value::as_str).unwrap_or("");
                let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
                if let Ok(mathml) = latex_to_mathml(latex, true) {
                    self.used_mathml = true;
                    let align_class = match align {
                        "left" => " df-math-left",
                        "right" => " df-math-right",
                        _ => "",
                    };
                    let _ = writeln!(
                        b,
                        r#"<div class="df-math-block{align_class}"{id_str}>{mathml}</div>"#
                    );
                    return;
                }
                self.warn(
                    ExportWarningCode::MathDegraded,
                    "complex mathBlock degraded to monospace box in EPUB",
                );
                let _ = writeln!(
                    b,
                    r#"<div class="df-codeblock"{id_str}>
  <div class="df-codeblock-header">{}</div>
  <pre><code>{}</code></pre>
</div>"#,
                    xml_escape_text(self.t("LaTeX 公式源码", "LaTeX Formula Source")),
                    xml_escape_text(latex.trim())
                );
            }
            "mermaidBlock" => {
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                if let Some(mr) = &blk.mermaid_render
                    && let Some(rel) = self.mermaid_paths.get(&mr.code_sha256)
                    && !rel.is_empty()
                {
                    let align_class = figure_align_class(&blk.attrs);
                    let _ = writeln!(
                        b,
                        "<figure class=\"df-figure{align_class}\"{id_str}>\n  <img src=\"../{}\" alt=\"Mermaid diagram\"/>\n</figure>",
                        xml_escape_attr(rel)
                    );
                    return;
                }
                let code = blk.attrs.get("code").and_then(Value::as_str).unwrap_or("");
                self.warn(
                    ExportWarningCode::MermaidDegraded,
                    "mermaidBlock exported as monospace diagram source card in EPUB",
                );
                let _ = writeln!(
                    b,
                    r#"<div class="df-codeblock"{id_str}>
  <div class="df-codeblock-header">{}</div>
  <pre><code>{}</code></pre>
</div>"#,
                    xml_escape_text(self.t("Mermaid 图表源码", "Mermaid Diagram Source")),
                    xml_escape_text(code.trim_end_matches('\n'))
                );
            }
            "columns" => {
                let cols: Vec<&ResolvedBlock> = blk
                    .content
                    .iter()
                    .filter(|c| c.block_type == "column")
                    .collect();
                if cols.is_empty() {
                    return;
                }
                let gap_px = int_attr(&blk.attrs, "gap", 24).clamp(0, 64);
                let tracks: Vec<String> = cols
                    .iter()
                    .map(|col| {
                        let w = int_attr(&col.attrs, "width", 0);
                        if w > 0 {
                            format!("minmax(0, {}fr)", w.clamp(10, 90))
                        } else {
                            "minmax(0, 1fr)".to_string()
                        }
                    })
                    .collect();
                let id_str = self.id_attr(&blk.id, ctx.allow_ids);
                let _ = writeln!(
                    b,
                    r#"<div class="df-columns"{id_str} style="grid-template-columns:{};gap:{gap_px}px">"#,
                    xml_escape_attr(&tracks.join(" "))
                );
                let col_ctx = RenderCtx {
                    in_table_cell: false,
                    ..ctx
                };
                for col in cols {
                    let col_id = self.id_attr(&col.id, ctx.allow_ids);
                    let _ = writeln!(b, r#"  <div class="df-column"{col_id}>"#);
                    self.write_blocks(b, &col.content, col_ctx);
                    b.push_str("  </div>\n");
                }
                b.push_str("</div>\n");
            }
            _ => {
                if !blk.content.is_empty() {
                    self.write_blocks(b, &blk.content, ctx);
                }
            }
        }
    }

    fn write_embed(&mut self, b: &mut String, blk: &ResolvedBlock, allow_ids: bool) {
        let id_str = self.id_attr(&blk.id, allow_ids);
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
        let (title, href) = match provider {
            "youtube" => (
                self.t("YouTube 视频", "YouTube Video"),
                format!("https://www.youtube.com/watch?v={}", path_escape(res_id)),
            ),
            "vimeo" => (
                self.t("Vimeo 视频", "Vimeo Video"),
                format!("https://vimeo.com/{}", path_escape(res_id)),
            ),
            "figma" => {
                let escaped = res_id
                    .split('/')
                    .map(path_escape)
                    .collect::<Vec<_>>()
                    .join("/");
                (
                    self.t("Figma 设计", "Figma Design"),
                    format!("https://www.figma.com/{escaped}"),
                )
            }
            "bilibili" => (
                self.t("Bilibili 视频", "Bilibili Video"),
                format!("https://www.bilibili.com/video/{}", path_escape(res_id)),
            ),
            "codesandbox" => (
                self.t("CodeSandbox 示例", "CodeSandbox Demo"),
                format!("https://codesandbox.io/s/{}", path_escape(res_id)),
            ),
            _ => {
                let _ = writeln!(
                    b,
                    r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                    xml_escape_text(self.t("嵌入内容", "Embed")),
                    xml_escape_text(self.t("嵌入内容不可用", "Embed unavailable"))
                );
                return;
            }
        };
        let _ = writeln!(
            b,
            r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p><a href="{}">{}</a></p></div>"#,
            xml_escape_text(title),
            xml_escape_attr(&href),
            xml_escape_text(&href)
        );
    }

    fn write_drawing_block(&mut self, b: &mut String, blk: &ResolvedBlock, allow_ids: bool) {
        let id_str = self.id_attr(&blk.id, allow_ids);
        let title = effective_drawing_title(blk);
        let rel = if !blk.unavailable
            && let Some(dr) = &blk.drawing
        {
            let key = drawing_key(&dr.drawing_id, dr.version);
            self.drawing_paths.get(&key).map(String::as_str).unwrap_or("")
        } else {
            ""
        };
        if rel.is_empty() {
            self.warn(
                ExportWarningCode::ImageUnavailable,
                "drawing block unavailable during EPUB export",
            );
            let label = if title.trim().is_empty() {
                self.t("画板不可用", "Drawing unavailable").to_string()
            } else {
                format!("{}{title}", self.t("画板不可用: ", "Drawing unavailable: "))
            };
            let _ = writeln!(
                b,
                r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                xml_escape_text(self.t("画板", "Drawing")),
                xml_escape_text(&label)
            );
            return;
        }
        let align_class = figure_align_class(&blk.attrs);
        let w = int_attr(&blk.attrs, "width", 0);
        let style_attr = if w > 0 {
            format!(
                r#" style="{}""#,
                xml_escape_attr(&format!("width: min({w}px, 100%)"))
            )
        } else {
            String::new()
        };
        let alt = if title.is_empty() {
            self.t("画板", "Drawing")
        } else {
            title.as_str()
        };
        let _ = writeln!(b, r#"<figure class="df-figure{align_class}"{id_str}>"#);
        let _ = writeln!(
            b,
            r#"  <img src="../{}" alt="{}"{style_attr}/>"#,
            xml_escape_attr(rel),
            xml_escape_attr(alt)
        );
        if !title.is_empty() {
            let _ = writeln!(b, "  <figcaption>{}</figcaption>", xml_escape_text(&title));
        }
        b.push_str("</figure>\n");
    }

    fn write_image(&mut self, b: &mut String, blk: &ResolvedBlock, allow_ids: bool) {
        let id_str = self.id_attr(&blk.id, allow_ids);
        let alt = effective_image_alt_text(blk);
        if blk.unavailable || blk.asset.is_none() {
            let label = if alt.trim().is_empty() {
                self.t("图片不可用", "Image unavailable").to_string()
            } else {
                format!("{}{alt}", self.t("图片不可用: ", "Image unavailable: "))
            };
            let _ = writeln!(
                b,
                r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                xml_escape_text(self.t("图片", "Image")),
                xml_escape_text(&label)
            );
            return;
        }
        let asset = blk.asset.as_ref().expect("checked Some");
        let Some(rel) = self.asset_paths.get(&asset.asset_id).filter(|s| !s.is_empty()) else {
            let _ = writeln!(
                b,
                r#"<div class="df-card"{id_str}><div class="df-card-title">{}</div><p>{}</p></div>"#,
                xml_escape_text(self.t("图片", "Image")),
                xml_escape_text(self.t("图片不可用", "Image unavailable"))
            );
            return;
        };
        let align_class = figure_align_class(&blk.attrs);
        let mut style_parts = Vec::new();
        let w = int_attr(&blk.attrs, "width", 0);
        if w > 0 {
            style_parts.push(format!("width: min({w}px, 100%)"));
        }
        let h = int_attr(&blk.attrs, "height", 0);
        if h > 0 {
            style_parts.push(format!("max-height: {h}px"));
        }
        let style_attr = if !style_parts.is_empty() {
            format!(r#" style="{}""#, xml_escape_attr(&style_parts.join("; ")))
        } else {
            String::new()
        };
        let _ = writeln!(b, r#"<figure class="df-figure{align_class}"{id_str}>"#);
        let _ = writeln!(
            b,
            r#"  <img src="../{}" alt="{}"{style_attr}/>"#,
            xml_escape_attr(rel),
            xml_escape_attr(&alt)
        );
        if !alt.trim().is_empty() {
            let _ = writeln!(b, "  <figcaption>{}</figcaption>", xml_escape_text(&alt));
        }
        b.push_str("</figure>\n");
    }

    fn write_table(&mut self, b: &mut String, blk: &ResolvedBlock, ctx: RenderCtx) {
        let rows = &blk.content;
        if rows.is_empty() {
            return;
        }
        let tbl_style = table_border_style(&blk.attrs);
        let id_str = self.id_attr(&blk.id, ctx.allow_ids);
        let _ = writeln!(b, r#"<table class="df-table"{id_str}{tbl_style}>"#);

        let mut header_rows = 0usize;
        for r in rows {
            if r.content.iter().any(|c| c.block_type == "tableHeader") {
                header_rows += 1;
            } else {
                break;
            }
        }
        let cell_ctx = RenderCtx {
            in_table_cell: true,
            ..ctx
        };
        if header_rows > 0 {
            b.push_str("<thead>\n");
            self.write_table_rows(b, &rows[..header_rows], cell_ctx);
            b.push_str("</thead>\n");
        }
        if header_rows < rows.len() {
            b.push_str("<tbody>\n");
            self.write_table_rows(b, &rows[header_rows..], cell_ctx);
            b.push_str("</tbody>\n");
        }
        b.push_str("</table>\n");
    }

    fn write_table_rows(&mut self, b: &mut String, rows: &[ResolvedBlock], cell_ctx: RenderCtx) {
        for row in rows {
            b.push_str("  <tr>\n");
            for cell in &row.content {
                let tag = if cell.block_type == "tableHeader" {
                    "th"
                } else {
                    "td"
                };
                let mut attrs = String::new();
                let cs = int_attr(&cell.attrs, "colspan", 1);
                if cs > 1 {
                    let _ = write!(attrs, r#" colspan="{cs}""#);
                }
                let rs = int_attr(&cell.attrs, "rowspan", 1);
                if rs > 1 {
                    let _ = write!(attrs, r#" rowspan="{rs}""#);
                }
                let st = cell_style(&cell.attrs);
                if !st.is_empty() {
                    let _ = write!(attrs, r#" style="{}""#, xml_escape_attr(&st));
                }
                let _ = writeln!(b, "    <{tag}{attrs}>");
                if cell.content.is_empty() {
                    b.push_str("      <p>&#160;</p>\n");
                } else {
                    self.write_blocks(b, &cell.content, cell_ctx);
                }
                let _ = writeln!(b, "    </{tag}>");
            }
            b.push_str("  </tr>\n");
        }
    }

    fn render_inlines(&mut self, inlines: &[ResolvedInline]) -> String {
        if inlines.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for inl in inlines {
            match inl.inline_type.as_str() {
                "hardBreak" => out.push_str("<br/>"),
                "mention" => {
                    let name = if inl.display_name.is_empty() {
                        &inl.user_id
                    } else {
                        &inl.display_name
                    };
                    let _ = write!(
                        out,
                        r#"<span class="df-mention">@{}</span>"#,
                        xml_escape_text(name)
                    );
                }
                "inlineMath" => {
                    if let Ok(mathml) = latex_to_mathml(&inl.latex, false) {
                        self.used_mathml = true;
                        out.push_str(&mathml);
                    } else {
                        self.warn(
                            ExportWarningCode::MathDegraded,
                            "complex inlineMath degraded to monospace text in EPUB",
                        );
                        let _ = write!(
                            out,
                            r#"<code class="df-inline-code">{}</code>"#,
                            xml_escape_text(inl.latex.trim())
                        );
                    }
                }
                "text" => {
                    if !inl.text.is_empty() {
                        out.push_str(&self.render_text_run(&inl.text, &inl.marks));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn render_text_run(&self, text: &str, marks: &[ResolvedMark]) -> String {
        let has_code = marks.iter().any(|m| m.mark_type == "code");
        let mut out = xml_escape_text(text);
        if has_code {
            out = format!(r#"<code class="df-inline-code">{out}</code>"#);
        }
        for m in marks {
            match m.mark_type.as_str() {
                "code" => {}
                "bold" | "strong" => out = format!("<strong>{out}</strong>"),
                "italic" | "em" => out = format!("<em>{out}</em>"),
                "underline" => out = format!("<u>{out}</u>"),
                "sub" => out = format!("<sub>{out}</sub>"),
                "sup" => out = format!("<sup>{out}</sup>"),
                "strike" => out = format!("<s>{out}</s>"),
                "highlight" => {
                    let fill = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                        .map(normalize_hex_color)
                        .unwrap_or_else(|| "#FEF08A".to_string());
                    out = format!(
                        r#"<mark style="background-color: {}">{out}</mark>"#,
                        xml_escape_attr(&fill)
                    );
                }
                "textStyle" => {
                    let mut styles = Vec::new();
                    if let Some(col) = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                    {
                        styles.push(format!("color: {}", normalize_hex_color(col)));
                    }
                    let sz = int_attr(&m.attrs, "fontSize", 0);
                    if (8..=72).contains(&sz) {
                        styles.push(format!("font-size: {sz}pt"));
                    }
                    if !styles.is_empty() {
                        out = format!(
                            r#"<span style="{}">{out}</span>"#,
                            xml_escape_attr(&styles.join("; "))
                        );
                    }
                }
                "link" => {
                    let href = m.attrs.get("href").and_then(Value::as_str).unwrap_or("");
                    if let Some(target_id) = parse_internal_anchor_href(href) {
                        if let Some(resolved) = self.resolve_local_anchor(target_id) {
                            out = format!("<a href=\"#{}\">{out}</a>", xml_escape_attr(&resolved));
                        }
                    } else if is_safe_external_href(href) {
                        out = format!(r#"<a href="{}">{out}</a>"#, xml_escape_attr(href.trim()));
                    }
                }
                "documentLink" => {
                    if let Some(target) = self.doc.lookup_link_target(&m.attrs)
                        && target.in_scope
                        && let Some(href) = self.resolve_document_link_href(target)
                    {
                        out = format!(r#"<a href="{}">{out}</a>"#, xml_escape_attr(&href));
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn resolve_local_anchor(&self, target_id: &str) -> Option<String> {
        let block_set = self.direct_blocks.get(&self.doc.document_id)?;
        if block_set.is_empty() {
            return None;
        }
        if block_set.contains(target_id) {
            return Some(block_anchor_id(target_id));
        }
        let decoded = percent_decode_str(target_id).decode_utf8().ok()?;
        if !decoded.is_empty() && block_set.contains(decoded.as_ref()) {
            Some(block_anchor_id(&decoded))
        } else {
            None
        }
    }

    fn resolve_document_link_href(&self, target: &LinkTarget) -> Option<String> {
        let target_doc = target
            .target_doc_index
            .and_then(|idx| self.ordered_docs.get(idx))?;
        let target_file = self.chapter_files.get(&target_doc.document_id)?;
        if target_file.is_empty() {
            return None;
        }
        if !target.block_id.is_empty()
            && self
                .direct_blocks
                .get(&target_doc.document_id)
                .is_some_and(|set| set.contains(&target.block_id))
        {
            return Some(format!("{target_file}#{}", block_anchor_id(&target.block_id)));
        }
        Some(target_file.clone())
    }
}

pub(crate) fn block_anchor_id(block_id: &str) -> String {
    valid_xml_id(&format!("blk-{block_id}"))
}

pub(crate) fn valid_xml_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '.');
    if trimmed.is_empty() {
        return String::new();
    }
    let first = trimmed.as_bytes()[0];
    if first.is_ascii_digit() || first == b'-' || first == b'.' {
        format!("id-{trimmed}")
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn xml_escape_text(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn xml_escape_attr(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_valid_xml_char(ch: char) -> bool {
    let code = ch as u32;
    code == 0x9
        || code == 0xA
        || code == 0xD
        || (0x20..=0xD7FF).contains(&code)
        || (0xE000..=0xFFFD).contains(&code)
        || (0x10000..=0x10FFFF).contains(&code)
}

fn path_escape(segment: &str) -> String {
    utf8_percent_encode(segment, PATH_ESCAPE_SET).to_string()
}

fn block_align_indent_style(attrs: &Map<String, Value>) -> String {
    let mut parts = Vec::new();
    if let Some(align) = attrs.get("align").and_then(Value::as_str)
        && matches!(align, "left" | "center" | "right" | "justify")
    {
        parts.push(format!("text-align: {align}"));
    }
    let indent = int_attr(attrs, "indent", 0);
    if indent > 0 {
        parts.push(format!("margin-left: {}pt", indent * 16));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(r#" style="{}""#, xml_escape_attr(&parts.join("; ")))
    }
}

fn figure_align_class(attrs: &Map<String, Value>) -> &'static str {
    match attrs.get("align").and_then(Value::as_str) {
        Some("left") => " df-align-left",
        Some("right") => " df-align-right",
        _ => "",
    }
}

fn table_border_style(attrs: &Map<String, Value>) -> String {
    let has_any = attrs.contains_key("borderStyle")
        || attrs.contains_key("borderWidth")
        || attrs.contains_key("borderColor")
        || attrs.contains_key("borderOpacity");
    if !has_any {
        return String::new();
    }
    let style = attrs
        .get("borderStyle")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "dashed" | "dotted" | "none" | "solid"))
        .unwrap_or("solid");
    let width = int_attr(attrs, "borderWidth", 1).clamp(1, 8);
    let color = attrs
        .get("borderColor")
        .and_then(Value::as_str)
        .filter(|c| is_safe_hex_color(c))
        .map(|c| format!("#{}", blend_hex_on_white(c, int_attr(attrs, "borderOpacity", 100))))
        .unwrap_or_else(|| "#CBD5E1".to_string());
    format!(r#" style="border: {width}px {style} {color}""#)
}

fn cell_style(attrs: &Map<String, Value>) -> String {
    let mut parts = Vec::new();
    if let Some(bg) = attrs
        .get("backgroundColor")
        .and_then(Value::as_str)
        .filter(|c| is_safe_hex_color(c))
    {
        let hex = blend_hex_on_white(bg, int_attr(attrs, "backgroundOpacity", 100));
        parts.push(format!("background-color: #{hex}"));
    }
    if let Some(align) = attrs.get("align").and_then(Value::as_str)
        && matches!(align, "left" | "center" | "right")
    {
        parts.push(format!("text-align: {align}"));
    }
    let has_border = attrs.contains_key("borderStyle")
        || attrs.contains_key("borderWidth")
        || attrs.contains_key("borderColor")
        || attrs.contains_key("borderOpacity");
    if has_border {
        let style = attrs
            .get("borderStyle")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "dashed" | "dotted" | "none" | "solid"))
            .unwrap_or("solid");
        let width = int_attr(attrs, "borderWidth", 1).clamp(1, 8);
        let color = attrs
            .get("borderColor")
            .and_then(Value::as_str)
            .filter(|c| is_safe_hex_color(c))
            .map(|c| format!("#{}", blend_hex_on_white(c, int_attr(attrs, "borderOpacity", 100))))
            .unwrap_or_else(|| "#CBD5E1".to_string());
        parts.push(format!("border: {width}px {style} {color}"));
    }
    parts.join("; ")
}

fn blend_hex_on_white(raw: &str, opacity: i64) -> String {
    let c = raw.trim().trim_start_matches('#');
    let full = if c.len() == 3 {
        let b = c.as_bytes();
        String::from_utf8(vec![b[0], b[0], b[1], b[1], b[2], b[2]]).unwrap_or_default()
    } else {
        c.to_string()
    };
    if full.len() != 6 {
        return "CBD5E1".to_string();
    }
    let (Ok(r), Ok(g), Ok(b)) = (
        i64::from_str_radix(&full[0..2], 16),
        i64::from_str_radix(&full[2..4], 16),
        i64::from_str_radix(&full[4..6], 16),
    ) else {
        return "CBD5E1".to_string();
    };
    let op = opacity.clamp(0, 100);
    let blend = |ch: i64| (ch * op + 255 * (100 - op)) / 100;
    format!("{:02X}{:02X}{:02X}", blend(r), blend(g), blend(b))
}

fn parse_internal_anchor_href(href: &str) -> Option<&str> {
    let trimmed = href.trim();
    let target = trimmed.strip_prefix('#')?.trim();
    (!target.is_empty()).then_some(target)
}

fn is_safe_external_href(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

fn is_safe_hex_color(raw: &str) -> bool {
    let c = raw.trim().trim_start_matches('#');
    (c.len() == 3 || c.len() == 6) && c.bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalize_hex_color(raw: &str) -> String {
    let c = raw.trim().trim_start_matches('#');
    if c.len() == 3 {
        let b = c.as_bytes();
        let expanded = String::from_utf8(vec![b[0], b[0], b[1], b[1], b[2], b[2]])
            .unwrap_or_default()
            .to_ascii_uppercase();
        format!("#{expanded}")
    } else {
        format!("#{}", c.to_ascii_uppercase())
    }
}

fn sanitize_lang(lang: &str) -> String {
    lang.trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(*c, '-' | '_' | '+' | '#'))
        .collect()
}

fn int_attr(attrs: &Map<String, Value>, key: &str, fallback: i64) -> i64 {
    let Some(val) = attrs.get(key) else {
        return fallback;
    };
    if let Some(i) = val.as_i64() {
        i
    } else if let Some(u) = val.as_u64() {
        u as i64
    } else if let Some(f) = val.as_f64() {
        f as i64
    } else {
        fallback
    }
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

pub(crate) fn doc_display_title(n: &ExportNode) -> String {
    if !n.title.trim().is_empty() {
        n.title.clone()
    } else if !n.slug.trim().is_empty() {
        n.slug.clone()
    } else if !n.document_id.trim().is_empty() {
        n.document_id.clone()
    } else {
        "Document".to_string()
    }
}

pub(crate) fn folder_display_title(title: &str, slug: &str) -> String {
    if !title.trim().is_empty() {
        title.to_string()
    } else if !slug.trim().is_empty() {
        slug.to_string()
    } else {
        "Section".to_string()
    }
}
