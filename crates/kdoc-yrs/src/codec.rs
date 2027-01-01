//! Bidirectional KDoc V1 <-> `yrs::XmlFragment` wire codec aligned with
//! `y-prosemirror@1.3.7`, `yjs@13.6.33`, `packages/kdoc-collab/src/docCodec.ts`,
//! and `packages/kdoc-editor/src/core/extensions/serialization.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use kdoc_core::{Validator, Verdict};
use serde_json::{Map, Number as JsonNumber, Value};
use yrs::block::{BLOCK_ITEM_TYPE_REF_NUMBER, HAS_RIGHT_ORIGIN};
use yrs::branch::Branch;
use yrs::encoding::write::Write;
use yrs::types::text::{Diff, YChange};
use yrs::types::{Attrs, TYPE_REFS_XML_ELEMENT};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::{Encode, Encoder, EncoderV1};
use yrs::{
    Any, BranchID, ClientID, Doc, GetString, In, OffsetKind, Options, Out, ReadTxn, StateVector,
    Text, Transact, TransactionMut, Update, WriteTxn, Xml, XmlElementPrelim, XmlElementRef,
    XmlFragment, XmlFragmentRef, XmlOut, XmlTextPrelim, XmlTextRef,
};

use crate::YrsError;
use crate::schema::{
    is_attrless_mark, is_inline_atom, is_known_mark, kdoc_type_to_yxml_tag, node_spec,
    strip_mark_hash_suffix, yxml_tag_to_kdoc_type,
};

/// Maximum JS safe integer value accepted for explicit Yjs `clientID` values (`2^53 - 1`).
pub const MAX_JS_SAFE_CLIENT_ID: u64 = 9_007_199_254_740_991;

const MAX_SAFE_INT_F64: f64 = 9_007_199_254_740_991.0;

/// Structural traversal limits enforced during decode, validation, and self-healing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecLimits {
    pub max_depth: usize,
    pub max_nodes: usize,
}

impl Default for CodecLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_nodes: 50_000,
        }
    }
}

/// Constructs a `yrs::Doc` configured with `OffsetKind::Utf16` to match Yjs/JS UTF-16 offsets.
pub fn new_kdoc_doc(client_id: Option<u64>) -> Doc {
    let mut opts = match client_id {
        Some(id) => Options::with_client_id(ClientID::new(id)),
        None => Options::default(),
    };
    opts.offset_kind = OffsetKind::Utf16;
    Doc::with_options(opts)
}

/// Rejects any root shared type other than `fragment_name` in `txn`.
pub fn validate_allowed_roots<T: ReadTxn>(txn: &T, fragment_name: &str) -> Result<(), YrsError> {
    for (root_key, _) in txn.root_refs() {
        if root_key != fragment_name {
            return Err(YrsError::Encoding(format!(
                "Unexpected root shared type '{root_key}'; only '{fragment_name}' is permitted"
            )));
        }
    }
    Ok(())
}

/// Converts a JSON value into a `yrs::Any` value suitable for Yjs wire encoding.
pub fn json_to_any(value: &Value) -> Any {
    match value {
        Value::Null => Any::Null,
        Value::Bool(b) => Any::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if (-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&i) {
                    Any::Number(i as f64)
                } else {
                    Any::BigInt(i)
                }
            } else {
                Any::Number(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Any::String(Arc::from(s.as_str())),
        Value::Array(arr) => {
            let items: Vec<Any> = arr.iter().map(json_to_any).collect();
            Any::Array(Arc::from(items))
        }
        Value::Object(obj) => {
            let mut map = HashMap::with_capacity(obj.len());
            for (k, v) in obj {
                map.insert(k.clone(), json_to_any(v));
            }
            Any::Map(Arc::new(map))
        }
    }
}

fn any_to_json_strict(any: &Any) -> Result<Option<Value>, YrsError> {
    match any {
        Any::Undefined => Ok(None),
        Any::Null => Ok(Some(Value::Null)),
        Any::Bool(b) => Ok(Some(Value::Bool(*b))),
        Any::BigInt(i) => Ok(Some(Value::Number(JsonNumber::from(*i)))),
        Any::Number(f) => {
            if !f.is_finite() {
                return Err(YrsError::Encoding(
                    "Non-finite number in Yjs attribute value".to_string(),
                ));
            }
            if f.fract() == 0.0 && (-MAX_SAFE_INT_F64..=MAX_SAFE_INT_F64).contains(f) {
                Ok(Some(Value::Number(JsonNumber::from(*f as i64))))
            } else {
                JsonNumber::from_f64(*f)
                    .map(|n| Some(Value::Number(n)))
                    .ok_or_else(|| {
                        YrsError::Encoding("Invalid JSON number in Yjs attribute value".to_string())
                    })
            }
        }
        Any::String(s) => Ok(Some(Value::String(s.to_string()))),
        Any::Array(arr) => {
            let mut items = Vec::with_capacity(arr.len());
            for item in arr.iter() {
                items.push(any_to_json_strict(item)?.unwrap_or(Value::Null));
            }
            Ok(Some(Value::Array(items)))
        }
        Any::Map(map) => {
            let mut sorted: BTreeMap<&str, &Any> = BTreeMap::new();
            for (k, v) in map.iter() {
                sorted.insert(k.as_str(), v);
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                if let Some(jv) = any_to_json_strict(v)? {
                    out.insert(k.to_string(), jv);
                }
            }
            Ok(Some(Value::Object(out)))
        }
        Any::Buffer(_) => Err(YrsError::Encoding(
            "Unsupported binary Buffer value in Yjs attribute".to_string(),
        )),
    }
}

/// Converts a `yrs::Any` value to JSON.
/// Returns `None` for `Any::Undefined` at object/attribute boundaries or non-JSON values;
/// safe-integer floats are converted losslessly back to JSON integers.
pub fn any_to_json(any: &Any) -> Option<Value> {
    any_to_json_strict(any).ok().flatten()
}

fn out_to_json_strict(out: &Out) -> Result<Option<Value>, YrsError> {
    match out {
        Out::Any(any) => any_to_json_strict(any),
        _ => Err(YrsError::Encoding(
            "Unsupported nested CRDT shared type in attribute".to_string(),
        )),
    }
}

fn any_eq(a: &Any, b: &Any) -> bool {
    match (a, b) {
        (Any::Undefined, Any::Undefined) | (Any::Null, Any::Null) => true,
        (Any::Bool(x), Any::Bool(y)) => x == y,
        (Any::BigInt(x), Any::BigInt(y)) => x == y,
        (Any::Number(x), Any::Number(y)) => x.to_bits() == y.to_bits() || (*x == *y),
        (Any::String(x), Any::String(y)) => x == y,
        (Any::Buffer(x), Any::Buffer(y)) => x == y,
        (Any::Array(x), Any::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(lx, ly)| any_eq(lx, ly))
        }
        (Any::Map(x), Any::Map(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, vx)| y.get(k).is_some_and(|vy| any_eq(vx, vy)))
        }
        _ => false,
    }
}

