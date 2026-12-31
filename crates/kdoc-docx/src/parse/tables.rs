//! Table, callout, and codeBlock/mermaidBlock reconstruction mirroring `transfer/docx/parse.go`.

use std::collections::HashMap;

use kdoc_transfer::{is_known_callout_label, is_valid_kdoc_code_language};
use serde_json::{Map, Value, json};

use crate::parse::DocxParser;
use crate::parse::inlines::plain_text_from_kdoc_inlines;
use crate::styles_parse::{
    border_eighth_points_to_px, border_style_from_ooxml, is_monospace_font, normalize_hex_color,
};
use crate::xml_dom::XmlNode;

impl DocxParser<'_> {
    pub(crate) fn parse_table_node(&mut self, tbl: &XmlNode) -> Option<Value> {
        if let Some(special) = self.try_parse_special_single_cell_table(tbl) {
            return Some(special);
        }

        let mut tbl_attrs = Map::new();
        let mut tbl_style_id = String::new();
        let mut is_fixed_layout = false;
        let mut tbl_w_twips = 0i32;

        if let Some(tbl_pr) = tbl.child("tblPr") {
            if let Some(ts) = tbl_pr.child("tblStyle") {
                tbl_style_id = ts.attr("val").trim().to_string();
            }
            if let Some(tl) = tbl_pr.child("tblLayout")
                && tl.attr("type").trim().eq_ignore_ascii_case("fixed")
            {
                is_fixed_layout = true;
            }
            if let Some(tw) = tbl_pr.child("tblW") {
                let tw_type = tw.attr("type").trim().to_ascii_lowercase();
                if (tw_type.is_empty() || tw_type == "dxa")
                    && let Ok(v) = tw.attr("w").parse::<i32>()
                    && v > 0
                {
                    tbl_w_twips = v;
                }
            }
            if let Some(bdrs) = tbl_pr.child("tblBorders")
                && let Some(top) = bdrs.child("top")
            {
                let bs = border_style_from_ooxml(top.attr("val"));
                let bw = if bs_non_none(top.attr("val")) {
                    border_eighth_points_to_px(top.attr("sz"))
                } else {
                    0
                };
                let bc = normalize_hex_color(top.attr("color"));
                let is_default_df_border = tbl_style_id == "DocFabricTable"
                    && bs == "solid"
                    && bw == 1
                    && bc.eq_ignore_ascii_case("#CBD5E1");
                if !is_default_df_border {
                    if !bs.is_empty() {
                        tbl_attrs.insert("borderStyle".to_string(), Value::String(bs.to_string()));
                    }
                    if bw > 0 {
                        tbl_attrs.insert("borderWidth".to_string(), json!(bw));
                    }
                    if !bc.is_empty() {
                        tbl_attrs.insert("borderColor".to_string(), Value::String(bc));
                    }
                }
            }
        }

        let mut grid_cols_px: Vec<i32> = Vec::new();
        let mut grid_cols_twips: Vec<i32> = Vec::new();
        if let Some(tbl_grid) = tbl.child("tblGrid") {
            for gc in tbl_grid.children("gridCol") {
                if let Ok(tw) = gc.attr("w").parse::<i32>()
                    && tw > 0
                {
                    grid_cols_twips.push(tw);
                    grid_cols_px.push((tw / 15).clamp(1, 2000));
                } else {
                    grid_cols_twips.push(0);
                    grid_cols_px.push(0);
                }
            }
        }

        let mut has_custom_col_widths = is_fixed_layout;
        if !has_custom_col_widths && !grid_cols_twips.is_empty() {
            let valid_all = grid_cols_twips.iter().all(|&tw| tw > 0);
            if valid_all {
                let min_tw = *grid_cols_twips.iter().min().unwrap();
                let max_tw = *grid_cols_twips.iter().max().unwrap();
                let total_tw: i32 = grid_cols_twips.iter().sum();
                if (grid_cols_twips.len() > 1 && max_tw - min_tw > 30)
                    || (total_tw > 0
                        && total_tw < 8800
                        && tbl_w_twips > 0
                        && (tbl_w_twips - total_tw).abs() <= 30)
                {
                    has_custom_col_widths = true;
                }
            }
        }

        struct ActiveVMerge {
            row_idx: usize,
            cell_idx: usize,
            rowspan: i32,
        }
        let mut v_merges: HashMap<usize, ActiveVMerge> = HashMap::new();
        let mut out_rows: Vec<Value> = Vec::new();

        for tr in tbl.children("tr") {
            let is_header_row = tr
                .child("trPr")
                .is_some_and(|tr_pr| tr_pr.child("tblHeader").is_some());
            let mut out_cells: Vec<Value> = Vec::new();
            let mut col_idx: usize = 0;

            for tc in tr.children("tc") {
                let tc_pr = tc.child("tcPr");
                let mut colspan = 1usize;
                let mut v_merge_state = "";
                let mut tc_fill = String::new();
                let mut tc_border_style = "";
                let mut tc_border_color = String::new();
                let mut tc_border_width = 0i32;

                if let Some(pr) = tc_pr {
                    if let Some(gs) = pr.child("gridSpan")
                        && let Ok(v) = gs.attr("val").parse::<usize>()
                        && (1..=1000).contains(&v)
                    {
                        colspan = v;
                    }
                    if let Some(vm) = pr.child("vMerge") {
                        let val = vm.attr("val").trim().to_ascii_lowercase();
                        v_merge_state = if val == "restart" {
                            "restart"
                        } else {
                            "continue"
                        };
                    }
                    if let Some(shd) = pr.child("shd") {
                        let fill = normalize_hex_color(shd.attr("fill"));
                        if !fill.is_empty() && fill != "#FFFFFF" {
                            tc_fill = fill;
                        }
                    }
                    if let Some(tc_bdr) = pr.child("tcBorders")
                        && let Some(top) = tc_bdr.child("top")
                    {
                        tc_border_style = border_style_from_ooxml(top.attr("val"));
                        if bs_non_none(top.attr("val")) {
                            tc_border_width = border_eighth_points_to_px(top.attr("sz"));
                        }
                        tc_border_color = normalize_hex_color(top.attr("color"));
                    }
                }

                if v_merge_state == "continue" {
                    if let Some(active) = v_merges.get_mut(&col_idx) {
                        active.rowspan += 1;
                        if let Some(cell_obj) = out_rows
                            .get_mut(active.row_idx)
                            .and_then(|r| r.get_mut("content"))
                            .and_then(Value::as_array_mut)
                            .and_then(|cells| cells.get_mut(active.cell_idx))
                            .and_then(Value::as_object_mut)
                        {
                            let attrs = cell_obj
                                .entry("attrs".to_string())
                                .or_insert_with(|| Value::Object(Map::new()));
                            if let Some(am) = attrs.as_object_mut() {
                                am.insert("rowspan".to_string(), json!(active.rowspan));
                            }
                        }
                    }
                    col_idx += colspan;
                    continue;
                }

                let mut cell_blocks = self.parse_container_nodes(&tc.children);
                if cell_blocks.is_empty() {
                    cell_blocks.push(json!({
                        "type": "paragraph",
                        "id": self.ids.next_block_id(),
                        "content": []
                    }));
                }

                let cell_type = if is_header_row {
                    "tableHeader"
                } else {
                    "tableCell"
                };
                let mut cell_attrs = Map::new();
                if colspan > 1 {
                    cell_attrs.insert("colspan".to_string(), json!(colspan));
                }
                let is_default_df_hdr_fill = tbl_style_id == "DocFabricTable"
                    && cell_type == "tableHeader"
                    && tc_fill.eq_ignore_ascii_case("#F1F5F9");
                if !tc_fill.is_empty() && !is_default_df_hdr_fill {
                    cell_attrs.insert("backgroundColor".to_string(), Value::String(tc_fill));
                }
                if !tc_border_style.is_empty() {
                    cell_attrs.insert(
                        "borderStyle".to_string(),
                        Value::String(tc_border_style.to_string()),
                    );
                }
                if tc_border_width > 0 {
                    cell_attrs.insert("borderWidth".to_string(), json!(tc_border_width));
                }
                if !tc_border_color.is_empty() {
                    cell_attrs.insert("borderColor".to_string(), Value::String(tc_border_color));
                }
                if has_custom_col_widths && col_idx + colspan <= grid_cols_px.len() && colspan > 0 {
                    let mut widths = Vec::with_capacity(colspan);
                    let mut valid = true;
                    for k in 0..colspan {
                        let w = grid_cols_px[col_idx + k];
                        if !(1..=2000).contains(&w) {
                            valid = false;
                            break;
                        }
                        widths.push(json!(w));
                    }
                    if valid {
                        cell_attrs.insert("colwidth".to_string(), Value::Array(widths));
                    }
                }

                let mut cell_map = Map::new();
                cell_map.insert("type".to_string(), Value::String(cell_type.to_string()));
                cell_map.insert("id".to_string(), Value::String(self.ids.next_block_id()));
                cell_map.insert("content".to_string(), Value::Array(cell_blocks));
                if !cell_attrs.is_empty() {
                    cell_map.insert("attrs".to_string(), Value::Object(cell_attrs));
                }

                let cell_idx = out_cells.len();
                let row_idx = out_rows.len();
                if v_merge_state == "restart" {
                    v_merges.insert(
                        col_idx,
                        ActiveVMerge {
                            row_idx,
                            cell_idx,
                            rowspan: 1,
                        },
                    );
                } else {
                    v_merges.remove(&col_idx);
                }
                out_cells.push(Value::Object(cell_map));
                col_idx += colspan;
            }

            if !out_cells.is_empty() {
                out_rows.push(json!({
                    "type": "tableRow",
                    "id": self.ids.next_block_id(),
                    "content": out_cells
                }));
            }
        }

        if out_rows.is_empty() {
            return None;
        }
        let mut tbl_map = Map::new();
        tbl_map.insert("type".to_string(), Value::String("table".to_string()));
        tbl_map.insert("id".to_string(), Value::String(self.ids.next_block_id()));
        tbl_map.insert("content".to_string(), Value::Array(out_rows));
        if !tbl_attrs.is_empty() {
            tbl_map.insert("attrs".to_string(), Value::Object(tbl_attrs));
        }
        Some(Value::Object(tbl_map))
    }

    fn try_parse_special_single_cell_table(&mut self, tbl: &XmlNode) -> Option<Value> {
        let rows: Vec<&XmlNode> = tbl.children("tr").collect();
        if rows.len() != 1 {
            return None;
        }
        let cells: Vec<&XmlNode> = rows[0].children("tc").collect();
        if cells.len() != 1 {
            return None;
        }
        let cell = cells[0];
        let fill = cell
            .child("tcPr")
            .and_then(|pr| pr.child("shd"))
            .map(|shd| shd.attr("fill").trim().to_ascii_uppercase())
            .unwrap_or_default();

        // 1. Callout single-cell table.
        if let Some(tbl_pr) = tbl.child("tblPr")
            && let Some(bdrs) = tbl_pr.child("tblBorders")
            && let (Some(left), Some(top)) = (bdrs.child("left"), bdrs.child("top"))
            && top.attr("val") == "none"
        {
            let accent = left.attr("color").to_ascii_uppercase();
            let kind = if accent == "3B82F6" || fill == "EFF6FF" {
                "info"
            } else if accent == "10B981" || fill == "ECFDF5" {
                "tip"
            } else if accent == "F59E0B" || fill == "FFFBEB" {
                "warning"
            } else if accent == "EF4444" || fill == "FEF2F2" {
                "danger"
            } else {
                ""
            };
            if !kind.is_empty() {
                let mut inner = self.parse_container_nodes(&cell.children);
                if inner.len() > 1
                    && inner[0].get("type").and_then(Value::as_str) == Some("paragraph")
                    && let Some(inls) = inner[0].get("content").and_then(Value::as_array)
                    && is_known_callout_label(plain_text_from_kdoc_inlines(inls).trim())
                {
                    inner.remove(0);
                }
                if inner.is_empty() {
                    inner.push(json!({
                        "type": "paragraph",
                        "id": self.ids.next_block_id(),
                        "content": []
                    }));
                }
                return Some(json!({
                    "type": "callout",
                    "id": self.ids.next_block_id(),
                    "attrs": { "kind": kind },
                    "content": inner
                }));
            }
        }

        // 2. CodeBlock / Mermaid single-cell table (fill F8FAFC).
        if fill == "F8FAFC" {
            let paras: Vec<&XmlNode> = cell.children("p").collect();
            let mut is_code_table = !paras.is_empty() && all_paragraphs_monospace(&paras);
            if !is_code_table
                && !paras.is_empty()
                && self
                    .rt_opts
                    .is_some_and(|o| o.relaxed_code_block_detection)
            {
                is_code_table = is_relaxed_code_block_table(tbl, &paras);
            }
            if is_code_table {
                let mut lines = Vec::new();
                let mut lang = String::new();
                let mut title = String::new();
                for (idx, para) in paras.iter().enumerate() {
                    let (txt, hdr_title, hdr_lang, is_hdr) = extract_code_table_paragraph(para);
                    if idx == 0 && is_hdr && paras.len() > 1 {
                        if !hdr_title.is_empty() {
                            title = hdr_title;
                        }
                        if !hdr_lang.is_empty() && is_valid_kdoc_code_language(&hdr_lang) {
                            lang = hdr_lang;
                        }
                        if !title.is_empty() || !lang.is_empty() {
                            continue;
                        }
                    }
                    lines.push(txt);
                }
                let joined = lines.join("\n");
                if lang.eq_ignore_ascii_case("mermaid") && title.is_empty() {
                    return Some(json!({
                        "type": "mermaidBlock",
                        "id": self.ids.next_block_id(),
                        "attrs": { "code": joined }
                    }));
                }
                let mut attrs = Map::new();
                if is_valid_kdoc_code_language(&lang) {
                    attrs.insert("language".to_string(), Value::String(lang));
                }
                if !title.is_empty() {
                    let clamped: String = title.chars().take(200).collect();
                    attrs.insert("title".to_string(), Value::String(clamped));
                }
                let content = if joined.is_empty() {
                    Vec::new()
                } else {
                    vec![json!({ "type": "text", "text": joined })]
                };
                return Some(json!({
                    "type": "codeBlock",
                    "id": self.ids.next_block_id(),
                    "attrs": attrs,
                    "content": content
                }));
            }
        }
        None
    }
}

