//! Bidirectional KDoc V1 <-> `yrs::XmlFragment` wire codec aligned with
//! `y-prosemirror@1.3.7`, `yjs@13.6.33`, `packages/kdoc-collab/src/docCodec.ts`,
//! and `packages/kdoc-editor/src/core/extensions/serialization.ts`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use kdoc_core::{Validator, Verdict};
use serde_json::{Map, Number as JsonNumber, Value};
use yrs::types::text::{Diff, YChange};
use yrs::types::Attrs;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, ClientID, Doc, GetString, In, OffsetKind, Options, Out, ReadTxn, StateVector, Text,
    Transact, Update, WriteTxn, Xml, XmlElementPrelim, XmlElementRef, XmlFragment, XmlFragmentRef,
    XmlOut, XmlTextPrelim, XmlTextRef,
};

use crate::YrsError;
use crate::schema::{
    is_attrless_mark, is_inline_atom, is_known_mark, kdoc_type_to_yxml_tag, node_spec,
    strip_mark_hash_suffix, yxml_tag_to_kdoc_type,
};

const MAX_SAFE_INT_F64: f64 = 9_007_199_254_740_991.0;

/// Constructs a `yrs::Doc` configured with `OffsetKind::Utf16` to match Yjs/JS UTF-16 offsets.
pub fn new_kdoc_doc(client_id: Option<u64>) -> Doc {
    let mut opts = match client_id {
        Some(id) => Options::with_client_id(ClientID::new(id)),
        None => Options::default(),
    };
    opts.offset_kind = OffsetKind::Utf16;
    Doc::with_options(opts)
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

/// Converts a `yrs::Any` value to JSON.
/// Returns `None` for `Any::Undefined` at object/attribute boundaries;
/// safe-integer floats are converted losslessly back to JSON integers.
pub fn any_to_json(any: &Any) -> Option<Value> {
    match any {
        Any::Undefined => None,
        Any::Null => Some(Value::Null),
        Any::Bool(b) => Some(Value::Bool(*b)),
        Any::BigInt(i) => Some(Value::Number(JsonNumber::from(*i))),
        Any::Number(f) => {
            if !f.is_finite() {
                return None;
            }
            if f.fract() == 0.0 && (-MAX_SAFE_INT_F64..=MAX_SAFE_INT_F64).contains(f) {
                Some(Value::Number(JsonNumber::from(*f as i64)))
            } else {
                JsonNumber::from_f64(*f).map(Value::Number)
            }
        }
        Any::String(s) => Some(Value::String(s.to_string())),
        Any::Array(arr) => {
            let items: Vec<Value> = arr
                .iter()
                .map(|item| any_to_json(item).unwrap_or(Value::Null))
                .collect();
            Some(Value::Array(items))
        }
        Any::Map(map) => {
            let mut sorted: BTreeMap<&str, &Any> = BTreeMap::new();
            for (k, v) in map.iter() {
                sorted.insert(k.as_str(), v);
            }
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                if let Some(jv) = any_to_json(v) {
                    out.insert(k.to_string(), jv);
                }
            }
            Some(Value::Object(out))
        }
        Any::Buffer(_) => None,
    }
}

fn out_to_json(out: &Out) -> Option<Value> {
    match out {
        Out::Any(any) => any_to_json(any),
        _ => None,
    }
}

