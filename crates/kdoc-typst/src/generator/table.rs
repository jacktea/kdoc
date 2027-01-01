//! Table grid placement (`rowspan`/`colspan`) and Typst table emission.

use std::collections::HashSet;

use kdoc_transfer::{ExportNode, ResolvedBlock};
use serde_json::Value;

use crate::escape::{blend_hex_on_white, write_bracket_block};

use super::Generator;
use super::blocks::RenderCtx;
use super::helpers::{int_attr, int_from_value, str_attr};
use super::labels::BlockCapture;

pub(crate) struct TableCellPlacement<'a> {
    pub cell: &'a ResolvedBlock,
    pub col: usize,
    pub colspan: usize,
    pub rowspan: usize,
}

pub(crate) fn compute_table_layout<'a>(
    rows: &'a [ResolvedBlock],
    header_row_count: usize,
) -> (usize, Vec<Vec<TableCellPlacement<'a>>>, HashSet<(usize, usize)>) {
    let mut max_cols = 0usize;
    let mut occupied: HashSet<(usize, usize)> = HashSet::new();
    let mut placements = Vec::with_capacity(rows.len());
    for (r_idx, row) in rows.iter().enumerate() {
        let row_end = if r_idx < header_row_count {
            header_row_count
        } else {
            rows.len()
        };
        let mut c_idx = 0usize;
        let mut row_ps = Vec::with_capacity(row.content.len());
        for cell in &row.content {
            while occupied.contains(&(r_idx, c_idx)) {
                c_idx += 1;
            }
            let raw_colspan = int_attr(&cell.attrs, "colspan", 1).clamp(1, 64) as usize;
            let raw_rowspan = int_attr(&cell.attrs, "rowspan", 1).max(1) as usize;
            let rowspan = if r_idx + raw_rowspan > row_end {
                (row_end - r_idx).max(1)
            } else {
                raw_rowspan
            };
            let mut avail_colspan = 1usize;
            while avail_colspan < raw_colspan && !occupied.contains(&(r_idx, c_idx + avail_colspan))
            {
                avail_colspan += 1;
            }
            for dr in 0..rowspan {
                for dc in 0..avail_colspan {
                    occupied.insert((r_idx + dr, c_idx + dc));
                }
            }
            row_ps.push(TableCellPlacement {
                cell,
                col: c_idx,
                colspan: avail_colspan,
                rowspan,
            });
            max_cols = max_cols.max(c_idx + avail_colspan);
            c_idx += avail_colspan;
        }
        placements.push(row_ps);
    }
    (max_cols.max(1), placements, occupied)
}

pub(crate) fn table_header_row_count(rows: &[ResolvedBlock]) -> usize {
    let mut count = 0usize;
    for row in rows {
        if !row.content.is_empty() && row.content.iter().any(|c| c.block_type == "tableHeader") {
            count += 1;
        } else {
            break;
        }
    }
    count
}

