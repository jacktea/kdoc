//! Block XML emitters mirroring `transfer/docx/writer.go`.

use serde_json::Value;

use kdoc_transfer::{
    ExportWarningCode, ResolvedBlock, ResolvedInline, callout_label, drawing_key,
    effective_drawing_title, effective_image_alt_text,
};

use crate::omml::latex_to_omml_aligned;
use crate::writer::inlines::write_inlines;
use crate::writer::table::{write_columns, write_table};
use crate::writer::{
    DocWriter, WriteCtx, align_to_ooxml, bookmark_name, clamp_avail_width,
    ensure_cell_ends_with_paragraph, inject_bookmark_wrap, int_attr, shrink_avail_width,
    twips_to_max_emu,
};
use crate::xml_dom::{xml_escape_attr, xml_escape_text};

pub(crate) fn write_blocks(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blocks: &[ResolvedBlock],
    indent_twips: i32,
    avail_width_twips: i32,
) {
    write_block_list(w, b, blocks, indent_twips, avail_width_twips, false, false, false);
}

pub(crate) fn write_cell_blocks(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blocks: &[ResolvedBlock],
    avail_width_twips: i32,
) {
    write_block_list(w, b, blocks, 0, avail_width_twips, true, true, true);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn write_block_list(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blocks: &[ResolvedBlock],
    indent_twips: i32,
    avail_width_twips: i32,
    in_table_cell: bool,
    can_first: bool,
    can_last: bool,
) {
    for (i, blk) in blocks.iter().enumerate() {
        let ctx = WriteCtx {
            in_table_cell,
            is_first: in_table_cell && can_first && i == 0,
            is_last: in_table_cell && can_last && i + 1 == blocks.len(),
        };
        write_block(w, b, blk, indent_twips, avail_width_twips, ctx);
    }
}

pub(crate) fn write_cell_para_spacing(b: &mut String, before: i32, after: i32) {
    b.push_str(&format!(
        r#"<w:spacing w:before="{before}" w:after="{after}" w:line="240" w:lineRule="auto"/>"#
    ));
}

pub(crate) fn write_trailing_table_spacer(b: &mut String, ctx: WriteCtx) {
    if !ctx.in_table_cell {
        b.push_str(r#"<w:p><w:pPr><w:spacing w:after="80"/></w:pPr></w:p>"#);
    } else if ctx.is_last {
        b.push_str(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/><w:szCs w:val="2"/></w:rPr></w:pPr></w:p>"#,
        );
    } else {
        b.push_str(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="60" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="8"/><w:szCs w:val="8"/></w:rPr></w:pPr></w:p>"#,
        );
    }
}

fn callout_palette(kind: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "tip" => ("tip", "10B981", "ECFDF5"),
        "warning" => ("warning", "F59E0B", "FFFBEB"),
        "danger" => ("danger", "EF4444", "FEF2F2"),
        _ => ("info", "3B82F6", "EFF6FF"),
    }
}

impl DocWriter<'_> {
    pub(crate) fn render_simple_heading(&mut self, level: i32, text: &str, id: &str) -> String {
        let bm_id = self.alloc_bookmark_id();
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading{}"/></w:pPr><w:bookmarkStart w:id="{bm_id}" w:name="{}"/><w:r><w:t xml:space="preserve">{}</w:t></w:r><w:bookmarkEnd w:id="{bm_id}"/></w:p>"#,
            level.clamp(1, 6),
            xml_escape_attr(&bookmark_name(id)),
            xml_escape_text(text)
        )
    }
}

