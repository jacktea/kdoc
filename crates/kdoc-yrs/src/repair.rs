//! Deterministic CRDT self-healing mirroring `packages/kdoc-collab/src/blockIdRepair.ts`
//! and `packages/kdoc-collab/src/invariantGuard.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use kdoc_core::MAX_STRUCTURAL_NESTING_DEPTH;
use yrs::branch::Branch;
use yrs::types::Attrs;
use yrs::types::text::{Diff, YChange};
use yrs::{
    Any, BranchID, ClientID, Doc, GetString, In, Out, ReadTxn, StateVector, Text, Transact,
    TransactionMut, WriteTxn, Xml, XmlElementPrelim, XmlElementRef, XmlFragment, XmlFragmentRef,
    XmlOut, XmlTextPrelim,
};

use crate::YrsError;
use crate::codec::{CodecLimits, insert_empty_xml_element_at};
use crate::schema::{
    is_container_item, is_non_empty_container, is_structural_container, is_valid_block_id,
    is_wrapper_container, node_spec, yxml_tag_to_kdoc_type,
};

/// Summary of deterministic repairs applied during [`self_heal_fragment`] /
/// [`self_heal_fragment_checked`].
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

fn check_limits(
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
) -> Result<(), YrsError> {
    if depth > limits.max_depth {
        return Err(YrsError::LimitExceeded(format!(
            "XML nesting depth {depth} exceeds limit {}",
            limits.max_depth
        )));
    }
    *node_count += 1;
    if *node_count > limits.max_nodes {
        return Err(YrsError::LimitExceeded(format!(
            "XML node count {} exceeds limit {}",
            *node_count, limits.max_nodes
        )));
    }
    Ok(())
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

fn item_id_token(item_id: Option<(u64, u32)>, fallback_path: &str) -> String {
    match item_id {
        Some((c, clock)) => format!("{}_{}", base36_u64(c), base36_u64(u64::from(clock))),
        None => fnv1a_base36_utf16(fallback_path),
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
    reserved_ids: &HashSet<String>,
) -> String {
    let base = match item_id {
        Some((c, clock)) => format!("b_y_{}_{}", base36_u64(c), base36_u64(u64::from(clock))),
        None => format!(
            "b_f_{}",
            fnv1a_base36_utf16(&format!("{client_id}:{structural_path}:{node_type}:{ordinal}"))
        ),
    };
    let is_available =
        |cand: &str| !used_ids.contains(cand) && !reserved_ids.contains(cand) && is_valid_block_id(cand);
    if is_available(&base) {
        return base;
    }
    for counter in 1..10_000usize {
        let candidate = clamp_candidate(&base, &format!("_{counter}"));
        if is_available(&candidate) {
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

fn is_blank_synthetic_paragraph<T: ReadTxn>(txn: &T, elem: &XmlElementRef) -> bool {
    for (k, v) in elem.attributes(txn) {
        if k == "id" || k == "ychange" {
            continue;
        }
        if !matches!(v, Out::Any(Any::Undefined)) {
            return false;
        }
    }
    for child in elem.children(txn) {
        match child {
            XmlOut::Text(xt) if xt.get_string(txn).is_empty() => {}
            _ => return false,
        }
    }
    true
}

struct SyntheticParagraphEntry {
    index: usize,
    item_id: Option<(u64, u32)>,
    is_blank: bool,
}

fn dedupe_synthetic_in_parent<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    events: &mut Vec<String>,
) -> Result<(), YrsError> {
    let children: Vec<XmlOut> = parent.children(txn).collect();
    let mut by_id: HashMap<String, Vec<SyntheticParagraphEntry>> = HashMap::new();

    for (idx, child) in children.iter().enumerate() {
        let XmlOut::Element(elem) = child else {
            continue;
        };
        if elem.tag().as_ref() != "paragraph" {
            continue;
        }
        let Some(Out::Any(Any::String(id))) = elem.get_attribute(txn, "id") else {
            continue;
        };
        if !id.starts_with("b_e_") {
            continue;
        }
        let is_blank = is_blank_synthetic_paragraph(txn, elem);
        by_id.entry(id.to_string()).or_default().push(
            SyntheticParagraphEntry {
                index: idx,
                item_id: element_item_id(elem),
                is_blank,
            },
        );
    }

    let mut to_remove: Vec<(usize, String)> = Vec::new();
    for (id, entries) in by_id {
        if entries.len() < 2 {
            continue;
        }
        let has_non_blank = entries.iter().any(|entry| !entry.is_blank);
        if has_non_blank {
            for entry in entries {
                if entry.is_blank {
                    to_remove.push((entry.index, id.clone()));
                }
            }
        } else {
            let keep_idx = entries
                .iter()
                .min_by_key(|entry| (entry.item_id.unwrap_or((u64::MAX, u32::MAX)), entry.index))
                .map(|entry| entry.index)
                .unwrap();
            for entry in entries {
                if entry.index != keep_idx {
                    to_remove.push((entry.index, id.clone()));
                }
            }
        }
    }

    if !to_remove.is_empty() {
        to_remove.sort_by(|a, b| b.0.cmp(&a.0));
        for (idx, id) in to_remove {
            parent.remove_range(txn, idx as u32, 1);
            events.push(format!("empty_container_deduped:{id}"));
        }
    }

    let surviving: Vec<XmlOut> = parent.children(txn).collect();
    for child in surviving {
        let XmlOut::Element(elem) = child else {
            continue;
        };
        check_limits(depth + 1, node_count, limits)?;
        let tag = elem.tag().to_string();
        let kdoc_type = yxml_tag_to_kdoc_type(&tag).unwrap_or(&tag);
        if node_spec(kdoc_type).is_some_and(|s| s.is_textblock || !s.content) {
            continue;
        }
        dedupe_synthetic_in_parent(txn, &elem, depth + 1, node_count, limits, events)?;
    }
    Ok(())
}

enum ContainerRepair {
    EmptyParagraph(String),
    Table(String),
    TableRow(String),
    BulletOrOrderedList(String),
    TaskList(String),
    Tabs(String),
    Steps(String),
    ColumnsMissing { token: String, existing: usize },
}

fn push_paragraph_child<P: XmlFragment>(txn: &mut TransactionMut<'_>, parent: &P, id: &str) {
    let p = parent.push_back(txn, XmlElementPrelim::empty("paragraph"));
    p.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(id))));
}

fn apply_container_repair(
    txn: &mut TransactionMut<'_>,
    elem: &XmlElementRef,
    node_name: &str,
    repair: ContainerRepair,
    events: &mut Vec<String>,
) {
    match repair {
        ContainerRepair::EmptyParagraph(id) => {
            if elem.len(txn) == 0 {
                push_paragraph_child(txn, elem, &id);
                events.push(format!("empty_container_healed:{node_name}:{id}"));
            }
        }
        ContainerRepair::Table(tok) => {
            if elem.len(txn) == 0 {
                let row_id = format!("b_e_r_{tok}");
                let cell_id = format!("b_e_c_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let row = elem.push_back(txn, XmlElementPrelim::empty("tableRow"));
                row.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(row_id.as_str()))));
                let cell = row.push_back(txn, XmlElementPrelim::empty("tableCell"));
                cell.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(cell_id.as_str()))));
                push_paragraph_child(txn, &cell, &p_id);
                events.push(format!("empty_container_healed:table:{row_id}"));
            }
        }
        ContainerRepair::TableRow(tok) => {
            if elem.len(txn) == 0 {
                let cell_id = format!("b_e_c_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let cell = elem.push_back(txn, XmlElementPrelim::empty("tableCell"));
                cell.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(cell_id.as_str()))));
                push_paragraph_child(txn, &cell, &p_id);
                events.push(format!("empty_container_healed:tableRow:{cell_id}"));
            }
        }
        ContainerRepair::BulletOrOrderedList(tok) => {
            if elem.len(txn) == 0 {
                let item_id = format!("b_e_i_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let item = elem.push_back(txn, XmlElementPrelim::empty("listItem"));
                item.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(item_id.as_str()))));
                push_paragraph_child(txn, &item, &p_id);
                events.push(format!("empty_container_healed:{node_name}:{item_id}"));
            }
        }
        ContainerRepair::TaskList(tok) => {
            if elem.len(txn) == 0 {
                let item_id = format!("b_e_i_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let item = elem.push_back(txn, XmlElementPrelim::empty("taskItem"));
                item.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(item_id.as_str()))));
                item.insert_attribute(txn, "checked", In::Any(Any::Bool(false)));
                push_paragraph_child(txn, &item, &p_id);
                events.push(format!("empty_container_healed:taskList:{item_id}"));
            }
        }
        ContainerRepair::Tabs(tok) => {
            if elem.len(txn) == 0 {
                let tab_id = format!("b_e_i_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let tab = elem.push_back(txn, XmlElementPrelim::empty("tab"));
                tab.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(tab_id.as_str()))));
                tab.insert_attribute(txn, "label", In::Any(Any::String(Arc::from("标签"))));
                push_paragraph_child(txn, &tab, &p_id);
                events.push(format!("empty_container_healed:tabs:{tab_id}"));
            }
        }
        ContainerRepair::Steps(tok) => {
            if elem.len(txn) == 0 {
                let step_id = format!("b_e_i_{tok}");
                let p_id = format!("b_e_p_{tok}");
                let step = elem.push_back(txn, XmlElementPrelim::empty("step"));
                step.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(step_id.as_str()))));
                push_paragraph_child(txn, &step, &p_id);
                events.push(format!("empty_container_healed:steps:{step_id}"));
            }
        }
        ContainerRepair::ColumnsMissing { token, existing } => {
            let cur = elem.len(txn) as usize;
            if cur >= 2 {
                return;
            }
            let start = cur.max(existing);
            for slot in start..2 {
                let col_id = format!("b_e_c_{token}_{slot}");
                let p_id = format!("b_e_p_{token}_{slot}");
                let col = elem.push_back(txn, XmlElementPrelim::empty("column"));
                col.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(col_id.as_str()))));
                push_paragraph_child(txn, &col, &p_id);
                events.push(format!("empty_container_healed:columns:{col_id}"));
            }
        }
    }
}

