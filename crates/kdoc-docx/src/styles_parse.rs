//! OOXML `rels`, `numbering.xml`, and `styles.xml` parsers with inheritance
//! chain resolution mirroring `transfer/docx/styles_parse.go`.

use std::collections::{HashMap, HashSet};

use kdoc_transfer::is_valid_kdoc_hex6;

use crate::DocxError;
use crate::xml_dom::{XmlNode, parse_xml_tree};

#[derive(Debug, Clone, Default)]
pub struct RelTarget {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub target_mode: String,
}

pub type RelsMap = HashMap<String, RelTarget>;

pub fn parse_rels_xml(data: &[u8]) -> Result<RelsMap, DocxError> {
    let mut out = HashMap::new();
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(out);
    }
    let Some(root) =
        parse_xml_tree(data).map_err(|e| DocxError::InvalidDocx(format!("rels xml: {e}")))?
    else {
        return Ok(out);
    };
    for rel in root.children("Relationship") {
        let id = rel.attr("Id");
        if id.is_empty() {
            continue;
        }
        out.insert(
            id.to_string(),
            RelTarget {
                id: id.to_string(),
                rel_type: rel.attr("Type").to_string(),
                target: rel.attr("Target").to_string(),
                target_mode: rel.attr("TargetMode").to_string(),
            },
        );
    }
    Ok(out)
}

#[derive(Debug, Clone, Default)]
pub struct NumLevelDef {
    pub num_fmt: String,
    pub lvl_text: String,
    pub start: i32,
    pub is_legal: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NumInstanceDef {
    pub abstract_num_id: String,
    pub start_overrides: HashMap<i32, i32>,
}

#[derive(Debug, Clone, Default)]
pub struct NumberingCatalog {
    pub abstract_nums: HashMap<String, HashMap<i32, NumLevelDef>>,
    pub nums: HashMap<String, NumInstanceDef>,
    counters: HashMap<String, HashMap<i32, i32>>,
}

pub fn parse_numbering_xml(data: &[u8]) -> Result<NumberingCatalog, DocxError> {
    let mut cat = NumberingCatalog::default();
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(cat);
    }
    let Some(root) =
        parse_xml_tree(data).map_err(|e| DocxError::InvalidDocx(format!("numbering xml: {e}")))?
    else {
        return Ok(cat);
    };
    for abs in root.children("abstractNum") {
        let abs_id = abs.attr("abstractNumId");
        if abs_id.is_empty() {
            continue;
        }
        let mut levels = HashMap::new();
        for lvl in abs.children("lvl") {
            let Ok(ilvl) = lvl.attr("ilvl").parse::<i32>() else {
                continue;
            };
            let num_fmt = lvl
                .child("numFmt")
                .map(|n| n.attr("val").to_string())
                .unwrap_or_default();
            let lvl_text = lvl
                .child("lvlText")
                .map(|n| n.attr("val").to_string())
                .unwrap_or_default();
            let start = lvl
                .child("start")
                .and_then(|n| n.attr("val").parse::<i32>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(1);
            levels.insert(
                ilvl,
                NumLevelDef {
                    num_fmt,
                    lvl_text,
                    start,
                    is_legal: lvl.child("isLgl").is_some(),
                },
            );
        }
        cat.abstract_nums.insert(abs_id.to_string(), levels);
    }
    for num in root.children("num") {
        let num_id = num.attr("numId");
        if num_id.is_empty() {
            continue;
        }
        let abs_ref = num
            .child("abstractNumId")
            .map(|n| n.attr("val").to_string())
            .unwrap_or_default();
        let mut overrides = HashMap::new();
        for ov in num.children("lvlOverride") {
            let Ok(ilvl) = ov.attr("ilvl").parse::<i32>() else {
                continue;
            };
            if let Some(so) = ov.child("startOverride")
                && let Ok(v) = so.attr("val").parse::<i32>()
                && v > 0
            {
                overrides.insert(ilvl, v);
            }
        }
        cat.nums.insert(
            num_id.to_string(),
            NumInstanceDef {
                abstract_num_id: abs_ref,
                start_overrides: overrides,
            },
        );
    }
    Ok(cat)
}

impl NumberingCatalog {
    /// Returns `Some((ordered, start))` when `(num_id, ilvl)` resolves.
    pub fn resolve(&self, num_id: &str, ilvl: i32) -> Option<(bool, i32)> {
        let (inst, levels, eff_ilvl, lvl) = self.lookup_level(num_id, ilvl)?;
        let start = level_start(inst, levels, eff_ilvl);
        match lvl.num_fmt.to_ascii_lowercase().as_str() {
            "bullet" | "none" | "" => Some((false, 1)),
            _ => Some((true, start)),
        }
    }