fn out_matches_any(out: &Out, desired: &Any) -> bool {
    match out {
        Out::Any(existing) => any_eq(existing, desired),
        _ => false,
    }
}

fn validate_kdoc_value(kdoc_doc: &Value) -> Result<(), YrsError> {
    let result = Validator::formal().validate(kdoc_doc);
    if result.verdict != Verdict::Valid {
        return Err(YrsError::InvalidKdoc(result.issues));
    }
    Ok(())
}

fn xml_out_nested_id(out: &XmlOut) -> Option<yrs::block::ID> {
    let branch: &Branch = match out {
        XmlOut::Element(e) => e.as_ref(),
        XmlOut::Text(t) => t.as_ref(),
        XmlOut::Fragment(f) => f.as_ref(),
    };
    match branch.id() {
        BranchID::Nested(id) => Some(id),
        BranchID::Root(_) => None,
    }
}

/// Inserts an empty `XmlElement` at `index`, working around `yrs@0.26.0`'s
/// `Branch::insert_at(0)` omitting `right_origin` when prepending into a non-empty container.
pub(crate) fn insert_empty_xml_element_at<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    index: u32,
    yxml_tag: &str,
    client_id: ClientID,
) -> Result<XmlElementRef, YrsError> {
    if index > 0 || parent.len(txn) == 0 {
        return Ok(parent.insert(txn, index, XmlElementPrelim::empty(yxml_tag)));
    }
    let Some(right_origin) = parent.get(txn, 0).and_then(|out| xml_out_nested_id(&out)) else {
        return Ok(parent.insert(txn, 0, XmlElementPrelim::empty(yxml_tag)));
    };
    let clock = txn.state_vector().get(&client_id);
    let mut enc = EncoderV1::new();
    enc.write_var(1u32);
    enc.write_var(1u32);
    enc.write_client(client_id);
    enc.write_var(clock);
    enc.write_info(HAS_RIGHT_ORIGIN | BLOCK_ITEM_TYPE_REF_NUMBER);
    enc.write_right_id(&right_origin);
    enc.write_type_ref(TYPE_REFS_XML_ELEMENT);
    enc.write_key(yxml_tag);
    enc.write_var(0u32);
    let update = Update::decode_v1(&enc.to_vec())
        .map_err(|e| YrsError::Encoding(format!("prepend xml element decode: {e}")))?;
    txn.apply_update(update)
        .map_err(|e| YrsError::Encoding(format!("prepend xml element apply: {e}")))?;
    parent
        .get(txn, 0)
        .and_then(XmlOut::into_xml_element)
        .ok_or_else(|| YrsError::Encoding("Prepended XmlElement missing at index 0".to_string()))
}

/// Seeds an empty `Y.XmlFragment` from a validated KDoc V1 document.
/// Strictly idempotent: if the fragment already contains any children, returns `Ok(false)`.
pub fn seed_kdoc_fragment(
    doc: &Doc,
    fragment_name: &str,
    kdoc_doc: &Value,
) -> Result<bool, YrsError> {
    validate_kdoc_value(kdoc_doc)?;
    let content = kdoc_doc
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| YrsError::Encoding("KDoc document missing content array".to_string()))?;

    let client_id = doc.client_id();
    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    if fragment.len(&txn) > 0 {
        return Ok(false);
    }
    for node in content {
        write_block_node(&mut txn, &fragment, node, client_id)?;
    }
    Ok(true)
}

/// Overwrites `fragment_name` with the contents of a validated KDoc V1 document.
pub fn write_kdoc_to_fragment(
    doc: &Doc,
    fragment_name: &str,
    kdoc_doc: &Value,
) -> Result<(), YrsError> {
    validate_kdoc_value(kdoc_doc)?;
    let content = kdoc_doc
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| YrsError::Encoding("KDoc document missing content array".to_string()))?;

    let client_id = doc.client_id();
    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    let existing = fragment.len(&txn);
    if existing > 0 {
        fragment.remove_range(&mut txn, 0, existing);
    }
    for node in content {
        write_block_node(&mut txn, &fragment, node, client_id)?;
    }
    Ok(())
}

/// Incrementally patches `fragment_name` to match a validated KDoc V1 document,
/// preserving CRDT creation IDs for unchanged and in-place-updated blocks.
///
/// Returns the transaction-scoped Yjs v1 update payload (or empty `Vec` if no changes).
pub fn patch_kdoc_fragment(
    doc: &Doc,
    fragment_name: &str,
    kdoc_doc: &Value,
) -> Result<Vec<u8>, YrsError> {
    validate_kdoc_value(kdoc_doc)?;
    let client_id = doc.client_id();
    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    patch_kdoc_fragment_in_txn(&mut txn, &fragment, kdoc_doc, client_id)?;
    let update = txn.encode_update_v1();
    Ok(if update == Update::EMPTY_V1 {
        Vec::new()
    } else {
        update
    })
}

pub(crate) fn patch_kdoc_fragment_in_txn(
    txn: &mut TransactionMut<'_>,
    fragment: &XmlFragmentRef,
    kdoc_doc: &Value,
    client_id: ClientID,
) -> Result<(), YrsError> {
    let target_content = kdoc_doc
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| YrsError::Encoding("KDoc document missing content array".to_string()))?;
    reconcile_block_children(txn, fragment, target_content, client_id)
}