fn validate_kdoc_value(kdoc_doc: &Value) -> Result<(), YrsError> {
    let result = Validator::formal().validate(kdoc_doc);
    if result.verdict != Verdict::Valid {
        return Err(YrsError::InvalidKdoc(result.issues));
    }
    Ok(())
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

    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    if fragment.len(&txn) > 0 {
        return Ok(false);
    }
    for node in content {
        write_block_node(&mut txn, &fragment, node)?;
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

    let mut txn = doc.transact_mut();
    let fragment = txn.get_or_insert_xml_fragment(fragment_name);
    let existing = fragment.len(&txn);
    if existing > 0 {
        fragment.remove_range(&mut txn, 0, existing);
    }
    for node in content {
        write_block_node(&mut txn, &fragment, node)?;
    }
    Ok(())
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
    txn: &mut yrs::TransactionMut<'_>,
    parent: &P,
    node: &Value,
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

    // XmlElementPrelim.attributes only accepts String values, so push empty first
    // and insert typed Any attributes directly on the integrated XmlElementRef.
    let elem = parent.push_back(txn, XmlElementPrelim::empty(yxml_tag));
    let id = obj.get("id").and_then(Value::as_str);
    let attrs = obj.get("attrs").and_then(Value::as_object);
    write_element_attrs(txn, &elem, id, attrs);

    if let Some(children) = obj.get("content").and_then(Value::as_array) {
        if spec.is_textblock {
            write_textblock_children(txn, &elem, children)?;
        } else {
            for child in children {
                write_block_node(txn, &elem, child)?;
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

/// Reads and normalizes a `Y.XmlFragment` into KDoc V1 JSON without running the formal validator.
/// Useful for diagnostics or pre-healing inspection.
pub fn read_raw_kdoc_from_fragment(doc: &Doc, fragment_name: &str) -> Result<Value, YrsError> {
    let txn = doc.transact();
    let Some(fragment) = txn.get_xml_fragment(fragment_name) else {
        let mut root = Map::new();
        root.insert("schema".to_string(), Value::String("kdoc".to_string()));
        root.insert("version".to_string(), Value::Number(JsonNumber::from(1)));
        root.insert("type".to_string(), Value::String("document".to_string()));
        root.insert("content".to_string(), Value::Array(Vec::new()));
        return Ok(Value::Object(root));
    };
    read_fragment_with_txn(&txn, &fragment)
}

/// Reads a `Y.XmlFragment` into KDoc V1 JSON and runs strict Fail-Closed validation.
pub fn read_kdoc_from_fragment(doc: &Doc, fragment_name: &str) -> Result<Value, YrsError> {
    let value = read_raw_kdoc_from_fragment(doc, fragment_name)?;
    validate_kdoc_value(&value)?;
    Ok(value)
}

fn read_fragment_with_txn<T: ReadTxn>(
    txn: &T,
    fragment: &XmlFragmentRef,
) -> Result<Value, YrsError> {
    let mut content = Vec::new();
    for child in fragment.children(txn) {
        match child {
            XmlOut::Element(elem) => content.push(read_element(txn, &elem)?),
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

fn read_element<T: ReadTxn>(txn: &T, elem: &XmlElementRef) -> Result<Value, YrsError> {
    let raw_tag = elem.tag().as_ref();
    let kdoc_type = yxml_tag_to_kdoc_type(raw_tag).ok_or_else(|| {
        YrsError::Encoding(format!("Unsupported Y.XmlElement tag: {raw_tag}"))
    })?;
    let spec = node_spec(kdoc_type).unwrap();

    // Collect attributes deterministically (skipping ychange & undefined; preserving image altText: null).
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
            if let Some(jv) = out_to_json(&out)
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
            // Preserve explicit `altText: null` on `image` so Fail-Closed validation catches it.
            if kdoc_type == "image" && key == "altText" {
                attrs.insert(key, Value::Null);
            }
            continue;
        }
        if let Some(jv) = out_to_json(&out) {
            attrs.insert(key, jv);
        }
    }

    normalize_node_attrs(kdoc_type, &mut attrs);

    let mut node = Map::new();
    node.insert("type".to_string(), Value::String(kdoc_type.to_string()));
    if let Some(id) = id_val {
        node.insert("id".to_string(), id);
    }
    if spec.attrs && (!attrs.is_empty() || spec.attrs_required) {
        node.insert("attrs".to_string(), Value::Object(attrs));
    }

    if spec.content {
        let mut children = Vec::new();
        if spec.is_textblock {
            for child in elem.children(txn) {
                match child {
                    XmlOut::Text(xt) => {
                        read_xml_text_runs(txn, &xt, &mut children);
                    }
                    XmlOut::Element(child_el) => {
                        children.push(read_element(txn, &child_el)?);
                    }
                    XmlOut::Fragment(_) => {}
                }
            }
            coalesce_text_runs(&mut children);
        } else {
            for child in elem.children(txn) {
                if let XmlOut::Element(child_el) = child {
                    children.push(read_element(txn, &child_el)?);
                }
            }
        }
        node.insert("content".to_string(), Value::Array(children));
    }

    Ok(Value::Object(node))
}

fn read_xml_text_runs<T: ReadTxn>(txn: &T, xt: &XmlTextRef, out: &mut Vec<Value>) {
    let diffs: Vec<Diff<YChange>> = xt.diff(txn, YChange::identity);
    for diff in diffs {
        let Out::Any(Any::String(s)) = diff.insert else {
            continue;
        };
        if s.is_empty() {
            continue;
        }
        let mut text_node = Map::new();
        text_node.insert("type".to_string(), Value::String("text".to_string()));
        text_node.insert("text".to_string(), Value::String(s.to_string()));
        if let Some(raw_attrs) = diff.attributes {
            let marks = normalize_marks(raw_attrs.as_ref());
            if !marks.is_empty() {
                text_node.insert("marks".to_string(), Value::Array(marks));
            }
        }
        out.push(Value::Object(text_node));
    }
}

fn normalize_marks(raw_attrs: &Attrs) -> Vec<Value> {
    let mut by_type: BTreeMap<String, Option<Map<String, Value>>> = BTreeMap::new();
    for (raw_key, any_val) in raw_attrs {
        let raw_key_str = raw_key.as_ref();
        if raw_key_str == "ychange" || matches!(any_val, Any::Null | Any::Undefined) {
            continue;
        }
        let mark_type = strip_mark_hash_suffix(raw_key_str);
        if !is_known_mark(mark_type) {
            continue;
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
                    if let Some(jv) = any_to_json(v)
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
    marks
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
                let valid_height = h
                    .as_i64()
                    .is_some_and(|n| (80..=2000).contains(&n));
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
    let decoded = Update::decode_v1(update)
        .map_err(|e| YrsError::WireDecode(format!("update v1: {e}")))?;
    doc.transact_mut()
        .apply_update(decoded)
        .map_err(|e| YrsError::WireDecode(format!("apply update: {e}")))
}