fn write_align_and_indent(b: &mut String, align: &str, indent_twips: i32) {
    let jc = align_to_ooxml(align);
    if !jc.is_empty() {
        b.push_str(&format!(r#"<w:jc w:val="{jc}"/>"#));
    }
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:ind w:left="{indent_twips}"/>"#));
    }
}

fn write_block(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    if let Some(rt) = w.opts.round_trip.as_ref() {
        if blk.block_type == "section" {
            let dec = rt
                .section_decorator
                .map(|f| f(blk))
                .unwrap_or_default();
            let prev_suppress = w.suppress_heading_numbering;
            if dec.suppress_heading_numbering {
                w.suppress_heading_numbering = true;
            }
            let mut sec_buf = dec.prefix_xml;
            write_block_list(
                w,
                &mut sec_buf,
                &blk.content,
                indent_twips + dec.extra_indent_twips,
                shrink_avail_width(avail_width_twips, dec.extra_indent_twips),
                ctx.in_table_cell,
                ctx.is_first,
                ctx.is_last,
            );
            w.suppress_heading_numbering = prev_suppress;
            if let Some(bm) = rt.section_bookmarks.get(&blk.id).filter(|s| !s.is_empty()) {
                let bm_id = w.alloc_bookmark_id();
                b.push_str(&inject_bookmark_wrap(&sec_buf, bm_id, bm));
            } else {
                b.push_str(&sec_buf);
            }
            return;
        }
        if let Some(bm) = rt.block_bookmarks.get(&blk.id).filter(|s| !s.is_empty()) {
            let mut blk_buf = String::new();
            write_block_inner(w, &mut blk_buf, blk, indent_twips, avail_width_twips, ctx);
            let bm_id = w.alloc_bookmark_id();
            b.push_str(&inject_bookmark_wrap(&blk_buf, bm_id, bm));
            return;
        }
    }
    write_block_inner(w, b, blk, indent_twips, avail_width_twips, ctx);
}

fn write_block_inner(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    match blk.block_type.as_str() {
        "heading" => {
            let num_label = if w.suppress_heading_numbering {
                String::new()
            } else {
                w.heading_tracker.next_for_resolved_block(blk)
            };
            let mut level = int_attr(&blk.attrs, "level", 2);
            if w.multi_doc {
                level += w.heading_offset;
            }
            level = level.clamp(1, 6);
            let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
            let indent_attr = int_attr(&blk.attrs, "indent", 0);
            b.push_str(&format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading{level}"/>"#));
            if ctx.in_table_cell {
                let before = if ctx.is_first { 0 } else { 140 };
                let after = if ctx.is_last { 0 } else { 100 };
                write_cell_para_spacing(b, before, after);
            }
            write_align_and_indent(b, align, indent_twips + indent_attr * 360);
            b.push_str("</w:pPr>");
            let doc_id = w.current_doc_id();
            let bm_name = w.resolve_block_bookmark(&doc_id, &blk.id);
            let bm_id = if !bm_name.is_empty() {
                let id = w.alloc_bookmark_id();
                b.push_str(&format!(
                    r#"<w:bookmarkStart w:id="{id}" w:name="{}"/>"#,
                    xml_escape_attr(&bm_name)
                ));
                Some(id)
            } else {
                None
            };
            if !num_label.is_empty() {
                let mark_num = w
                    .opts
                    .round_trip
                    .as_ref()
                    .is_some_and(|rt| rt.mark_heading_numbers);
                if mark_num {
                    b.push_str(&format!(
                        r#"<w:r><w:rPr><w:rStyle w:val="DFHeadingNum"/></w:rPr><w:t xml:space="preserve">{} </w:t></w:r>"#,
                        xml_escape_text(&num_label)
                    ));
                } else {
                    b.push_str(&format!(
                        r#"<w:r><w:t xml:space="preserve">{} </w:t></w:r>"#,
                        xml_escape_text(&num_label)
                    ));
                }
            }
            write_inlines(w, b, &blk.inlines);
            if let Some(id) = bm_id {
                b.push_str(&format!(r#"<w:bookmarkEnd w:id="{id}"/>"#));
            }
            b.push_str("</w:p>");
        }
        "paragraph" => {
            let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
            let indent_attr = int_attr(&blk.attrs, "indent", 0);
            let total_indent = indent_twips + indent_attr * 360;
            b.push_str("<w:p>");
            if ctx.in_table_cell || !align.is_empty() || total_indent > 0 {
                b.push_str("<w:pPr>");
                if ctx.in_table_cell {
                    write_cell_para_spacing(b, 0, if ctx.is_last { 0 } else { 80 });
                }
                write_align_and_indent(b, align, total_indent);
                b.push_str("</w:pPr>");
            }
            write_inlines(w, b, &blk.inlines);
            b.push_str("</w:p>");
        }
        "blockquote" => write_blockquote(
            w,
            b,
            &blk.content,
            indent_twips + 360,
            shrink_avail_width(avail_width_twips, 360),
            ctx,
        ),
        "codeBlock" => write_code_block(b, blk, indent_twips, avail_width_twips, ctx),
        "divider" => {
            if ctx.in_table_cell {
                let before = if ctx.is_first { 0 } else { 60 };
                let after = if ctx.is_last { 0 } else { 60 };
                b.push_str(&format!(
                    r#"<w:p><w:pPr><w:spacing w:before="{before}" w:after="{after}" w:line="240" w:lineRule="auto"/><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="CBD5E1"/></w:pBdr></w:pPr></w:p>"#
                ));
            } else {
                b.push_str(
                    r#"<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="CBD5E1"/></w:pBdr></w:pPr></w:p>"#,
                );
            }
        }
        "bulletList" => write_list(w, b, blk, 1, 0, false, indent_twips, avail_width_twips, ctx),
        "orderedList" => {
            let start = int_attr(&blk.attrs, "start", 1);
            let num_id = w.alloc_num_id(start, 0);
            write_list(w, b, blk, num_id, 0, false, indent_twips, avail_width_twips, ctx);
        }
        "taskList" => write_list(w, b, blk, 0, 0, true, indent_twips, avail_width_twips, ctx),
        "image" => write_image(w, b, blk, indent_twips, avail_width_twips, ctx),
        "attachment" => write_attachment(w, b, blk, indent_twips, ctx),
        "table" => write_table(w, b, blk, indent_twips, avail_width_twips, ctx),
        "columns" => write_columns(w, b, blk, indent_twips, avail_width_twips, ctx),
        "callout" => write_callout(w, b, blk, indent_twips, avail_width_twips, ctx),
        "steps" => write_steps(w, b, blk, indent_twips, avail_width_twips, ctx),
        "tabs" => write_tabs(w, b, blk, indent_twips, avail_width_twips, ctx),
        "details" => write_details(w, b, blk, indent_twips, avail_width_twips, ctx),
        "snippetRef" => {
            if blk.unavailable {
                write_neutral_box(b, w.t("引用片段不可用", "Snippet unavailable"), indent_twips, ctx);
            } else {
                write_block_list(
                    w,
                    b,
                    &blk.snippet_blocks,
                    indent_twips,
                    avail_width_twips,
                    ctx.in_table_cell,
                    ctx.is_first,
                    ctx.is_last,
                );
            }
        }
        "documentRef" => {
            if blk.unavailable || blk.document_ref_blocks.is_empty() {
                write_neutral_box(
                    b,
                    w.t("引用内容不可用", "Referenced content unavailable"),
                    indent_twips,
                    ctx,
                );
            } else {
                write_document_ref_box(w, b, blk, indent_twips, avail_width_twips, ctx);
            }
        }
        "apiRef" => write_api_ref_box(w, b, blk, indent_twips, ctx),
        "embed" => write_embed_box(w, b, blk, indent_twips, ctx),
        "mathBlock" => write_math_block(w, b, blk, indent_twips, avail_width_twips, ctx),
        "mermaidBlock" => write_mermaid_block(w, b, blk, indent_twips, avail_width_twips, ctx),
        "drawingBlock" => write_drawing_block(w, b, blk, indent_twips, avail_width_twips, ctx),
        _ => {
            if !blk.content.is_empty() {
                write_block_list(
                    w,
                    b,
                    &blk.content,
                    indent_twips,
                    avail_width_twips,
                    ctx.in_table_cell,
                    ctx.is_first,
                    ctx.is_last,
                );
            }
        }
    }
}

fn write_blockquote(
    w: &mut DocWriter<'_>,
    b: &mut String,
    children: &[ResolvedBlock],
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    for (i, child) in children.iter().enumerate() {
        let child_ctx = WriteCtx {
            in_table_cell: ctx.in_table_cell,
            is_first: ctx.is_first && i == 0,
            is_last: ctx.is_last && i + 1 == children.len(),
        };
        if matches!(child.block_type.as_str(), "paragraph" | "heading") {
            b.push_str("<w:p><w:pPr>");
            if child_ctx.in_table_cell {
                write_cell_para_spacing(b, 0, if child_ctx.is_last { 0 } else { 60 });
            }
            b.push_str(&format!(
                r#"<w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="CBD5E1"/></w:pBdr><w:ind w:left="{indent_twips}"/></w:pPr>"#
            ));
            write_inlines(w, b, &child.inlines);
            b.push_str("</w:p>");
        } else {
            write_block(w, b, child, indent_twips, avail_width_twips, child_ctx);
        }
    }
}

fn write_code_block(
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let lang = blk.attrs.get("language").and_then(Value::as_str).unwrap_or("");
    let title = blk
        .attrs
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let mut raw_lines: Vec<&str> = Vec::new();
    for inl in &blk.inlines {
        if !inl.text.is_empty() {
            raw_lines.extend(inl.text.split('\n'));
        }
    }
    if raw_lines.is_empty() {
        raw_lines.push("");
    }
    let cell_width = clamp_avail_width(avail_width_twips);
    b.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="{cell_width}" w:type="dxa"/>"#
    ));
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:tblInd w:w="{indent_twips}" w:type="dxa"/>"#));
    }
    b.push_str(&format!(
        r#"<w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:left w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:right w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/></w:tblBorders><w:tblCellMar><w:top w:w="120" w:type="dxa"/><w:left w:w="160" w:type="dxa"/><w:bottom w:w="120" w:type="dxa"/><w:right w:w="160" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{cell_width}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{cell_width}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/></w:tcPr>"#
    ));
    if !title.is_empty() || !lang.is_empty() {
        b.push_str(r#"<w:p><w:pPr><w:spacing w:after="60"/>"#);
        if !title.is_empty() && !lang.is_empty() {
            let tab_pos = (cell_width - 320).max(1000);
            b.push_str(&format!(
                r#"<w:tabs><w:tab w:val="right" w:pos="{tab_pos}"/></w:tabs>"#
            ));
        }
        b.push_str(
            r#"<w:pBdr><w:bottom w:val="single" w:sz="4" w:space="4" w:color="E2E8F0"/></w:pBdr></w:pPr>"#,
        );
        if !title.is_empty() {
            b.push_str(&format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:eastAsia="Noto Sans Mono CJK SC" w:cs="Consolas"/><w:b/><w:color w:val="334155"/><w:sz w:val="18"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                xml_escape_text(title)
            ));
        }
        if !title.is_empty() && !lang.is_empty() {
            b.push_str(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/></w:rPr><w:tab/></w:r>"#,
            );
        }
        if !lang.is_empty() {
            b.push_str(&format!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:b/><w:color w:val="64748B"/><w:sz w:val="18"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                xml_escape_text(lang)
            ));
        }
        b.push_str("</w:p>");
    }
    for line in raw_lines {
        b.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:eastAsia="Noto Sans Mono CJK SC" w:cs="Consolas"/><w:color w:val="0F172A"/><w:sz w:val="19"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape_text(line)
        ));
    }
    b.push_str("</w:tc></w:tr></w:tbl>");
    write_trailing_table_spacer(b, ctx);
}