fn collect_empty_containers<T: ReadTxn>(
    txn: &T,
    elem: XmlElementRef,
    path: &str,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    out: &mut Vec<(XmlElementRef, String, ContainerRepair)>,
) -> Result<(), YrsError> {
    check_limits(depth, node_count, limits)?;
    let tag = elem.tag().to_string();
    let kdoc_type = yxml_tag_to_kdoc_type(&tag).unwrap_or(&tag);
    if node_spec(kdoc_type).is_some_and(|s| s.is_textblock || !s.content) {
        return Ok(());
    }

    let len = elem.len(txn) as usize;
    let tok = item_id_token(element_item_id(&elem), path);
    match kdoc_type {
        "table" if len == 0 => {
            out.push((elem, tag, ContainerRepair::Table(tok)));
            return Ok(());
        }
        "tableRow" if len == 0 => {
            out.push((elem, tag, ContainerRepair::TableRow(tok)));
            return Ok(());
        }
        "bulletList" | "orderedList" if len == 0 => {
            out.push((elem, tag, ContainerRepair::BulletOrOrderedList(tok)));
            return Ok(());
        }
        "taskList" if len == 0 => {
            out.push((elem, tag, ContainerRepair::TaskList(tok)));
            return Ok(());
        }
        "tabs" if len == 0 => {
            out.push((elem, tag, ContainerRepair::Tabs(tok)));
            return Ok(());
        }
        "steps" if len == 0 => {
            out.push((elem, tag, ContainerRepair::Steps(tok)));
            return Ok(());
        }
        "columns" if len < 2 => {
            out.push((
                elem.clone(),
                tag.clone(),
                ContainerRepair::ColumnsMissing {
                    token: tok,
                    existing: len,
                },
            ));
            // Also recurse into any existing column child so an empty sole column gets healed too.
        }
        _ if is_non_empty_container(kdoc_type) && len == 0 => {
            let id = deterministic_empty_paragraph_id(element_item_id(&elem), false, path);
            out.push((elem, tag, ContainerRepair::EmptyParagraph(id)));
            return Ok(());
        }
        _ => {}
    }

    let children: Vec<XmlOut> = elem.children(txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(child_el) = child {
            collect_empty_containers(
                txn,
                child_el,
                &format!("{path}/{idx}"),
                depth + 1,
                node_count,
                limits,
                out,
            )?;
        }
    }
    Ok(())
}

