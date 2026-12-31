//! Container block assembly, paragraph parsing, list/task/quote grouping,
//! caption folding, and heading-number stripping mirroring `transfer/docx/parse.go`.

use std::sync::LazyLock;

use kdoc_transfer::{ImportWarningCode, normalize_heading_level};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::parse::DocxParser;
use crate::parse::inlines::{coalesce_text_inlines, plain_text_from_kdoc_inlines};
use crate::parse::roundtrip_events::{
    RoundTripTrackedChange, RtSpanTracker, RtStreamEvent, collect_rt_events_recursive,
    collect_table_rt_events_split, extract_plain_text_from_xml_node, has_list_boundary_event,
    rt_boundary_event,
};
use crate::styles_parse::parse_para_props_node;
use crate::xml_dom::XmlNode;

static MULTI_LEVEL_NUM_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)+\.?)\s+(.*)$").expect("valid regex"));
static SINGLE_DOTTED_NUM_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+\.)\s+(.*)$").expect("valid regex"));
static SINGLE_BARE_NUM_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)\s+(.*)$").expect("valid regex"));

#[derive(Debug, Default)]
pub(crate) struct ParsedParaItem {
    pub is_spacer_para: bool,
    pub is_caption: bool,
    pub is_list: bool,
    pub list_ordered: bool,
    pub list_start: i32,
    pub list_level: i32,
    pub is_task: bool,
    pub task_checked: bool,
    pub is_quote: bool,
    pub is_divider: bool,
    pub is_math_block: bool,
    pub math_latex: String,
    pub math_align: String,
    pub heading_level: usize,
    pub heading_numbering: bool,
    pub heading_number_start: i32,
    pub align: String,
    pub indent: i32,
    pub inlines: Vec<Value>,
    pub trailing_imgs: Vec<Value>,
    pub raw_text_for_hdr: String,
    pub block: Option<Value>,
    pub extra_blocks: Vec<Value>,
    pub style_id: String,
    pub style_name: String,
    pub indent_twips: i32,
    pub is_req_title_style: bool,
    pub pre_events: Vec<RtStreamEvent>,
    pub mid_events: Vec<RtStreamEvent>,
    pub post_events: Vec<RtStreamEvent>,
    pub tracked_changes: Vec<RoundTripTrackedChange>,
}

