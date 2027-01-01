//! Image, drawingBlock, and Mermaid diagram media block rendering.

use kdoc_transfer::{
    ExportNode, ExportWarningCode, ResolvedBlock, drawing_key, effective_drawing_title,
    effective_image_alt_text,
};
use serde_json::Value;

use crate::escape::{escape_typst_markup, root_abs_path, typst_string};

use super::Generator;
use super::blocks::RenderCtx;
use super::helpers::{int_attr, localized_text};

impl Generator<'_> {
    pub(crate) fn write_image(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        let alt = effective_image_alt_text(blk);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let unavailable_card = |out: &mut String, locale: &str| {
            let label = if alt.trim().is_empty() {
                localized_text(locale, "图片不可用", "Image unavailable").to_string()
            } else {
                format!(
                    "{}{}",
                    localized_text(locale, "图片不可用: ", "Image unavailable: "),
                    alt.trim()
                )
            };
            out.push_str(&format!(
                "#df-card({}, [{}])\n\n",
                typst_string(localized_text(locale, "图片", "Image")),
                escape_typst_markup(&label)
            ));
        };

        if blk.unavailable || blk.asset.is_none() {
            unavailable_card(b, &self.ro.locale);
            return;
        }
        let asset_id = &blk.asset.as_ref().unwrap().asset_id;
        let Some(rel_path) = self.sandbox.asset_path(asset_id) else {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                "image asset invalid or unsupported during PDF export",
                &doc.document_id,
            );
            unavailable_card(b, &self.ro.locale);
            return;
        };
        let abs_path = root_abs_path(rel_path);
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "left",
        };
        let req_w = int_attr(&blk.attrs, "width", 0);
        let req_h = int_attr(&blk.attrs, "height", 0);
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let req_w_arg = if req_w > 0 {
                format!("{}pt", (req_w * 3 / 4).clamp(24, 440))
            } else {
                "none".to_string()
            };
            let req_h_arg = if req_h > 0 {
                format!("{}pt", (req_h * 3 / 4).clamp(24, 480))
            } else {
                "none".to_string()
            };
            let cap_arg = if !alt.trim().is_empty() {
                format!("[{}]", escape_typst_markup(&alt))
            } else {
                "none".to_string()
            };
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, caption: {cap_arg})\n\n",
                typst_string(&abs_path)
            ));
            return;
        }

        let img_expr = if req_w == 0 && req_h == 0 {
            format!(
                "box(width: auto, image({}, fit: \"contain\"))",
                typst_string(&abs_path)
            )
        } else {
            let mut img_args = vec![typst_string(&abs_path)];
            if req_w > 0 {
                let raw_w = (req_w * 3 / 4).max(24);
                let w_pt = raw_w.min(460);
                img_args.push(format!("width: {w_pt}pt"));
                if req_h > 0 {
                    let raw_h = (req_h * 3 / 4).max(24);
                    let h_pt = ((raw_h as i64 * w_pt as i64 / raw_w as i64) as i32).clamp(24, 620);
                    img_args.push(format!("height: {h_pt}pt"));
                }
            } else {
                img_args.push("width: auto".to_string());
                if req_h > 0 {
                    let h_pt = (req_h * 3 / 4).clamp(24, 620);
                    img_args.push(format!("height: {h_pt}pt"));
                }
            }
            format!("box(width: auto, image({}))", img_args.join(", "))
        };

        if !alt.trim().is_empty() {
            b.push_str(&format!(
                "#df-figure({typ_align}, {img_expr}, [{}])\n\n",
                escape_typst_markup(&alt)
            ));
        } else {
            b.push_str(&format!(
                "#block(above: 0.85em, below: 0.95em, width: 100%, align({typ_align}, {img_expr}))\n\n"
            ));
        }
    }

    pub(crate) fn write_drawing_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        let title = effective_drawing_title(blk);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "center",
        };
        let rel_path = if !blk.unavailable
            && let Some(ref dr) = blk.drawing
        {
            self.sandbox
                .drawing_path(&drawing_key(&dr.drawing_id, dr.version))
                .unwrap_or_default()
                .to_string()
        } else {
            String::new()
        };
        if rel_path.is_empty() {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                "drawing block unavailable during PDF export",
                &doc.document_id,
            );
            let label = if title.trim().is_empty() {
                self.t("画板不可用", "Drawing unavailable").to_string()
            } else {
                format!(
                    "{}{}",
                    self.t("画板不可用: ", "Drawing unavailable: "),
                    title.trim()
                )
            };
            b.push_str(&format!(
                "#df-card({}, [{}])\n\n",
                typst_string(self.t("画板", "Drawing")),
                escape_typst_markup(&label)
            ));
            return;
        }
        let abs_path = root_abs_path(&rel_path);
        let dr = blk.drawing.as_ref().unwrap();
        let req_w = int_attr(&blk.attrs, "width", 0);
        let (nat_w, nat_h) = (dr.width_px, dr.height_px);
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let (mut req_w_arg, mut req_h_arg) = ("none".to_string(), "none".to_string());
            if req_w > 0 {
                let w_pt = (req_w * 3 / 4).clamp(24, 440);
                if nat_w > 0 && nat_h > 0 && (w_pt as i64 * nat_h as i64 / nat_w as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            } else if nat_w > 0 && nat_h > 0 {
                let w_pt = (nat_w * 3 / 4).clamp(48, 440);
                if (w_pt as i64 * nat_h as i64 / nat_w as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            }
            let cap_arg = if !title.is_empty() {
                format!("[{}]", escape_typst_markup(&title))
            } else {
                "none".to_string()
            };
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, caption: {cap_arg}, keep-together: true)\n\n",
                typst_string(&abs_path)
            ));
            return;
        }
        let size_args = if req_w > 0 {
            let w_pt = (req_w * 3 / 4).clamp(24, 460);
            if nat_w > 0 && nat_h > 0 && (w_pt as i64 * nat_h as i64 / nat_w as i64) > 620 {
                ", height: 620pt, fit: \"contain\"".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else if nat_w > 0 && nat_h > 0 {
            let w_pt = (nat_w * 3 / 4).clamp(48, 460);
            if (w_pt as i64 * nat_h as i64 / nat_w as i64) > 620 {
                ", height: 620pt, fit: \"contain\"".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else {
            ", fit: \"contain\"".to_string()
        };
        let img_expr = format!(
            "box(width: auto, image({}{size_args}))",
            typst_string(&abs_path)
        );
        if !title.is_empty() {
            b.push_str(&format!(
                "#df-figure({typ_align}, {img_expr}, [{}])\n\n",
                escape_typst_markup(&title)
            ));
        } else {
            b.push_str(&format!(
                "#block(above: 0.85em, below: 0.95em, width: 100%, breakable: false, align({typ_align}, {img_expr}))\n\n"
            ));
        }
    }

    pub(crate) fn write_mermaid_image(
        &mut self,
        b: &mut String,
        blk: &ResolvedBlock,
        rel_path: &str,
        ctx: RenderCtx,
    ) {
        let abs_path = root_abs_path(rel_path);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "center",
        };
        let mr = blk.mermaid_render.as_ref();
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let (mut req_w_arg, mut req_h_arg) = ("none".to_string(), "none".to_string());
            if let Some(m) = mr
                && m.width_px > 0
                && m.height_px > 0
            {
                let w_pt = (m.width_px * 3 / 8).clamp(60, 440);
                if (w_pt as i64 * m.height_px as i64 / m.width_px as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            }
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, keep-together: true)\n\n",
                typst_string(&abs_path)
            ));
            return;
        }
        let size_args = if let Some(m) = mr
            && m.width_px > 0
            && m.height_px > 0
        {
            let w_pt = (m.width_px * 3 / 8).clamp(60, 460);
            if (w_pt as i64 * m.height_px as i64 / m.width_px as i64) > 620 {
                ", height: 620pt".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else {
            ", fit: \"contain\"".to_string()
        };
        let img_expr = format!(
            "box(width: auto, image({}{size_args}))",
            typst_string(&abs_path)
        );
        b.push_str(&format!(
            "#block(above: 0.85em, below: 0.95em, width: 100%, breakable: false, align({typ_align}, {img_expr}))\n\n"
        ));
    }
}