/// Computes the longest strictly increasing subsequence over `candidates[i].1` (`new_idx`).
/// Returns the kept `(old_idx, new_idx)` pairs in ascending order.
fn lis_pairs(candidates: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut tails: Vec<usize> = Vec::with_capacity(candidates.len());
    let mut prev: Vec<Option<usize>> = vec![None; candidates.len()];

    for (i, &(_, new_idx)) in candidates.iter().enumerate() {
        let pos = tails.partition_point(|&tail_i| candidates[tail_i].1 < new_idx);
        if pos > 0 {
            prev[i] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }

    let mut kept = Vec::with_capacity(tails.len());
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        kept.push(candidates[i]);
        cur = prev[i];
    }
    kept.reverse();
    kept
}

fn reconcile_block_children<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    target_nodes: &[Value],
    client_id: ClientID,
) -> Result<(), YrsError> {
    let old_children: Vec<XmlOut> = parent.children(txn).collect();
    let mut new_index_by_id: HashMap<&str, (usize, &str)> =
        HashMap::with_capacity(target_nodes.len());
    for (new_idx, node) in target_nodes.iter().enumerate() {
        let Some(obj) = node.as_object() else {
            return Err(YrsError::Encoding(
                "Expected JSON object for KDoc block node".to_string(),
            ));
        };
        let kdoc_type = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| YrsError::Encoding("KDoc node missing string type".to_string()))?;
        if let Some(id) = obj.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            new_index_by_id.insert(id, (new_idx, kdoc_type_to_yxml_tag(kdoc_type)));
        }
    }

    let mut candidates: Vec<(usize, usize)> = Vec::new();
    for (old_idx, child) in old_children.iter().enumerate() {
        let XmlOut::Element(elem) = child else {
            continue;
        };
        let Some(Out::Any(Any::String(id))) = elem.get_attribute(txn, "id") else {
            continue;
        };
        if let Some(&(new_idx, expected_tag)) = new_index_by_id.get(id.as_ref())
            && elem.tag().as_ref() == expected_tag
        {
            candidates.push((old_idx, new_idx));
        }
    }

    let keep_pairs = lis_pairs(&candidates);
    let keep_old: HashSet<usize> = keep_pairs.iter().map(|&(old_idx, _)| old_idx).collect();

    for old_idx in (0..old_children.len()).rev() {
        if !keep_old.contains(&old_idx) {
            parent.remove_range(txn, old_idx as u32, 1);
        }
    }

    let mut keep_cursor = 0usize;
    for (new_idx, target_node) in target_nodes.iter().enumerate() {
        let cur_pos = new_idx as u32;
        if keep_cursor < keep_pairs.len() && keep_pairs[keep_cursor].1 == new_idx {
            let elem = parent
                .get(txn, cur_pos)
                .and_then(XmlOut::into_xml_element)
                .ok_or_else(|| {
                    YrsError::Encoding(format!(
                        "Expected existing XmlElement at position {cur_pos} during patch"
                    ))
                })?;
            reconcile_block_element(txn, &elem, target_node, client_id)?;
            keep_cursor += 1;
        } else {
            insert_block_node_at(txn, parent, cur_pos, target_node, client_id)?;
        }
    }

    Ok(())
}

fn reconcile_block_element(
    txn: &mut TransactionMut<'_>,
    elem: &XmlElementRef,
    target_node: &Value,
    client_id: ClientID,
) -> Result<(), YrsError> {
    let obj = target_node
        .as_object()
        .ok_or_else(|| YrsError::Encoding("Expected JSON object for KDoc block node".to_string()))?;
    let kdoc_type = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| YrsError::Encoding("KDoc node missing string type".to_string()))?;
    let spec = node_spec(kdoc_type)
        .ok_or_else(|| YrsError::Encoding(format!("Unsupported KDoc node type: {kdoc_type}")))?;

    let id = obj.get("id").and_then(Value::as_str);
    let attrs = obj.get("attrs").and_then(Value::as_object);
    sync_element_attrs(txn, elem, id, attrs);

    let target_children = obj
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    if spec.is_textblock {
        sync_textblock_children(txn, elem, target_children)?;
    } else if spec.content {
        reconcile_block_children(txn, elem, target_children, client_id)?;
    } else if elem.len(txn) > 0 {
        elem.remove_range(txn, 0, elem.len(txn));
    }
    Ok(())
}

fn sync_element_attrs(
    txn: &mut yrs::TransactionMut<'_>,
    elem: &XmlElementRef,
    id: Option<&str>,
    attrs: Option<&Map<String, Value>>,
) {
    let mut desired: BTreeMap<String, Any> = BTreeMap::new();
    if let Some(id_val) = id {
        desired.insert("id".to_string(), Any::String(Arc::from(id_val)));
    }
    if let Some(map) = attrs {
        for (k, v) in map {
            if k == "id" {
                continue;
            }
            desired.insert(k.clone(), json_to_any(v));
        }
    }

    let mut existing: HashMap<String, Out> = HashMap::new();
    for (k, v) in elem.attributes(txn) {
        if k == "ychange" {
            continue;
        }
        existing.insert(k.to_string(), v);
    }

    let mut to_remove: Vec<String> = existing
        .keys()
        .filter(|k| !desired.contains_key(*k))
        .cloned()
        .collect();
    to_remove.sort_unstable();
    for key in to_remove {
        elem.remove_attribute(txn, &key);
    }

    for (key, val) in desired {
        let unchanged = existing
            .get(&key)
            .is_some_and(|current| out_matches_any(current, &val));
        if !unchanged {
            elem.insert_attribute(txn, key.as_str(), In::Any(val));
        }
    }
}

