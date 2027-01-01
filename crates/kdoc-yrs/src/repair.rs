//! Deterministic CRDT self-healing mirroring `packages/kdoc-collab/src/blockIdRepair.ts`
//! and `packages/kdoc-collab/src/invariantGuard.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use kdoc_core::MAX_STRUCTURAL_NESTING_DEPTH;
use yrs::types::text::{Diff, YChange};
use yrs::branch::Branch;
use yrs::types::Attrs;
use yrs::{
    Any, BranchID, Doc, In, Out, ReadTxn, Text, Transact, WriteTxn, Xml, XmlElementPrelim,
    XmlElementRef, XmlFragment, XmlOut, XmlTextPrelim,
};

use crate::schema::{
    is_container_item, is_non_empty_container, is_structural_container, is_valid_block_id,
    is_wrapper_container, node_spec, yxml_tag_to_kdoc_type,
};

/// Summary of deterministic repairs applied during [`self_heal_fragment`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelfHealReport {
    pub empty_containers_healed: Vec<String>,
    pub nesting_healed: Vec<String>,
    pub block_ids_repaired: Vec<String>,
}

impl SelfHealReport {
    pub fn is_empty(&self) -> bool {
        self.empty_containers_healed.is_empty()
            && self.nesting_healed.is_empty()
            && self.block_ids_repaired.is_empty()
    }
}

/// Deterministic 32-bit FNV-1a hash over UTF-16 code units, encoded in lowercase base36.
/// Mirrors `fnv1aBase36` in `packages/kdoc-collab/src/docCodec.ts`.
pub fn fnv1a_base36_utf16(input: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in input.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    base36_u64(u64::from(hash))
}

fn base36_u64(mut n: u64) -> String {
    if n == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut buf = Vec::with_capacity(13);
    while n > 0 {
        buf.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    buf.reverse();
    String::from_utf8(buf).expect("base36 digits are ASCII")
}

fn element_item_id(elem: &XmlElementRef) -> Option<(u64, u32)> {
    let branch: &Branch = elem.as_ref();
    match branch.id() {
        BranchID::Nested(id) => Some((id.client.get(), id.clock)),
        BranchID::Root(_) => None,
    }
}

fn clamp_candidate(base: &str, suffix: &str) -> String {
    let max_base = 128usize.saturating_sub(suffix.len());
    let trimmed = if base.len() > max_base {
        &base[..max_base]
    } else {
        base
    };
    format!("{trimmed}{suffix}")
}

fn resolve_deterministic_block_id(
    item_id: Option<(u64, u32)>,
    client_id: u64,
    structural_path: &str,
    node_type: &str,
    ordinal: usize,
    used_ids: &HashSet<String>,
) -> String {
    let base = match item_id {
        Some((c, clock)) => format!("b_y_{}_{}", base36_u64(c), base36_u64(u64::from(clock))),
        None => format!(
            "b_f_{}",
            fnv1a_base36_utf16(&format!("{client_id}:{structural_path}:{node_type}:{ordinal}"))
        ),
    };
    if !used_ids.contains(&base) && is_valid_block_id(&base) {
        return base;
    }
    for counter in 1..10_000usize {
        let candidate = clamp_candidate(&base, &format!("_{counter}"));
        if !used_ids.contains(&candidate) && is_valid_block_id(&candidate) {
            return candidate;
        }
    }
    format!(
        "b_f_{}",
        fnv1a_base36_utf16(&format!("{base}:{}:{ordinal}", used_ids.len()))
    )
}

fn deterministic_empty_paragraph_id(
    item_id: Option<(u64, u32)>,
    is_root: bool,
    fallback_path: &str,
) -> String {
    if let Some((c, clock)) = item_id {
        return format!("b_e_{}_{}", base36_u64(c), base36_u64(u64::from(clock)));
    }
    if is_root {
        return "b_e_root".to_string();
    }
    format!("b_e_{}", fnv1a_base36_utf16(fallback_path))
}

/// Inserts deterministic empty paragraphs (`b_e_*`) into empty `NON_EMPTY_CONTAINER_PARENTS`.
pub fn repair_empty_containers(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    let mut events = Vec::new();

    if fragment.len(&txn) == 0 {
        let p = fragment.insert(&mut txn, 0, XmlElementPrelim::empty("paragraph"));
        let id = deterministic_empty_paragraph_id(None, true, "root");
        p.insert_attribute(&mut txn, "id", In::Any(Any::String(Arc::from(id.as_str()))));
        events.push(format!("empty_container_healed:document:{id}"));
        return events;
    }

    let mut targets: Vec<(XmlElementRef, String, String)> = Vec::new();
    let children: Vec<XmlOut> = fragment.children(&txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(elem) = child {
            collect_empty_containers(&txn, elem, &format!("/{idx}"), &mut targets);
        }
    }

    for (elem, node_name, id) in targets {
        if elem.len(&txn) > 0 {
            continue;
        }
        let p = elem.insert(&mut txn, 0, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String(Arc::from(id.as_str()))));
        events.push(format!("empty_container_healed:{node_name}:{id}"));
    }

    events
}

