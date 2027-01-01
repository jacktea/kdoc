//! Table and multi-column layout XML emitters mirroring `transfer/docx/writer.go`.

use std::collections::HashSet;

use serde_json::Value;

use kdoc_transfer::ResolvedBlock;

use crate::styles::{blend_hex_on_white, border_style_to_ooxml, px_to_border_eighth_points, px_to_twips};
use crate::writer::blocks::{write_cell_blocks, write_trailing_table_spacer};
use crate::writer::{
    DocWriter, WriteCtx, clamp_avail_width, ensure_cell_ends_with_paragraph, int_attr,
    int_from_value, shrink_avail_width, str_attr,
};

pub(crate) fn write_table(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let rows = &blk.content;
    if rows.is_empty() {
        return;
    }

    #[derive(Clone, Default)]
    struct CellSlot {
        is_origin: bool,
        is_v_cont: bool,
        is_h_covered: bool,
        cell: Option<ResolvedBlock>,
        colspan: usize,
        rowspan: usize,
    }

    let mut occupied = HashSet::new();
    let mut grid: Vec<Vec<CellSlot>> = Vec::new();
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
            let colspan = int_attr(&cell.attrs, "colspan", 1).clamp(1, 1000) as usize;
            let rowspan = int_attr(&cell.attrs, "rowspan", 1).clamp(1, 1000) as usize;
            for dr in 0..rowspan {
                let rr = r_idx + dr;
                while grid.len() <= rr {
                    grid.push(Vec::new());
                }
                for dc in 0..colspan {
                    let cc = c_idx + dc;
                    occupied.insert((rr, cc));
                    while grid[rr].len() <= cc {
                        grid[rr].push(CellSlot::default());
                    }
                    if dr == 0 && dc == 0 {
                        grid[rr][cc] = CellSlot {
                            is_origin: true,
                            cell: Some(cell.clone()),
                            colspan,
                            rowspan,
                            ..Default::default()
                        };
                    } else if dr > 0 && dc == 0 {
                        grid[rr][cc] = CellSlot {
                            is_v_cont: true,
                            cell: Some(cell.clone()),
                            colspan,
                            ..Default::default()
                        };
                    } else {
                        grid[rr][cc] = CellSlot {
                            is_h_covered: true,
                            ..Default::default()
                        };
                    }
                }
            }
            max_cols = max_cols.max(c_idx + colspan);
            c_idx += colspan;
        }
    }
    if max_cols < 1 {
        return;
    }

    let avail_width = clamp_avail_width(avail_width_twips);
    let default_w = (avail_width / max_cols as i32).max(120);
    let mut col_widths = vec![default_w; max_cols];
    let mut sized = vec![false; max_cols];

    for row_slots in &grid {
        for (c_idx, slot) in row_slots.iter().enumerate() {
            if !slot.is_origin {
                continue;
            }
            if let Some(cell) = &slot.cell
                && let Some(cw_raw) = cell.attrs.get("colwidth").and_then(Value::as_array)
                && cw_raw.len() == slot.colspan
            {
                for (dc, item) in cw_raw.iter().enumerate() {
                    if c_idx + dc < max_cols {
                        let px = int_from_value(Some(item));
                        if px > 0 {
                            col_widths[c_idx + dc] = px_to_twips(px);
                            sized[c_idx + dc] = true;
                        }
                    }
                }
            }
        }
    }

    let all_sized = sized.iter().all(|&s| s);
    let total_col_twips: i32 = col_widths.iter().sum();
    let narrow_table = all_sized && total_col_twips > 0 && total_col_twips < avail_width;
    let table_width_twips = if narrow_table {
        total_col_twips
    } else {
        if total_col_twips > avail_width && total_col_twips > 0 {
            let mut scaled_sum = 0;
            for cw in &mut col_widths {
                let mut scaled = *cw * avail_width / total_col_twips;
                if scaled < 120 && avail_width >= (max_cols as i32) * 120 {
                    scaled = 120;
                }
                *cw = scaled;
                scaled_sum += scaled;
            }
            if let Some(last) = col_widths.last_mut() {
                *last += avail_width - scaled_sum;
            }
        }
        avail_width
    };

    let has_custom_border = ["borderStyle", "borderWidth", "borderColor", "borderOpacity"]
        .iter()
        .any(|k| blk.attrs.contains_key(*k));
    let first_row_is_header = rows.first().is_some_and(row_has_header_cell);
    let first_row_look = if first_row_is_header { "1" } else { "0" };

    b.push_str(r#"<w:tbl><w:tblPr><w:tblStyle w:val="DocFabricTable"/>"#);
    b.push_str(&format!(
        r#"<w:tblW w:w="{table_width_twips}" w:type="dxa"/>"#
    ));
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:tblInd w:w="{indent_twips}" w:type="dxa"/>"#));
    }
    if has_custom_border {
        let bv = border_style_to_ooxml(str_attr(&blk.attrs, "borderStyle", "solid"));
        let bsz = px_to_border_eighth_points(int_attr(&blk.attrs, "borderWidth", 1));
        let bcol = blend_hex_on_white(
            str_attr(&blk.attrs, "borderColor", "#CBD5E1"),
            int_attr(&blk.attrs, "borderOpacity", 100),
        );
        b.push_str(&format!(
            r#"<w:tblBorders><w:top w:val="{bv}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:left w:val="{bv}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:bottom w:val="{bv}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:right w:val="{bv}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/></w:tblBorders>"#
        ));
    }
    if narrow_table {
        b.push_str(r#"<w:tblLayout w:type="fixed"/>"#);
    }
    b.push_str(&format!(
        r#"<w:tblLook w:val="04A0" w:firstRow="{first_row_look}" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid>"#
    ));
    for cw in &col_widths {
        b.push_str(&format!(r#"<w:gridCol w:w="{cw}"/>"#));
    }
    b.push_str("</w:tblGrid>");

    for (r_idx, row_slots) in grid.iter().enumerate() {
        b.push_str("<w:tr>");
        if rows.get(r_idx).is_some_and(row_has_header_cell) {
            b.push_str("<w:trPr><w:tblHeader/></w:trPr>");
        }
        for c_idx in 0..max_cols {
            let Some(slot) = row_slots.get(c_idx) else {
                b.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#,
                    col_widths[c_idx]
                ));
                continue;
            };
            if slot.is_h_covered {
                continue;
            }
            if !slot.is_origin && !slot.is_v_cont {
                b.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#,
                    col_widths[c_idx]
                ));
                continue;
            }
            let span = slot.colspan.max(1);
            let tc_width: i32 = col_widths[c_idx..(c_idx + span).min(max_cols)].iter().sum();

            b.push_str(&format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="{tc_width}" w:type="dxa"/>"#
            ));
            if span > 1 {
                b.push_str(&format!(r#"<w:gridSpan w:val="{span}"/>"#));
            }
            if slot.is_origin && slot.rowspan > 1 {
                b.push_str(r#"<w:vMerge w:val="restart"/>"#);
            } else if slot.is_v_cont {
                b.push_str("<w:vMerge/>");
            }
            let cell = slot.cell.as_ref().expect("origin/vcont has cell");
            let fill_hex = if let Some(bg) = cell
                .attrs
                .get("backgroundColor")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                blend_hex_on_white(bg, int_attr(&cell.attrs, "backgroundOpacity", 100))
            } else if cell.block_type == "tableHeader" && r_idx > 0 {
                "F1F5F9".to_string()
            } else {
                String::new()
            };
            if !fill_hex.is_empty() {
                b.push_str(&format!(
                    r#"<w:shd w:val="clear" w:color="auto" w:fill="{fill_hex}"/>"#
                ));
            }
            write_cell_borders(b, &cell.attrs);
            if cell.block_type == "tableHeader" {
                b.push_str(r#"<w:vAlign w:val="center"/>"#);
            }
            b.push_str("</w:tcPr>");

            if slot.is_v_cont || cell.content.is_empty() {
                b.push_str("<w:p/>");
            } else {
                let cell_avail = shrink_avail_width(tc_width, 280);
                let content = match cell.attrs.get("align").and_then(Value::as_str) {
                    Some(a @ ("left" | "center" | "right")) => {
                        apply_default_cell_align(&cell.content, a)
                    }
                    _ => cell.content.clone(),
                };
                let mut cell_buf = String::new();
                write_cell_blocks(w, &mut cell_buf, &content, cell_avail);
                b.push_str(&ensure_cell_ends_with_paragraph(&cell_buf));
            }
            b.push_str("</w:tc>");
        }
        b.push_str("</w:tr>");
    }
    b.push_str("</w:tbl>");
    write_trailing_table_spacer(b, ctx);
}