#[allow(clippy::too_many_arguments)]
fn write_list(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    num_id: i32,
    level: i32,
    is_task: bool,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let level = level.min(8);
    for (item_idx, item) in blk.content.iter().enumerate() {
        let checked = item
            .attrs
            .get("checked")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut wrote_first_para = false;
        for (child_idx, child) in item.content.iter().enumerate() {
            let is_last_in_list =
                item_idx + 1 == blk.content.len() && child_idx + 1 == item.content.len();
            let child_ctx = WriteCtx {
                in_table_cell: ctx.in_table_cell,
                is_first: false,
                is_last: ctx.is_last && is_last_in_list,
            };
            match child.block_type.as_str() {
                "bulletList" => {
                    write_list(w, b, child, 1, level + 1, false, indent_twips, avail_width_twips, child_ctx);
                }
                "orderedList" => {
                    let sub_num_id = w.alloc_num_id(int_attr(&child.attrs, "start", 1), level + 1);
                    write_list(w, b, child, sub_num_id, level + 1, false, indent_twips, avail_width_twips, child_ctx);
                }
                "taskList" => {
                    write_list(w, b, child, 0, level + 1, true, indent_twips, avail_width_twips, child_ctx);
                }
                "paragraph" | "heading" => {
                    b.push_str("<w:p><w:pPr>");
                    if ctx.in_table_cell {
                        let after = if is_last_in_list {
                            if ctx.is_last { 0 } else { 80 }
                        } else {
                            40
                        };
                        write_cell_para_spacing(b, 0, after);
                    }
                    if !wrote_first_para && !is_task {
                        b.push_str(&format!(
                            r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num_id}"/></w:numPr>"#
                        ));
                    } else {
                        b.push_str(&format!(
                            r#"<w:ind w:left="{}"/>"#,
                            indent_twips + (level + 1) * 360
                        ));
                    }
                    b.push_str("</w:pPr>");
                    if is_task && !wrote_first_para {
                        let box_ch = if checked { "☑ " } else { "☐ " };
                        b.push_str(&format!(
                            r#"<w:r><w:t xml:space="preserve">{box_ch}</w:t></w:r>"#
                        ));
                    }
                    write_inlines(w, b, &child.inlines);
                    b.push_str("</w:p>");
                    wrote_first_para = true;
                }
                _ => {
                    let delta = (level + 1) * 360;
                    write_block(
                        w,
                        b,
                        child,
                        indent_twips + delta,
                        shrink_avail_width(avail_width_twips, delta),
                        child_ctx,
                    );
                    wrote_first_para = true;
                }
            }
        }
    }
}