fn bs_non_none(val: &str) -> bool {
    let v = val.trim().to_ascii_lowercase();
    !v.is_empty() && v != "none" && v != "nil"
}

fn all_paragraphs_monospace(paras: &[&XmlNode]) -> bool {
    let mut saw_any = false;
    for para in paras {
        for r in para.children("r") {
            saw_any = true;
            let Some(rf) = r.child("rPr").and_then(|rp| rp.child("rFonts")) else {
                return false;
            };
            if !is_monospace_font(rf.attr("ascii")) {
                return false;
            }
        }
    }
    saw_any
}

fn is_run_monospace_any(r: &XmlNode) -> bool {
    let Some(rf) = r.child("rPr").and_then(|rp| rp.child("rFonts")) else {
        return false;
    };
    ["ascii", "hAnsi", "eastAsia", "cs"]
        .iter()
        .any(|a| is_monospace_font(rf.attr(a)))
}

fn is_relaxed_code_block_table(tbl: &XmlNode, paras: &[&XmlNode]) -> bool {
    if let Some(tbl_pr) = tbl.child("tblPr") {
        if let Some(ts) = tbl_pr.child("tblStyle")
            && ts.attr("val").trim().eq_ignore_ascii_case("DocFabricTable")
        {
            return false;
        }
        if let Some(bdrs) = tbl_pr.child("tblBorders") {
            if let Some(left) = bdrs.child("left")
                && left.attr("color").trim().eq_ignore_ascii_case("64748B")
            {
                return false;
            }
            if is_code_block_border_match(bdrs) {
                return true;
            }
        }
    }
    paras
        .iter()
        .any(|para| para.children("r").any(is_run_monospace_any))
}