/// Deduplicates concurrent synthetic empty paragraphs (`b_e_*`), inserts deterministic
/// empty paragraphs into empty `NON_EMPTY_CONTAINER_PARENTS`, and repairs empty/under-populated
/// strict structural containers (`table`, `tableRow`, lists, `tabs`, `steps`, `columns`).
pub fn repair_empty_containers_in_txn(
    txn: &mut TransactionMut<'_>,
    fragment_name: &str,
    limits: CodecLimits,
) -> Result<Vec<String>, YrsError> {
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    let mut events = Vec::new();
    let mut dedupe_nodes = 0usize;
    dedupe_synthetic_in_parent(txn, &fragment, 0, &mut dedupe_nodes, limits, &mut events)?;

    if fragment.len(txn) == 0 {
        let p = fragment.insert(txn, 0, XmlElementPrelim::empty("paragraph"));
        let id = deterministic_empty_paragraph_id(None, true, "root");
        p.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(id.as_str()))));
        events.push(format!("empty_container_healed:document:{id}"));
        return Ok(events);
    }

    let mut targets: Vec<(XmlElementRef, String, ContainerRepair)> = Vec::new();
    let mut node_count = 0usize;
    let children: Vec<XmlOut> = fragment.children(txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(elem) = child {
            collect_empty_containers(
                txn,
                elem,
                &format!("/{idx}"),
                1,
                &mut node_count,
                limits,
                &mut targets,
            )?;
        }
    }

    for (elem, node_name, repair) in targets {
        apply_container_repair(txn, &elem, &node_name, repair, &mut events);
    }

    Ok(events)
}

