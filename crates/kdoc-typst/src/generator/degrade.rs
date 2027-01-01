//! Pure doc-file assembly, hazard classification, and block/document plain-text degradation.

use std::collections::HashSet;

use kdoc_transfer::{
    ResolvedBlock, ResolvedInline, effective_drawing_title, effective_image_alt_text,
};
use serde_json::Value;

use crate::escape::{sanitize_label_part, typst_string, write_bracket_block};

use super::helpers::{localized_text, truncate_with_ellipsis};
use super::{BlockLineRange, DocFile};

pub(crate) fn sanitize_doc_filename_part(doc_id: &str) -> String {
    let part = sanitize_label_part(doc_id);
    if part.len() > 48 {
        let trimmed = part[..48].trim_end_matches(['-', '_']);
        if trimmed.is_empty() {
            "doc".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        part
    }
}

fn doc_file_header(uses_mitex: bool, uses_native_mitex: bool, has_base_template: bool) -> String {
    let mut out = String::new();
    if has_base_template {
        out.push_str("#import \"/template-base.typ\": *\n");
    }
    out.push_str("#import \"/template.typ\": *\n");
    if uses_native_mitex {
        out.push_str("#import \"/mitex-prelude.typ\": *\n");
    } else if uses_mitex {
        out.push_str("#import \"@preview/mitex:0.2.7\": mitex, mi\n");
    }
    out.push('\n');
    out
}

pub(crate) fn assemble_doc_file_source(
    block_sources: &[String],
    block_meta: &[BlockLineRange],
    doc_uses_mitex: bool,
    doc_uses_native_mitex: bool,
    has_base_template: bool,
) -> (String, Vec<BlockLineRange>) {
    let header = doc_file_header(doc_uses_mitex, doc_uses_native_mitex, has_base_template);
    let mut doc_buf = String::from(&header);
    let mut cur_line = 1 + header.bytes().filter(|&b| b == b'\n').count();
    let mut ranges = Vec::with_capacity(block_sources.len());

    for (i, src) in block_sources.iter().enumerate() {
        let mut meta = block_meta.get(i).cloned().unwrap_or_default();
        meta.block_idx = i;
        if src.is_empty() {
            meta.start_line = 0;
            meta.end_line = 0;
            ranges.push(meta);
            continue;
        }
        let newlines = src.bytes().filter(|&b| b == b'\n').count();
        meta.start_line = cur_line;
        if src.ends_with('\n') {
            meta.end_line = cur_line + newlines - 1;
            doc_buf.push_str(src);
            cur_line += newlines;
        } else {
            meta.end_line = cur_line + newlines;
            doc_buf.push_str(src);
            doc_buf.push('\n');
            cur_line += newlines + 1;
        }
        ranges.push(meta);
    }
    (doc_buf, ranges)
}

pub(crate) fn classify_block_hazards(blk: &ResolvedBlock) -> (bool, bool, bool, bool) {
    let mut has_math = blk.block_type == "mathBlock";
    let mut has_media = matches!(
        blk.block_type.as_str(),
        "image" | "drawingBlock" | "mermaidBlock"
    );
    let has_table = blk.block_type == "table";
    let mut is_container = matches!(
        blk.block_type.as_str(),
        "table"
            | "blockquote"
            | "callout"
            | "steps"
            | "tabs"
            | "details"
            | "columns"
            | "column"
            | "documentRef"
            | "snippetRef"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "listItem"
    );
    if blk.inlines.iter().any(|i| i.inline_type == "inlineMath") {
        has_math = true;
    }
    let mut merged_table = has_table;
    for child in blk
        .content
        .iter()
        .chain(&blk.snippet_blocks)
        .chain(&blk.document_ref_blocks)
    {
        let (m, med, tbl, cont) = classify_block_hazards(child);
        has_math |= m;
        has_media |= med;
        merged_table |= tbl;
        is_container |= cont;
    }
    (has_math, has_media, merged_table, is_container)
}

/// Re-renders a `DocFile` with selected block indices degraded to safe plain-text
/// cards while preserving all declared `<blk-...>` anchors.
pub fn render_doc_file_with_degraded_blocks(
    df: &DocFile,
    degraded: &HashSet<usize>,
    locale: &str,
    has_base_template: bool,
) -> (String, Vec<BlockLineRange>) {
    let doc_uses_mitex = df
        .block_ranges
        .iter()
        .enumerate()
        .any(|(i, m)| !degraded.contains(&i) && m.uses_mitex);
    let doc_uses_native_mitex = df
        .block_ranges
        .iter()
        .enumerate()
        .any(|(i, m)| !degraded.contains(&i) && m.uses_native_mitex);
    let mut sources = Vec::with_capacity(df.block_sources.len());
    let mut metas = Vec::with_capacity(df.block_ranges.len());
    for (i, src) in df.block_sources.iter().enumerate() {
        let mut meta = df.block_ranges.get(i).cloned().unwrap_or_default();
        if degraded.contains(&i) {
            let empty = ResolvedBlock::default();
            let blk = df.prepared_blocks.get(i).unwrap_or(&empty);
            sources.push(render_degraded_block_typst(
                blk,
                &meta.declared_labels,
                locale,
            ));
            meta.uses_mitex = false;
            meta.uses_native_mitex = false;
        } else {
            sources.push(src.clone());
        }
        metas.push(meta);
    }
    assemble_doc_file_source(
        &sources,
        &metas,
        doc_uses_mitex,
        doc_uses_native_mitex,
        has_base_template,
    )
}

fn render_degraded_block_typst(
    blk: &ResolvedBlock,
    declared_labels: &[String],
    locale: &str,
) -> String {
    let mut out = String::new();
    for lbl in declared_labels {
        if !lbl.is_empty() {
            out.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }
    let title = localized_text(locale, "内容块已简化展示", "Simplified Content");
    let notice = localized_text(
        locale,
        "该内容块因 PDF 排版兼容问题已简化展示。",
        "This content block was simplified due to PDF layout compatibility.",
    );
    let mut card_body = format!(
        "#text(size: 8.5pt, fill: rgb(\"#475569\"), {})",
        typst_string(notice)
    );
    for line in extract_safe_plain_text_from_block(blk, locale)
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(12)
    {
        card_body.push_str("\n#v(3pt)\n");
        card_body.push_str(&format!(
            "#text({})",
            typst_string(&truncate_with_ellipsis(&line, 500))
        ));
    }
    out.push_str(&format!("#df-card({}, ", typst_string(title)));
    write_bracket_block(&mut out, &card_body, "");
    out.push_str(")\n\n");
    out
}

/// Renders an entire `DocFile` as safe plain text while keeping referenced `<blk-...>` anchors.
pub fn render_degraded_document_plain_text(
    df: &DocFile,
    referenced_labels: &HashSet<String>,
    locale: &str,
    has_base_template: bool,
) -> String {
    let mut out = doc_file_header(false, false, has_base_template);
    for lbl in &df.declared_labels {
        if !lbl.is_empty() && referenced_labels.contains(lbl) {
            out.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }
    let title = localized_text(locale, "兼容展示提示", "Compatibility Notice");
    let notice = localized_text(
        locale,
        "本文档正文因 PDF 排版兼容问题已降级为纯文本安全展示。",
        "This document body was rendered as plain text due to PDF layout compatibility.",
    );
    out.push_str(&format!(
        "#df-card({}, [#text({})])\n\n",
        typst_string(title),
        typst_string(notice)
    ));
    for blk in &df.prepared_blocks {
        for para in extract_safe_plain_text_from_block(blk, locale) {
            let trimmed = para.trim();
            if !trimmed.is_empty() {
                out.push_str(&format!("#text({})\n\n", typst_string(trimmed)));
            }
        }
    }
    out
}

fn extract_safe_plain_text_from_block(blk: &ResolvedBlock, locale: &str) -> Vec<String> {
    match blk.block_type.as_str() {
        "heading" | "paragraph" => {
            let line = extract_safe_inline_plain_text(&blk.inlines);
            if line.is_empty() { vec![] } else { vec![line] }
        }
        "codeBlock" => {
            let joined: Vec<&str> = blk
                .inlines
                .iter()
                .filter(|i| !i.text.trim().is_empty())
                .map(|i| i.text.as_str())
                .collect();
            if joined.is_empty() {
                vec![]
            } else {
                vec![joined.join("\n")]
            }
        }
        "mathBlock" => blk
            .attrs
            .get("latex")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        "mermaidBlock" => blk
            .attrs
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        "image" => {
            if blk.unavailable || blk.asset.is_none() {
                return vec![localized_text(locale, "图片不可用", "Image unavailable").to_string()];
            }
            let alt = effective_image_alt_text(blk);
            if !alt.trim().is_empty() {
                vec![format!(
                    "{}{}",
                    localized_text(locale, "图片: ", "Image: "),
                    alt.trim()
                )]
            } else {
                vec![localized_text(locale, "图片", "Image").to_string()]
            }
        }
        "drawingBlock" => {
            if blk.unavailable || blk.drawing.is_none() {
                return vec![
                    localized_text(locale, "画板不可用", "Drawing unavailable").to_string(),
                ];
            }
            let title = effective_drawing_title(blk);
            if !title.trim().is_empty() {
                vec![format!(
                    "{}{}",
                    localized_text(locale, "画板: ", "Drawing: "),
                    title.trim()
                )]
            } else {
                vec![localized_text(locale, "画板", "Drawing").to_string()]
            }
        }
        "attachment" => {
            let Some(asset) = blk.asset.as_ref().filter(|_| !blk.unavailable) else {
                return vec![
                    localized_text(locale, "附件不可用", "Attachment unavailable").to_string(),
                ];
            };
            if !asset.filename.trim().is_empty() {
                vec![format!(
                    "{}{}",
                    localized_text(locale, "附件: ", "Attachment: "),
                    asset.filename.trim()
                )]
            } else {
                vec![localized_text(locale, "附件", "Attachment").to_string()]
            }
        }
        "snippetRef" => {
            if blk.unavailable {
                vec![localized_text(locale, "引用片段不可用", "Snippet unavailable").to_string()]
            } else {
                blk.snippet_blocks
                    .iter()
                    .flat_map(|c| extract_safe_plain_text_from_block(c, locale))
                    .collect()
            }
        }
        "documentRef" => {
            if blk.unavailable || blk.document_ref_blocks.is_empty() {
                return vec![
                    localized_text(locale, "引用内容不可用", "Referenced content unavailable")
                        .to_string(),
                ];
            }
            let mut out = Vec::new();
            if !blk.document_ref_title.trim().is_empty() {
                out.push(format!(
                    "{}{}",
                    localized_text(locale, "引用: ", "Reference: "),
                    blk.document_ref_title.trim()
                ));
            }
            for c in &blk.document_ref_blocks {
                out.extend(extract_safe_plain_text_from_block(c, locale));
            }
            out
        }
        "table" => blk
            .content
            .iter()
            .filter_map(|row| {
                let cells: Vec<String> = row
                    .content
                    .iter()
                    .map(|cell| {
                        cell.content
                            .iter()
                            .flat_map(|c| extract_safe_plain_text_from_block(c, locale))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                (!cells.is_empty()).then(|| cells.join(" | "))
            })
            .collect(),
        _ => {
            let mut out = Vec::new();
            let line = extract_safe_inline_plain_text(&blk.inlines);
            if !line.is_empty() {
                out.push(line);
            }
            for c in &blk.content {
                out.extend(extract_safe_plain_text_from_block(c, locale));
            }
            out
        }
    }
}

fn extract_safe_inline_plain_text(inlines: &[ResolvedInline]) -> String {
    let mut out = String::new();
    for inl in inlines {
        match inl.inline_type.as_str() {
            "hardBreak" => out.push(' '),
            "mention" => {
                let name = if !inl.display_name.trim().is_empty() {
                    inl.display_name.trim()
                } else {
                    inl.user_id.trim()
                };
                if !name.is_empty() {
                    out.push('@');
                    out.push_str(name);
                }
            }
            "inlineMath" => out.push_str(inl.latex.trim()),
            "text" => out.push_str(&inl.text),
            _ => {}
        }
    }
    out.trim().to_string()
}