impl DocxParser<'_> {
    pub(crate) fn parse_container_nodes(&mut self, children: &[XmlNode]) -> Vec<Value> {
        let (items, _, _) = self.parse_container_nodes_with_events(children, false);
        let (blocks, _) = self.assemble_blocks_core(items, &[], &[], false);
        blocks
    }

    pub(crate) fn parse_container_nodes_with_events(
        &mut self,
        children: &[XmlNode],
        capture_rt: bool,
    ) -> (Vec<ParsedParaItem>, Vec<RtStreamEvent>, Vec<RoundTripTrackedChange>) {
        let mut items: Vec<ParsedParaItem> = Vec::new();
        let mut pending_pre: Vec<RtStreamEvent> = Vec::new();
        let mut pending_tracked: Vec<RoundTripTrackedChange> = Vec::new();

        let attach_pending = |it: &mut ParsedParaItem,
                              pre: &mut Vec<RtStreamEvent>,
                              tracked: &mut Vec<RoundTripTrackedChange>| {
            if !pre.is_empty() {
                let mut combined = std::mem::take(pre);
                combined.append(&mut it.pre_events);
                it.pre_events = combined;
            }
            if !tracked.is_empty() {
                let mut combined = std::mem::take(tracked);
                combined.append(&mut it.tracked_changes);
                it.tracked_changes = combined;
            }
        };

        for ch in children {
            match ch.local.as_str() {
                "p" => {
                    let mut it = self.parse_paragraph_node(ch);
                    if capture_rt {
                        attach_pending(&mut it, &mut pending_pre, &mut pending_tracked);
                    }
                    items.push(it);
                }
                "tbl" => {
                    let (tbl_pre, tbl_mid, tbl_post) = if capture_rt {
                        collect_table_rt_events_split(ch)
                    } else {
                        (Vec::new(), Vec::new(), Vec::new())
                    };
                    if let Some(blk) = self.parse_table_node(ch) {
                        let mut it = ParsedParaItem {
                            block: Some(blk),
                            pre_events: tbl_pre,
                            mid_events: tbl_mid,
                            post_events: tbl_post,
                            ..ParsedParaItem::default()
                        };
                        if capture_rt {
                            attach_pending(&mut it, &mut pending_pre, &mut pending_tracked);
                        }
                        items.push(it);
                    } else if capture_rt {
                        pending_pre.extend(tbl_pre);
                        pending_pre.extend(tbl_mid);
                        pending_pre.extend(tbl_post);
                    }
                }
                "sdt" => {
                    if let Some(sdt_content) = ch.child("sdtContent") {
                        if capture_rt {
                            let (mut sub_items, sub_trail, sub_tracked) =
                                self.parse_container_nodes_with_events(&sdt_content.children, true);
                            for (idx, mut si) in sub_items.drain(..).enumerate() {
                                if idx == 0 {
                                    attach_pending(&mut si, &mut pending_pre, &mut pending_tracked);
                                }
                                items.push(si);
                            }
                            pending_pre.extend(sub_trail);
                            pending_tracked.extend(sub_tracked);
                        } else {
                            for b in self.parse_container_nodes(&sdt_content.children) {
                                items.push(ParsedParaItem {
                                    block: Some(b),
                                    ..ParsedParaItem::default()
                                });
                            }
                        }
                    }
                }
                "sectPr" => {}
                "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
                | "commentReference" => {
                    if capture_rt
                        && let Some(ev) = rt_boundary_event(ch)
                    {
                        pending_pre.push(ev);
                    }
                }
                "ins" | "moveTo" => {
                    self.warn_once(
                        ImportWarningCode::TrackedChangesFlattened,
                        "Word tracked changes (insertions/moves) were flattened to accepted text",
                        "word/document.xml",
                    );
                    if capture_rt {
                        pending_tracked.push(RoundTripTrackedChange {
                            kind: ch.local.clone(),
                            author: ch.attr("author").to_string(),
                            date: ch.attr("date").to_string(),
                            text: extract_plain_text_from_xml_node(ch).trim().to_string(),
                            block_index: 0,
                        });
                        let (mut sub_items, sub_trail, sub_tracked) =
                            self.parse_container_nodes_with_events(&ch.children, true);
                        for (idx, mut si) in sub_items.drain(..).enumerate() {
                            if idx == 0 {
                                attach_pending(&mut si, &mut pending_pre, &mut pending_tracked);
                            }
                            items.push(si);
                        }
                        pending_pre.extend(sub_trail);
                        pending_tracked.extend(sub_tracked);
                    } else {
                        for b in self.parse_container_nodes(&ch.children) {
                            items.push(ParsedParaItem {
                                block: Some(b),
                                ..ParsedParaItem::default()
                            });
                        }
                    }
                }
                "del" | "moveFrom" => {
                    self.warn_once(
                        ImportWarningCode::TrackedChangesFlattened,
                        "Word tracked deletions were removed during flattening",
                        "word/document.xml",
                    );
                    if capture_rt {
                        pending_pre.extend(collect_rt_events_recursive(ch));
                        pending_tracked.push(RoundTripTrackedChange {
                            kind: ch.local.clone(),
                            author: ch.attr("author").to_string(),
                            date: ch.attr("date").to_string(),
                            text: extract_plain_text_from_xml_node(ch).trim().to_string(),
                            block_index: 0,
                        });
                    }
                }
                _ => {}
            }
        }
        (items, pending_pre, pending_tracked)
    }

    pub(crate) fn assemble_blocks_with_tracker(
        &mut self,
        items: Vec<ParsedParaItem>,
        trailing_events: &[RtStreamEvent],
        trailing_tracked: &[RoundTripTrackedChange],
    ) -> (Vec<Value>, Option<RtSpanTracker>) {
        self.assemble_blocks_core(items, trailing_events, trailing_tracked, true)
    }

    fn assemble_blocks_core(
        &mut self,
        items: Vec<ParsedParaItem>,
        trailing_events: &[RtStreamEvent],
        trailing_tracked: &[RoundTripTrackedChange],
        track_rt: bool,
    ) -> (Vec<Value>, Option<RtSpanTracker>) {
        let mut tracker = track_rt.then(RtSpanTracker::new);
        let mut blocks: Vec<Value> = Vec::with_capacity(items.len());

        let emit_block = |blocks: &mut Vec<Value>,
                          tracker: &mut Option<RtSpanTracker>,
                          blk: Value,
                          style_id: &str,
                          style_name: &str,
                          indent_twips: i32,
                          is_req_title: bool|
         -> usize {
            let idx = blocks.len();
            if let Some(tr) = tracker.as_mut() {
                tr.cover_block(idx as i32);
                tr.record_block_meta(idx, &blk, style_id, style_name, indent_twips, is_req_title);
            }
            blocks.push(blk);
            idx
        };

        let mut i = 0;
        while i < items.len() {
            let it = &items[i];
            if let Some(blk) = it.block.clone() {
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.pre_events);
                }
                let idx = emit_block(
                    &mut blocks,
                    &mut tracker,
                    blk,
                    &it.style_id,
                    &it.style_name,
                    it.indent_twips,
                    it.is_req_title_style,
                );
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&it.tracked_changes, idx as i32);
                    tr.flush_at(&it.mid_events, idx as i32);
                    tr.cover_block(idx as i32);
                    tr.flush(&it.post_events);
                }
                i += 1;
                continue;
            }
            if it.is_divider {
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.pre_events);
                }
                let blk = json!({ "type": "divider", "id": self.ids.next_block_id() });
                let idx = emit_block(
                    &mut blocks,
                    &mut tracker,
                    blk,
                    &it.style_id,
                    &it.style_name,
                    it.indent_twips,
                    false,
                );
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&it.tracked_changes, idx as i32);
                    tr.flush(&it.mid_events);
                }
                for ex in it.extra_blocks.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.post_events);
                }
                i += 1;
                continue;
            }
            if it.is_math_block {
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.pre_events);
                }
                let mut attrs = Map::new();
                attrs.insert("latex".to_string(), Value::String(it.math_latex.clone()));
                if matches!(it.math_align.as_str(), "left" | "center" | "right") {
                    attrs.insert("align".to_string(), Value::String(it.math_align.clone()));
                }
                let blk = json!({
                    "type": "mathBlock",
                    "id": self.ids.next_block_id(),
                    "attrs": attrs
                });
                let idx = emit_block(
                    &mut blocks,
                    &mut tracker,
                    blk,
                    &it.style_id,
                    &it.style_name,
                    it.indent_twips,
                    false,
                );
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&it.tracked_changes, idx as i32);
                    tr.flush(&it.mid_events);
                }
                for ex in it.extra_blocks.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.post_events);
                }
                i += 1;
                continue;
            }
            if it.is_list {
                let mut j = i;
                while j < items.len() && items[j].is_list {
                    j += 1;
                }
                let mut group_start = i;
                while group_start < j {
                    let root_ordered = items[group_start].list_ordered;
                    let mut group_end = group_start + 1;
                    while group_end < j {
                        let prev = &items[group_end - 1];
                        let cur = &items[group_end];
                        let has_boundary = has_list_boundary_event(&prev.post_events)
                            || has_list_boundary_event(&cur.pre_events);
                        let same_top = cur.list_level > 0 || cur.list_ordered == root_ordered;
                        if (!same_top || has_boundary) && cur.list_level == 0 {
                            break;
                        }
                        group_end += 1;
                    }
                    if let Some(tr) = tracker.as_mut() {
                        tr.flush(&items[group_start].pre_events);
                    }
                    let emitted = self.build_list_blocks(&items[group_start..group_end]);
                    let mut last_idx: i32 = -1;
                    for lb in emitted {
                        last_idx = emit_block(&mut blocks, &mut tracker, lb, "", "", 0, false) as i32;
                    }
                    if let Some(tr) = tracker.as_mut() {
                        tr.record_tracked(&items[group_start].tracked_changes, last_idx);
                        tr.flush_at(&items[group_start].mid_events, last_idx);
                        tr.flush(&items[group_start].post_events);
                        for item_m in &items[group_start + 1..group_end] {
                            tr.flush(&item_m.pre_events);
                            if last_idx >= 0 {
                                tr.cover_block(last_idx);
                            }
                            tr.record_tracked(&item_m.tracked_changes, last_idx);
                            tr.flush_at(&item_m.mid_events, last_idx);
                            tr.flush(&item_m.post_events);
                        }
                    }
                    group_start = group_end;
                }
                i = j;
                continue;
            }
            if it.is_task {
                let mut j = i;
                while j < items.len() && items[j].is_task {
                    j += 1;
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&items[i].pre_events);
                }
                let task_blk = self.build_task_list(&items[i..j]);
                let idx = emit_block(&mut blocks, &mut tracker, task_blk, "", "", 0, false) as i32;
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&items[i].tracked_changes, idx);
                    tr.flush_at(&items[i].mid_events, idx);
                    tr.flush(&items[i].post_events);
                    for item_m in &items[i + 1..j] {
                        tr.flush(&item_m.pre_events);
                        tr.cover_block(idx);
                        tr.record_tracked(&item_m.tracked_changes, idx);
                        tr.flush_at(&item_m.mid_events, idx);
                        tr.flush(&item_m.post_events);
                    }
                }
                i = j;
                continue;
            }
            if it.is_quote {
                let mut j = i;
                let mut quote_content = Vec::new();
                while j < items.len() && items[j].is_quote {
                    quote_content.push(json!({
                        "type": "paragraph",
                        "id": self.ids.next_block_id(),
                        "content": items[j].inlines.clone()
                    }));
                    quote_content.extend(items[j].trailing_imgs.iter().cloned());
                    quote_content.extend(items[j].extra_blocks.iter().cloned());
                    j += 1;
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&items[i].pre_events);
                }
                let idx: i32 = if !quote_content.is_empty() {
                    let qblk = json!({
                        "type": "blockquote",
                        "id": self.ids.next_block_id(),
                        "content": quote_content
                    });
                    emit_block(&mut blocks, &mut tracker, qblk, "", "", 0, false) as i32
                } else {
                    -1
                };
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&items[i].tracked_changes, idx);
                    tr.flush_at(&items[i].mid_events, idx);
                    tr.flush(&items[i].post_events);
                    for item_m in &items[i + 1..j] {
                        tr.flush(&item_m.pre_events);
                        if idx >= 0 {
                            tr.cover_block(idx);
                        }
                        tr.record_tracked(&item_m.tracked_changes, idx);
                        tr.flush_at(&item_m.mid_events, idx);
                        tr.flush(&item_m.post_events);
                    }
                }
                i = j;
                continue;
            }
            if it.heading_level > 0 {
                if self.first_heading_title.is_empty() && !it.raw_text_for_hdr.trim().is_empty() {
                    self.first_heading_title = it.raw_text_for_hdr.trim().to_string();
                }
                let mut attrs = Map::new();
                attrs.insert("level".to_string(), json!(it.heading_level));
                if it.heading_numbering {
                    attrs.insert("numbering".to_string(), Value::Bool(true));
                    if it.heading_number_start >= 1 {
                        attrs.insert("numberingStart".to_string(), json!(it.heading_number_start));
                    }
                }
                if !it.align.is_empty() {
                    attrs.insert("align".to_string(), Value::String(it.align.clone()));
                }
                if (1..=6).contains(&it.indent) {
                    attrs.insert("indent".to_string(), json!(it.indent));
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.pre_events);
                }
                let hblk = json!({
                    "type": "heading",
                    "id": self.ids.next_block_id(),
                    "attrs": attrs,
                    "content": it.inlines.clone()
                });
                let idx = emit_block(
                    &mut blocks,
                    &mut tracker,
                    hblk,
                    &it.style_id,
                    &it.style_name,
                    it.indent_twips,
                    false,
                );
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&it.tracked_changes, idx as i32);
                    tr.flush(&it.mid_events);
                }
                for ex in it.trailing_imgs.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                for ex in it.extra_blocks.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.post_events);
                }
                i += 1;
                continue;
            }

            // Caption folding into immediately preceding image block.
            if it.is_caption
                && it.trailing_imgs.is_empty()
                && it.extra_blocks.is_empty()
                && let Some(prev) = blocks.last_mut()
                && prev.get("type").and_then(Value::as_str) == Some("image")
                && self.fold_image_caption(prev, &it.inlines)
            {
                let last_idx = (blocks.len() - 1) as i32;
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.pre_events);
                    tr.record_tracked(&it.tracked_changes, last_idx);
                    tr.flush(&it.mid_events);
                    tr.flush(&it.post_events);
                }
                i += 1;
                continue;
            }

            let mut emitted_any = false;
            let mut first_idx: i32 = -1;
            if !it.inlines.is_empty()
                || (it.trailing_imgs.is_empty() && it.extra_blocks.is_empty())
            {
                if !it.inlines.is_empty() {
                    if let Some(tr) = tracker.as_mut() {
                        tr.flush(&it.pre_events);
                    }
                    let mut para = Map::new();
                    para.insert("type".to_string(), Value::String("paragraph".to_string()));
                    para.insert("id".to_string(), Value::String(self.ids.next_block_id()));
                    para.insert("content".to_string(), Value::Array(it.inlines.clone()));
                    let mut attrs = Map::new();
                    if !it.align.is_empty() {
                        attrs.insert("align".to_string(), Value::String(it.align.clone()));
                    }
                    if (1..=6).contains(&it.indent) {
                        attrs.insert("indent".to_string(), json!(it.indent));
                    }
                    if !attrs.is_empty() {
                        para.insert("attrs".to_string(), Value::Object(attrs));
                    }
                    first_idx = emit_block(
                        &mut blocks,
                        &mut tracker,
                        Value::Object(para),
                        &it.style_id,
                        &it.style_name,
                        it.indent_twips,
                        it.is_req_title_style,
                    ) as i32;
                    emitted_any = true;
                } else if !it.is_spacer_para && i > 0 && i + 1 < items.len() {
                    let prev = &items[i - 1];
                    if prev.block.is_none()
                        && !prev.is_divider
                        && !prev.is_math_block
                        && !prev.inlines.is_empty()
                    {
                        if let Some(tr) = tracker.as_mut() {
                            tr.flush(&it.pre_events);
                        }
                        let para = json!({
                            "type": "paragraph",
                            "id": self.ids.next_block_id(),
                            "content": []
                        });
                        first_idx = emit_block(
                            &mut blocks,
                            &mut tracker,
                            para,
                            &it.style_id,
                            &it.style_name,
                            it.indent_twips,
                            it.is_req_title_style,
                        ) as i32;
                        emitted_any = true;
                    }
                }
            }
            if !emitted_any
                && let Some(tr) = tracker.as_mut()
            {
                tr.flush(&it.pre_events);
            }
            if !it.trailing_imgs.is_empty() || !it.extra_blocks.is_empty() {
                if let Some(tr) = tracker.as_mut() {
                    tr.flush(&it.mid_events);
                }
                for ex in it.trailing_imgs.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                for ex in it.extra_blocks.iter().cloned() {
                    emit_block(&mut blocks, &mut tracker, ex, "", "", 0, false);
                }
                if first_idx < 0 && !blocks.is_empty() {
                    first_idx = (blocks.len() - 1) as i32;
                }
                if let Some(tr) = tracker.as_mut() {
                    tr.record_tracked(&it.tracked_changes, first_idx);
                    tr.flush(&it.post_events);
                }
            } else if let Some(tr) = tracker.as_mut() {
                tr.record_tracked(&it.tracked_changes, first_idx);
                tr.flush_at(&it.mid_events, first_idx);
                tr.flush(&it.post_events);
            }
            i += 1;
        }

        if let Some(tr) = tracker.as_mut() {
            let last = tr.last_block_idx;
            tr.record_tracked(trailing_tracked, last);
            tr.flush(trailing_events);
            tr.finish();
        }
        (blocks, tracker)
    }

    fn build_list_blocks(&mut self, items: &[ParsedParaItem]) -> Vec<Value> {
        struct ListFrame {
            ordered: bool,
            start: i32,
            level: i32,
            items: Vec<Value>,
        }
        let mut stack: Vec<ListFrame> = Vec::new();
        let mut top_lists: Vec<Value> = Vec::new();

        let finish_frame = |f: ListFrame, ids: &mut kdoc_transfer::BlockIdAllocator| -> Value {
            if f.ordered {
                let start = f.start.max(1);
                json!({
                    "type": "orderedList",
                    "id": ids.next_block_id(),
                    "attrs": { "start": start },
                    "content": f.items
                })
            } else {
                json!({
                    "type": "bulletList",
                    "id": ids.next_block_id(),
                    "content": f.items
                })
            }
        };

        let pop_one = |stack: &mut Vec<ListFrame>,
                       top_lists: &mut Vec<Value>,
                       ids: &mut kdoc_transfer::BlockIdAllocator| {
            let Some(top) = stack.pop() else {
                return;
            };
            let list_node = finish_frame(top, ids);
            if let Some(parent) = stack.last_mut() {
                if let Some(last_item) = parent.items.last_mut() {
                    if let Some(content) = last_item.get_mut("content").and_then(Value::as_array_mut)
                    {
                        content.push(list_node);
                    }
                } else {
                    parent.items.push(json!({
                        "type": "listItem",
                        "id": ids.next_block_id(),
                        "content": [list_node]
                    }));
                }
            } else {
                top_lists.push(list_node);
            }
        };

        for it in items {
            while let Some(top) = stack.last() {
                if top.level > it.list_level
                    || (top.level == it.list_level && top.ordered != it.list_ordered)
                {
                    pop_one(&mut stack, &mut top_lists, &mut self.ids);
                } else {
                    break;
                }
            }
            if stack.last().is_none_or(|t| t.level < it.list_level) {
                stack.push(ListFrame {
                    ordered: it.list_ordered,
                    start: it.list_start,
                    level: it.list_level,
                    items: Vec::new(),
                });
            }
            let mut item_content = vec![json!({
                "type": "paragraph",
                "id": self.ids.next_block_id(),
                "content": it.inlines.clone()
            })];
            item_content.extend(it.trailing_imgs.iter().cloned());
            item_content.extend(it.extra_blocks.iter().cloned());
            let li = json!({
                "type": "listItem",
                "id": self.ids.next_block_id(),
                "content": item_content
            });
            stack.last_mut().unwrap().items.push(li);
        }

        while !stack.is_empty() {
            pop_one(&mut stack, &mut top_lists, &mut self.ids);
        }
        top_lists
    }

    fn build_task_list(&mut self, items: &[ParsedParaItem]) -> Value {
        let mut task_items = Vec::with_capacity(items.len());
        for it in items {
            let mut content = vec![json!({
                "type": "paragraph",
                "id": self.ids.next_block_id(),
                "content": it.inlines.clone()
            })];
            content.extend(it.trailing_imgs.iter().cloned());
            content.extend(it.extra_blocks.iter().cloned());
            task_items.push(json!({
                "type": "taskItem",
                "id": self.ids.next_block_id(),
                "attrs": { "checked": it.task_checked },
                "content": content
            }));
        }
        json!({
            "type": "taskList",
            "id": self.ids.next_block_id(),
            "content": task_items
        })
    }

    fn parse_paragraph_node(&mut self, para: &XmlNode) -> ParsedParaItem {
        let mut p_style_id = "";
        let mut direct_pp = crate::styles_parse::ParaProps::default();
        let mut has_bottom_border = false;
        let mut is_spacer_marker = false;

        if let Some(p_pr) = para.child("pPr") {
            if let Some(ps) = p_pr.child("pStyle") {
                p_style_id = ps.attr("val");
            }
            direct_pp = parse_para_props_node(p_pr);
            if p_pr.child("pPrChange").is_some() {
                self.warn_once(
                    ImportWarningCode::TrackedChangesFlattened,
                    "Word paragraph property tracked changes were flattened",
                    "word/document.xml",
                );
            }
            if let Some(p_bdr) = p_pr.child("pBdr")
                && let Some(bot) = p_bdr.child("bottom")
            {
                let bv = bot.attr("val");
                if !bv.is_empty() && bv != "none" && bv != "nil" {
                    has_bottom_border = true;
                }
            }
            if let Some(sp) = p_pr.child("spacing") {
                let after_val = sp.attr("after");
                let line_val = sp.attr("line");
                let line_rule = sp.attr("lineRule");
                if after_val == "80"
                    || after_val == "60"
                    || (line_val == "20" && line_rule == "exact")
                {
                    is_spacer_marker = true;
                }
            }
        }

        let resolved_style = self.styles.resolve_paragraph_style(p_style_id);
        let align = if !direct_pp.align.is_empty() {
            direct_pp.align.clone()
        } else {
            resolved_style.para.align.clone()
        };
        let indent_twips = if direct_pp.indent_twips > 0 {
            direct_pp.indent_twips
        } else {
            resolved_style.para.indent_twips
        };
        let hanging_twips = if direct_pp.hanging_twips > 0 {
            direct_pp.hanging_twips
        } else {
            resolved_style.para.hanging_twips
        };
        let has_left_border = resolved_style.para.has_left_border || direct_pp.has_left_border;

        let (numbering_id, numbering_level) = if !direct_pp.num_id.is_empty() {
            (direct_pp.num_id.clone(), direct_pp.num_ilvl.unwrap_or(0))
        } else if !resolved_style.para.num_id.is_empty() {
            (
                resolved_style.para.num_id.clone(),
                resolved_style.para.num_ilvl.unwrap_or(0),
            )
        } else {
            (String::new(), 0)
        };

        let mut para_run = resolved_style.run.clone();
        if resolved_style.heading_level > 0 {
            para_run.bold = None;
        }

        let strip_headings = self.rt_opts.is_some_and(|o| o.strip_heading_numbers);
        let (filtered_owned, marked_num_label) =
            if strip_headings && resolved_style.heading_level > 0 {
                strip_leading_df_heading_num_run(&para.children)
            } else {
                (None, String::new())
            };
        let inline_slice = filtered_owned.as_deref().unwrap_or(&para.children);

        let mut flow = self.parse_paragraph_inline_children(inline_slice, &para_run, false);
        flow.inlines = coalesce_text_inlines(flow.inlines);

        if matches!(align.as_str(), "center" | "right") {
            for img in &mut flow.trailing_imgs {
                if img.get("type").and_then(Value::as_str) == Some("image")
                    && let Some(obj) = img.as_object_mut()
                {
                    let attrs = obj
                        .entry("attrs".to_string())
                        .or_insert_with(|| Value::Object(Map::new()));
                    if let Some(am) = attrs.as_object_mut() {
                        let cur = am.get("align").and_then(Value::as_str).unwrap_or("");
                        if cur.is_empty() {
                            am.insert("align".to_string(), Value::String(align.clone()));
                        }
                    }
                }
            }
        }

        // Display math block (<m:oMathPara> sole child).
        if flow.inlines.len() == 1
            && flow.trailing_imgs.is_empty()
            && flow.had_math_para
            && flow.inlines[0].get("type").and_then(Value::as_str) == Some("inlineMath")
        {
            let latex = flow.inlines[0]
                .get("attrs")
                .and_then(|a| a.get("latex"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let mut math_align = if !flow.math_para_align.is_empty() {
                flow.math_para_align
            } else {
                align
            };
            if math_align == "justify" {
                math_align = "center".to_string();
            }
            return ParsedParaItem {
                is_math_block: true,
                math_latex: latex,
                math_align,
                extra_blocks: flow.extra_blocks,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        // Divider (empty paragraph with bottom border).
        if has_bottom_border && flow.inlines.is_empty() && flow.trailing_imgs.is_empty() {
            return ParsedParaItem {
                is_divider: true,
                extra_blocks: flow.extra_blocks,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        // Task list prefix.
        if direct_pp.num_id.is_empty()
            && let Some((checked, stripped)) = strip_task_prefix(&flow.inlines)
        {
            return ParsedParaItem {
                is_task: true,
                task_checked: checked,
                inlines: coalesce_text_inlines(stripped),
                trailing_imgs: flow.trailing_imgs,
                extra_blocks: flow.extra_blocks,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        // Advance auto-numbering once per numbered paragraph.
        let num_info = self.numbering.resolve(&numbering_id, numbering_level);
        let is_numbered = num_info.is_some();
        let (ordered, start) = num_info.unwrap_or((false, 1));
        let mut number_label = String::new();
        if is_numbered
            && let Some(lbl) = self.numbering.next_label(&numbering_id, numbering_level)
            && resolved_style.heading_level > 0
        {
            number_label = lbl.trim().to_string();
        }

        // Heading style wins over numbering.
        if resolved_style.heading_level > 0 {
            let mut inlines = flow.inlines;
            let mut heading_numbering = false;
            let mut heading_number_start = 0i32;
            if strip_headings {
                if !marked_num_label.is_empty() {
                    heading_numbering = true;
                    heading_number_start = self
                        .record_and_detect_heading_start(resolved_style.heading_level, &marked_num_label);
                } else if is_numbered {
                    heading_numbering = true;
                    if !number_label.is_empty() {
                        heading_number_start = self
                            .record_and_detect_heading_start(resolved_style.heading_level, &number_label);
                    }
                } else {
                    let plain = plain_text_from_kdoc_inlines(&inlines);
                    if let Some((pfx, _rest)) = strip_heading_number_prefix(
                        &plain,
                        resolved_style.heading_level,
                        self.expected_h1 + 1,
                    ) {
                        inlines = trim_leading_runes_from_inlines(inlines, pfx.chars().count());
                        heading_numbering = true;
                        heading_number_start = self.record_and_detect_heading_start(
                            resolved_style.heading_level,
                            pfx.trim(),
                        );
                    }
                }
            } else if !number_label.is_empty() && !inlines.is_empty() {
                let mut prefixed = Vec::with_capacity(inlines.len() + 1);
                prefixed.push(json!({ "type": "text", "text": format!("{number_label} ") }));
                prefixed.append(&mut inlines);
                inlines = coalesce_text_inlines(prefixed);
            }
            let heading_indent_twips = if is_numbered {
                indent_twips - hanging_twips
            } else {
                indent_twips
            };
            let raw_text_for_hdr = plain_text_from_kdoc_inlines(&inlines);
            return ParsedParaItem {
                heading_level: resolved_style.heading_level,
                heading_numbering,
                heading_number_start,
                align,
                indent: indent_level_from_twips(heading_indent_twips),
                inlines,
                trailing_imgs: flow.trailing_imgs,
                extra_blocks: flow.extra_blocks,
                raw_text_for_hdr,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips: heading_indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        if is_numbered {
            return ParsedParaItem {
                is_list: true,
                list_ordered: ordered,
                list_start: start,
                list_level: numbering_level,
                inlines: flow.inlines,
                trailing_imgs: flow.trailing_imgs,
                extra_blocks: flow.extra_blocks,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        if has_left_border {
            return ParsedParaItem {
                is_quote: true,
                inlines: flow.inlines,
                trailing_imgs: flow.trailing_imgs,
                extra_blocks: flow.extra_blocks,
                style_id: resolved_style.style_id,
                style_name: resolved_style.style_name,
                indent_twips,
                pre_events: flow.pre_events,
                mid_events: flow.mid_events,
                post_events: flow.post_events,
                tracked_changes: flow.tracked,
                ..ParsedParaItem::default()
            };
        }

        let raw_text_for_hdr = plain_text_from_kdoc_inlines(&flow.inlines);
        ParsedParaItem {
            is_spacer_para: is_spacer_marker
                && flow.inlines.is_empty()
                && flow.trailing_imgs.is_empty()
                && flow.extra_blocks.is_empty(),
            is_caption: resolved_style.is_caption,
            align,
            indent: indent_level_from_twips(indent_twips),
            inlines: flow.inlines,
            trailing_imgs: flow.trailing_imgs,
            extra_blocks: flow.extra_blocks,
            raw_text_for_hdr,
            style_id: resolved_style.style_id,
            style_name: resolved_style.style_name,
            indent_twips,
            is_req_title_style: resolved_style.is_req_title,
            pre_events: flow.pre_events,
            mid_events: flow.mid_events,
            post_events: flow.post_events,
            tracked_changes: flow.tracked,
            ..ParsedParaItem::default()
        }
    }

    fn fold_image_caption(&mut self, img_block: &mut Value, inlines: &[Value]) -> bool {
        let cap_text = plain_text_from_kdoc_inlines(inlines).trim().to_string();
        if cap_text.is_empty() {
            return false;
        }
        let Some(attrs) = img_block.get_mut("attrs").and_then(Value::as_object_mut) else {
            return false;
        };
        let prev_alt = attrs
            .get("altText")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let asset_id = attrs
            .get("assetId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if !prev_alt.is_empty() && prev_alt != cap_text {
            if !self.rt_opts.is_some_and(|o| o.prefer_edited_image_caption) {
                return false;
            }
            attrs.insert("altText".to_string(), Value::String(cap_text.clone()));
            if let Some(&idx) = self.seen_img_by_key.get(&asset_id)
                && let Some(img_ref) = self.doc.images.get_mut(idx)
            {
                img_ref.alt_text = cap_text;
            }
            return true;
        }
        if prev_alt.is_empty() {
            attrs.insert("altText".to_string(), Value::String(cap_text.clone()));
            if let Some(&idx) = self.seen_img_by_key.get(&asset_id)
                && let Some(img_ref) = self.doc.images.get_mut(idx)
            {
                img_ref.alt_text = cap_text;
            }
        }
        true
    }

    fn record_and_detect_heading_start(&mut self, level: usize, label: &str) -> i32 {
        let lvl = normalize_heading_level(Some(&Value::from(level as i64)));
        let idx = lvl - 1;
        let clean = label.trim().trim_end_matches('.');
        let last_part = clean.split('.').next_back().unwrap_or("");
        let parsed = last_part.parse::<i32>().ok().filter(|&v| v >= 1);
        let expected = self.heading_counters[idx] + 1;
        let mut start = 0;
        if let Some(last_num) = parsed {
            if last_num != expected {
                start = last_num;
            }
            self.heading_counters[idx] = last_num;
            if lvl == 1 {
                self.expected_h1 = last_num;
            }
        } else {
            self.heading_counters[idx] = expected;
            if lvl == 1 {
                self.expected_h1 = expected;
            }
        }
        for c in &mut self.heading_counters[idx + 1..6] {
            *c = 0;
        }
        start
    }
}

fn indent_level_from_twips(indent_twips: i32) -> i32 {
    if indent_twips < 180 {
        return 0;
    }
    ((indent_twips + 180) / 360).clamp(1, 6)
}

fn strip_task_prefix(inlines: &[Value]) -> Option<(bool, Vec<Value>)> {
    let first = inlines.first()?;
    if first.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    let txt = first.get("text").and_then(Value::as_str)?;
    let (checked, rest) = if let Some(r) = txt.strip_prefix("☑ ") {
        (true, r)
    } else if let Some(r) = txt.strip_prefix("☐ ") {
        (false, r)
    } else {
        return None;
    };
    let mut out = Vec::with_capacity(inlines.len());
    if !rest.is_empty() {
        let mut cloned = first.clone();
        if let Some(obj) = cloned.as_object_mut() {
            obj.insert("text".to_string(), Value::String(rest.to_string()));
        }
        out.push(cloned);
    }
    out.extend(inlines[1..].iter().cloned());
    Some((checked, out))
}

/// Reversibly strips auto-generated numbering prefix while avoiding false
/// positives like `"2026 Roadmap"`.
pub fn strip_heading_number_prefix(
    text: &str,
    level: usize,
    expected_h1: i32,
) -> Option<(String, &str)> {
    if let Some(caps) = MULTI_LEVEL_NUM_PREFIX_RE.captures(text) {
        let pfx = format!("{} ", caps.get(1)?.as_str());
        let rest = caps.get(2)?.as_str();
        return Some((pfx, rest));
    }
    if let Some(caps) = SINGLE_DOTTED_NUM_PREFIX_RE.captures(text) {
        let raw_pfx = caps.get(1)?.as_str();
        if let Ok(n) = raw_pfx.trim_end_matches('.').parse::<i32>()
            && ((expected_h1 > 0 && n == expected_h1) || (level == 1 && (1..=99).contains(&n)))
        {
            return Some((format!("{raw_pfx} "), caps.get(2)?.as_str()));
        }
    }
    if expected_h1 > 0
        && let Some(caps) = SINGLE_BARE_NUM_PREFIX_RE.captures(text)
    {
        let raw_pfx = caps.get(1)?.as_str();
        if let Ok(n) = raw_pfx.parse::<i32>()
            && n == expected_h1
        {
            return Some((format!("{raw_pfx} "), caps.get(2)?.as_str()));
        }
    }
    None
}

fn strip_leading_df_heading_num_run(nodes: &[XmlNode]) -> (Option<Vec<XmlNode>>, String) {
    let mut label = String::new();
    let mut found = false;
    for ch in nodes {
        if matches!(
            ch.local.as_str(),
            "pPr" | "bookmarkStart" | "bookmarkEnd"
        ) {
            continue;
        }
        if ch.local == "r"
            && ch
                .child("rPr")
                .and_then(|rp| rp.child("rStyle"))
                .is_some_and(|rs| rs.attr("val") == "DFHeadingNum")
        {
            for t in ch.children("t") {
                label.push_str(&t.text);
            }
            found = true;
            continue;
        }
        break;
    }
    if !found {
        return (None, String::new());
    }
    let out: Vec<XmlNode> = nodes
        .iter()
        .filter(|ch| {
            !(ch.local == "r"
                && ch
                    .child("rPr")
                    .and_then(|rp| rp.child("rStyle"))
                    .is_some_and(|rs| rs.attr("val") == "DFHeadingNum"))
        })
        .cloned()
        .collect();
    (Some(out), label.trim().to_string())
}

fn trim_leading_runes_from_inlines(inlines: Vec<Value>, count: usize) -> Vec<Value> {
    if count == 0 || inlines.is_empty() {
        return inlines;
    }
    let mut rem = count;
    let mut out = Vec::with_capacity(inlines.len());
    for item in inlines {
        if rem == 0 {
            out.push(item);
            continue;
        }
        if item.get("type").and_then(Value::as_str) != Some("text") {
            rem = 0;
            out.push(item);
            continue;
        }
        let txt = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let char_count = txt.chars().count();
        if char_count <= rem {
            rem -= char_count;
            continue;
        }
        let rest: String = txt.chars().skip(rem).collect();
        let mut cloned = item.clone();
        if let Some(obj) = cloned.as_object_mut() {
            obj.insert("text".to_string(), Value::String(rest));
        }
        rem = 0;
        out.push(cloned);
    }
    coalesce_text_inlines(out)
}