/// Inserts deterministic empty paragraphs (`b_e_*`) into empty `NON_EMPTY_CONTAINER_PARENTS`
/// and repairs strict structural containers.
pub fn repair_empty_containers(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let mut txn = doc.transact_mut();
    repair_empty_containers_in_txn(&mut txn, fragment_name, CodecLimits::default())
        .unwrap_or_default()
}

struct BlockIdEntry {
    elem: XmlElementRef,
    tag: String,
    path: String,
    ordinal: usize,
    item_id: Option<(u64, u32)>,
    current_id: Option<String>,
    is_preexisting: bool,
}

#[allow(clippy::too_many_arguments)]
fn walk_collect_block_ids<T: ReadTxn>(
    txn: &T,
    elem: XmlElementRef,
    path: &str,
    ordinal: usize,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    preexisting_sv: Option<&StateVector>,
    out: &mut Vec<BlockIdEntry>,
) -> Result<(), YrsError> {
    check_limits(depth, node_count, limits)?;
    let tag = elem.tag().to_string();
    let Some(kdoc_type) = yxml_tag_to_kdoc_type(&tag) else {
        return Ok(());
    };
    let Some(spec) = node_spec(kdoc_type) else {
        return Ok(());
    };
    if !spec.block {
        return Ok(());
    }

    let current_id = match elem.get_attribute(txn, "id") {
        Some(Out::Any(Any::String(s))) => Some(s.to_string()),
        _ => None,
    };
    let item_id = element_item_id(&elem);
    let is_preexisting = preexisting_sv.is_some_and(|sv| {
        item_id.is_some_and(|(c, clock)| clock < sv.get(&ClientID::new(c)))
    });

    out.push(BlockIdEntry {
        elem: elem.clone(),
        tag,
        path: path.to_string(),
        ordinal,
        item_id,
        current_id,
        is_preexisting,
    });

    if !spec.is_textblock && spec.content {
        let children: Vec<XmlOut> = elem.children(txn).collect();
        for (idx, child) in children.into_iter().enumerate() {
            if let XmlOut::Element(child_el) = child {
                walk_collect_block_ids(
                    txn,
                    child_el,
                    &format!("{path}/{idx}"),
                    idx,
                    depth + 1,
                    node_count,
                    limits,
                    preexisting_sv,
                    out,
                )?;
            }
        }
    }
    Ok(())
}