fn normalize_target_inline_children(children: &[Value]) -> Result<Vec<Value>, YrsError> {
    let mut out = Vec::with_capacity(children.len());
    for child in children {
        let obj = child.as_object().ok_or_else(|| {
            YrsError::Encoding("Expected JSON object for inline child".to_string())
        })?;
        let child_type = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| YrsError::Encoding("Inline child missing string type".to_string()))?;
        if child_type == "text" {
            let text_str = obj.get("text").and_then(Value::as_str).unwrap_or("");
            if text_str.is_empty() {
                continue;
            }
            let mut text_node = Map::new();
            text_node.insert("type".to_string(), Value::String("text".to_string()));
            text_node.insert("text".to_string(), Value::String(text_str.to_string()));
            if let Some(raw_marks) = obj.get("marks").and_then(Value::as_array) {
                let mut normalized_marks = Vec::with_capacity(raw_marks.len());
                for m in raw_marks {
                    let Some(mobj) = m.as_object() else {
                        continue;
                    };
                    let Some(mtype) = mobj.get("type").and_then(Value::as_str) else {
                        continue;
                    };
                    if !is_known_mark(mtype) {
                        continue;
                    }
                    let mut entry = Map::new();
                    entry.insert("type".to_string(), Value::String(mtype.to_string()));
                    if !is_attrless_mark(mtype)
                        && let Some(attrs) = mobj.get("attrs").and_then(Value::as_object)
                        && !attrs.is_empty()
                    {
                        let mut sorted = Map::new();
                        let mut keys: Vec<&str> = attrs.keys().map(String::as_str).collect();
                        keys.sort_unstable();
                        for k in keys {
                            if let Some(v) = attrs.get(k)
                                && !v.is_null()
                            {
                                sorted.insert(k.to_string(), v.clone());
                            }
                        }
                        if mtype == "highlight" && is_exact_num(&sorted, "opacity", 100.0) {
                            sorted.remove("opacity");
                        }
                        if !sorted.is_empty() || matches!(mtype, "link" | "documentLink") {
                            entry.insert("attrs".to_string(), Value::Object(sorted));
                        }
                    }
                    normalized_marks.push(Value::Object(entry));
                }
                normalized_marks.sort_by(|a, b| {
                    let ta = a.get("type").and_then(Value::as_str).unwrap_or("");
                    let tb = b.get("type").and_then(Value::as_str).unwrap_or("");
                    ta.cmp(tb)
                });
                if !normalized_marks.is_empty() {
                    text_node.insert("marks".to_string(), Value::Array(normalized_marks));
                }
            }
            out.push(Value::Object(text_node));
        } else {
            out.push(child.clone());
        }
    }
    coalesce_text_runs(&mut out);
    Ok(out)
}

fn text_common_diff<'a>(old: &'a str, new: &'a str) -> (u32, u32, &'a str) {
    let mut prefix_bytes = 0usize;
    let mut prefix_u16 = 0u32;
    let mut old_chars = old.chars();
    let mut new_chars = new.chars();
    loop {
        match (old_chars.next(), new_chars.next()) {
            (Some(a), Some(b)) if a == b => {
                prefix_bytes += a.len_utf8();
                prefix_u16 += a.len_utf16() as u32;
            }
            _ => break,
        }
    }
    let old_rem = &old[prefix_bytes..];
    let new_rem = &new[prefix_bytes..];
    let mut suffix_old_bytes = 0usize;
    let mut suffix_new_bytes = 0usize;
    let mut old_rev = old_rem.chars().rev();
    let mut new_rev = new_rem.chars().rev();
    loop {
        match (old_rev.next(), new_rev.next()) {
            (Some(a), Some(b)) if a == b => {
                suffix_old_bytes += a.len_utf8();
                suffix_new_bytes += b.len_utf8();
            }
            _ => break,
        }
    }
    let old_mid = &old_rem[..old_rem.len() - suffix_old_bytes];
    let new_mid = &new_rem[..new_rem.len() - suffix_new_bytes];
    let del_u16 = old_mid.encode_utf16().count() as u32;
    (prefix_u16, del_u16, new_mid)
}

fn read_textblock_children_best_effort<T: ReadTxn>(
    txn: &T,
    elem: &XmlElementRef,
) -> Result<Vec<Value>, YrsError> {
    let mut node_count = 0usize;
    let limits = CodecLimits::default();
    let mut children = Vec::new();
    for child in elem.children(txn) {
        match child {
            XmlOut::Text(xt) => read_xml_text_runs(txn, &xt, &mut children)?,
            XmlOut::Element(child_el) => {
                children.push(read_element(txn, &child_el, 1, &mut node_count, limits)?);
            }
            XmlOut::Fragment(_) => {
                return Err(YrsError::Encoding(
                    "Unexpected nested XmlFragment inside textblock".to_string(),
                ));
            }
        }
    }
    coalesce_text_runs(&mut children);
    Ok(children)
}

