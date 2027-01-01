//! Inline runs, complex field stack, hyperlinks, OMML, drawings, textboxes,
//! and embedded media parsing mirroring `transfer/docx/parse.go`.

use kdoc_transfer::{
    ImportImageKind, ImportImageRef, ImportWarningCode, MAX_IMPORT_IMAGES,
    deterministic_placeholder_asset_id, is_safe_kdoc_link_href, sniff_import_image_media_type,
};
use serde_json::{Map, Value, json};

use crate::omml::extract_omml;
use crate::parse::roundtrip_events::{
    RoundTripTrackedChange, RtStreamEvent, collect_rt_events_recursive,
    extract_plain_text_from_xml_node, rt_boundary_event,
};
use crate::parse::{DocxParser, REL_NS, STRICT_REL_NS, STRICT_WML_NS, WML_NS};
use crate::styles::MAX_CONTENT_WIDTH_EMU;
use crate::styles_parse::{RunProps, half_points_to_px};
use crate::xml_dom::XmlNode;
use crate::zip_pkg::lookup_zip_entry;

const EMUS_PER_PIXEL: i64 = 9525;

#[derive(Debug, Default)]
pub(crate) struct InlineFlowResult {
    pub inlines: Vec<Value>,
    pub trailing_imgs: Vec<Value>,
    pub extra_blocks: Vec<Value>,
    pub had_math_para: bool,
    pub math_para_align: String,
    pub has_content: bool,
    pub pre_events: Vec<RtStreamEvent>,
    pub mid_events: Vec<RtStreamEvent>,
    pub post_events: Vec<RtStreamEvent>,
    pub tracked: Vec<RoundTripTrackedChange>,
}

impl InlineFlowResult {
    pub fn push_events(&mut self, evs: impl IntoIterator<Item = RtStreamEvent>) {
        if !self.has_content {
            self.pre_events.extend(evs);
        } else {
            self.post_events.extend(evs);
        }
    }

    pub fn mark_content(&mut self) {
        if !self.post_events.is_empty() {
            self.mid_events.append(&mut self.post_events);
        }
        self.has_content = true;
    }