fn collect_empty_containers<T: ReadTxn>(
    txn: &T,
    elem: XmlElementRef,
    path: &str,
    out: &mut Vec<(XmlElementRef, String, String)>,
) {
    let tag = elem.tag().to_string();
    let kdoc_type = yxml_tag_to_kdoc_type(&tag).unwrap_or(&tag);
    if node_spec(kdoc_type).is_some_and(|s| s.is_textblock) {
        return;
    }
    if is_non_empty_container(kdoc_type) && elem.len(txn) == 0 {
        let id = deterministic_empty_paragraph_id(element_item_id(&elem), false, path);
        out.push((elem, tag, id));
        return;
    }
    let children: Vec<XmlOut> = elem.children(txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(child_el) = child {
            collect_empty_containers(txn, child_el, &format!("{path}/{idx}"), out);
        }
    }
}

/// Repairs missing, invalid, or duplicate Block IDs across `fragment_name` using
/// immutable Yjs creation coordinates (`b_y_{client36}_{clock36}`) with FNV-1a fallback.
pub fn repair_block_ids(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let client_id = doc.client_id().get();
    let mut txn = doc.transact_mut();
    let Some(fragment) = txn.get_xml_fragment(fragment_name) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut updates: Vec<(XmlElementRef, String)> = Vec::new();
    let children: Vec<XmlOut> = fragment.children(&txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(elem) = child {
            walk_repair_ids(
                &txn,
                elem,
                client_id,
                &format!("/{idx}"),
                idx,
                &mut seen,
                &mut updates,
            );
        }
    }

    let mut assigned = Vec::with_capacity(updates.len());
    for (elem, new_id) in updates {
        elem.insert_attribute(
            &mut txn,
            "id",
            In::Any(Any::String(Arc::from(new_id.as_str()))),
        );
        assigned.push(new_id);
    }
    assigned
}