fn write_callout(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let raw_kind = blk.attrs.get("kind").and_then(Value::as_str).unwrap_or("info");
    let (kind, accent, fill) = callout_palette(raw_kind);
    let label = callout_label(kind, w.locale());
    let cell_width = clamp_avail_width(avail_width_twips);
    b.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="{cell_width}" w:type="dxa"/>"#
    ));
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:tblInd w:w="{indent_twips}" w:type="dxa"/>"#));
    }
    b.push_str(&format!(
        r#"<w:tblBorders><w:top w:val="none"/><w:bottom w:val="none"/><w:right w:val="none"/><w:left w:val="single" w:sz="24" w:space="0" w:color="{accent}"/></w:tblBorders><w:tblCellMar><w:top w:w="100" w:type="dxa"/><w:left w:w="180" w:type="dxa"/><w:bottom w:w="100" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{cell_width}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{cell_width}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="{fill}"/></w:tcPr>"#
    ));
    let mut cell_buf = format!(
        r#"<w:p><w:pPr><w:spacing w:after="60"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="{accent}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        xml_escape_text(label)
    );
    if !blk.content.is_empty() {
        write_block_list(
            w,
            &mut cell_buf,
            &blk.content,
            0,
            shrink_avail_width(cell_width, 320),
            true,
            false,
            true,
        );
    }
    b.push_str(&ensure_cell_ends_with_paragraph(&cell_buf));
    b.push_str("</w:tc></w:tr></w:tbl>");
    write_trailing_table_spacer(b, ctx);
}