/// Repairs missing, invalid, or duplicate Block IDs across `fragment_name` using
/// immutable Yjs creation coordinates (`b_y_{client36}_{clock36}`) with FNV-1a fallback.
///
/// When `preexisting_sv` is provided, valid IDs belonging to blocks created before
/// `preexisting_sv` are reserved so newly inserted duplicates cannot hijack stable block IDs.
pub fn repair_block_ids_in_txn(
    txn: &mut TransactionMut<'_>,
    fragment_name: &str,
    client_id: u64,
    limits: CodecLimits,
    preexisting_sv: Option<&StateVector>,
) -> Result<Vec<String>, YrsError> {
    let Some(fragment) = txn.get_xml_fragment(fragment_name) else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    let mut node_count = 0usize;
    let children: Vec<XmlOut> = fragment.children(txn).collect();
    for (idx, child) in children.into_iter().enumerate() {
        if let XmlOut::Element(elem) = child {
            walk_collect_block_ids(
                txn,
                elem,
                &format!("/{idx}"),
                idx,
                1,
                &mut node_count,
                limits,
                preexisting_sv,
                &mut entries,
            )?;
        }
    }

    let mut reserved_preexisting_ids: HashSet<String> = HashSet::new();
    for entry in &entries {
        if entry.is_preexisting
            && let Some(id) = entry.current_id.as_deref()
            && is_valid_block_id(id)
        {
            reserved_preexisting_ids.insert(id.to_string());
        }
    }

    let mut seen = HashSet::new();
    let mut updates: Vec<(XmlElementRef, String)> = Vec::new();
    for entry in entries {
        let needs_repair = match entry.current_id.as_deref() {
            Some(id) => {
                !is_valid_block_id(id)
                    || seen.contains(id)
                    || (!entry.is_preexisting && reserved_preexisting_ids.contains(id))
            }
            None => true,
        };
        let final_id = if needs_repair {
            let new_id = resolve_deterministic_block_id(
                entry.item_id,
                client_id,
                &entry.path,
                &entry.tag,
                entry.ordinal,
                &seen,
                &reserved_preexisting_ids,
            );
            updates.push((entry.elem, new_id.clone()));
            new_id
        } else {
            entry.current_id.unwrap()
        };
        seen.insert(final_id);
    }

    let mut assigned = Vec::with_capacity(updates.len());
    for (elem, new_id) in updates {
        elem.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(new_id.as_str()))));
        assigned.push(new_id);
    }
    Ok(assigned)
}

/// Repairs missing, invalid, or duplicate Block IDs across `fragment_name` using
/// immutable Yjs creation coordinates (`b_y_{client36}_{clock36}`) with FNV-1a fallback.
pub fn repair_block_ids(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let client_id = doc.client_id().get();
    let mut txn = doc.transact_mut();
    repair_block_ids_in_txn(&mut txn, fragment_name, client_id, CodecLimits::default(), None)
        .unwrap_or_default()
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

fn filter_ychange_attrs(raw: &Attrs) -> Attrs {
    let mut cleaned = Attrs::with_capacity(raw.len());
    for (k, v) in raw {
        if k.as_ref() == "ychange" {
            continue;
        }
        cleaned.insert(k.clone(), v.clone());
    }
    cleaned
}

fn snapshot_elem<T: ReadTxn>(
    txn: &T,
    elem: &XmlElementRef,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
) -> Result<RawElem, YrsError> {
    check_limits(depth, node_count, limits)?;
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
            XmlOut::Element(ce) => {
                children.push(RawChild::Elem(snapshot_elem(
                    txn,
                    &ce,
                    depth + 1,
                    node_count,
                    limits,
                )?));
            }
            XmlOut::Text(xt) => {
                let diffs: Vec<Diff<YChange>> = xt.diff(txn, YChange::identity);
                let mut runs = Vec::new();
                for d in diffs {
                    if let Out::Any(Any::String(s)) = d.insert
                        && !s.is_empty()
                    {
                        let attrs = d.attributes.map(|b| filter_ychange_attrs(&b));
                        runs.push((s.to_string(), attrs));
                    }
                }
                if !runs.is_empty() {
                    children.push(RawChild::Text(runs));
                }
            }
            XmlOut::Fragment(_) => {}
        }
    }
    Ok(RawElem {
        tag: elem.tag().to_string(),
        attrs,
        children,
    })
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