fn is_code_block_border_match(bdrs: &XmlNode) -> bool {
    for side in ["top", "left", "bottom", "right"] {
        let Some(el) = bdrs.child(side) else {
            return false;
        };
        if !el.attr("val").trim().eq_ignore_ascii_case("single")
            || !el.attr("color").trim().eq_ignore_ascii_case("E2E8F0")
            || el.attr("sz").trim() != "4"
        {
            return false;
        }
    }
    true
}

fn extract_code_table_paragraph(para: &XmlNode) -> (String, String, String, bool) {
    let mut all = String::new();
    let mut title_buf = String::new();
    let mut lang_buf = String::new();
    let mut is_header = false;
    for r in para.children("r") {
        let mut r_text = String::new();
        for t in r.children("t") {
            r_text.push_str(&t.text);
        }
        all.push_str(&r_text);
        if let Some(r_pr) = r.child("rPr")
            && r_pr.child("b").is_some()
            && let Some(c) = r_pr.child("color")
        {
            let col = c.attr("val");
            if col.eq_ignore_ascii_case("64748B") {
                is_header = true;
                lang_buf.push_str(&r_text);
            } else if col.eq_ignore_ascii_case("334155") {
                is_header = true;
                title_buf.push_str(&r_text);
            }
        }
    }
    (
        all,
        title_buf.trim().to_string(),
        lang_buf.trim().to_string(),
        is_header,
    )
}
