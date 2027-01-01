//! Opt-in round-trip XML event tracking, comment/custom-prop extraction,
//! and post-normalization re-indexing mirroring `transfer/docx/parse.go`.

use std::collections::HashMap;

use serde_json::Value;

use crate::xml_dom::{XmlNode, parse_xml_tree};

#[derive(Debug, Clone, Default)]
pub struct RoundTripBookmarkSpan {
    pub id: String,
    pub name: String,
    pub start_block: i32,
    pub end_block: i32,
    pub anchor_block: i32,
    pub empty: bool,
    pub unclosed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RoundTripComment {
    pub id: String,
    pub author: String,
    pub initials: String,
    pub date: String,
    pub text: String,
    pub start_block: i32,
    pub end_block: i32,
    pub anchored: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RoundTripBlockMeta {
    pub block_index: usize,
    pub block_id: String,
    pub block_type: String,
    pub style_id: String,
    pub style_name: String,
    pub indent_twips: i32,
    pub is_req_title_style: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RoundTripTrackedChange {
    pub kind: String, // "ins" | "del" | "moveTo" | "moveFrom"
    pub author: String,
    pub date: String,
    pub text: String,
    pub block_index: usize,
}

#[derive(Debug, Clone, Default)]
pub struct RoundTripParseData {
    pub custom_properties: HashMap<String, String>,
    pub core_description: String,
    pub bookmarks: Vec<RoundTripBookmarkSpan>,
    pub comments: Vec<RoundTripComment>,
    pub block_meta: Vec<RoundTripBlockMeta>,
    pub tracked_changes: Vec<RoundTripTrackedChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RtStreamEventKind {
    BookmarkStart,
    BookmarkEnd,
    CommentStart,
    CommentEnd,
    CommentRef,
}

#[derive(Debug, Clone)]
pub(crate) struct RtStreamEvent {
    pub kind: RtStreamEventKind,
    pub id: String,
    pub name: String,
}

pub(crate) fn has_list_boundary_event(events: &[RtStreamEvent]) -> bool {
    events.iter().any(|ev| {
        matches!(
            ev.kind,
            RtStreamEventKind::BookmarkStart
                | RtStreamEventKind::BookmarkEnd
                | RtStreamEventKind::CommentStart
                | RtStreamEventKind::CommentEnd
        )
    })
}

pub(crate) fn rt_boundary_event(node: &XmlNode) -> Option<RtStreamEvent> {
    match node.local.as_str() {
        "bookmarkStart" => Some(RtStreamEvent {
            kind: RtStreamEventKind::BookmarkStart,
            id: node.attr("id").trim().to_string(),
            name: node.attr("name").to_string(),
        }),
        "bookmarkEnd" => Some(RtStreamEvent {
            kind: RtStreamEventKind::BookmarkEnd,
            id: node.attr("id").trim().to_string(),
            name: String::new(),
        }),
        "commentRangeStart" => Some(RtStreamEvent {
            kind: RtStreamEventKind::CommentStart,
            id: node.attr("id").trim().to_string(),
            name: String::new(),
        }),
        "commentRangeEnd" => Some(RtStreamEvent {
            kind: RtStreamEventKind::CommentEnd,
            id: node.attr("id").trim().to_string(),
            name: String::new(),
        }),
        "commentReference" => Some(RtStreamEvent {
            kind: RtStreamEventKind::CommentRef,
            id: node.attr("id").trim().to_string(),
            name: String::new(),
        }),
        _ => None,
    }
}

pub(crate) fn collect_rt_events_recursive(node: &XmlNode) -> Vec<RtStreamEvent> {
    let mut out = Vec::new();
    fn walk(n: &XmlNode, out: &mut Vec<RtStreamEvent>) {
        if let Some(ev) = rt_boundary_event(n) {
            out.push(ev);
        }
        for ch in &n.children {
            walk(ch, out);
        }
    }
    walk(node, &mut out);
    out
}

pub(crate) fn collect_table_rt_events_split(
    tbl: &XmlNode,
) -> (Vec<RtStreamEvent>, Vec<RtStreamEvent>, Vec<RtStreamEvent>) {
    let mut pre = Vec::new();
    let mut mid = Vec::new();
    let mut post = Vec::new();
    let mut saw_row = false;
    let last_row_idx = tbl.children.iter().rposition(|ch| ch.local == "tr");

    for (idx, ch) in tbl.children.iter().enumerate() {
        if let Some(ev) = rt_boundary_event(ch) {
            if !saw_row {
                pre.push(ev);
            } else if last_row_idx.is_some_and(|last| idx > last) {
                post.push(ev);
            } else {
                mid.push(ev);
            }
            continue;
        }
        if ch.local == "tr" {
            saw_row = true;
            mid.extend(collect_rt_events_recursive(ch));
            continue;
        }
        if ch.local != "tblPr" && ch.local != "tblGrid" {
            let evs = collect_rt_events_recursive(ch);
            if !saw_row {
                pre.extend(evs);
            } else if last_row_idx.is_some_and(|last| idx > last) {
                post.extend(evs);
            } else {
                mid.extend(evs);
            }
        }
    }
    (pre, mid, post)
}

#[derive(Debug, Clone)]
struct RtOpenSpan {
    id: String,
    name: String,
    start_block: i32,
    end_block: i32,
    anchor_hint: i32,
    has_block: bool,
}

#[derive(Debug, Default)]
pub(crate) struct RtSpanTracker {
    open_bookmarks: HashMap<String, RtOpenSpan>,
    open_bookmark_q: Vec<String>,
    open_comments: HashMap<String, RtOpenSpan>,
    open_comment_q: Vec<String>,
    pub bookmarks: Vec<RoundTripBookmarkSpan>,
    pub comment_spans: HashMap<String, RoundTripBookmarkSpan>,
    pub comment_refs: HashMap<String, i32>,
    pub block_meta: Vec<RoundTripBlockMeta>,
    pub tracked_changes: Vec<RoundTripTrackedChange>,
    pub last_block_idx: i32,
}

impl RtSpanTracker {
    pub fn new() -> Self {
        Self {
            last_block_idx: -1,
            ..Self::default()
        }
    }

    pub fn flush(&mut self, events: &[RtStreamEvent]) {
        self.flush_at(events, -1);
    }

    pub fn flush_at(&mut self, events: &[RtStreamEvent], active_block_idx: i32) {
        for ev in events {
            match ev.kind {
                RtStreamEventKind::BookmarkStart => {
                    if ev.id.is_empty() {
                        continue;
                    }
                    if !self.open_bookmarks.contains_key(&ev.id) {
                        self.open_bookmark_q.push(ev.id.clone());
                    }
                    let mut sp = RtOpenSpan {
                        id: ev.id.clone(),
                        name: ev.name.clone(),
                        start_block: -1,
                        end_block: -1,
                        anchor_hint: (self.last_block_idx + 1).max(0),
                        has_block: false,
                    };
                    if active_block_idx >= 0 {
                        sp.start_block = active_block_idx;
                        sp.end_block = active_block_idx;
                        sp.anchor_hint = active_block_idx;
                        sp.has_block = true;
                    }
                    self.open_bookmarks.insert(ev.id.clone(), sp);
                }
                RtStreamEventKind::BookmarkEnd => {
                    if ev.id.is_empty() {
                        continue;
                    }
                    if let Some(sp) = self.open_bookmarks.remove(&ev.id) {
                        self.bookmarks.push(finalize_open_span(&sp, false));
                    }
                }
                RtStreamEventKind::CommentStart => {
                    if ev.id.is_empty() {
                        continue;
                    }
                    if !self.open_comments.contains_key(&ev.id) {
                        self.open_comment_q.push(ev.id.clone());
                    }
                    let mut sp = RtOpenSpan {
                        id: ev.id.clone(),
                        name: String::new(),
                        start_block: -1,
                        end_block: -1,
                        anchor_hint: (self.last_block_idx + 1).max(0),
                        has_block: false,
                    };
                    if active_block_idx >= 0 {
                        sp.start_block = active_block_idx;
                        sp.end_block = active_block_idx;
                        sp.anchor_hint = active_block_idx;
                        sp.has_block = true;
                    }
                    self.open_comments.insert(ev.id.clone(), sp);
                }
                RtStreamEventKind::CommentEnd => {
                    if ev.id.is_empty() {
                        continue;
                    }
                    if let Some(sp) = self.open_comments.remove(&ev.id) {
                        self.comment_spans
                            .insert(ev.id.clone(), finalize_open_span(&sp, false));
                    }
                }
                RtStreamEventKind::CommentRef => {
                    if ev.id.is_empty() {
                        continue;
                    }
                    if !self.comment_refs.contains_key(&ev.id) {
                        let idx = if active_block_idx >= 0 {
                            active_block_idx
                        } else if self.last_block_idx >= 0 {
                            self.last_block_idx
                        } else {
                            0
                        };
                        self.comment_refs.insert(ev.id.clone(), idx);
                    }
                }
            }
        }
    }

    pub fn cover_block(&mut self, idx: i32) {
        if idx < 0 {
            return;
        }
        if idx > self.last_block_idx {
            self.last_block_idx = idx;
        }
        for sp in self.open_bookmarks.values_mut() {
            if !sp.has_block {
                sp.start_block = idx;
                sp.end_block = idx;
                sp.has_block = true;
            } else {
                sp.start_block = sp.start_block.min(idx);
                sp.end_block = sp.end_block.max(idx);
            }
        }
        for sp in self.open_comments.values_mut() {
            if !sp.has_block {
                sp.start_block = idx;
                sp.end_block = idx;
                sp.has_block = true;
            } else {
                sp.start_block = sp.start_block.min(idx);
                sp.end_block = sp.end_block.max(idx);
            }
        }
    }

    pub fn record_block_meta(
        &mut self,
        idx: usize,
        blk: &Value,
        style_id: &str,
        style_name: &str,
        indent_twips: i32,
        is_req_title: bool,
    ) {
        let Some(obj) = blk.as_object() else {
            return;
        };
        let block_id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let block_type = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.block_meta.push(RoundTripBlockMeta {
            block_index: idx,
            block_id,
            block_type,
            style_id: style_id.to_string(),
            style_name: style_name.to_string(),
            indent_twips,
            is_req_title_style: is_req_title,
        });
    }

    pub fn record_tracked(&mut self, changes: &[RoundTripTrackedChange], block_idx: i32) {
        if changes.is_empty() {
            return;
        }
        let eff = if block_idx < 0 {
            self.last_block_idx.max(0) as usize
        } else {
            block_idx as usize
        };
        for ch in changes {
            let mut copy = ch.clone();
            copy.block_index = eff;
            self.tracked_changes.push(copy);
        }
    }

    pub fn finish(&mut self) {
        for id in self.open_bookmark_q.clone() {
            if let Some(sp) = self.open_bookmarks.remove(&id) {
                self.bookmarks.push(finalize_open_span(&sp, true));
            }
        }
        for id in self.open_comment_q.clone() {
            if let Some(sp) = self.open_comments.remove(&id) {
                self.comment_spans
                    .insert(id, finalize_open_span(&sp, true));
            }
        }
    }
}

fn finalize_open_span(sp: &RtOpenSpan, unclosed: bool) -> RoundTripBookmarkSpan {
    if !sp.has_block {
        RoundTripBookmarkSpan {
            id: sp.id.clone(),
            name: sp.name.clone(),
            start_block: -1,
            end_block: -1,
            anchor_block: sp.anchor_hint,
            empty: true,
            unclosed,
        }
    } else {
        RoundTripBookmarkSpan {
            id: sp.id.clone(),
            name: sp.name.clone(),
            start_block: sp.start_block,
            end_block: sp.end_block,
            anchor_block: sp.start_block,
            empty: false,
            unclosed,
        }
    }
}

pub(crate) fn merge_round_trip_comments(
    defs: Vec<RoundTripComment>,
    spans: &HashMap<String, RoundTripBookmarkSpan>,
    refs: &HashMap<String, i32>,
) -> Vec<RoundTripComment> {
    let mut out = Vec::with_capacity(defs.len());
    for mut cm in defs {
        if let Some(sp) = spans.get(&cm.id) {
            if !sp.empty {
                cm.start_block = sp.start_block;
                cm.end_block = sp.end_block;
                cm.anchored = true;
            } else {
                cm.start_block = sp.anchor_block;
                cm.end_block = sp.anchor_block;
                cm.anchored = true;
            }
        } else if let Some(&ref_idx) = refs.get(&cm.id) {
            cm.start_block = ref_idx;
            cm.end_block = ref_idx;
            cm.anchored = true;
        } else {
            cm.start_block = -1;
            cm.end_block = -1;
            cm.anchored = false;
        }
        out.push(cm);
    }
    out
}

pub(crate) fn reindex_round_trip_data(rt: &mut RoundTripParseData, final_blocks: &[Value]) {
    let mut id_to_new: HashMap<&str, usize> = HashMap::with_capacity(final_blocks.len());
    for (i, raw) in final_blocks.iter().enumerate() {
        if let Some(id) = raw.get("id").and_then(Value::as_str)
            && !id.is_empty()
        {
            id_to_new.insert(id, i);
        }
    }

    let mut old_to_new: HashMap<usize, usize> = HashMap::with_capacity(rt.block_meta.len());
    let mut updated_meta = Vec::with_capacity(rt.block_meta.len());
    for mut bm in rt.block_meta.drain(..) {
        if let Some(&new_idx) = id_to_new.get(bm.block_id.as_str()) {
            old_to_new.insert(bm.block_index, new_idx);
            bm.block_index = new_idx;
            updated_meta.push(bm);
        }
    }
    updated_meta.sort_by_key(|m| m.block_index);
    rt.block_meta = updated_meta;

    let remap_idx = |old_idx: i32| -> i32 {
        if old_idx < 0 || final_blocks.is_empty() {
            return old_idx;
        }
        if let Some(&ni) = old_to_new.get(&(old_idx as usize)) {
            return ni as i32;
        }
        if (old_idx as usize) >= final_blocks.len() {
            return (final_blocks.len() - 1) as i32;
        }
        old_idx
    };

    for bm in &mut rt.bookmarks {
        if bm.empty {
            if final_blocks.is_empty() {
                bm.anchor_block = 0;
            } else if (bm.anchor_block as usize) >= final_blocks.len() {
                bm.anchor_block = (final_blocks.len() - 1) as i32;
            }
            continue;
        }
        bm.start_block = remap_idx(bm.start_block);
        bm.end_block = remap_idx(bm.end_block);
        if bm.end_block < bm.start_block {
            std::mem::swap(&mut bm.start_block, &mut bm.end_block);
        }
        bm.anchor_block = bm.start_block;
    }

    for cm in &mut rt.comments {
        if !cm.anchored {
            continue;
        }
        cm.start_block = remap_idx(cm.start_block);
        cm.end_block = remap_idx(cm.end_block);
        if cm.end_block < cm.start_block {
            std::mem::swap(&mut cm.start_block, &mut cm.end_block);
        }
    }

    for tc in &mut rt.tracked_changes {
        let mapped = remap_idx(tc.block_index as i32);
        tc.block_index = mapped.max(0) as usize;
    }
}

pub(crate) fn extract_docx_core_title(core_xml: Option<&[u8]>) -> String {
    let Some(bytes) = core_xml else {
        return String::new();
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return String::new();
    }
    let Ok(Some(root)) = parse_xml_tree(bytes) else {
        return String::new();
    };
    root.child("title")
        .map(|t| t.text.trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn extract_docx_core_description(core_xml: Option<&[u8]>) -> String {
    let Some(bytes) = core_xml else {
        return String::new();
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return String::new();
    }
    let Ok(Some(root)) = parse_xml_tree(bytes) else {
        return String::new();
    };
    root.child("description")
        .map(|d| d.text.trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn parse_custom_props_xml(custom_xml: Option<&[u8]>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(bytes) = custom_xml else {
        return out;
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return out;
    }
    let Ok(Some(root)) = parse_xml_tree(bytes) else {
        return out;
    };
    for prop in root.children("property") {
        let name = prop.attr("name").trim();
        if name.is_empty() {
            continue;
        }
        let val = if let Some(first_child) = prop.children.first() {
            first_child.text.clone()
        } else {
            prop.text.clone()
        };
        out.insert(name.to_string(), val);
    }
    out
}

pub(crate) fn parse_comments_xml(comments_xml: Option<&[u8]>) -> Vec<RoundTripComment> {
    let Some(bytes) = comments_xml else {
        return Vec::new();
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Vec::new();
    }
    let Ok(Some(root)) = parse_xml_tree(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cm in root.children("comment") {
        let id = cm.attr("id").trim();
        if id.is_empty() {
            continue;
        }
        let mut paras = Vec::new();
        for p_node in cm.children("p") {
            paras.push(extract_plain_text_from_xml_node(p_node));
        }
        let text = if paras.is_empty() {
            extract_plain_text_from_xml_node(cm)
        } else {
            paras.join("\n")
        };
        out.push(RoundTripComment {
            id: id.to_string(),
            author: cm.attr("author").to_string(),
            initials: cm.attr("initials").to_string(),
            date: cm.attr("date").to_string(),
            text: text.trim().to_string(),
            start_block: -1,
            end_block: -1,
            anchored: false,
        });
    }
    out
}

pub(crate) fn extract_plain_text_from_xml_node(n: &XmlNode) -> String {
    let mut out = String::new();
    fn walk(cur: &XmlNode, out: &mut String) {
        match cur.local.as_str() {
            "t" | "delText" => out.push_str(&cur.text),
            "tab" => out.push('\t'),
            "br" => out.push('\n'),
            "delInstrText" | "instrText" | "pPr" | "rPr" => {}
            _ => {
                for ch in &cur.children {
                    walk(ch, out);
                }
            }
        }
    }
    walk(n, &mut out);
    out
}