#[allow(clippy::too_many_arguments)]
fn flatten_raw_elem(
    elem: RawElem,
    ctx: NestingCtx,
    path: &str,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    synth_counter: &mut usize,
    events: &mut Vec<String>,
) -> Result<Vec<RawElem>, YrsError> {
    check_limits(depth, node_count, limits)?;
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
                depth + 1,
                node_count,
                limits,
                synth_counter,
                events,
            )?);
        } else {
            out.extend(sanitize_raw_elem(
                child_el,
                ctx,
                &child_path,
                depth + 1,
                node_count,
                limits,
                synth_counter,
                events,
            )?);
        }
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn sanitize_raw_elem(
    mut elem: RawElem,
    ctx: NestingCtx,
    path: &str,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    synth_counter: &mut usize,
    events: &mut Vec<String>,
) -> Result<Vec<RawElem>, YrsError> {
    check_limits(depth, node_count, limits)?;
    let kdoc_type = yxml_tag_to_kdoc_type(&elem.tag)
        .unwrap_or(&elem.tag)
        .to_string();
    if let Some(code) = ctx.violation(&kdoc_type) {
        events.push(format!("{code}:{kdoc_type}:{path}"));
        return flatten_raw_elem(
            elem,
            ctx,
            path,
            depth,
            node_count,
            limits,
            synth_counter,
            events,
        );
    }

    if node_spec(&kdoc_type).is_some_and(|s| s.is_textblock) {
        return Ok(vec![elem]);
    }

    let child_ctx = ctx.descend(&kdoc_type);
    let mut next_children = Vec::with_capacity(elem.children.len());
    for (idx, child) in elem.children.into_iter().enumerate() {
        match child {
            RawChild::Elem(ce) => {
                for healed in sanitize_raw_elem(
                    ce,
                    child_ctx,
                    &format!("{path}/{idx}"),
                    depth + 1,
                    node_count,
                    limits,
                    synth_counter,
                    events,
                )? {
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
    Ok(vec![elem])
}

fn write_raw_elem<P: XmlFragment>(txn: &mut TransactionMut<'_>, parent: &P, elem: &RawElem) {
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

fn insert_raw_elem_at<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    index: u32,
    elem: &RawElem,
    client_id: ClientID,
) -> Result<(), YrsError> {
    let node = insert_empty_xml_element_at(txn, parent, index, elem.tag.as_str(), client_id)?;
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
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn heal_nesting_in_container<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    parent_type: &str,
    client_id: ClientID,
    ctx: NestingCtx,
    path: &str,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
    synth_counter: &mut usize,
    events: &mut Vec<String>,
) -> Result<(), YrsError> {
    let children: Vec<XmlOut> = parent.children(txn).collect();
    let mut violating: Vec<(usize, Vec<RawElem>)> = Vec::new();

    for (idx, child) in children.into_iter().enumerate() {
        let XmlOut::Element(ce) = child else {
            continue;
        };
        let child_path = format!("{path}/{idx}");
        let tag = ce.tag().to_string();
        let kdoc_type = yxml_tag_to_kdoc_type(&tag).unwrap_or(&tag).to_string();
        if ctx.violation(&kdoc_type).is_some() {
            let mut snap_nodes = *node_count;
            let raw = snapshot_elem(txn, &ce, depth + 1, &mut snap_nodes, limits)?;
            *node_count = snap_nodes;
            let mut sanitize_nodes = 0usize;
            let replacements = sanitize_raw_elem(
                raw,
                ctx,
                &child_path,
                depth + 1,
                &mut sanitize_nodes,
                limits,
                synth_counter,
                events,
            )?;
            violating.push((idx, replacements));
        } else {
            check_limits(depth + 1, node_count, limits)?;
            if node_spec(&kdoc_type).is_some_and(|s| !s.is_textblock && s.content) {
                heal_nesting_in_container(
                    txn,
                    &ce,
                    &kdoc_type,
                    client_id,
                    ctx.descend(&kdoc_type),
                    &child_path,
                    depth + 1,
                    node_count,
                    limits,
                    synth_counter,
                    events,
                )?;
            }
        }
    }

    if violating.is_empty() {
        return Ok(());
    }

    for (idx, replacements) in violating.into_iter().rev() {
        parent.remove_range(txn, idx as u32, 1);
        for (offset, elem) in replacements.iter().enumerate() {
            insert_raw_elem_at(txn, parent, (idx + offset) as u32, elem, client_id)?;
        }
    }

    if parent.len(txn) == 0 && is_non_empty_container(parent_type) {
        *synth_counter += 1;
        let id = format!(
            "b_s_{}",
            fnv1a_base36_utf16(&format!("{path}:fallback:{synth_counter}"))
        );
        let fallback = make_paragraph_elem(id, None);
        insert_raw_elem_at(txn, parent, 0, &fallback, client_id)?;
    }
    Ok(())
}

/// Flattens the 5 illegal KDoc nesting violations (`nested_table`, `nested_tabs`,
/// `nested_columns`, `columns_in_table`, `max_nesting_depth > 3`), preserving
/// `details.summary` and `tab.label` as bold paragraphs (`b_s_*`).
///
/// Replaces only the minimal violating child subtrees in reverse index order so
/// valid sibling and ancestor blocks retain their original CRDT creation IDs.
pub fn heal_illegal_nesting_in_txn(
    txn: &mut TransactionMut<'_>,
    fragment_name: &str,
    client_id: u64,
    limits: CodecLimits,
) -> Result<Vec<String>, YrsError> {
    let Some(fragment): Option<XmlFragmentRef> = txn.get_xml_fragment(fragment_name) else {
        return Ok(Vec::new());
    };
    let mut events = Vec::new();
    let mut synth_counter = 0usize;
    let mut node_count = 0usize;
    heal_nesting_in_container(
        txn,
        &fragment,
        "doc",
        ClientID::new(client_id),
        NestingCtx::default(),
        "",
        0,
        &mut node_count,
        limits,
        &mut synth_counter,
        &mut events,
    )?;
    Ok(events)
}

/// Flattens the 5 illegal KDoc nesting violations while preserving valid siblings and ancestors.
pub fn heal_illegal_nesting(doc: &Doc, fragment_name: &str) -> Vec<String> {
    let client_id = doc.client_id().get();
    let mut txn = doc.transact_mut();
    heal_illegal_nesting_in_txn(&mut txn, fragment_name, client_id, CodecLimits::default())
        .unwrap_or_default()
}

/// Runs deterministic empty-container healing (with concurrent synthetic deduplication
/// and strict container repair), minimal-subtree nesting flattening, post-flatten
/// empty-container repair, and Block ID convergence repair within one write transaction.
pub fn self_heal_fragment_in_txn(
    txn: &mut TransactionMut<'_>,
    fragment_name: &str,
    client_id: u64,
    limits: CodecLimits,
    preexisting_sv: Option<&StateVector>,
) -> Result<SelfHealReport, YrsError> {
    let mut empty_containers_healed =
        repair_empty_containers_in_txn(txn, fragment_name, limits)?;
    let nesting_healed = heal_illegal_nesting_in_txn(txn, fragment_name, client_id, limits)?;
    if !nesting_healed.is_empty() {
        empty_containers_healed.extend(repair_empty_containers_in_txn(txn, fragment_name, limits)?);
    }
    let block_ids_repaired =
        repair_block_ids_in_txn(txn, fragment_name, client_id, limits, preexisting_sv)?;
    Ok(SelfHealReport {
        empty_containers_healed,
        nesting_healed,
        block_ids_repaired,
    })
}

/// Runs [`self_heal_fragment_in_txn`] in a single write transaction on `doc`.
pub fn self_heal_fragment_checked(
    doc: &Doc,
    fragment_name: &str,
    limits: CodecLimits,
    preexisting_sv: Option<&StateVector>,
) -> Result<SelfHealReport, YrsError> {
    let client_id = doc.client_id().get();
    let mut txn = doc.transact_mut();
    self_heal_fragment_in_txn(&mut txn, fragment_name, client_id, limits, preexisting_sv)
}

/// Runs deterministic empty-container healing, illegal-nesting flattening,
/// post-flatten empty-container repair, and Block ID convergence repair.
pub fn self_heal_fragment(doc: &Doc, fragment_name: &str) -> SelfHealReport {
    self_heal_fragment_checked(doc, fragment_name, CodecLimits::default(), None)
        .unwrap_or_default()
}