    /// Consumes the next automatic number at `(num_id, ilvl)` and returns the rendered label.
    pub fn next_label(&mut self, num_id: &str, ilvl: i32) -> Option<String> {
        let (inst, levels, eff_ilvl, lvl) = {
            let (inst, levels, eff_ilvl, lvl) = self.lookup_level(num_id, ilvl)?;
            (inst.clone(), levels.clone(), eff_ilvl, lvl.clone())
        };
        if matches!(
            lvl.num_fmt.to_ascii_lowercase().as_str(),
            "bullet" | "none" | ""
        ) {
            return None;
        }
        let counters = self.counters.entry(num_id.to_string()).or_default();
        for deeper in (eff_ilvl + 1)..=9 {
            counters.remove(&deeper);
        }
        let start = level_start(&inst, &levels, eff_ilvl);
        let mut current = *counters.get(&eff_ilvl).unwrap_or(&0);
        if current < start - 1 {
            current = start - 1;
        }
        current += 1;
        counters.insert(eff_ilvl, current);
        Some(render_num_label(&lvl.lvl_text, eff_ilvl, counters, &levels, &inst))
    }

    fn lookup_level(
        &self,
        num_id: &str,
        ilvl: i32,
    ) -> Option<(&NumInstanceDef, &HashMap<i32, NumLevelDef>, i32, &NumLevelDef)> {
        if num_id.is_empty() || num_id == "0" {
            return None;
        }
        let inst = self.nums.get(num_id)?;
        let levels = self.abstract_nums.get(&inst.abstract_num_id)?;
        if let Some(lvl) = levels.get(&ilvl) {
            return Some((inst, levels, ilvl, lvl));
        }
        levels.get(&0).map(|lvl| (inst, levels, 0, lvl))
    }
}

fn level_start(inst: &NumInstanceDef, levels: &HashMap<i32, NumLevelDef>, ilvl: i32) -> i32 {
    let mut start = levels
        .get(&ilvl)
        .map(|l| l.start)
        .filter(|&s| s > 0)
        .unwrap_or(1);
    if let Some(&ov) = inst.start_overrides.get(&ilvl)
        && ov > 0
    {
        start = ov;
    }
    start
}

fn render_num_label(
    lvl_text: &str,
    lvl: i32,
    counters: &HashMap<i32, i32>,
    levels: &HashMap<i32, NumLevelDef>,
    inst: &NumInstanceDef,
) -> String {
    let template = if lvl_text.is_empty() {
        format!("%{}.", lvl + 1)
    } else {
        lvl_text.to_string()
    };
    let legal = levels.get(&lvl).is_some_and(|d| d.is_legal);
    let bytes = template.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() && (b'1'..=b'9').contains(&bytes[i + 1]) {
            let r = (bytes[i + 1] - b'0') as i32 - 1;
            let mut value = *counters.get(&r).unwrap_or(&0);
            let mut num_fmt = "";
            if let Some(def) = levels.get(&r) {
                num_fmt = def.num_fmt.as_str();
                if value <= 0 {
                    value = level_start(inst, levels, r);
                }
            } else if value <= 0 {
                value = 1;
            }
            if legal {
                num_fmt = "decimal";
            }
            out.push_str(&format_num_value(value, num_fmt));
            i += 2;
            continue;
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn format_num_value(value: i32, num_fmt: &str) -> String {
    let value = value.max(1);
    match num_fmt.to_ascii_lowercase().as_str() {
        "upperroman" => roman_num_value(value).to_ascii_uppercase(),
        "lowerroman" => roman_num_value(value).to_ascii_lowercase(),
        "upperletter" => letter_num_value(value, true),
        "lowerletter" => letter_num_value(value, false),
        "decimalzero" => format!("{value:02}"),
        "fullwidth" => value
            .to_string()
            .chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    char::from_u32('０' as u32 + (c as u32 - '0' as u32)).unwrap_or(c)
                } else {
                    c
                }
            })
            .collect(),
        "chinesecounting"
        | "chinesecountingthousand"
        | "ideographdigital"
        | "taiwanesecounting"
        | "japanesecounting" => chinese_num_value(value),
        "decimalenclosedcircle" | "decimalenclosedcirclechinese" => {
            if value <= 20 {
                char::from_u32(0x2460 + (value as u32) - 1)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| value.to_string())
            } else {
                value.to_string()
            }
        }
        "ideographtraditional" => {
            const STEMS: [char; 10] = ['甲', '乙', '丙', '丁', '戊', '己', '庚', '辛', '壬', '癸'];
            if value <= 10 {
                STEMS[(value - 1) as usize].to_string()
            } else {
                value.to_string()
            }
        }
        _ => value.to_string(),
    }
}