    pub fn merge(&mut self, sub: InlineFlowResult) {
        let sub_has_content = sub.has_content
            || !sub.inlines.is_empty()
            || !sub.trailing_imgs.is_empty()
            || !sub.extra_blocks.is_empty();
        if !sub.pre_events.is_empty() {
            self.push_events(sub.pre_events);
        }
        if sub_has_content {
            self.mark_content();
        }
        if !sub.mid_events.is_empty() {
            self.mid_events.extend(sub.mid_events);
        }
        if !sub.post_events.is_empty() {
            self.push_events(sub.post_events);
        }
        self.inlines.extend(sub.inlines);
        self.trailing_imgs.extend(sub.trailing_imgs);
        self.extra_blocks.extend(sub.extra_blocks);
        self.tracked.extend(sub.tracked);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldPhase {
    Instr,
    Result,
}

#[derive(Debug, Clone)]
struct FieldFrame {
    phase: FieldPhase,
    instr: String,
    valid_href: String,
    has_link_ctx: bool,
}

#[derive(Debug, Default)]
pub(crate) struct ParagraphFieldState {
    stack: Vec<FieldFrame>,
}

impl ParagraphFieldState {
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn in_instr_phase(&self) -> bool {
        self.stack
            .last()
            .is_some_and(|top| top.phase == FieldPhase::Instr)
    }

    pub fn begin(&mut self) {
        self.stack.push(FieldFrame {
            phase: FieldPhase::Instr,
            instr: String::new(),
            valid_href: String::new(),
            has_link_ctx: false,
        });
    }

    pub fn append_instr(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        if let Some(top) = self.stack.last_mut()
            && top.phase == FieldPhase::Instr
        {
            top.instr.push_str(s);
        }
    }

    pub fn separate(&mut self, p: &mut DocxParser<'_>) {
        let Some(top) = self.stack.last_mut() else {
            return;
        };
        if top.phase != FieldPhase::Instr {
            return;
        }
        top.phase = FieldPhase::Result;
        if is_hyperlink_field_instr(&top.instr) {
            let href = p.resolve_field_hyperlink_href(&top.instr);
            top.has_link_ctx = true;
            top.valid_href = href;
        }
    }

    pub fn end(&mut self) {
        self.stack.pop();
    }

    pub fn effective_link(
        &self,
        base_in_hyperlink: bool,
        base_link_href: &str,
        base_depth: usize,
    ) -> (bool, String) {
        for frame in self.stack[base_depth..].iter().rev() {
            if frame.phase == FieldPhase::Result && frame.has_link_ctx {
                return (true, frame.valid_href.clone());
            }
        }
        (base_in_hyperlink, base_link_href.to_string())
    }
}

impl DocxParser<'_> {
    pub(crate) fn parse_paragraph_inline_children(
        &mut self,
        nodes: &[XmlNode],
        para_run: &RunProps,
        in_hyperlink: bool,
    ) -> InlineFlowResult {
        let mut fields = ParagraphFieldState::default();
        self.parse_paragraph_inline_children_with_fields(
            nodes,
            para_run,
            in_hyperlink,
            "",
            &mut fields,
            0,
        )
    }

    pub(crate) fn parse_paragraph_inline_children_with_fields(
        &mut self,
        nodes: &[XmlNode],
        para_run: &RunProps,
        in_hyperlink: bool,
        active_link_href: &str,
        fields: &mut ParagraphFieldState,
        field_base_depth: usize,
    ) -> InlineFlowResult {
        let mut res = InlineFlowResult::default();
        for ch in nodes {
            match ch.local.as_str() {
                "pPr" => {}
                "bookmarkStart" | "bookmarkEnd" => {
                    if self.rt_opts.is_some()
                        && let Some(ev) = rt_boundary_event(ch)
                    {
                        res.push_events([ev]);
                    }
                }
                "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
                    if self.rt_opts.is_some() {
                        if let Some(ev) = rt_boundary_event(ch) {
                            res.push_events([ev]);
                        }
                    } else {
                        self.warn_once(
                            ImportWarningCode::CommentRemoved,
                            "Word comments were removed during import",
                            "word/document.xml",
                        );
                    }
                }
                "r" => {
                    let sub = self.parse_run_node_with_fields(
                        ch,
                        para_run,
                        in_hyperlink,
                        active_link_href,
                        Some(fields),
                        field_base_depth,
                    );
                    res.merge(sub);
                }
                "hyperlink" => {
                    let r_id = ch.attr_ns("id", &[REL_NS, STRICT_REL_NS]);
                    let anchor = ch.attr_ns("anchor", &[WML_NS, STRICT_WML_NS]);
                    let mut url_target = "";
                    let mut missing_rel = false;
                    if !r_id.is_empty() {
                        if let Some(rel) = self.rels.get(r_id)
                            && !rel.target.is_empty()
                        {
                            url_target = rel.target.as_str();
                        } else {
                            missing_rel = true;
                        }
                    }
                    let raw_href = combine_hyperlink_target(url_target, anchor);
                    let valid_href =
                        self.validate_and_normalize_hyperlink(&raw_href, r_id, missing_rel);
                    let depth = fields.depth();
                    let sub = self.parse_paragraph_inline_children_with_fields(
                        &ch.children,
                        para_run,
                        true,
                        &valid_href,
                        fields,
                        depth,
                    );
                    res.merge(sub);
                }
                "fldSimple" => {
                    let instr = ch.attr_ns("instr", &[WML_NS, STRICT_WML_NS]);
                    let (next_in, next_href, next_depth) = if is_hyperlink_field_instr(instr) {
                        (true, self.resolve_field_hyperlink_href(instr), fields.depth())
                    } else {
                        (in_hyperlink, active_link_href.to_string(), field_base_depth)
                    };
                    let sub = self.parse_paragraph_inline_children_with_fields(
                        &ch.children,
                        para_run,
                        next_in,
                        &next_href,
                        fields,
                        next_depth,
                    );
                    res.merge(sub);
                }
                "oMathPara" => {
                    res.had_math_para = true;
                    for sub in &ch.children {
                        match sub.local.as_str() {
                            "oMathParaPr" => {
                                if let Some(jc) = sub.child("jc") {
                                    match jc.attr("val").trim().to_ascii_lowercase().as_str() {
                                        "left" => res.math_para_align = "left".to_string(),
                                        "right" => res.math_para_align = "right".to_string(),
                                        "center" | "centergroup" => {
                                            res.math_para_align = "center".to_string();
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            "oMath" => {
                                let (latex, _degraded) = extract_omml(sub);
                                if !latex.is_empty() {
                                    res.mark_content();
                                    res.inlines.push(json!({
                                        "type": "inlineMath",
                                        "attrs": { "latex": latex }
                                    }));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "oMath" => {
                    let (latex, _degraded) = extract_omml(ch);
                    if !latex.is_empty() {
                        res.mark_content();
                        res.inlines.push(json!({
                            "type": "inlineMath",
                            "attrs": { "latex": latex }
                        }));
                    }
                }
                "ins" | "moveTo" => {
                    self.warn_once(
                        ImportWarningCode::TrackedChangesFlattened,
                        "Word tracked changes were flattened to accepted content",
                        "word/document.xml",
                    );
                    if self.rt_opts.is_some() {
                        res.tracked.push(RoundTripTrackedChange {
                            kind: ch.local.clone(),
                            author: ch.attr("author").to_string(),
                            date: ch.attr("date").to_string(),
                            text: extract_plain_text_from_xml_node(ch).trim().to_string(),
                            block_index: 0,
                        });
                    }
                    let sub = self.parse_paragraph_inline_children_with_fields(
                        &ch.children,
                        para_run,
                        in_hyperlink,
                        active_link_href,
                        fields,
                        field_base_depth,
                    );
                    res.merge(sub);
                }
                "del" | "moveFrom" => {
                    self.warn_once(
                        ImportWarningCode::TrackedChangesFlattened,
                        "Word tracked deletions were removed during flattening",
                        "word/document.xml",
                    );
                    if self.rt_opts.is_some() {
                        res.push_events(collect_rt_events_recursive(ch));
                        res.tracked.push(RoundTripTrackedChange {
                            kind: ch.local.clone(),
                            author: ch.attr("author").to_string(),
                            date: ch.attr("date").to_string(),
                            text: extract_plain_text_from_xml_node(ch).trim().to_string(),
                            block_index: 0,
                        });
                    }
                }
                "smartTag" | "customXml" => {
                    let sub = self.parse_paragraph_inline_children_with_fields(
                        &ch.children,
                        para_run,
                        in_hyperlink,
                        active_link_href,
                        fields,
                        field_base_depth,
                    );
                    res.merge(sub);
                }
                "sdt" => {
                    if let Some(sdt_content) = ch.child("sdtContent") {
                        let sub = self.parse_paragraph_inline_children_with_fields(
                            &sdt_content.children,
                            para_run,
                            in_hyperlink,
                            active_link_href,
                            fields,
                            field_base_depth,
                        );
                        res.merge(sub);
                    }
                }
                "drawing" => {
                    let (imgs, boxes) = self.parse_drawing_node(ch);
                    if !imgs.is_empty() || !boxes.is_empty() {
                        res.mark_content();
                    }
                    res.trailing_imgs.extend(imgs);
                    res.extra_blocks.extend(boxes);
                }
                "pict" => {
                    if has_descendant(ch, "textpath") {
                        self.warn_once(
                            ImportWarningCode::TextBoxFlattened,
                            "WordArt / decorative text shape was flattened or skipped",
                            "word/document.xml",
                        );
                    }
                    if let Some(txbx) = find_descendant(ch, "txbxContent") {
                        self.warn_once(
                            ImportWarningCode::TextBoxFlattened,
                            "Word text box content was flattened into main document flow",
                            "word/document.xml",
                        );
                        let extra = self.parse_container_nodes(&txbx.children);
                        if !extra.is_empty() {
                            res.mark_content();
                        }
                        res.extra_blocks.extend(extra);
                    } else {
                        self.warn_once(
                            ImportWarningCode::StyleIgnored,
                            "legacy VML drawing/shape was ignored",
                            "word/document.xml",
                        );
                    }
                }
                "AlternateContent" => {
                    if let Some(branch) = ch.child("Choice").or_else(|| ch.child("Fallback")) {
                        let sub = self.parse_paragraph_inline_children_with_fields(
                            &branch.children,
                            para_run,
                            in_hyperlink,
                            active_link_href,
                            fields,
                            field_base_depth,
                        );
                        res.merge(sub);
                    }
                }
                _ => {}
            }
        }
        res
    }

    fn parse_run_node_with_fields(
        &mut self,
        run: &XmlNode,
        para_run: &RunProps,
        in_hyperlink: bool,
        link_href: &str,
        mut fields: Option<&mut ParagraphFieldState>,
        field_base_depth: usize,
    ) -> InlineFlowResult {
        let mut res = InlineFlowResult::default();
        let r_pr = run.child("rPr");
        if let Some(rp_node) = r_pr
            && rp_node.child("rPrChange").is_some()
        {
            self.warn_once(
                ImportWarningCode::TrackedChangesFlattened,
                "Word run formatting tracked changes were flattened",
                "word/document.xml",
            );
        }
        let char_style_id = r_pr
            .and_then(|rp| rp.child("rStyle"))
            .map(|rs| rs.attr("val"))
            .unwrap_or("");

        let mut marks_cache: Option<(bool, String, Vec<Value>)> = None;
        let resolve_marks =
            |parser: &DocxParser<'_>,
             fields_opt: &Option<&mut ParagraphFieldState>,
             cache: &mut Option<(bool, String, Vec<Value>)>|
             -> Vec<Value> {
                let (eff_in, eff_href) = if let Some(fs) = fields_opt {
                    fs.effective_link(in_hyperlink, link_href, field_base_depth)
                } else {
                    (in_hyperlink, link_href.to_string())
                };
                if let Some((c_in, c_href, c_marks)) = cache
                    && *c_in == eff_in
                    && *c_href == eff_href
                {
                    return c_marks.clone();
                }
                let rp = parser
                    .styles
                    .resolve_run_props(char_style_id, para_run, r_pr, eff_in);
                let built = parser.build_marks_from_run_props(&rp, &eff_href);
                *cache = Some((eff_in, eff_href, built.clone()));
                built
            };

        for ch in &run.children {
            match ch.local.as_str() {
                "rPr" | "delInstrText" => {}
                "fldChar" => {
                    if let Some(fs) = fields.as_deref_mut() {
                        match ch
                            .attr_ns("fldCharType", &[WML_NS, STRICT_WML_NS])
                            .trim()
                            .to_ascii_lowercase()
                            .as_str()
                        {
                            "begin" => fs.begin(),
                            "separate" => fs.separate(self),
                            "end" => fs.end(),
                            _ => {}
                        }
                    }
                }
                "instrText" => {
                    if let Some(fs) = fields.as_deref_mut() {
                        fs.append_instr(&ch.text);
                    }
                }
                "commentReference" => {
                    if self.rt_opts.is_some() {
                        if let Some(ev) = rt_boundary_event(ch) {
                            res.push_events([ev]);
                        }
                    } else {
                        self.warn_once(
                            ImportWarningCode::CommentRemoved,
                            "Word comments were removed during import",
                            "word/document.xml",
                        );
                    }
                }
                "t" => {
                    if fields.as_deref().is_some_and(ParagraphFieldState::in_instr_phase) {
                        continue;
                    }
                    if !ch.text.is_empty() {
                        res.mark_content();
                        let marks = resolve_marks(self, &fields, &mut marks_cache);
                        res.inlines.push(make_kdoc_text(&ch.text, marks));
                    }
                }
                "tab" => {
                    if fields.as_deref().is_some_and(ParagraphFieldState::in_instr_phase) {
                        continue;
                    }
                    res.mark_content();
                    let marks = resolve_marks(self, &fields, &mut marks_cache);
                    res.inlines.push(make_kdoc_text("\t", marks));
                }
                "br" => {
                    if ch.attr("type") != "page" {
                        res.mark_content();
                        res.inlines.push(json!({ "type": "hardBreak" }));
                    }
                }
                "drawing" => {
                    let (imgs, boxes) = self.parse_drawing_node(ch);
                    if !imgs.is_empty() || !boxes.is_empty() {
                        res.mark_content();
                    }
                    res.trailing_imgs.extend(imgs);
                    res.extra_blocks.extend(boxes);
                }
                "pict" => {
                    if has_descendant(ch, "textpath") {
                        self.warn_once(
                            ImportWarningCode::TextBoxFlattened,
                            "WordArt / decorative text shape was flattened or skipped",
                            "word/document.xml",
                        );
                    }
                    if let Some(txbx) = find_descendant(ch, "txbxContent") {
                        self.warn_once(
                            ImportWarningCode::TextBoxFlattened,
                            "Word text box content was flattened into main document flow",
                            "word/document.xml",
                        );
                        let extra = self.parse_container_nodes(&txbx.children);
                        if !extra.is_empty() {
                            res.mark_content();
                        }
                        res.extra_blocks.extend(extra);
                    } else {
                        self.warn_once(
                            ImportWarningCode::StyleIgnored,
                            "legacy VML drawing/shape was ignored",
                            "word/document.xml",
                        );
                    }
                }
                "AlternateContent" => {
                    if let Some(branch) = ch.child("Choice").or_else(|| ch.child("Fallback")) {
                        if let Some(fs) = fields.as_deref_mut() {
                            let sub = self.parse_paragraph_inline_children_with_fields(
                                &branch.children,
                                para_run,
                                in_hyperlink,
                                link_href,
                                fs,
                                field_base_depth,
                            );
                            res.merge(sub);
                        } else {
                            let mut temp = ParagraphFieldState::default();
                            let sub = self.parse_paragraph_inline_children_with_fields(
                                &branch.children,
                                para_run,
                                in_hyperlink,
                                link_href,
                                &mut temp,
                                0,
                            );
                            res.merge(sub);
                        }
                    }
                }
                _ => {}
            }
        }
        res
    }

    pub(crate) fn resolve_field_hyperlink_href(&mut self, instr: &str) -> String {
        let Some(raw_href) = parse_hyperlink_field_instr(instr) else {
            self.warn_once(
                ImportWarningCode::LinkTargetUnresolved,
                "unresolved HYPERLINK field instruction degraded to plain text",
                "word/document.xml",
            );
            return String::new();
        };
        self.validate_and_normalize_hyperlink(&raw_href, "", false)
    }

    fn validate_and_normalize_hyperlink(
        &mut self,
        raw_href: &str,
        missing_rel_id: &str,
        missing_rel: bool,
    ) -> String {
        let href = normalize_imported_link_href(raw_href);
        if is_safe_kdoc_link_href(&href) {
            return href;
        }
        if !href.is_empty() {
            self.warn_once(
                ImportWarningCode::LinkTargetUnresolved,
                &format!("unsupported hyperlink target {href:?} degraded to plain text"),
                "word/document.xml",
            );
        } else if missing_rel {
            self.warn_once(
                ImportWarningCode::LinkTargetUnresolved,
                &format!("missing hyperlink relationship {missing_rel_id:?} degraded to plain text"),
                "word/_rels/document.xml.rels",
            );
        }
        String::new()
    }

    fn build_marks_from_run_props(&self, rp: &RunProps, link_href: &str) -> Vec<Value> {
        let mut marks = Vec::new();
        let is_code = rp.code == Some(true);
        if is_code {
            marks.push(json!({ "type": "code" }));
        }
        if rp.bold == Some(true) {
            marks.push(json!({ "type": "bold" }));
        }
        if rp.italic == Some(true) {
            marks.push(json!({ "type": "italic" }));
        }
        if rp.underline == Some(true) {
            marks.push(json!({ "type": "underline" }));
        }
        if rp.strike == Some(true) {
            marks.push(json!({ "type": "strike" }));
        }
        if !(rp.highlight_hex.is_empty()
            || is_code && rp.highlight_hex.eq_ignore_ascii_case("#F3F4F6"))
        {
            marks.push(json!({
                "type": "highlight",
                "attrs": { "color": rp.highlight_hex }
            }));
        }
        let mut ts_attrs = Map::new();
        if !rp.color_hex.is_empty() && !is_code {
            let is_default_color = (!self.styles.default_color_hex.is_empty()
                && rp.color_hex.eq_ignore_ascii_case(&self.styles.default_color_hex))
                || (!self.styles.effective_default_color_hex.is_empty()
                    && rp
                        .color_hex
                        .eq_ignore_ascii_case(&self.styles.effective_default_color_hex));
            if !is_default_color {
                ts_attrs.insert("color".to_string(), Value::String(rp.color_hex.clone()));
            }
        }
        if rp.font_size_half_pts > 0 && !is_code {
            let is_default_size = rp.font_size_half_pts == self.styles.default_font_hp
                || (self.styles.effective_default_font_hp > 0
                    && rp.font_size_half_pts == self.styles.effective_default_font_hp);
            if !is_default_size {
                let px = half_points_to_px(rp.font_size_half_pts);
                if (10..=72).contains(&px) {
                    ts_attrs.insert("fontSize".to_string(), json!(px));
                }
            }
        }
        if !ts_attrs.is_empty() {
            marks.push(json!({
                "type": "textStyle",
                "attrs": ts_attrs
            }));
        }
        if !link_href.is_empty() {
            marks.push(json!({
                "type": "link",
                "attrs": { "href": link_href }
            }));
        }
        marks
    }

    fn parse_drawing_node(&mut self, drawing: &XmlNode) -> (Vec<Value>, Vec<Value>) {
        let mut img_blocks = Vec::new();
        let mut box_blocks = Vec::new();
        if let Some(txbx) = find_descendant(drawing, "txbxContent") {
            self.warn_once(
                ImportWarningCode::TextBoxFlattened,
                "Word text box content was flattened into document flow",
                "word/document.xml",
            );
            box_blocks.extend(self.parse_container_nodes(&txbx.children));
        }
        if has_descendant(drawing, "textpath") {
            self.warn_once(
                ImportWarningCode::TextBoxFlattened,
                "WordArt decorative text was flattened or ignored",
                "word/document.xml",
            );
        }
        let Some(blip) = find_descendant(drawing, "blip") else {
            return (img_blocks, box_blocks);
        };

        let alt = find_descendant(drawing, "docPr")
            .map(|n| n.attr("descr").trim().to_string())
            .unwrap_or_default();

        let mut width_px = 0i32;
        let mut height_px = 0i32;
        if let Some(ext) = find_descendant(drawing, "extent") {
            if let Ok(cx) = ext.attr("cx").parse::<i64>()
                && cx > 0
            {
                let w = (cx / EMUS_PER_PIXEL) as i32;
                if (1..=2000).contains(&w) {
                    width_px = w;
                }
            }
            if let Ok(cy) = ext.attr("cy").parse::<i64>()
                && cy > 0
            {
                let h = (cy / EMUS_PER_PIXEL) as i32;
                if (1..=2000).contains(&h) {
                    height_px = h;
                }
            }
        }

        let r_embed = blip.attr("embed");
        if r_embed.is_empty() {
            self.warn_once(
                ImportWarningCode::ImageUnavailable,
                "linked external Word drawing image without embedded bytes is unavailable",
                "word/document.xml",
            );
            img_blocks.push(self.unavailable_image_paragraph(&alt));
            return (img_blocks, box_blocks);
        }

        let Some(rel_target) = self
            .rels
            .get(r_embed)
            .filter(|r| !r.target.is_empty())
            .map(|r| r.target.clone())
        else {
            self.warn_once(
                ImportWarningCode::ImageUnavailable,
                &format!("missing relationship {r_embed:?} for embedded image"),
                "word/_rels/document.xml.rels",
            );
            img_blocks.push(self.unavailable_image_paragraph(&alt));
            return (img_blocks, box_blocks);
        };

        let media_path = resolve_word_rel_path(&rel_target);
        let Some(raw_bytes) = lookup_zip_entry(self.entries, &media_path).map(<[u8]>::to_vec)
        else {
            self.warn_once(
                ImportWarningCode::ImageUnavailable,
                &format!("missing embedded media {media_path:?}"),
                &media_path,
            );
            img_blocks.push(self.unavailable_image_paragraph(&alt));
            return (img_blocks, box_blocks);
        };

        let Some(media_type) = sniff_import_image_media_type(&raw_bytes, &media_path) else {
            self.warn_once(
                ImportWarningCode::ImageUnavailable,
                &format!("unsupported embedded media format in {media_path:?}"),
                &media_path,
            );
            img_blocks.push(self.unavailable_image_paragraph(&alt));
            return (img_blocks, box_blocks);
        };

        let placeholder_id =
            self.record_embedded_image(&media_path, &alt, media_type, &raw_bytes);
        let mut attrs = Map::new();
        attrs.insert("assetId".to_string(), Value::String(placeholder_id));
        if !alt.is_empty() {
            attrs.insert("altText".to_string(), Value::String(alt));
        }

        let (mut emit_w, mut emit_h) = (width_px, height_px);
        if emit_w > 0
            && emit_h > 0
            && let Ok(sz) = imagesize::blob_size(&raw_bytes)
            && sz.width > 0
            && sz.height > 0
        {
            let max_img_w = (MAX_CONTENT_WIDTH_EMU / EMUS_PER_PIXEL) as i32;
            let (mut clamped_w, mut clamped_h) = (sz.width as i32, sz.height as i32);
            if clamped_w > max_img_w {
                clamped_h = (clamped_h as i64 * max_img_w as i64 / clamped_w as i64).max(1) as i32;
                clamped_w = max_img_w;
            }
            if (emit_w - clamped_w).abs() <= 2 && (emit_h - clamped_h).abs() <= 2 {
                emit_w = 0;
                emit_h = 0;
            } else {
                let expected_h =
                    ((emit_w as f64) * (sz.height as f64) / (sz.width as f64)).round() as i32;
                if (emit_h - expected_h).abs() <= 2 {
                    emit_h = 0;
                }
            }
        }
        if emit_w > 0 {
            attrs.insert("width".to_string(), json!(emit_w));
        }
        if emit_h > 0 {
            attrs.insert("height".to_string(), json!(emit_h));
        }
        img_blocks.push(json!({
            "type": "image",
            "id": self.ids.next_block_id(),
            "attrs": attrs
        }));
        (img_blocks, box_blocks)
    }

    fn record_embedded_image(
        &mut self,
        media_path: &str,
        alt: &str,
        media_type: &str,
        data: &[u8],
    ) -> String {
        let placeholder_id =
            deterministic_placeholder_asset_id(ImportImageKind::Embedded, media_path);
        if self.seen_img_by_key.contains_key(&placeholder_id) {
            return placeholder_id;
        }
        if self.doc.images.len() >= MAX_IMPORT_IMAGES {
            return placeholder_id;
        }
        let ref_item = ImportImageRef {
            kind: ImportImageKind::Embedded,
            source_ref: media_path.to_string(),
            alt_text: alt.trim().to_string(),
            media_type: media_type.to_string(),
            byte_size: Some(data.len()),
            placeholder_asset_id: placeholder_id.clone(),
            resolved_asset_id: String::new(),
        };
        let idx = self.doc.images.len();
        self.seen_img_by_key.insert(placeholder_id.clone(), idx);
        self.doc.images.push(ref_item);
        self.doc
            .image_bytes
            .insert(placeholder_id.clone(), data.to_vec());
        placeholder_id
    }

    fn unavailable_image_paragraph(&mut self, alt: &str) -> Value {
        let trimmed = alt.trim();
        let label = if trimmed.is_empty() {
            "图片不可用".to_string()
        } else {
            format!("图片不可用: {trimmed}")
        };
        json!({
            "type": "paragraph",
            "id": self.ids.next_block_id(),
            "content": [{ "type": "text", "text": format!("[{label}]") }]
        })
    }
}

struct FieldInstrToken {
    val: String,
    quoted: bool,
}

fn tokenize_field_instr(instr: &str) -> Vec<FieldInstrToken> {
    let bytes = instr.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < n {
        while i < n && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        if i >= n {
            break;
        }
        if bytes[i] == b'"' {
            i += 1;
            let mut val = Vec::new();
            while i < n {
                let ch = bytes[i];
                if ch == b'"' {
                    i += 1;
                    break;
                }
                if ch == b'\\' && i + 1 < n {
                    let next = bytes[i + 1];
                    if next == b'"' || next == b'\\' {
                        val.push(next);
                        i += 2;
                        continue;
                    }
                }
                val.push(ch);
                i += 1;
            }
            tokens.push(FieldInstrToken {
                val: String::from_utf8_lossy(&val).into_owned(),
                quoted: true,
            });
            continue;
        }
        if bytes[i] == b'\\'
            && i + 1 < n
            && (i + 2 >= n || matches!(bytes[i + 2], b' ' | b'\t' | b'\n' | b'\r' | b'"'))
        {
            tokens.push(FieldInstrToken {
                val: String::from_utf8_lossy(&bytes[i..i + 2]).into_owned(),
                quoted: false,
            });
            i += 2;
            continue;
        }
        let start = i;
        while i < n && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | b'"') {
            i += 1;
        }
        tokens.push(FieldInstrToken {
            val: String::from_utf8_lossy(&bytes[start..i]).into_owned(),
            quoted: false,
        });
    }
    tokens
}

pub(crate) fn is_hyperlink_field_instr(instr: &str) -> bool {
    let tokens = tokenize_field_instr(instr);
    tokens
        .first()
        .is_some_and(|t| !t.quoted && t.val.eq_ignore_ascii_case("HYPERLINK"))
}

pub(crate) fn parse_hyperlink_field_instr(instr: &str) -> Option<String> {
    let tokens = tokenize_field_instr(instr);
    let first = tokens.first()?;
    if first.quoted || !first.val.eq_ignore_ascii_case("HYPERLINK") {
        return None;
    }
    let mut url_target = String::new();
    let mut anchor_target = String::new();
    let mut i = 1;
    while i < tokens.len() {
        let tok = &tokens[i];
        if !tok.quoted && tok.val.starts_with('\\') {
            match tok.val.to_ascii_lowercase().as_str() {
                "\\l" => {
                    if i + 1 < tokens.len() {
                        i += 1;
                        if anchor_target.is_empty() {
                            anchor_target = tokens[i].val.clone();
                        }
                    }
                }
                "\\o" | "\\t" | "\\*" | "\\#" | "\\@" => {
                    if i + 1 < tokens.len() {
                        i += 1;
                    }
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        if url_target.is_empty() {
            url_target = tok.val.clone();
        }
        i += 1;
    }
    let href = combine_hyperlink_target(&url_target, &anchor_target);
    if href.is_empty() { None } else { Some(href) }
}

pub(crate) fn combine_hyperlink_target(url_target: &str, anchor_target: &str) -> String {
    let url = url_target.trim();
    let anchor = anchor_target.trim();
    if !url.is_empty() && !anchor.is_empty() {
        let clean = anchor.strip_prefix('#').unwrap_or(anchor);
        if clean.is_empty() {
            return url.to_string();
        }
        if url.ends_with('#') {
            return format!("{url}{clean}");
        }
        if !url.contains('#') {
            return format!("{url}#{clean}");
        }
        return url.to_string();
    }
    if !url.is_empty() {
        return url.to_string();
    }
    if !anchor.is_empty() {
        let clean = anchor.strip_prefix('#').unwrap_or(anchor);
        if clean.is_empty() {
            return "#".to_string();
        }
        return format!("#{clean}");
    }
    String::new()
}

pub(crate) fn normalize_imported_link_href(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.is_empty() {
        return s;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("https://") {
        s = format!("https://{}", &s["https://".len()..]);
    } else if lower.starts_with("http://") {
        s = format!("http://{}", &s["http://".len()..]);
    } else if lower.starts_with("mailto:") {
        s = format!("mailto:{}", &s["mailto:".len()..]);
    } else if lower.starts_with("www.") {
        s = format!("https://www.{}", &s["www.".len()..]);
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        let scheme_end = s.find("://").unwrap() + 3;
        let rest = &s[scheme_end..];
        if let Some(sep) = rest.find(['/', '?', '#']) {
            let host = &rest[..sep];
            let tail = rest[sep..].replace(' ', "%20");
            s = format!("{}{host}{tail}", &s[..scheme_end]);
        }
    }
    s
}

pub(crate) fn resolve_word_rel_path(target: &str) -> String {
    let clean = target.replace('\\', "/");
    let trimmed = clean.trim_start_matches('/');
    let joined = if trimmed.starts_with("word/") {
        trimmed.to_string()
    } else {
        format!("word/{trimmed}")
    };
    posix_clean(&joined)
}

fn posix_clean(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

pub(crate) fn make_kdoc_text(text: &str, marks: Vec<Value>) -> Value {
    if marks.is_empty() {
        json!({ "type": "text", "text": text })
    } else {
        json!({ "type": "text", "text": text, "marks": marks })
    }
}

pub(crate) fn coalesce_text_inlines(inlines: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(inlines.len());
    for item in inlines {
        let is_text = item.get("type").and_then(Value::as_str) == Some("text");
        if is_text && let Some(prev) = out.last_mut() {
            let prev_is_text = prev.get("type").and_then(Value::as_str) == Some("text");
            if prev_is_text && prev.get("marks") == item.get("marks") {
                if let (Some(pt), Some(ct)) = (
                    prev.get("text").and_then(Value::as_str).map(str::to_string),
                    item.get("text").and_then(Value::as_str),
                ) {
                    if let Some(obj) = prev.as_object_mut() {
                        obj.insert("text".to_string(), Value::String(format!("{pt}{ct}")));
                    }
                    continue;
                }
            }
        }
        out.push(item);
    }
    out
}

pub(crate) fn plain_text_from_kdoc_inlines(inlines: &[Value]) -> String {
    let mut out = String::new();
    for item in inlines {
        match item.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
            Some("hardBreak") => out.push('\n'),
            _ => {}
        }
    }
    out
}

pub(crate) fn find_descendant<'a>(node: &'a XmlNode, local: &str) -> Option<&'a XmlNode> {
    for ch in &node.children {
        if ch.local == local {
            return Some(ch);
        }
        if let Some(found) = find_descendant(ch, local) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn has_descendant(node: &XmlNode, local: &str) -> bool {
    find_descendant(node, local).is_some()
}
