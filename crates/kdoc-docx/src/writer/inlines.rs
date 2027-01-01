//! Inline and mark XML emitters mirroring `transfer/docx/writer.go`.

use serde_json::Value;

use kdoc_transfer::{ExportWarningCode, ResolvedInline, ResolvedMark};

use crate::omml::latex_to_omml;
use crate::styles::{blend_hex_on_white, px_to_half_points};
use crate::writer::{DocWriter, int_attr, str_attr};
use crate::xml_dom::{xml_escape_attr, xml_escape_text};

pub(crate) fn write_inlines(w: &mut DocWriter<'_>, b: &mut String, inlines: &[ResolvedInline]) {
    for inl in inlines {
        match inl.inline_type.as_str() {
            "hardBreak" => b.push_str("<w:r><w:br/></w:r>"),
            "mention" => {
                let name = if inl.display_name.is_empty() {
                    inl.user_id.as_str()
                } else {
                    inl.display_name.as_str()
                };
                b.push_str(&format!(
                    r#"<w:r><w:rPr><w:b/><w:color w:val="2563EB"/></w:rPr><w:t xml:space="preserve">@{}</w:t></w:r>"#,
                    xml_escape_text(name)
                ));
            }
            "inlineMath" => match latex_to_omml(&inl.latex, false) {
                Ok(omml) => b.push_str(&omml),
                Err(_) => {
                    let doc_id = w.current_doc_id();
                    w.bundle.add_warning(
                        ExportWarningCode::MathDegraded,
                        "complex inlineMath degraded to monospace text in .docx",
                        &doc_id,
                    );
                    b.push_str(&format!(
                        r#"<w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:shd w:val="clear" w:color="auto" w:fill="F3F4F6"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                        xml_escape_text(&inl.latex)
                    ));
                }
            },
            "text" => write_text_run(w, b, &inl.text, &inl.marks),
            _ => {}
        }
    }
}

fn write_text_run(w: &mut DocWriter<'_>, b: &mut String, text: &str, marks: &[ResolvedMark]) {
    if text.is_empty() {
        return;
    }
    let mut ext_href = String::new();
    let mut anchor = String::new();
    let mut is_link = false;

    let doc_id = w.current_doc_id();
    for m in marks {
        match m.mark_type.as_str() {
            "link" => {
                let href = m.attrs.get("href").and_then(Value::as_str).unwrap_or("");
                if let Some(target_id) = href.strip_prefix('#') {
                    is_link = true;
                    anchor = w.resolve_block_bookmark(&doc_id, target_id);
                } else if is_safe_external_href(href) {
                    is_link = true;
                    ext_href = href.to_string();
                }
            }
            "documentLink" => {
                let Some(target) = w.current_doc().lookup_link_target(&m.attrs) else {
                    continue;
                };
                if !target.in_scope {
                    continue;
                }
                let Some(target_idx) = target.target_doc_index else {
                    continue;
                };
                let target_doc_id = w.bundle.ordered_docs[target_idx].document_id.clone();
                let block_id = target.block_id.clone();
                if w.multi_doc {
                    is_link = true;
                    anchor = if !block_id.is_empty() {
                        w.resolve_block_bookmark(&target_doc_id, &block_id)
                    } else {
                        w.resolve_doc_bookmark(&target_doc_id)
                    };
                } else if target_doc_id == doc_id {
                    is_link = true;
                    anchor = if !block_id.is_empty() {
                        crate::writer::bookmark_name(&block_id)
                    } else {
                        crate::writer::bookmark_name("doc-title")
                    };
                }
            }
            _ => {}
        }
    }

    let emit_run = |out: &mut String, hyper_style: bool| {
        out.push_str("<w:r>");
        let rpr = build_run_props_xml(marks, hyper_style);
        out.push_str(&rpr);
        out.push_str(&format!(
            r#"<w:t xml:space="preserve">{}</w:t></w:r>"#,
            xml_escape_text(text)
        ));
    };

    if is_link && !ext_href.is_empty() {
        let r_id = w.register_external_link(&ext_href);
        b.push_str(&format!(r#"<w:hyperlink r:id="{}">"#, xml_escape_attr(&r_id)));
        emit_run(b, true);
        b.push_str("</w:hyperlink>");
        return;
    }
    if is_link && !anchor.is_empty() {
        b.push_str(&format!(
            r#"<w:hyperlink w:anchor="{}">"#,
            xml_escape_attr(&anchor)
        ));
        emit_run(b, true);
        b.push_str("</w:hyperlink>");
        return;
    }
    emit_run(b, false);
}

fn build_run_props_xml(marks: &[ResolvedMark], hyperlink_style: bool) -> String {
    if marks.is_empty() && !hyperlink_style {
        return String::new();
    }
    let mut b = String::from("<w:rPr>");
    if hyperlink_style {
        b.push_str(r#"<w:rStyle w:val="Hyperlink"/>"#);
    }
    for m in marks {
        match m.mark_type.as_str() {
            "bold" | "strong" => b.push_str("<w:b/>"),
            "italic" | "em" => b.push_str("<w:i/>"),
            "underline" => b.push_str(r#"<w:u w:val="single"/>"#),
            "sub" => b.push_str(r#"<w:vertAlign w:val="subscript"/>"#),
            "sup" => b.push_str(r#"<w:vertAlign w:val="superscript"/>"#),
            "strike" => b.push_str("<w:strike/>"),
            "code" => b.push_str(
                r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:shd w:val="clear" w:color="auto" w:fill="F3F4F6"/>"#,
            ),
            "highlight" => {
                let color = str_attr(&m.attrs, "color", "#FEF08A");
                let opacity = int_attr(&m.attrs, "opacity", 100);
                let fill = blend_hex_on_white(color, opacity);
                b.push_str(&format!(
                    r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill}"/>"#
                ));
            }
            "textStyle" => {
                if let Some(color) = m.attrs.get("color").and_then(Value::as_str)
                    && !color.is_empty()
                {
                    let hex = color.trim_start_matches('#').to_ascii_uppercase();
                    if hex.len() == 6 {
                        b.push_str(&format!(
                            r#"<w:color w:val="{}"/>"#,
                            xml_escape_attr(&hex)
                        ));
                    }
                }
                let fs = int_attr(&m.attrs, "fontSize", 0);
                if (10..=72).contains(&fs) {
                    let hp = px_to_half_points(fs);
                    b.push_str(&format!(r#"<w:sz w:val="{hp}"/><w:szCs w:val="{hp}"/>"#));
                }
            }
            _ => {}
        }
    }
    if b == "<w:rPr>" {
        String::new()
    } else {
        b.push_str("</w:rPr>");
        b
    }
}

fn is_safe_external_href(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
}