fn roman_num_value(mut n: i32) -> String {
    if n <= 0 || n > 3999 {
        return n.to_string();
    }
    const UNITS: &[(i32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(val, sym) in UNITS {
        while n >= val {
            out.push_str(sym);
            n -= val;
        }
    }
    out
}

fn letter_num_value(mut n: i32, upper: bool) -> String {
    if n <= 0 {
        return n.to_string();
    }
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    out.reverse();
    let s = String::from_utf8(out).unwrap_or_default();
    if upper {
        s.to_ascii_uppercase()
    } else {
        s
    }
}

fn chinese_num_value(n: i32) -> String {
    if n <= 0 || n >= 10_000 {
        return n.to_string();
    }
    const DIGITS: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
    const UNITS: [&str; 4] = ["", "十", "百", "千"];
    let mut out = String::new();
    let mut started = false;
    let mut zero_pending = false;
    let divisors = [1000, 100, 10, 1];
    for (i, div) in divisors.iter().enumerate() {
        let d = (n / div % 10) as usize;
        let pos = 3 - i;
        if d == 0 {
            if started {
                zero_pending = true;
            }
            continue;
        }
        if zero_pending {
            out.push('零');
            zero_pending = false;
        }
        out.push(DIGITS[d]);
        out.push_str(UNITS[pos]);
        started = true;
    }
    if let Some(rest) = out.strip_prefix("一十") {
        format!("十{rest}")
    } else {
        out
    }
}

// --- Styles ---

#[derive(Debug, Clone, Default)]
pub struct RunProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub code: Option<bool>,
    pub color_hex: String,
    pub font_size_half_pts: i32,
    pub highlight_hex: String,
}

#[derive(Debug, Clone, Default)]
pub struct ParaProps {
    pub align: String,
    pub indent_twips: i32,
    pub hanging_twips: i32,
    pub has_left_border: bool,
    pub outline_lvl: Option<i32>,
    pub num_id: String,
    pub num_ilvl: Option<i32>,
}

#[derive(Debug, Clone, Default)]
pub struct StyleDef {
    pub id: String,
    pub style_type: String,
    pub name: String,
    pub based_on: String,
    pub para: ParaProps,
    pub run: RunProps,
}

#[derive(Debug, Clone)]
pub struct StyleSheet {
    pub default_para: ParaProps,
    pub default_run: RunProps,
    pub styles: HashMap<String, StyleDef>,
    pub default_para_id: String,
    pub default_char_id: String,
    pub default_font_hp: i32,
    pub default_color_hex: String,
    pub effective_default_font_hp: i32,
    pub effective_default_color_hex: String,
}

impl Default for StyleSheet {
    fn default() -> Self {
        Self {
            default_para: ParaProps::default(),
            default_run: RunProps::default(),
            styles: HashMap::new(),
            default_para_id: String::new(),
            default_char_id: String::new(),
            default_font_hp: 22,
            default_color_hex: String::new(),
            effective_default_font_hp: 0,
            effective_default_color_hex: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ResolvedParaStyle {
    pub style_id: String,
    pub style_name: String,
    pub heading_level: usize,
    pub is_caption: bool,
    pub is_req_title: bool,
    pub para: ParaProps,
    pub run: RunProps,
}

fn word_highlight_color(name: &str) -> Option<&'static str> {
    match name {
        "yellow" => Some("#FEF08A"),
        "green" => Some("#BBF7D0"),
        "cyan" => Some("#A5F3FC"),
        "magenta" => Some("#F5D0FE"),
        "blue" => Some("#BFDBFE"),
        "red" => Some("#FECACA"),
        "darkblue" => Some("#93C5FD"),
        "darkcyan" => Some("#67E8F9"),
        "darkgreen" => Some("#86EFAC"),
        "darkmagenta" => Some("#E879F9"),
        "darkred" => Some("#FCA5A5"),
        "darkyellow" => Some("#FDE047"),
        "darkgray" => Some("#D1D5DB"),
        "lightgray" => Some("#E5E7EB"),
        "black" => Some("#CBD5E1"),
        _ => None,
    }
}

pub fn is_monospace_font(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const MONO: &[&str] = &[
        "consolas",
        "courier",
        "menlo",
        "monaco",
        "dejavu sans mono",
        "noto sans mono",
        "jetbrains mono",
        "fira code",
        "source code pro",
        "sf mono",
        "ubuntu mono",
        "monospace",
    ];
    MONO.iter().any(|m| lower.contains(m))
}

pub fn parse_styles_xml(data: &[u8]) -> Result<StyleSheet, DocxError> {
    let mut ss = StyleSheet::default();
    if data.iter().all(u8::is_ascii_whitespace) {
        return Ok(ss);
    }
    let Some(root) =
        parse_xml_tree(data).map_err(|e| DocxError::InvalidDocx(format!("styles xml: {e}")))?
    else {
        return Ok(ss);
    };

    if let Some(dd) = root.child("docDefaults") {
        if let Some(r_pr) = dd.child("rPrDefault").and_then(|n| n.child("rPr")) {
            ss.default_run = parse_run_props_node(r_pr);
            if ss.default_run.font_size_half_pts > 0 {
                ss.default_font_hp = ss.default_run.font_size_half_pts;
            }
            if !ss.default_run.color_hex.is_empty() {
                ss.default_color_hex = ss.default_run.color_hex.clone();
            }
        }
        if let Some(p_pr) = dd.child("pPrDefault").and_then(|n| n.child("pPr")) {
            ss.default_para = parse_para_props_node(p_pr);
        }
    }

    for st in root.children("style") {
        let id = st.attr("styleId");
        if id.is_empty() {
            continue;
        }
        let def = StyleDef {
            id: id.to_string(),
            style_type: st.attr("type").to_string(),
            name: st
                .child("name")
                .map(|n| n.attr("val").to_string())
                .unwrap_or_default(),
            based_on: st
                .child("basedOn")
                .map(|n| n.attr("val").to_string())
                .unwrap_or_default(),
            para: st
                .child("pPr")
                .map(parse_para_props_node)
                .unwrap_or_default(),
            run: st
                .child("rPr")
                .map(parse_run_props_node)
                .unwrap_or_default(),
        };
        let is_default =
            st.attr("default") == "1" || st.attr("default").eq_ignore_ascii_case("true");
        if is_default && def.style_type == "paragraph" && ss.default_para_id.is_empty() {
            ss.default_para_id = id.to_string();
        }
        if is_default && def.style_type == "character" && ss.default_char_id.is_empty() {
            ss.default_char_id = id.to_string();
        }
        ss.styles.insert(id.to_string(), def);
    }

    if !ss.default_para_id.is_empty() {
        let normal = ss.resolve_paragraph_style(&ss.default_para_id);
        if normal.run.font_size_half_pts > 0 {
            ss.effective_default_font_hp = normal.run.font_size_half_pts;
        }
        if !normal.run.color_hex.is_empty() {
            ss.effective_default_color_hex = normal.run.color_hex;
        }
    }
    Ok(ss)
}

impl StyleSheet {
    pub fn resolve_paragraph_style(&self, style_id: &str) -> ResolvedParaStyle {
        let eff_id = if style_id.is_empty() {
            self.default_para_id.as_str()
        } else {
            style_id
        };
        let mut out = ResolvedParaStyle {
            style_id: eff_id.to_string(),
            para: self.default_para.clone(),
            ..Default::default()
        };
        let chain = self.collect_chain(eff_id);
        let mut raw_name = "";
        for st in chain {
            if !st.name.is_empty() {
                raw_name = st.name.as_str();
            }
            let lvl = heading_level_from_style(st);
            if lvl > 0 {
                out.heading_level = lvl;
            }
            if let Some(ol) = st.para.outline_lvl
                && (0..=5).contains(&ol)
            {
                out.heading_level = (ol + 1) as usize;
            }
            if is_caption_style(st) {
                out.is_caption = true;
            }
            if st.id.trim().eq_ignore_ascii_case("dfreqtitle")
                || st.name.trim().eq_ignore_ascii_case("dfreqtitle")
            {
                out.is_req_title = true;
            }
            merge_para_props(&mut out.para, &st.para);
            merge_run_props(&mut out.run, &st.run);
        }
        out.style_name = normalize_localized_style_name(eff_id, raw_name);
        if eff_id.trim().eq_ignore_ascii_case("dfreqtitle")
            || raw_name.trim().eq_ignore_ascii_case("dfreqtitle")
        {
            out.is_req_title = true;
        }
        out
    }

    pub fn resolve_run_props(
        &self,
        char_style_id: &str,
        para_run: &RunProps,
        r_pr_node: Option<&XmlNode>,
        in_hyperlink: bool,
    ) -> RunProps {
        let mut out = RunProps {
            bold: para_run.bold,
            italic: para_run.italic,
            underline: para_run.underline,
            strike: para_run.strike,
            code: para_run.code,
            ..Default::default()
        };
        if !char_style_id.is_empty() {
            for st in self.collect_chain(char_style_id) {
                if in_hyperlink && is_hyperlink_character_style(st) {
                    continue;
                }
                merge_run_props(&mut out, &st.run);
            }
        }
        if let Some(node) = r_pr_node {
            let direct = parse_run_props_node(node);
            merge_run_props(&mut out, &direct);
        }
        out
    }

    fn collect_chain<'a>(&'a self, style_id: &str) -> Vec<&'a StyleDef> {
        if style_id.is_empty() {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        let mut rev = Vec::new();
        let mut cur = style_id;
        while !cur.is_empty() && seen.insert(cur) && rev.len() < 16 {
            let Some(st) = self.styles.get(cur) else {
                break;
            };
            rev.push(st);
            cur = st.based_on.as_str();
        }
        rev.reverse();
        rev
    }
}

fn is_caption_style(st: &StyleDef) -> bool {
    for cand in [st.id.as_str(), st.name.as_str()] {
        let clean = cand.trim().to_lowercase();
        if matches!(
            clean.as_str(),
            "caption"
                | "题注"
                | "图注"
                | "圖注"
                | "titulek"
                | "beschriftung"
                | "légende"
                | "legende"
                | "didascalia"
                | "podpis"
                | "название"
                | "図表番号"
                | "캡션"
        ) {
            return true;
        }
    }
    false
}

fn is_hyperlink_character_style(st: &StyleDef) -> bool {
    for cand in [st.id.as_str(), st.name.as_str()] {
        let clean: String = cand
            .trim()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        if clean == "hyperlink" || clean == "followedhyperlink" {
            return true;
        }
    }
    false
}

fn localized_heading_level(raw: &str) -> usize {
    const PREFIXES: &[&str] = &[
        "heading",
        "标题",
        "標題",
        "nadpis",
        "überschrift",
        "uberschrift",
        "titre",
        "título",
        "titulo",
        "titolo",
        "nagłówek",
        "naglowek",
        "заголовок",
        "見出し",
        "제목",
        "kop",
        "rubrik",
        "overskrift",
    ];
    let clean: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !matches!(*c, ' ' | '-' | '_'))
        .collect();
    for pfx in PREFIXES {
        if let Some(rest) = clean.strip_prefix(pfx)
            && rest.len() == 1
        {
            let b = rest.as_bytes()[0];
            if (b'1'..=b'6').contains(&b) {
                return (b - b'0') as usize;
            }
        }
    }
    0
}

/// Maps localized Word/WPS/LibreOffice heading style names (e.g. `"Nadpis1"`,
/// `"标题 1"`, `"Überschrift 2"`) to canonical `"heading N"`.
pub fn normalize_localized_style_name(style_id: &str, style_name: &str) -> String {
    for cand in [style_name, style_id] {
        let lvl = localized_heading_level(cand);
        if lvl > 0 {
            return format!("heading {lvl}");
        }
    }
    let name = style_name.trim();
    if !name.is_empty() {
        name.to_string()
    } else {
        style_id.trim().to_string()
    }
}

fn heading_level_from_style(st: &StyleDef) -> usize {
    for cand in [st.name.as_str(), st.id.as_str()] {
        let lvl = localized_heading_level(cand);
        if lvl > 0 {
            return lvl;
        }
    }
    0
}

pub fn parse_para_props_node(p_pr: &XmlNode) -> ParaProps {
    let mut pp = ParaProps::default();
    if let Some(jc) = p_pr.child("jc") {
        pp.align = ooxml_to_kdoc_align(jc.attr("val")).to_string();
    }
    if let Some(ind) = p_pr.child("ind") {
        if let Ok(v) = ind.attr("left").parse::<i32>()
            && v > 0
        {
            pp.indent_twips = v;
        }
        if let Ok(v) = ind.attr("hanging").parse::<i32>()
            && v > 0
        {
            pp.hanging_twips = v;
        }
    }
    if let Some(np) = p_pr.child("numPr") {
        if let Some(nid) = np.child("numId") {
            pp.num_id = nid.attr("val").trim().to_string();
        }
        if let Some(il) = np.child("ilvl")
            && let Ok(v) = il.attr("val").parse::<i32>()
            && v >= 0
        {
            pp.num_ilvl = Some(v);
        }
    }
    if let Some(p_bdr) = p_pr.child("pBdr")
        && let Some(left) = p_bdr.child("left")
    {
        let v = left.attr("val");
        if v != "none" && v != "nil" {
            pp.has_left_border = true;
        }
    }
    if let Some(ol) = p_pr.child("outlineLvl")
        && let Ok(v) = ol.attr("val").parse::<i32>()
        && (0..=9).contains(&v)
    {
        pp.outline_lvl = Some(v);
    }
    pp
}

pub fn parse_run_props_node(r_pr: &XmlNode) -> RunProps {
    let mut rp = RunProps::default();
    if let Some(b) = r_pr.child("b") {
        rp.bold = Some(parse_ooxml_bool(b));
    }
    if let Some(i) = r_pr.child("i") {
        rp.italic = Some(parse_ooxml_bool(i));
    }
    if let Some(u) = r_pr.child("u") {
        let val = u.attr("val").to_ascii_lowercase();
        rp.underline = Some(val != "none" && val != "0" && val != "false");
    }
    if let Some(st) = r_pr.child("strike") {
        rp.strike = Some(parse_ooxml_bool(st));
    } else if let Some(dst) = r_pr.child("dstrike") {
        rp.strike = Some(parse_ooxml_bool(dst));
    }
    if let Some(rf) = r_pr.child("rFonts") {
        for attr in ["ascii", "hAnsi", "cs"] {
            if is_monospace_font(rf.attr(attr)) {
                rp.code = Some(true);
                break;
            }
        }
    }
    if let Some(c) = r_pr.child("color") {
        let hex = normalize_hex_color(c.attr("val"));
        if !hex.is_empty() {
            rp.color_hex = hex;
        }
    }
    if let Some(sz) = r_pr.child("sz")
        && let Ok(v) = sz.attr("val").parse::<i32>()
        && v > 0
    {
        rp.font_size_half_pts = v;
    }
    if let Some(hi) = r_pr.child("highlight")
        && let Some(mapped) = word_highlight_color(&hi.attr("val").to_ascii_lowercase())
    {
        rp.highlight_hex = mapped.to_string();
    }
    if rp.highlight_hex.is_empty()
        && let Some(shd) = r_pr.child("shd")
    {
        let fill = normalize_hex_color(shd.attr("fill"));
        if !fill.is_empty() && fill != "#FFFFFF" {
            rp.highlight_hex = fill;
        }
    }
    rp
}

fn merge_para_props(dst: &mut ParaProps, src: &ParaProps) {
    if !src.align.is_empty() {
        dst.align = src.align.clone();
    }
    if src.indent_twips > 0 {
        dst.indent_twips = src.indent_twips;
    }
    if src.hanging_twips > 0 {
        dst.hanging_twips = src.hanging_twips;
    }
    if src.has_left_border {
        dst.has_left_border = true;
    }
    if src.outline_lvl.is_some() {
        dst.outline_lvl = src.outline_lvl;
    }
    if !src.num_id.is_empty() {
        dst.num_id = src.num_id.clone();
        dst.num_ilvl = src.num_ilvl;
    }
}

fn merge_run_props(dst: &mut RunProps, src: &RunProps) {
    if src.bold.is_some() {
        dst.bold = src.bold;
    }
    if src.italic.is_some() {
        dst.italic = src.italic;
    }
    if src.underline.is_some() {
        dst.underline = src.underline;
    }
    if src.strike.is_some() {
        dst.strike = src.strike;
    }
    if src.code.is_some() {
        dst.code = src.code;
    }
    if !src.color_hex.is_empty() {
        dst.color_hex = src.color_hex.clone();
    }
    if src.font_size_half_pts > 0 {
        dst.font_size_half_pts = src.font_size_half_pts;
    }
    if !src.highlight_hex.is_empty() {
        dst.highlight_hex = src.highlight_hex.clone();
    }
}

pub fn parse_ooxml_bool(n: &XmlNode) -> bool {
    let val = n.attr("val").trim().to_ascii_lowercase();
    val != "0" && val != "false" && val != "off"
}

pub fn normalize_hex_color(raw: &str) -> String {
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() != 6 || clean.eq_ignore_ascii_case("auto") {
        return String::new();
    }
    let cand = format!("#{}", clean.to_ascii_uppercase());
    if is_valid_kdoc_hex6(&cand) {
        cand
    } else {
        String::new()
    }
}

pub fn ooxml_to_kdoc_align(jc: &str) -> &'static str {
    match jc.trim().to_ascii_lowercase().as_str() {
        "left" | "start" => "left",
        "center" => "center",
        "right" | "end" => "right",
        "both" | "distribute" | "justify" => "justify",
        _ => "",
    }
}

pub fn half_points_to_px(hp: i32) -> i32 {
    if hp <= 0 {
        0
    } else {
        (f64::from(hp) / 1.5).round() as i32
    }
}

pub fn border_style_from_ooxml(val: &str) -> &'static str {
    match val.trim().to_ascii_lowercase().as_str() {
        "none" | "nil" => "none",
        "dashed" | "dashsmallgap" | "dotdash" | "dotdotdash" => "dashed",
        "dotted" => "dotted",
        "" => "",
        _ => "solid",
    }
}

pub fn border_eighth_points_to_px(sz_str: &str) -> i32 {
    let Ok(sz) = sz_str.parse::<i32>() else {
        return 0;
    };
    if sz <= 0 {
        return 0;
    }
    ((f64::from(sz) / 6.0).round() as i32).clamp(1, 8)
}