pub(crate) fn write_columns(
    w: &mut DocWriter<'_>,
    b: &mut String,
    blk: &ResolvedBlock,
    indent_twips: i32,
    avail_width_twips: i32,
    ctx: WriteCtx,
) {
    let cols: Vec<&ResolvedBlock> = blk
        .content
        .iter()
        .filter(|c| c.block_type == "column")
        .collect();
    if cols.is_empty() {
        return;
    }

    let avail_width = clamp_avail_width(avail_width_twips - indent_twips).max(600);
    let gap_px = int_attr(&blk.attrs, "gap", 24).clamp(0, 64);
    let half_gap_twips = (gap_px * 15) / 2;

    let mut weights = vec![0i32; cols.len()];
    let mut unspecified = 0i32;
    let mut specified_sum = 0i32;
    for (i, col) in cols.iter().enumerate() {
        let wp = int_attr(&col.attrs, "width", 0);
        if wp > 0 {
            let clamped = wp.clamp(10, 90);
            weights[i] = clamped;
            specified_sum += clamped;
        } else {
            unspecified += 1;
        }
    }
    if unspecified > 0 {
        let rem = 100 - specified_sum;
        let fill = if rem >= unspecified * 10 {
            rem / unspecified
        } else {
            100 / cols.len() as i32
        };
        for wt in &mut weights {
            if *wt == 0 {
                *wt = fill;
            }
        }
    }
    let mut total_weight: i32 = weights.iter().sum();
    if total_weight <= 0 {
        total_weight = cols.len() as i32 * 10;
        weights.fill(10);
    }

    let mut col_widths = vec![0i32; cols.len()];
    let mut allocated = 0i32;
    for i in 0..cols.len() {
        if i == cols.len() - 1 {
            col_widths[i] = (avail_width - allocated).max(240);
        } else {
            let cw = (avail_width * weights[i] / total_weight).max(240);
            col_widths[i] = cw;
            allocated += cw;
        }
    }

    b.push_str("<w:tbl><w:tblPr>");
    b.push_str(&format!(r#"<w:tblW w:w="{avail_width}" w:type="dxa"/>"#));
    if indent_twips > 0 {
        b.push_str(&format!(r#"<w:tblInd w:w="{indent_twips}" w:type="dxa"/>"#));
    }
    b.push_str(r#"<w:tblLayout w:type="fixed"/><w:tblBorders><w:top w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:insideH w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:insideV w:val="none" w:sz="0" w:space="0" w:color="auto"/></w:tblBorders><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#);
    for cw in &col_widths {
        b.push_str(&format!(r#"<w:gridCol w:w="{cw}"/>"#));
    }
    b.push_str("</w:tblGrid><w:tr>");

    for (i, col) in cols.iter().enumerate() {
        let pad_left = if i > 0 { half_gap_twips } else { 0 };
        let pad_right = if i + 1 < cols.len() { half_gap_twips } else { 0 };
        let tc_w = col_widths[i];
        b.push_str(&format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{tc_w}" w:type="dxa"/><w:tcBorders><w:top w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:left w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:bottom w:val="none" w:sz="0" w:space="0" w:color="auto"/><w:right w:val="none" w:sz="0" w:space="0" w:color="auto"/></w:tcBorders>"#
        ));
        if pad_left > 0 || pad_right > 0 {
            b.push_str(&format!(
                r#"<w:tcMar><w:top w:w="0" w:type="dxa"/><w:left w:w="{pad_left}" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="{pad_right}" w:type="dxa"/></w:tcMar>"#
            ));
        }
        b.push_str(r#"<w:vAlign w:val="top"/></w:tcPr>"#);
        if col.content.is_empty() {
            b.push_str("<w:p/>");
        } else {
            let cell_avail = shrink_avail_width(tc_w, pad_left + pad_right);
            let mut cell_buf = String::new();
            write_cell_blocks(w, &mut cell_buf, &col.content, cell_avail);
            b.push_str(&ensure_cell_ends_with_paragraph(&cell_buf));
        }
        b.push_str("</w:tc>");
    }
    b.push_str("</w:tr></w:tbl>");
    write_trailing_table_spacer(b, ctx);
}

fn write_cell_borders(b: &mut String, attrs: &serde_json::Map<String, Value>) {
    if !["borderStyle", "borderWidth", "borderColor", "borderOpacity"]
        .iter()
        .any(|k| attrs.contains_key(*k))
    {
        return;
    }
    let bs = border_style_to_ooxml(str_attr(attrs, "borderStyle", "solid"));
    let bsz = px_to_border_eighth_points(int_attr(attrs, "borderWidth", 1));
    let bcol = blend_hex_on_white(
        str_attr(attrs, "borderColor", "#CBD5E1"),
        int_attr(attrs, "borderOpacity", 100),
    );
    b.push_str(&format!(
        r#"<w:tcBorders><w:top w:val="{bs}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:left w:val="{bs}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:bottom w:val="{bs}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/><w:right w:val="{bs}" w:sz="{bsz}" w:space="0" w:color="{bcol}"/></w:tcBorders>"#
    ));
}

fn row_has_header_cell(row: &ResolvedBlock) -> bool {
    row.content.iter().any(|c| c.block_type == "tableHeader")
}

fn apply_default_cell_align(blocks: &[ResolvedBlock], align: &str) -> Vec<ResolvedBlock> {
    blocks
        .iter()
        .cloned()
        .map(|mut blk| {
            if matches!(blk.block_type.as_str(), "paragraph" | "heading")
                && blk
                    .attrs
                    .get("align")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .is_empty()
            {
                blk.attrs
                    .insert("align".to_string(), Value::String(align.to_string()));
            }
            blk
        })
        .collect()
}
