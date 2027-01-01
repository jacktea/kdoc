//! Inline run, mark nesting, link, mention, and inline math rendering.

use kdoc_transfer::{ExportNode, ExportWarningCode, PdfTemplate, ResolvedInline, ResolvedMark};
use serde_json::Value;

use crate::escape::{
    escape_linebreak_ordered_lists, escape_typst_markup, is_safe_external_href, is_safe_hex_color,
    normalize_hex_color, typst_string,
};
use crate::math::is_supported_mitex_latex;

use super::Generator;
use super::helpers::{EDITOR_DEFAULT_FONT_SIZE_PX, int_attr, parse_internal_anchor_href};
use super::labels::BlockCapture;

impl Generator<'_> {
    pub(crate) fn render_inlines(
        &mut self,
        doc: &ExportNode,
        inlines: &[ResolvedInline],
        mut capture: Option<&mut BlockCapture>,
    ) -> String {
        if inlines.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for inl in inlines {
            match inl.inline_type.as_str() {
                "hardBreak" => out.push_str("#linebreak();"),
                "mention" => {
                    let name = if inl.display_name.is_empty() {
                        &inl.user_id
                    } else {
                        &inl.display_name
                    };
                    out.push_str(&format!(
                        "#text(weight: \"semibold\", fill: rgb(\"#1D4ED8\"))[\\@{}];",
                        escape_typst_markup(name)
                    ));
                }
                "inlineMath" => {
                    #[cfg(feature = "native-mitex")]
                    if self.math_mode == super::MathMode::NativeMitex {
                        if let Ok(typst_math) = crate::math::translate_latex_to_typst_math(&inl.latex)
                        {
                            self.docs.uses_native_mitex = true;
                            if let Some(cap) = capture.as_deref_mut() {
                                cap.uses_native_mitex = true;
                            }
                            out.push_str(&format!(
                                "#math.equation(block: false, $ {typst_math} $);"
                            ));
                        } else {
                            self.bundle.add_warning(
                                ExportWarningCode::MathDegraded,
                                "complex inlineMath degraded to monospace text in PDF",
                                &doc.document_id,
                            );
                            out.push_str(&format!(
                                "#raw({}, block: false);",
                                typst_string(inl.latex.trim())
                            ));
                        }
                        continue;
                    }
                    if is_supported_mitex_latex(&inl.latex).is_ok() {
                        self.docs.uses_mitex = true;
                        if let Some(cap) = capture.as_deref_mut() {
                            cap.uses_mitex = true;
                        }
                        out.push_str(&format!("#mi({});", typst_string(inl.latex.trim())));
                    } else {
                        self.bundle.add_warning(
                            ExportWarningCode::MathDegraded,
                            "complex inlineMath degraded to monospace text in PDF",
                            &doc.document_id,
                        );
                        out.push_str(&format!(
                            "#raw({}, block: false);",
                            typst_string(inl.latex.trim())
                        ));
                    }
                }
                "text" => {
                    if !inl.text.is_empty() {
                        out.push_str(&self.render_text_run(doc, &inl.text, &inl.marks));
                    }
                }
                _ => {}
            }
        }
        escape_linebreak_ordered_lists(&out)
    }

    fn render_text_run(&mut self, doc: &ExportNode, text: &str, marks: &[ResolvedMark]) -> String {
        let has_code = marks.iter().any(|m| m.mark_type == "code");
        let mut out = if has_code {
            format!("#raw({}, block: false)", typst_string(text))
        } else {
            escape_typst_markup(text)
        };
        for m in marks {
            match m.mark_type.as_str() {
                "code" => {}
                "bold" | "strong" => out = format!("#strong[{out}]"),
                "italic" | "em" => out = format!("#emph[{out}]"),
                "underline" => out = format!("#underline[{out}]"),
                "sub" => out = format!("#sub[{out}]"),
                "sup" => out = format!("#super[{out}]"),
                "strike" => out = format!("#strike[{out}]"),
                "highlight" => {
                    let fill = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                        .map(normalize_hex_color)
                        .unwrap_or_else(|| "#FEF08A".to_string());
                    out = format!("#highlight(fill: rgb({}))[{out}]", typst_string(&fill));
                }
                "textStyle" => {
                    let mut style_args = Vec::new();
                    if let Some(c) = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                    {
                        style_args.push(format!(
                            "fill: rgb({})",
                            typst_string(&normalize_hex_color(c))
                        ));
                    }
                    let sz = int_attr(&m.attrs, "fontSize", 0);
                    if (8..=72).contains(&sz) {
                        let pt = (sz as f64) * self.body_size_pt() / EDITOR_DEFAULT_FONT_SIZE_PX;
                        style_args.push(format!("size: {pt:.2}pt"));
                    }
                    if !style_args.is_empty() {
                        out = format!("#text({})[{out}]", style_args.join(", "));
                    }
                }
                "link" => {
                    let href = m.attrs.get("href").and_then(Value::as_str).unwrap_or("");
                    if let Some(target_id) = parse_internal_anchor_href(href) {
                        if let Some(lbl) = self.labels.resolve_local_block_label(doc, target_id) {
                            self.labels.record_reference(&lbl);
                            out = format!("#link(<{lbl}>)[{out}]");
                        }
                    } else if is_safe_external_href(href) {
                        out = format!("#link({})[{out}]", typst_string(href));
                    }
                }
                "documentLink" => {
                    if let Some(target) = doc.lookup_link_target(&m.attrs)
                        && target.in_scope
                        && let Some(lbl) = self.labels.resolve_link_label(
                            &self.bundle.ordered_docs,
                            &self.docs.doc_index_map,
                            target,
                        )
                    {
                        self.labels.record_reference(&lbl);
                        out = format!("#link(<{lbl}>)[{out}]");
                    }
                }
                _ => {}
            }
        }
        if out.starts_with('#') {
            out.push(';');
        }
        out
    }

    fn body_size_pt(&self) -> f64 {
        if self.ro.template == PdfTemplate::CompactPrint.as_str() {
            9.5
        } else {
            10.5
        }
    }
}