fn sync_textblock_children(
    txn: &mut yrs::TransactionMut<'_>,
    elem: &XmlElementRef,
    target_children: &[Value],
) -> Result<(), YrsError> {
    let new_runs = normalize_target_inline_children(target_children)?;
    if let Ok(old_runs) = read_textblock_children_best_effort(txn, elem) {
        if old_runs == new_runs {
            return Ok(());
        }
        // Fast path: single XmlText child with at most one text run on each side
        // and compatible marks — apply minimal char-boundary UTF-16 prefix/suffix diff.
        if elem.len(txn) == 1
            && let Some(XmlOut::Text(xt)) = elem.get(txn, 0)
            && old_runs.len() <= 1
            && new_runs.len() <= 1
        {
            let old_obj = old_runs.first().and_then(Value::as_object);
            let new_obj = new_runs.first().and_then(Value::as_object);
            let old_is_text = old_obj.is_none_or(|o| o.get("type").and_then(Value::as_str) == Some("text"));
            let new_is_text = new_obj.is_none_or(|o| o.get("type").and_then(Value::as_str) == Some("text"));
            if old_is_text && new_is_text {
                let old_marks = old_obj.and_then(|o| o.get("marks")).and_then(Value::as_array);
                let new_marks = new_obj.and_then(|o| o.get("marks")).and_then(Value::as_array);
                let marks_compatible =
                    old_obj.is_none() || new_obj.is_none() || old_marks == new_marks;
                if marks_compatible {
                    let old_text = old_obj
                        .and_then(|o| o.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let new_text = new_obj
                        .and_then(|o| o.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let (prefix_u16, del_u16, new_mid) = text_common_diff(old_text, new_text);
                    if del_u16 > 0 {
                        xt.remove_range(txn, prefix_u16, del_u16);
                    }
                    if !new_mid.is_empty() {
                        let mark_attrs = encode_marks_to_attrs(new_marks).unwrap_or_default();
                        xt.insert_with_attributes(txn, prefix_u16, new_mid, mark_attrs);
                    }
                    return Ok(());
                }
            }
        }
    }

    let existing = elem.len(txn);
    if existing > 0 {
        elem.remove_range(txn, 0, existing);
    }
    write_textblock_children(txn, elem, target_children)
}

fn write_element_attrs(
    txn: &mut yrs::TransactionMut<'_>,
    elem: &XmlElementRef,
    id: Option<&str>,
    attrs: Option<&Map<String, Value>>,
) {
    if let Some(id_val) = id {
        elem.insert_attribute(txn, "id", In::Any(Any::String(Arc::from(id_val))));
    }
    let Some(map) = attrs else {
        return;
    };
    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
    keys.sort_unstable();
    for key in keys {
        if key == "id" {
            continue;
        }
        if let Some(val) = map.get(key) {
            elem.insert_attribute(txn, key, In::Any(json_to_any(val)));
        }
    }
}

fn encode_marks_to_attrs(marks: Option<&Vec<Value>>) -> Option<Attrs> {
    let list = marks?;
    if list.is_empty() {
        return None;
    }
    let mut attrs = Attrs::with_capacity(list.len());
    for mark in list {
        let Some(mark_obj) = mark.as_object() else {
            continue;
        };
        let Some(mark_type) = mark_obj.get("type").and_then(Value::as_str) else {
            continue;
        };
        if !is_known_mark(mark_type) {
            continue;
        }
        // In y-prosemirror@1.3.7, attr-less marks encode as empty Map `{}` (never bool `true`).
        let mut mark_map = HashMap::new();
        if !is_attrless_mark(mark_type)
            && let Some(raw_attrs) = mark_obj.get("attrs").and_then(Value::as_object)
        {
            for (k, v) in raw_attrs {
                mark_map.insert(k.clone(), json_to_any(v));
            }
        }
        attrs.insert(Arc::from(mark_type), Any::Map(Arc::new(mark_map)));
    }
    if attrs.is_empty() { None } else { Some(attrs) }
}

fn write_block_node<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    node: &Value,
    client_id: ClientID,
) -> Result<(), YrsError> {
    let idx = parent.len(txn);
    insert_block_node_at(txn, parent, idx, node, client_id)
}

fn insert_block_node_at<P: XmlFragment>(
    txn: &mut TransactionMut<'_>,
    parent: &P,
    index: u32,
    node: &Value,
    client_id: ClientID,
) -> Result<(), YrsError> {
    let obj = node
        .as_object()
        .ok_or_else(|| YrsError::Encoding("Expected JSON object for KDoc block node".to_string()))?;
    let kdoc_type = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| YrsError::Encoding("KDoc node missing string type".to_string()))?;
    let spec = node_spec(kdoc_type)
        .ok_or_else(|| YrsError::Encoding(format!("Unsupported KDoc node type: {kdoc_type}")))?;
    let yxml_tag = kdoc_type_to_yxml_tag(kdoc_type);

    // XmlElementPrelim.attributes only accepts String values, so insert empty first
    // (preserving right_origin when index == 0) and insert typed Any attributes directly.
    let elem = insert_empty_xml_element_at(txn, parent, index, yxml_tag, client_id)?;
    let id = obj.get("id").and_then(Value::as_str);
    let attrs = obj.get("attrs").and_then(Value::as_object);
    write_element_attrs(txn, &elem, id, attrs);

    if let Some(children) = obj.get("content").and_then(Value::as_array) {
        if spec.is_textblock {
            write_textblock_children(txn, &elem, children)?;
        } else {
            for child in children {
                write_block_node(txn, &elem, child, client_id)?;
            }
        }
    }
    Ok(())
}

fn write_textblock_children(
    txn: &mut yrs::TransactionMut<'_>,
    elem: &XmlElementRef,
    children: &[Value],
) -> Result<(), YrsError> {
    let mut current_text: Option<(XmlTextRef, u32)> = None;
    for child in children {
        let obj = child.as_object().ok_or_else(|| {
            YrsError::Encoding("Expected JSON object for inline child".to_string())
        })?;
        let child_type = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| YrsError::Encoding("Inline child missing string type".to_string()))?;
        if child_type == "text" {
            let text_str = obj.get("text").and_then(Value::as_str).unwrap_or("");
            if text_str.is_empty() {
                continue;
            }
            let (xml_text, offset) = match &mut current_text {
                Some(pair) => pair,
                None => {
                    let xt = elem.push_back(txn, XmlTextPrelim::new(""));
                    current_text = Some((xt, 0));
                    current_text.as_mut().unwrap()
                }
            };
            let marks = obj.get("marks").and_then(Value::as_array);
            let mark_attrs = encode_marks_to_attrs(marks).unwrap_or_default();
            // Always use insert_with_attributes (even with empty Attrs) so prior
            // left-adjacent formatting marks are explicitly closed with Any::Null
            // instead of bleeding into unformatted text runs.
            xml_text.insert_with_attributes(txn, *offset, text_str, mark_attrs);
            *offset += text_str.encode_utf16().count() as u32;
        } else if is_inline_atom(child_type) {
            // Inline atoms (`hardBreak`, `mention`, `inlineMath`) are sibling Y.XmlElements,
            // never Y.XmlText.insertEmbed.
            current_text = None;
            let atom = elem.push_back(txn, XmlElementPrelim::empty(child_type));
            let attrs = obj.get("attrs").and_then(Value::as_object);
            write_element_attrs(txn, &atom, None, attrs);
        } else {
            return Err(YrsError::Encoding(format!(
                "Unsupported inline child node type: {child_type}"
            )));
        }
    }
    Ok(())
}

/// Reads and normalizes a `Y.XmlFragment` into KDoc V1 JSON with explicit traversal limits
/// without running the formal validator.
pub fn read_raw_kdoc_from_fragment_with_limits(
    doc: &Doc,
    fragment_name: &str,
    limits: CodecLimits,
) -> Result<Value, YrsError> {
    let txn = doc.transact();
    let Some(fragment) = txn.get_xml_fragment(fragment_name) else {
        let mut root = Map::new();
        root.insert("schema".to_string(), Value::String("kdoc".to_string()));
        root.insert("version".to_string(), Value::Number(JsonNumber::from(1)));
        root.insert("type".to_string(), Value::String("document".to_string()));
        root.insert("content".to_string(), Value::Array(Vec::new()));
        return Ok(Value::Object(root));
    };
    read_fragment_with_txn(&txn, &fragment, limits)
}