fn walk_repair_ids<T: ReadTxn>(
    txn: &T,
    elem: XmlElementRef,
    client_id: u64,
    path: &str,
    ordinal: usize,
    seen: &mut HashSet<String>,
    updates: &mut Vec<(XmlElementRef, String)>,
) {
    let tag = elem.tag().to_string();
    let Some(kdoc_type) = yxml_tag_to_kdoc_type(&tag) else {
        return;
    };
    let Some(spec) = node_spec(kdoc_type) else {
        return;
    };
    if !spec.block {
        return;
    }

    let current_id = match elem.get_attribute(txn, "id") {
        Some(Out::Any(Any::String(s))) => Some(s.to_string()),
        _ => None,
    };
    let needs_repair = match current_id.as_deref() {
        Some(id) => !is_valid_block_id(id) || seen.contains(id),
        None => true,
    };
    let final_id = if needs_repair {
        let new_id = resolve_deterministic_block_id(
            element_item_id(&elem),
            client_id,
            path,
            &tag,
            ordinal,
            seen,
        );
        updates.push((elem.clone(), new_id.clone()));
        new_id
    } else {
        current_id.unwrap()
    };
    seen.insert(final_id);

    if !spec.is_textblock && spec.content {
        let children: Vec<XmlOut> = elem.children(txn).collect();
        for (idx, child) in children.into_iter().enumerate() {
            if let XmlOut::Element(child_el) = child {
                walk_repair_ids(
                    txn,
                    child_el,
                    client_id,
                    &format!("{path}/{idx}"),
                    idx,
                    seen,
                    updates,
                );
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct NestingCtx {
    in_table: bool,
    in_tabs: bool,
    in_columns: bool,
    depth: usize,
}

impl NestingCtx {
    fn violation(self, kdoc_type: &str) -> Option<&'static str> {
        if kdoc_type == "table" && self.in_table {
            return Some("nested_table");
        }
        if kdoc_type == "tabs" && self.in_tabs {
            return Some("nested_tabs");
        }
        if kdoc_type == "columns" && self.in_columns {
            return Some("nested_columns");
        }
        if kdoc_type == "columns" && self.in_table {
            return Some("columns_in_table");
        }
        if is_structural_container(kdoc_type) && self.depth + 1 > MAX_STRUCTURAL_NESTING_DEPTH {
            return Some("max_nesting_depth");
        }
        None
    }

    fn descend(self, kdoc_type: &str) -> Self {
        Self {
            in_table: self.in_table || kdoc_type == "table",
            in_tabs: self.in_tabs || kdoc_type == "tabs",
            in_columns: self.in_columns || kdoc_type == "columns",
            depth: if is_structural_container(kdoc_type) {
                self.depth + 1
            } else {
                self.depth
            },
        }
    }
}

#[derive(Clone)]
struct RawElem {
    tag: String,
    attrs: Vec<(String, Any)>,
    children: Vec<RawChild>,
}

#[derive(Clone)]
enum RawChild {
    Elem(RawElem),
    Text(Vec<(String, Option<Attrs>)>),
}

fn snapshot_elem<T: ReadTxn>(txn: &T, elem: &XmlElementRef) -> RawElem {
    let mut attrs: Vec<(String, Any)> = Vec::new();
    for (k, v) in elem.attributes(txn) {
        if k == "ychange" {
            continue;
        }
        if let Out::Any(any) = v
            && !matches!(any, Any::Undefined)
        {
            attrs.push((k.to_string(), any));
        }
    }
    attrs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut children = Vec::new();
    for child in elem.children(txn) {
        match child {
            XmlOut::Element(ce) => children.push(RawChild::Elem(snapshot_elem(txn, &ce))),
            XmlOut::Text(xt) => {
                let diffs: Vec<Diff<YChange>> = xt.diff(txn, YChange::identity);
                let mut runs = Vec::new();
                for d in diffs {
                    if let Out::Any(Any::String(s)) = d.insert
                        && !s.is_empty()
                    {
                        runs.push((s.to_string(), d.attributes.map(|b| *b)));
                    }
                }
                if !runs.is_empty() {
                    children.push(RawChild::Text(runs));
                }
            }
            XmlOut::Fragment(_) => {}
        }
    }
    RawElem {
        tag: elem.tag().to_string(),
        attrs,
        children,
    }
}

fn elem_str_attr(elem: &RawElem, key: &str) -> Option<String> {
    elem.attrs.iter().find_map(|(k, v)| {
        if k == key
            && let Any::String(s) = v
        {
            Some(s.to_string())
        } else {
            None
        }
    })
}

fn make_paragraph_elem(id: String, text: Option<(&str, bool)>) -> RawElem {
    let attrs = vec![("id".to_string(), Any::String(Arc::from(id.as_str())))];
    let children = match text {
        Some((s, bold)) if !s.trim().is_empty() => {
            let trimmed = s.trim().to_string();
            let mark_attrs = if bold {
                let mut m = Attrs::new();
                m.insert(Arc::from("bold"), Any::Map(Arc::new(HashMap::new())));
                Some(m)
            } else {
                None
            };
            vec![RawChild::Text(vec![(trimmed, mark_attrs)])]
        }
        _ => Vec::new(),
    };
    RawElem {
        tag: "paragraph".to_string(),
        attrs,
        children,
    }
}

fn flatten_raw_elem(
    elem: RawElem,
    ctx: NestingCtx,
    path: &str,
    synth_counter: &mut usize,
    events: &mut Vec<String>,
) -> Vec<RawElem> {
    let kdoc_type = yxml_tag_to_kdoc_type(&elem.tag).unwrap_or(&elem.tag);
    let mut out = Vec::new();

    if kdoc_type == "details"
        && let Some(summary) = elem_str_attr(&elem, "summary")
        && !summary.trim().is_empty()
    {
        *synth_counter += 1;
        let id = format!(
            "b_s_{}",
            fnv1a_base36_utf16(&format!("{path}:summary:{synth_counter}"))
        );
        out.push(make_paragraph_elem(id, Some((&summary, true))));
    } else if kdoc_type == "tab"
        && let Some(label) = elem_str_attr(&elem, "label")
        && !label.trim().is_empty()
    {
        *synth_counter += 1;
        let id = format!(
            "b_s_{}",
            fnv1a_base36_utf16(&format!("{path}:label:{synth_counter}"))
        );
        out.push(make_paragraph_elem(id, Some((&label, true))));
    }

    for (idx, child) in elem.children.into_iter().enumerate() {
        let RawChild::Elem(child_el) = child else {
            continue;
        };
        let child_path = format!("{path}/{idx}");
        let child_type = yxml_tag_to_kdoc_type(&child_el.tag).unwrap_or(&child_el.tag);
        if is_wrapper_container(child_type) && is_container_item(child_type) {
            out.extend(flatten_raw_elem(
                child_el,
                ctx,
                &child_path,
                synth_counter,
                events,
            ));
        } else {
            out.extend(sanitize_raw_elem(
                child_el,
                ctx,
                &child_path,
                synth_counter,
                events,
            ));
        }
    }

    out
}

fn sanitize_raw_elem(
    mut elem: RawElem,
    ctx: NestingCtx,
    path: &str,
    synth_counter: &mut usize,
    events: &mut Vec<String>,
) -> Vec<RawElem> {
    let kdoc_type = yxml_tag_to_kdoc_type(&elem.tag)
        .unwrap_or(&elem.tag)
        .to_string();
    if let Some(code) = ctx.violation(&kdoc_type) {
        events.push(format!("{code}:{kdoc_type}:{path}"));
        return flatten_raw_elem(elem, ctx, path, synth_counter, events);
    }

    if node_spec(&kdoc_type).is_some_and(|s| s.is_textblock) {
        return vec![elem];
    }

    let child_ctx = ctx.descend(&kdoc_type);
    let mut next_children = Vec::with_capacity(elem.children.len());
    for (idx, child) in elem.children.into_iter().enumerate() {
        match child {
            RawChild::Elem(ce) => {
                for healed in
                    sanitize_raw_elem(ce, child_ctx, &format!("{path}/{idx}"), synth_counter, events)
                {
                    next_children.push(RawChild::Elem(healed));
                }
            }
            RawChild::Text(runs) => next_children.push(RawChild::Text(runs)),
        }
    }

    if next_children.is_empty() && is_non_empty_container(&kdoc_type) {
        *synth_counter += 1;
        let id = format!(
            "b_s_{}",
            fnv1a_base36_utf16(&format!("{path}:fallback:{synth_counter}"))
        );
        events.push(format!("empty_container_healed:{kdoc_type}:{id}"));
        next_children.push(RawChild::Elem(make_paragraph_elem(id, None)));
    }

    elem.children = next_children;
    vec![elem]
}

fn write_raw_elem<P: XmlFragment>(txn: &mut yrs::TransactionMut<'_>, parent: &P, elem: &RawElem) {
    let node = parent.push_back(txn, XmlElementPrelim::empty(elem.tag.as_str()));
    for (k, v) in &elem.attrs {
        node.insert_attribute(txn, k.as_str(), In::Any(v.clone()));
    }
    for child in &elem.children {
        match child {
            RawChild::Elem(ce) => write_raw_elem(txn, &node, ce),
            RawChild::Text(runs) => {
                let xt = node.push_back(txn, XmlTextPrelim::new(""));
                let mut offset = 0u32;
                for (text, attrs_opt) in runs {
                    xt.insert_with_attributes(
                        txn,
                        offset,
                        text,
                        attrs_opt.clone().unwrap_or_default(),
                    );
                    offset += text.encode_utf16().count() as u32;
                }
            }
        }
    }
}

fn has_nesting_violation<T: ReadTxn>(txn: &T, elem: &XmlElementRef, ctx: NestingCtx) -> bool {
    let tag = elem.tag().to_string();
    let kdoc_type = yxml_tag_to_kdoc_type(&tag).unwrap_or(&tag);
    if ctx.violation(kdoc_type).is_some() {
        return true;
    }
    if node_spec(kdoc_type).is_some_and(|s| s.is_textblock) {
        return false;
    }
    let child_ctx = ctx.descend(kdoc_type);
    for child in elem.children(txn) {
        if let XmlOut::Element(ce) = child
            && has_nesting_violation(txn, &ce, child_ctx)
        {
            return true;
        }
    }
    false
}

fn insert_raw_elem_at(
    txn: &mut yrs::TransactionMut<'_>,
    parent: &yrs::XmlFragmentRef,
    index: u32,
    elem: &RawElem,
) {
    let node = parent.insert(txn, index, XmlElementPrelim::empty(elem.tag.as_str()));
    for (k, v) in &elem.attrs {
        node.insert_attribute(txn, k.as_str(), In::Any(v.clone()));
    }
    for child in &elem.children {
        match child {
            RawChild::Elem(ce) => write_raw_elem(txn, &node, ce),
            RawChild::Text(runs) => {
                let xt = node.push_back(txn, XmlTextPrelim::new(""));
                let mut offset = 0u32;
                for (text, attrs_opt) in runs {
                    xt.insert_with_attributes(
                        txn,
                        offset,
                        text,
                        attrs_opt.clone().unwrap_or_default(),
                    );
                    offset += text.encode_utf16().count() as u32;
                }
            }
        }
    }
}

/// Flattens the 5 illegal KDoc nesting violations (`nested_table`, `nested_tabs`,
/// `nested_columns`, `columns_in_table`, `max_nesting_depth > 3`), preserving
/// `details.summary` and `tab.label` as bold paragraphs (`b_s_*`).
///
/// Only violating top-level subtrees are replaced in reverse index order so
/// unrelated valid sibling blocks keep their original CRDT creation IDs.
pub fn heal_illegal_nesting(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let mut txn = doc.transact_mut();
    let Some(fragment) = txn.get_xml_fragment(fragment_name) else {
        return Vec::new();
    };
    let children: Vec<XmlOut> = fragment.children(&txn).collect();
    let mut violating: Vec<(usize, Vec<RawElem>)> = Vec::new();
    let mut events = Vec::new();
    let mut synth_counter = 0usize;

    for (idx, child) in children.iter().enumerate() {
        if let XmlOut::Element(ce) = child
            && has_nesting_violation(&txn, ce, NestingCtx::default())
        {
            let raw = snapshot_elem(&txn, ce);
            let replacements = sanitize_raw_elem(
                raw,
                NestingCtx::default(),
                &format!("/{idx}"),
                &mut synth_counter,
                &mut events,
            );
            violating.push((idx, replacements));
        }
    }
    if violating.is_empty() {
        return Vec::new();
    }

    // Apply surgical replacements in reverse index order to keep indices stable
    // and avoid disturbing unrelated valid sibling CRDT items.
    for (idx, replacements) in violating.into_iter().rev() {
        fragment.remove_range(&mut txn, idx as u32, 1);
        for (offset, elem) in replacements.iter().enumerate() {
            insert_raw_elem_at(&mut txn, &fragment, (idx + offset) as u32, elem);
        }
    }
    if fragment.len(&txn) == 0 {
        synth_counter += 1;
        let id = format!(
            "b_s_{}",
            fnv1a_base36_utf16(&format!("/root:fallback:{synth_counter}"))
        );
        let fallback = make_paragraph_elem(id, None);
        insert_raw_elem_at(&mut txn, &fragment, 0, &fallback);
    }
    events
}

/// Runs deterministic empty-container healing, illegal-nesting flattening,
/// post-flatten empty-container repair, and Block ID convergence repair.
pub fn self_heal_fragment(doc: &Doc, fragment_name: &str) -> SelfHealReport {
    let mut empty_containers_healed = repair_empty_containers(doc, fragment_name);
    let nesting_healed = heal_illegal_nesting(doc, fragment_name);
    if !nesting_healed.is_empty() {
        empty_containers_healed.extend(repair_empty_containers(doc, fragment_name));
    }
    let block_ids_repaired = repair_block_ids(doc, fragment_name);
    SelfHealReport {
        empty_containers_healed,
        nesting_healed,
        block_ids_repaired,
    }
}