fn write_steps(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let child_avail = shrink_avail_width(avail_width_twips, 360);
    for (idx, step) in blk.content.iter().enumerate() {
        b.push_str("<w:p><w:pPr>");
        if ctx.in_table_cell {
            write_cell_para_spacing(b, if ctx.is_first && idx == 0 { 0 } else { 80 }, 40);
        } else {
            b.push_str(r#"<w:spacing w:before="80" w:after="40"/>"#);
        }
        let step_label = if w.is_zh() {
            format!("步骤 {}", idx + 1)
        } else {
            format!("Step {}", idx + 1)
        };
        b.push_str(&format!(
            r#"<w:ind w:left="{indent_twips}"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="1D4ED8"/></w:rPr><w:t xml:space="preserve">{step_label}</w:t></w:r></w:p>"#
        ));
        write_block_list(
            w,
            b,
            &step.content,
            indent_twips + 360,
            child_avail,
            ctx.in_table_cell,
            false,
            ctx.is_last && idx + 1 == blk.content.len(),
        );
    }
}

fn write_tabs(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let child_avail = shrink_avail_width(avail_width_twips, 240);
    for (idx, tab) in blk.content.iter().enumerate() {
        let label = tab
            .attrs
            .get("label")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Tab");
        b.push_str("<w:p><w:pPr>");
        if ctx.in_table_cell {
            write_cell_para_spacing(b, if ctx.is_first && idx == 0 { 0 } else { 100 }, 60);
        } else {
            b.push_str(r#"<w:spacing w:before="100" w:after="60"/>"#);
        }
        b.push_str(&format!(
            r#"<w:ind w:left="{indent_twips}"/><w:pBdr><w:bottom w:val="single" w:sz="4" w:space="2" w:color="CBD5E1"/></w:pBdr></w:pPr><w:r><w:rPr><w:b/><w:color w:val="0F172A"/></w:rPr><w:t xml:space="preserve">[Tab] {}</w:t></w:r></w:p>"#,
            xml_escape_text(label)
        ));
        write_block_list(
            w,
            b,
            &tab.content,
            indent_twips + 240,
            child_avail,
            ctx.in_table_cell,
            false,
            ctx.is_last && idx + 1 == blk.content.len(),
        );
    }
}

fn write_details(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let summary = blk
        .attrs
        .get("summary")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| w.t("详情", "Details"));
    b.push_str("<w:p><w:pPr>");
    if ctx.in_table_cell {
        let before = if ctx.is_first { 0 } else { 80 };
        let after = if ctx.is_last && blk.content.is_empty() { 0 } else { 40 };
        write_cell_para_spacing(b, before, after);
    } else {
        b.push_str(r#"<w:spacing w:before="80" w:after="40"/>"#);
    }
    b.push_str(&format!(
        r#"<w:ind w:left="{indent_twips}"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">▸ {}</w:t></w:r></w:p>"#,
        xml_escape_text(summary)
    ));
    write_block_list(
        w,
        b,
        &blk.content,
        indent_twips + 360,
        shrink_avail_width(avail_width_twips, 360),
        ctx.in_table_cell,
        false,
        ctx.is_last,
    );
}

fn write_image(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let alt = effective_image_alt_text(blk);
    let caption = alt.trim();
    let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
    let Some(asset) = blk
        .asset
        .as_ref()
        .filter(|a| !blk.unavailable && (!a.data.is_empty() || a.open_stream.is_some()))
    else {
        let label = if caption.is_empty() {
            w.t("图片不可用", "Image unavailable")
        } else {
            caption
        };
        write_neutral_box(
            b,
            &format!("[{}: {label}]", w.t("图片不可用", "Image unavailable")),
            indent_twips,
            ctx,
        );
        return;
    };
    let asset_id = asset.asset_id.clone();
    let asset_clone = asset.clone();
    let Some((r_id, cx, cy)) = w.ensure_embedded_image(
        &asset_clone,
        int_attr(&blk.attrs, "width", 0),
        int_attr(&blk.attrs, "height", 0),
        twips_to_max_emu(avail_width_twips),
    ) else {
        let doc_id = w.current_doc_id();
        w.bundle.add_warning(
            ExportWarningCode::ImageUnavailable,
            &format!("unsupported or corrupt image {asset_id:?}"),
            &doc_id,
        );
        let msg = if caption.is_empty() {
            format!("[{}]", w.t("图片不可用", "Image unavailable"))
        } else {
            format!("[{}: {caption}]", w.t("图片不可用", "Image unavailable"))
        };
        write_neutral_box(b, &msg, indent_twips, ctx);
        return;
    };
    emit_inline_drawing_para(w, b, "Image", &alt, &r_id, cx, cy, align, indent_twips, !caption.is_empty(), ctx);
    if !caption.is_empty() {
        write_centered_caption_paragraph(b, caption, align, indent_twips, avail_width_twips, cx, ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_inline_drawing_para(
    w: &mut DocWriter<'_>,
    b: &mut String,
    name_prefix: &str,
    descr: &str,
    r_id: &str,
    cx: i64,
    cy: i64,
    align: &str,
    indent_twips: i32,
    has_caption: bool,
    ctx: WriteCtx,
) {
    b.push_str("<w:p>");
    if ctx.in_table_cell || !align.is_empty() || indent_twips > 0 || has_caption {
        b.push_str("<w:pPr>");
        if ctx.in_table_cell {
            let after = if has_caption {
                80
            } else if ctx.is_last {
                0
            } else {
                100
            };
            write_cell_para_spacing(b, 0, after);
        } else if has_caption {
            b.push_str(r#"<w:spacing w:after="80"/>"#);
        }
        if has_caption {
            b.push_str("<w:keepNext/>");
        }
        write_align_and_indent(b, align, indent_twips);
        b.push_str("</w:pPr>");
    }
    let id = w.next_img_seq;
    w.next_img_seq += 1;
    b.push_str(&format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="{name_prefix} {id}" descr="{}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="{name_prefix} {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
        xml_escape_attr(descr),
        xml_escape_attr(r_id)
    ));
}

fn write_centered_caption_paragraph(
    b: &mut String,
    caption: &str,
    align: &str,
    indent_twips: i32,
    avail_width_twips: i32,
    img_width_emu: i64,
    ctx: WriteCtx,
) {
    b.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Caption"/>"#);
    if ctx.in_table_cell {
        write_cell_para_spacing(b, 0, if ctx.is_last { 0 } else { 120 });
    }
    b.push_str(r#"<w:jc w:val="center"/>"#);
    let avail = clamp_avail_width(avail_width_twips);
    let img_twips = if img_width_emu / 635 > 0 {
        (img_width_emu / 635) as i32
    } else {
        avail
    };
    let box_twips = img_twips.max(1600).min(avail);
    let mut left_ind = indent_twips;
    let mut right_ind = 0;
    match align {
        "center" => {}
        "right" => {
            if box_twips < avail - indent_twips {
                left_ind = avail - box_twips;
            }
        }
        _ => {
            if box_twips < avail - indent_twips {
                right_ind = avail - indent_twips - box_twips;
            }
        }
    }
    if left_ind > 0 && right_ind > 0 {
        b.push_str(&format!(r#"<w:ind w:left="{left_ind}" w:right="{right_ind}"/>"#));
    } else if left_ind > 0 {
        b.push_str(&format!(r#"<w:ind w:left="{left_ind}"/>"#));
    } else if right_ind > 0 {
        b.push_str(&format!(r#"<w:ind w:right="{right_ind}"/>"#));
    }
    b.push_str("</w:pPr>");
    for (i, line) in caption.split('\n').enumerate() {
        if i > 0 {
            b.push_str("<w:r><w:br/></w:r>");
        }
        if !line.is_empty() {
            b.push_str(&format!(
                r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
                xml_escape_text(line)
            ));
        }
    }
    b.push_str("</w:p>");
}

fn write_attachment(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    ctx: WriteCtx,
) {
    let Some(asset) = blk.asset.as_ref().filter(|_| !blk.unavailable) else {
        write_neutral_box(b, w.t("附件不可用", "Attachment unavailable"), indent_twips, ctx);
        return;
    };
    let msg = if w.is_zh() {
        format!("附件: {} ({}, {} bytes)", asset.filename, asset.media_type, asset.byte_size)
    } else {
        format!("Attachment: {} ({}, {} bytes)", asset.filename, asset.media_type, asset.byte_size)
    };
    write_neutral_box(b, &msg, indent_twips, ctx);
}

fn write_document_ref_box(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let cell_width = clamp_avail_width(avail_width_twips);
    b.push_str(&format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="{cell_width}" w:type="dxa"/>"#
    ));
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:tblInd w:w="{indent_twips}" w:type="dxa"/>"#));
    }
    b.push_str(&format!(
        r#"<w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:right w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:left w:val="single" w:sz="18" w:space="0" w:color="64748B"/></w:tblBorders><w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:left w:w="140" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="{cell_width}"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="{cell_width}" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/></w:tcPr>"#
    ));
    let mut cell_buf = String::new();
    if !blk.document_ref_title.is_empty() {
        let label = format!("{}{}", w.t("引用: ", "Reference: "), blk.document_ref_title);
        cell_buf.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val="475569"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape_text(&label)
        ));
    }
    write_block_list(
        w,
        &mut cell_buf,
        &blk.document_ref_blocks,
        0,
        shrink_avail_width(cell_width, 280),
        true,
        blk.document_ref_title.is_empty(),
        true,
    );
    b.push_str(&ensure_cell_ends_with_paragraph(&cell_buf));
    b.push_str("</w:tc></w:tr></w:tbl>");
    write_trailing_table_spacer(b, ctx);
}

fn write_api_ref_box(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    ctx: WriteCtx,
) {
    let api_id = blk.attrs.get("apiDefinitionId").and_then(Value::as_str).unwrap_or("");
    let op_id = blk.attrs.get("operationId").and_then(Value::as_str).unwrap_or("");
    let prefix = w.t("API 引用: ", "API Reference: ");
    let label = if let Some(info) = &blk.api_info {
        let title = if info.title.is_empty() { api_id } else { info.title.as_str() };
        let summary_suffix = if info.summary.trim().is_empty() {
            String::new()
        } else {
            format!(" — {}", info.summary.trim())
        };
        if !info.method.is_empty() && !info.path.is_empty() {
            format!("{prefix}{title} ({} {}){summary_suffix}", info.method, info.path)
        } else {
            format!("{prefix}{title}{summary_suffix}")
        }
    } else if !op_id.is_empty() {
        format!("{prefix}{api_id}#{op_id}")
    } else {
        format!("{prefix}{api_id}")
    };
    write_neutral_box(b, &label, indent_twips, ctx);
}

fn write_embed_box(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    ctx: WriteCtx,
) {
    let provider = blk.attrs.get("provider").and_then(Value::as_str).unwrap_or("");
    let res_id = blk.attrs.get("resourceId").and_then(Value::as_str).unwrap_or("");
    let (label, href) = match provider {
        "youtube" => (w.t("YouTube 视频", "YouTube Video"), format!("https://www.youtube.com/watch?v={res_id}")),
        "vimeo" => (w.t("Vimeo 视频", "Vimeo Video"), format!("https://vimeo.com/{res_id}")),
        "figma" => (w.t("Figma 设计", "Figma Design"), format!("https://www.figma.com/{res_id}")),
        "bilibili" => (w.t("Bilibili 视频", "Bilibili Video"), format!("https://www.bilibili.com/video/{res_id}")),
        "codesandbox" => (w.t("CodeSandbox 示例", "CodeSandbox Demo"), format!("https://codesandbox.io/s/{res_id}")),
        _ => {
            write_neutral_box(b, w.t("嵌入内容不可用", "Embed unavailable"), indent_twips, ctx);
            return;
        }
    };
    let r_id = w.register_external_link(&href);
    b.push_str("<w:p><w:pPr>");
    if ctx.in_table_cell {
        write_cell_para_spacing(b, 0, if ctx.is_last { 0 } else { 80 });
    }
    b.push_str(&format!(
        r#"<w:ind w:left="{indent_twips}"/></w:pPr><w:hyperlink r:id="{}"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t xml:space="preserve">{} ({})</w:t></w:r></w:hyperlink></w:p>"#,
        xml_escape_attr(&r_id),
        xml_escape_text(label),
        xml_escape_text(&href)
    ));
}

fn write_math_block(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let latex = blk.attrs.get("latex").and_then(Value::as_str).unwrap_or("");
    let align = blk
        .attrs
        .get("align")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("center");
    if let Ok(omml) = latex_to_omml_aligned(latex, true, align) {
        b.push_str("<w:p><w:pPr>");
        if ctx.in_table_cell {
            write_cell_para_spacing(b, 0, if ctx.is_last { 0 } else { 80 });
        }
        write_align_and_indent(b, align, indent_twips);
        b.push_str("</w:pPr>");
        b.push_str(&omml);
        b.push_str("</w:p>");
        return;
    }
    let doc_id = w.current_doc_id();
    w.bundle.add_warning(
        ExportWarningCode::MathDegraded,
        "complex mathBlock degraded to monospace box in .docx",
        &doc_id,
    );
    let mut attrs = serde_json::Map::new();
    attrs.insert("language".to_string(), Value::String("latex".to_string()));
    let fallback = ResolvedBlock {
        block_type: "codeBlock".to_string(),
        attrs,
        inlines: vec![ResolvedInline {
            inline_type: "text".to_string(),
            text: latex.to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    write_code_block(b, &fallback, indent_twips, avail_width_twips, ctx);
}

fn write_mermaid_block(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    if let Some(mr) = blk.mermaid_render.as_ref().filter(|m| !m.data.is_empty()) {
        let req_w = if mr.width_px > 0 { (mr.width_px / 2).max(1) } else { 0 };
        let key = format!("mermaid:{}", mr.code_sha256);
        let data = mr.data.clone();
        let mt = mr.media_type.clone();
        if let Some((r_id, cx, cy)) =
            w.ensure_embedded_bytes(&key, &data, "png", &mt, req_w, 0, twips_to_max_emu(avail_width_twips))
        {
            let align = blk
                .attrs
                .get("align")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("center");
            emit_inline_drawing_para(w, b, "Mermaid", "Mermaid Diagram", &r_id, cx, cy, align, indent_twips, false, ctx);
            return;
        }
    }
    let code = blk.attrs.get("code").and_then(Value::as_str).unwrap_or("");
    let doc_id = w.current_doc_id();
    w.bundle.add_warning(
        ExportWarningCode::MermaidDegraded,
        "mermaidBlock exported as source card in .docx",
        &doc_id,
    );
    let mut attrs = serde_json::Map::new();
    attrs.insert("language".to_string(), Value::String("mermaid".to_string()));
    let fallback = ResolvedBlock {
        block_type: "codeBlock".to_string(),
        attrs,
        inlines: vec![ResolvedInline {
            inline_type: "text".to_string(),
            text: code.to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    write_code_block(b, &fallback, indent_twips, avail_width_twips, ctx);
}

fn write_drawing_block(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let title = effective_drawing_title(blk);
    let align = blk
        .attrs
        .get("align")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("center");

    let degrade = |w: &mut DocWriter<'_>, b: &mut String| {
        let doc_id = w.current_doc_id();
        w.bundle.add_warning(
            ExportWarningCode::ImageUnavailable,
            "drawing block has no PNG preview for .docx export",
            &doc_id,
        );
        if !title.is_empty() {
            write_neutral_box(b, &format!("{}{title}", w.t("[画板] ", "[Drawing] ")), indent_twips, ctx);
        } else {
            write_neutral_box(b, w.t("[画板不可用]", "[Drawing unavailable]"), indent_twips, ctx);
        }
    };

    let Some(dr) = blk.drawing.as_ref().filter(|_| !blk.unavailable) else {
        degrade(w, b);
        return;
    };
    let key = format!("drawing:{}", drawing_key(&dr.drawing_id, dr.version));
    let (data, ext, mt) = if !dr.png_data.is_empty() {
        (dr.png_data.clone(), "png", "image/png")
    } else if !dr.svg_data.is_empty() && w.opts.svg_rasterizer.is_some() {
        (dr.svg_data.clone(), "svg", "image/svg+xml")
    } else {
        degrade(w, b);
        return;
    };
    let Some((r_id, cx, cy)) = w.ensure_embedded_bytes(
        &key,
        &data,
        ext,
        mt,
        int_attr(&blk.attrs, "width", 0),
        0,
        twips_to_max_emu(avail_width_twips),
    ) else {
        degrade(w, b);
        return;
    };
    let descr = if title.is_empty() { "Drawing" } else { title.as_str() };
    emit_inline_drawing_para(w, b, "Drawing", descr, &r_id, cx, cy, align, indent_twips, !title.is_empty(), ctx);
    if !title.is_empty() {
        write_centered_caption_paragraph(b, &title, align, indent_twips, avail_width_twips, cx, ctx);
    }
}

fn write_neutral_box(b: &mut String, text: &str, indent_twips: i32, ctx: WriteCtx) {
    b.push_str("<w:p><w:pPr>");
    if ctx.in_table_cell {
        write_cell_para_spacing(b, 0, if ctx.is_last { 0 } else { 80 });
    }
    b.push_str(&format!(
        r#"<w:ind w:left="{indent_twips}"/><w:pBdr><w:top w:val="single" w:sz="4" w:space="4" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="4" w:space="4" w:color="CBD5E1"/><w:left w:val="single" w:sz="4" w:space="6" w:color="CBD5E1"/><w:right w:val="single" w:sz="4" w:space="6" w:color="CBD5E1"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/></w:pPr><w:r><w:rPr><w:color w:val="475569"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        xml_escape_text(text)
    ));
}