/// Reads and normalizes a `Y.XmlFragment` into KDoc V1 JSON without running the formal validator.
/// Useful for diagnostics or pre-healing inspection.
pub fn read_raw_kdoc_from_fragment(doc: &Doc, fragment_name: &str) -> Result<Value, YrsError> {
    read_raw_kdoc_from_fragment_with_limits(doc, fragment_name, CodecLimits::default())
}

/// Reads a `Y.XmlFragment` into KDoc V1 JSON with explicit traversal limits and runs strict
/// Fail-Closed validation.
pub fn read_kdoc_from_fragment_with_limits(
    doc: &Doc,
    fragment_name: &str,
    limits: CodecLimits,
) -> Result<Value, YrsError> {
    let value = read_raw_kdoc_from_fragment_with_limits(doc, fragment_name, limits)?;
    validate_kdoc_value(&value)?;
    Ok(value)
}

/// Reads a `Y.XmlFragment` into KDoc V1 JSON and runs strict Fail-Closed validation.
pub fn read_kdoc_from_fragment(doc: &Doc, fragment_name: &str) -> Result<Value, YrsError> {
    read_kdoc_from_fragment_with_limits(doc, fragment_name, CodecLimits::default())
}

fn read_fragment_with_txn<T: ReadTxn>(
    txn: &T,
    fragment: &XmlFragmentRef,
    limits: CodecLimits,
) -> Result<Value, YrsError> {
    let mut content = Vec::new();
    let mut node_count = 0usize;
    for child in fragment.children(txn) {
        match child {
            XmlOut::Element(elem) => {
                content.push(read_element(txn, &elem, 1, &mut node_count, limits)?)
            }
            XmlOut::Text(txt) => {
                // Ignore empty stray XmlText at root.
                if !txt.get_string(txn).is_empty() {
                    return Err(YrsError::Encoding(
                        "Unexpected non-empty XmlText child at document root".to_string(),
                    ));
                }
            }
            XmlOut::Fragment(_) => {
                return Err(YrsError::Encoding(
                    "Unexpected nested XmlFragment at document root".to_string(),
                ));
            }
        }
    }
    let mut root = Map::new();
    root.insert("schema".to_string(), Value::String("kdoc".to_string()));
    root.insert("version".to_string(), Value::Number(JsonNumber::from(1)));
    root.insert("type".to_string(), Value::String("document".to_string()));
    root.insert("content".to_string(), Value::Array(content));
    Ok(Value::Object(root))
}

/// Whitelist of runtime-nullable attributes stripped by
/// `packages/kdoc-editor/src/core/extensions/serialization.ts`.
/// Deliberately excludes `image.altText` so explicit `altText: null` fails closed.
fn is_strippable_null_attr(kdoc_type: &str, key: &str) -> bool {
    match kdoc_type {
        "tableCell" | "tableHeader" => matches!(
            key,
            "colspan"
                | "rowspan"
                | "colwidth"
                | "backgroundColor"
                | "backgroundOpacity"
                | "borderStyle"
                | "borderWidth"
                | "borderColor"
                | "borderOpacity"
                | "align"
        ),
        "table" => matches!(
            key,
            "borderStyle" | "borderWidth" | "borderColor" | "borderOpacity" | "align"
        ),
        "paragraph" => matches!(key, "align" | "indent"),
        "heading" => matches!(key, "align" | "indent" | "numbering" | "numberingStart"),
        "image" => matches!(key, "width" | "height" | "align" | "src" | "assetId"),
        "mathBlock" | "mermaidBlock" => key == "align",
        "drawingBlock" => matches!(key, "title" | "width" | "align"),
        "codeBlock" => matches!(
            key,
            "language"
                | "wrap"
                | "title"
                | "collapsed"
                | "height"
                | "showLineNumbers"
                | "highlightLines"
        ),
        "columns" => key == "gap",
        "column" => key == "width",
        "documentInclude" => matches!(key, "blockId" | "revision" | "headingOffset"),
        _ => false,
    }
}