impl Generator<'_> {
    pub(crate) fn write_table(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        let rows = &blk.content;
        if rows.is_empty() {
            return;
        }
        let header_row_count = table_header_row_count(rows);
        let (max_cols, placements, occupied) = compute_table_layout(rows, header_row_count);

        let mut col_weights = vec![0i32; max_cols];
        for row_ps in &placements {
            for p in row_ps {
                if let Some(raw_widths) = p.cell.attrs.get("colwidth").and_then(Value::as_array) {
                    for dc in 0..p.colspan.min(raw_widths.len()) {
                        let w = int_from_value(Some(&raw_widths[dc]));
                        if w > 0 && p.col + dc < max_cols && col_weights[p.col + dc] == 0 {
                            col_weights[p.col + dc] = w;
                        }
                    }
                }
            }
        }
        let (known_sum, known_cols): (i32, usize) = col_weights
            .iter()
            .filter(|&&w| w > 0)
            .fold((0, 0), |(s, c), &w| (s + w, c + 1));
        let all_sized = known_cols == max_cols && max_cols > 0;
        if known_cols > 0 {
            let fallback = (known_sum / known_cols as i32).max(1);
            for w in &mut col_weights {
                if *w == 0 {
                    *w = fallback;
                }
            }
        }
        let total_px: i32 = col_weights.iter().copied().sum();
        let col_spec: Vec<String> = col_weights
            .iter()
            .map(|&w| {
                if w > 0 {
                    format!("{w}fr")
                } else {
                    "1fr".to_string()
                }
            })
            .collect();

        let border_style = str_attr(&blk.attrs, "borderStyle", "solid");
        let border_width_pt = (int_attr(&blk.attrs, "borderWidth", 1).max(1) as f64) * 0.6;
        let border_color_hex = blend_hex_on_white(
            str_attr(&blk.attrs, "borderColor", "#CBD5E1"),
            int_attr(&blk.attrs, "borderOpacity", 100),
        );
        let tbl_stroke = if border_style == "none" {
            "none".to_string()
        } else {
            format!("{border_width_pt:.2}pt + rgb(\"#{border_color_hex}\")")
        };

        let use_sized_wrapper = all_sized && total_px > 0;
        if use_sized_wrapper {
            b.push_str(&format!(
                "#df-sized-table({:.2}pt, table(\n  columns: ({}),\n  inset: 6pt,\n  stroke: {tbl_stroke},\n  align: left + top,\n",
                (total_px as f64) * 0.75,
                col_spec.join(", ")
            ));
        } else {
            b.push_str(&format!(
                "#table(\n  columns: ({}),\n  inset: 6pt,\n  stroke: {tbl_stroke},\n  align: left + top,\n",
                col_spec.join(", ")
            ));
        }

        if header_row_count > 0 {
            b.push_str("  table.header(\n    repeat: true,\n");
            for (r_idx, row_ps) in placements.iter().enumerate().take(header_row_count) {
                self.emit_table_row(
                    b,
                    doc,
                    row_ps,
                    &occupied,
                    r_idx,
                    header_row_count,
                    max_cols,
                    ctx,
                    "  ",
                    capture.as_deref_mut(),
                );
            }
            b.push_str("  ),\n");
        }
        for (r_idx, row_ps) in placements
            .iter()
            .enumerate()
            .take(rows.len())
            .skip(header_row_count)
        {
            self.emit_table_row(
                b,
                doc,
                row_ps,
                &occupied,
                r_idx,
                header_row_count,
                max_cols,
                ctx,
                "",
                capture.as_deref_mut(),
            );
        }
        if use_sized_wrapper {
            b.push_str("))\n\n");
        } else {
            b.push_str(")\n\n");
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_table_row(
        &mut self,
        out: &mut String,
        doc: &ExportNode,
        row_placements: &[TableCellPlacement<'_>],
        occupied: &HashSet<(usize, usize)>,
        r_idx: usize,
        header_row_count: usize,
        max_cols: usize,
        ctx: RenderCtx,
        indent: &str,
        mut capture: Option<&mut BlockCapture>,
    ) {
        let mut c_idx = 0usize;
        for p in row_placements {
            let cell = &p.cell;
            let mut args = Vec::new();
            if p.colspan > 1 {
                args.push(format!("colspan: {}", p.colspan));
            }
            if p.rowspan > 1 {
                args.push(format!("rowspan: {}", p.rowspan));
            }
            if let Some(bg) = cell
                .attrs
                .get("backgroundColor")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                let fill_hex =
                    blend_hex_on_white(bg, int_attr(&cell.attrs, "backgroundOpacity", 100));
                args.push(format!("fill: rgb(\"#{fill_hex}\")"));
            } else if cell.block_type == "tableHeader" {
                args.push("fill: rgb(\"#F1F5F9\")".to_string());
            }
            if let Some(align) = cell.attrs.get("align").and_then(Value::as_str)
                && matches!(align, "left" | "center" | "right")
            {
                args.push(format!("align: {align} + top"));
            }
            let mut cell_ctx = ctx.enter_table_cell();
            if r_idx < header_row_count {
                // Repeating table.header forbids <blk-...> label declarations.
                cell_ctx.allow_labels = false;
            }
            let mut cell_body = String::new();
            self.write_blocks(
                &mut cell_body,
                doc,
                &cell.content,
                cell_ctx,
                capture.as_deref_mut(),
            );
            let mut body_str = cell_body.trim().to_string();
            if cell.block_type == "tableHeader" && !body_str.is_empty() {
                body_str = format!("#set text(weight: \"bold\"); {body_str}");
            }
            if !args.is_empty() {
                out.push_str(&format!("{indent}  table.cell({})", args.join(", ")));
            } else {
                out.push_str(&format!("{indent}  "));
            }
            write_bracket_block(out, &body_str, &format!("{indent}  "));
            out.push_str(",\n");
            c_idx = p.col + p.colspan;
        }
        while c_idx < max_cols {
            if !occupied.contains(&(r_idx, c_idx)) {
                out.push_str(&format!("{indent}  [],\n"));
            }
            c_idx += 1;
        }
    }
}