fn read_element<T: ReadTxn>(
    txn: &T,
    elem: &XmlElementRef,
    depth: usize,
    node_count: &mut usize,
    limits: CodecLimits,
) -> Result<Value, YrsError> {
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

    let raw_tag = elem.tag().as_ref();
    let kdoc_type = yxml_tag_to_kdoc_type(raw_tag).ok_or_else(|| {
        YrsError::Encoding(format!("Unsupported Y.XmlElement tag: {raw_tag}"))
    })?;
    let spec = node_spec(kdoc_type).unwrap();

    // Collect attributes deterministically (skipping ychange & undefined; stripping only whitelisted nulls).
    let mut sorted_attrs: BTreeMap<String, Out> = BTreeMap::new();
    for (k, v) in elem.attributes(txn) {
        if k == "ychange" {
            continue;
        }
        sorted_attrs.insert(k.to_string(), v);
    }

    let mut id_val: Option<Value> = None;
    let mut attrs = Map::new();
    for (key, out) in sorted_attrs {
        if spec.block && key == "id" {
            if matches!(&out, Out::Any(Any::Undefined | Any::Null)) {
                continue;
            }
            if let Some(jv) = out_to_json_strict(&out)?
                && !jv.is_null()
            {
                id_val = Some(jv);
            }
            continue;
        }
        if matches!(&out, Out::Any(Any::Undefined)) {
            continue;
        }
        if matches!(&out, Out::Any(Any::Null)) {
            if is_strippable_null_attr(kdoc_type, &key) {
                continue;
            }
            attrs.insert(key, Value::Null);
            continue;
        }
        if let Some(jv) = out_to_json_strict(&out)? {
            attrs.insert(key, jv);
        } else {
            return Err(YrsError::Encoding(format!(
                "Unsupported non-JSON attribute value for '{key}' on {kdoc_type}"
            )));
        }
    }

    normalize_node_attrs(kdoc_type, &mut attrs);

    let mut node = Map::new();
    node.insert("type".to_string(), Value::String(kdoc_type.to_string()));
    if let Some(id) = id_val {
        node.insert("id".to_string(), id);
    }
    if spec.attrs {
        if !attrs.is_empty() || spec.attrs_required {
            node.insert("attrs".to_string(), Value::Object(attrs));
        }
    } else if !attrs.is_empty() {
        let first_key = attrs.keys().next().unwrap();
        return Err(YrsError::Encoding(format!(
            "Unexpected attribute '{first_key}' on {kdoc_type} node"
        )));
    }

    if spec.content {
        let mut children = Vec::new();
        if spec.is_textblock {
            for child in elem.children(txn) {
                match child {
                    XmlOut::Text(xt) => {
                        read_xml_text_runs(txn, &xt, &mut children)?;
                    }
                    XmlOut::Element(child_el) => {
                        children.push(read_element(txn, &child_el, depth + 1, node_count, limits)?);
                    }
                    XmlOut::Fragment(_) => {
                        return Err(YrsError::Encoding(format!(
                            "Unexpected nested XmlFragment inside {kdoc_type} node"
                        )));
                    }
                }
            }
            coalesce_text_runs(&mut children);
        } else {
            for child in elem.children(txn) {
                match child {
                    XmlOut::Element(child_el) => {
                        children.push(read_element(txn, &child_el, depth + 1, node_count, limits)?);
                    }
                    XmlOut::Text(xt) => {
                        if !xt.get_string(txn).is_empty() {
                            return Err(YrsError::Encoding(format!(
                                "Unexpected non-empty XmlText inside container {kdoc_type} node"
                            )));
                        }
                    }
                    XmlOut::Fragment(_) => {
                        return Err(YrsError::Encoding(format!(
                            "Unexpected nested XmlFragment inside container {kdoc_type} node"
                        )));
                    }
                }
            }
        }
        node.insert("content".to_string(), Value::Array(children));
    } else if elem.len(txn) > 0 {
        return Err(YrsError::Encoding(format!(
            "Unexpected child nodes inside leaf {kdoc_type} node"
        )));
    }

    Ok(Value::Object(node))
}

fn read_xml_text_runs<T: ReadTxn>(
    txn: &T,
    xt: &XmlTextRef,
    out: &mut Vec<Value>,
) -> Result<(), YrsError> {
    let diffs: Vec<Diff<YChange>> = xt.diff(txn, YChange::identity);
    for diff in diffs {
        let Out::Any(Any::String(s)) = diff.insert else {
            return Err(YrsError::Encoding(
                "Unexpected non-text embed inside XmlText".to_string(),
            ));
        };
        if s.is_empty() {
            continue;
        }
        let mut text_node = Map::new();
        text_node.insert("type".to_string(), Value::String("text".to_string()));
        text_node.insert("text".to_string(), Value::String(s.to_string()));
        if let Some(raw_attrs) = diff.attributes {
            let marks = normalize_marks(raw_attrs.as_ref())?;
            if !marks.is_empty() {
                text_node.insert("marks".to_string(), Value::Array(marks));
            }
        }
        out.push(Value::Object(text_node));
    }
    Ok(())
}

fn normalize_marks(raw_attrs: &Attrs) -> Result<Vec<Value>, YrsError> {
    let mut sorted_entries: Vec<(&str, &Any)> =
        raw_attrs.iter().map(|(k, v)| (k.as_ref(), v)).collect();
    sorted_entries.sort_unstable_by(|a, b| a.0.cmp(b.0));

    let mut by_type: BTreeMap<String, Option<Map<String, Value>>> = BTreeMap::new();
    for (raw_key_str, any_val) in sorted_entries {
        if raw_key_str == "ychange" || matches!(any_val, Any::Null | Any::Undefined) {
            continue;
        }
        let mark_type = strip_mark_hash_suffix(raw_key_str);
        if !is_known_mark(mark_type) {
            return Err(YrsError::Encoding(format!(
                "Unsupported mark type: {mark_type}"
            )));
        }
        if is_attrless_mark(mark_type) {
            by_type.insert(mark_type.to_string(), None);
            continue;
        }
        let raw_map = match any_val {
            Any::Map(m) => {
                let mut sorted: BTreeMap<&str, &Any> = BTreeMap::new();
                for (k, v) in m.iter() {
                    sorted.insert(k.as_str(), v);
                }
                let mut obj = Map::new();
                for (k, v) in sorted {
                    if let Some(jv) = any_to_json_strict(v)?
                        && !jv.is_null()
                    {
                        obj.insert(k.to_string(), jv);
                    }
                }
                obj
            }
            _ => Map::new(),
        };

        match mark_type {
            "textStyle" => {
                if !raw_map.is_empty() {
                    by_type.insert(mark_type.to_string(), Some(raw_map));
                }
            }
            "highlight" => {
                let mut cleaned = raw_map;
                if is_exact_num(&cleaned, "opacity", 100.0) {
                    cleaned.remove("opacity");
                }
                if cleaned.is_empty() {
                    by_type.insert(mark_type.to_string(), None);
                } else {
                    by_type.insert(mark_type.to_string(), Some(cleaned));
                }
            }
            "documentLink" | "link" => {
                by_type.insert(mark_type.to_string(), Some(raw_map));
            }
            _ => {}
        }
    }

    let mut marks = Vec::with_capacity(by_type.len());
    for (mark_type, attrs_opt) in by_type {
        let mut obj = Map::new();
        obj.insert("type".to_string(), Value::String(mark_type));
        if let Some(attrs) = attrs_opt {
            obj.insert("attrs".to_string(), Value::Object(attrs));
        }
        marks.push(Value::Object(obj));
    }
    Ok(marks)
}

fn coalesce_text_runs(children: &mut Vec<Value>) {
    if children.len() < 2 {
        return;
    }
    let mut merged: Vec<Value> = Vec::with_capacity(children.len());
    for item in children.drain(..) {
        let can_merge = match (merged.last(), &item) {
            (Some(Value::Object(prev)), Value::Object(curr))
                if prev.get("type").and_then(Value::as_str) == Some("text")
                    && curr.get("type").and_then(Value::as_str) == Some("text") =>
            {
                prev.get("marks") == curr.get("marks")
            }
            _ => false,
        };
        if can_merge {
            let add_text = item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(Value::Object(prev)) = merged.last_mut()
                && let Some(Value::String(s)) = prev.get_mut("text")
            {
                s.push_str(&add_text);
            }
        } else {
            merged.push(item);
        }
    }
    *children = merged;
}

fn is_exact_num(attrs: &Map<String, Value>, key: &str, target: f64) -> bool {
    attrs
        .get(key)
        .and_then(Value::as_f64)
        .is_some_and(|n| n == target)
}

fn is_unset_or_partial_colwidth(val: &Value) -> bool {
    let Some(arr) = val.as_array() else {
        return true;
    };
    if arr.is_empty() {
        return true;
    }
    arr.iter().any(|entry| match entry.as_f64() {
        Some(n) => !n.is_finite() || n <= 0.0 || n.fract() != 0.0,
        None => true,
    })
}

/// Applies runtime default stripping and schema default backfilling matching
/// `packages/kdoc-editor/src/core/extensions/serialization.ts`.
fn normalize_node_attrs(kdoc_type: &str, attrs: &mut Map<String, Value>) {
    match kdoc_type {
        "tableCell" | "tableHeader" => {
            if is_exact_num(attrs, "colspan", 1.0) {
                attrs.remove("colspan");
            }
            if is_exact_num(attrs, "rowspan", 1.0) {
                attrs.remove("rowspan");
            }
            if attrs.get("colwidth").is_some_and(is_unset_or_partial_colwidth) {
                attrs.remove("colwidth");
            }
            if is_exact_num(attrs, "backgroundOpacity", 100.0) {
                attrs.remove("backgroundOpacity");
            }
            if is_exact_num(attrs, "borderOpacity", 100.0) {
                attrs.remove("borderOpacity");
            }
        }
        "table" => {
            if is_exact_num(attrs, "borderOpacity", 100.0) {
                attrs.remove("borderOpacity");
            }
        }
        "paragraph" => {
            if is_exact_num(attrs, "indent", 0.0) {
                attrs.remove("indent");
            }
        }
        "heading" => {
            if is_exact_num(attrs, "indent", 0.0) {
                attrs.remove("indent");
            }
            let numbering_true = attrs.get("numbering").and_then(Value::as_bool) == Some(true);
            if !numbering_true {
                attrs.remove("numbering");
                attrs.remove("numberingStart");
            }
            attrs
                .entry("level".to_string())
                .or_insert_with(|| Value::Number(JsonNumber::from(2)));
        }
        "orderedList" => {
            attrs
                .entry("start".to_string())
                .or_insert_with(|| Value::Number(JsonNumber::from(1)));
        }
        "taskItem" => {
            attrs
                .entry("checked".to_string())
                .or_insert(Value::Bool(false));
        }
        "callout" => {
            attrs
                .entry("kind".to_string())
                .or_insert_with(|| Value::String("info".to_string()));
        }
        "tab" => {
            attrs
                .entry("label".to_string())
                .or_insert_with(|| Value::String("标签".to_string()));
        }
        "details" => {
            attrs
                .entry("summary".to_string())
                .or_insert_with(|| Value::String("详情".to_string()));
        }
        "mathBlock" => {
            if !attrs.get("latex").is_some_and(Value::is_string) {
                attrs.insert("latex".to_string(), Value::String(String::new()));
            }
        }
        "inlineMath" => {
            if !attrs.get("latex").is_some_and(Value::is_string) {
                attrs.insert("latex".to_string(), Value::String(String::new()));
            }
        }
        "mermaidBlock" => {
            if !attrs.get("code").is_some_and(Value::is_string) {
                attrs.insert("code".to_string(), Value::String(String::new()));
            }
        }
        "drawingBlock" => {
            if attrs.get("title").and_then(Value::as_str) == Some("") {
                attrs.remove("title");
            }
            attrs
                .entry("version".to_string())
                .or_insert_with(|| Value::Number(JsonNumber::from(1)));
        }
        "codeBlock" => {
            if attrs.get("language").and_then(Value::as_str) == Some("") {
                attrs.remove("language");
            }
            if attrs.get("wrap").and_then(Value::as_bool) == Some(false) {
                attrs.remove("wrap");
            }
            if attrs
                .get("title")
                .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
            {
                attrs.remove("title");
            }
            if attrs.get("collapsed").and_then(Value::as_bool) == Some(false) {
                attrs.remove("collapsed");
            }
            if let Some(h) = attrs.get("height") {
                let valid_height = h.as_i64().is_some_and(|n| (80..=2000).contains(&n));
                if !valid_height {
                    attrs.remove("height");
                }
            }
            if attrs.get("showLineNumbers").and_then(Value::as_bool) == Some(false) {
                attrs.remove("showLineNumbers");
            }
            if attrs
                .get("highlightLines")
                .is_some_and(|v| v.as_array().is_some_and(Vec::is_empty))
            {
                attrs.remove("highlightLines");
            }
        }
        _ => {}
    }
}

/// Encodes the full state of `doc` as a Yjs v1 update.
pub fn encode_state_as_update_v1(doc: &Doc) -> Vec<u8> {
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// Encodes the current state vector of `doc` in Yjs v1 wire format.
pub fn encode_state_vector(doc: &Doc) -> Vec<u8> {
    doc.transact().state_vector().encode_v1()
}

/// Encodes the v1 differential update between `remote_sv` and `doc`.
pub fn encode_diff_v1(doc: &Doc, remote_sv: &[u8]) -> Result<Vec<u8>, YrsError> {
    let sv = StateVector::decode_v1(remote_sv)
        .map_err(|e| YrsError::WireDecode(format!("state vector: {e}")))?;
    Ok(doc.transact().encode_diff_v1(&sv))
}

/// Applies a Yjs v1 update payload to `doc`.
pub fn apply_update_v1(doc: &Doc, update: &[u8]) -> Result<(), YrsError> {
    let decoded =
        Update::decode_v1(update).map_err(|e| YrsError::WireDecode(format!("update v1: {e}")))?;
    doc.transact_mut()
        .apply_update(decoded)
        .map_err(|e| YrsError::WireDecode(format!("apply update: {e}")))
}
