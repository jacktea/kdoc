//! Noise normalization and canonical section signatures mirroring
//! `transfer/docxroundtrip/normalize.go`.

use std::collections::HashMap;

use kdoc_transfer::{ImageRasterizer, block_readable_text, canonical_block_signature_value};
use serde_json::{Value, json};

use super::fingerprint::match_asset_fingerprint;
use super::model::AssetFingerprint;

#[derive(Debug, Clone, Default)]
pub struct NormalizeOptions {
    pub readonly_markers: Vec<String>,
    pub req_nesting_level: i32,
    pub asset_dims_by_id: HashMap<String, [i32; 2]>,
}

/// Restores original `assetId` values for visually unchanged embedded images.
pub fn restore_image_asset_ids(
    blocks: &mut [Value],
    image_bytes: &HashMap<String, Vec<u8>>,
    known: &HashMap<String, AssetFingerprint>,
    rasterizer: Option<&dyn ImageRasterizer>,
) -> usize {
    if blocks.is_empty() || image_bytes.is_empty() || known.is_empty() {
        return 0;
    }
    let mut cache: HashMap<String, String> = HashMap::new();
    let mut restored = 0usize;

    fn walk(
        nodes: &mut [Value],
        image_bytes: &HashMap<String, Vec<u8>>,
        known: &HashMap<String, AssetFingerprint>,
        rasterizer: Option<&dyn ImageRasterizer>,
        cache: &mut HashMap<String, String>,
        restored: &mut usize,
    ) {
        for raw in nodes {
            let Some(obj) = raw.as_object_mut() else {
                continue;
            };
            let typ = obj
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if (typ == "image" || typ == "attachment")
                && let Some(attrs) = obj.get_mut("attrs").and_then(Value::as_object_mut)
                && let Some(aid) = attrs
                    .get("assetId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            {
                if let Some(mapped) = cache.get(&aid) {
                    if !mapped.is_empty() {
                        attrs.insert("assetId".to_string(), Value::String(mapped.clone()));
                        *restored += 1;
                    }
                } else if let Some(data) = image_bytes.get(&aid).filter(|b| !b.is_empty()) {
                    if let Some((orig_id, _method)) =
                        match_asset_fingerprint(data, "", known, rasterizer)
                    {
                        cache.insert(aid, orig_id.clone());
                        attrs.insert("assetId".to_string(), Value::String(orig_id));
                        *restored += 1;
                    } else {
                        cache.insert(aid, String::new());
                    }
                }
            }
            if let Some(children) = obj.get_mut("content").and_then(Value::as_array_mut) {
                walk(children, image_bytes, known, rasterizer, cache, restored);
            }
        }
    }

    walk(
        blocks,
        image_bytes,
        known,
        rasterizer,
        &mut cache,
        &mut restored,
    );
    restored
}

/// Returns a cloned, noise-normalized section node suitable for canonical comparison.
/// Code blocks preserve indentation, newlines, and non-breaking spaces verbatim.
pub fn normalize_section_for_compare(sec: Option<&Value>, opts: &NormalizeOptions) -> Option<Value> {
    let mut cloned = sec?.clone();
    let Some(obj) = cloned.as_object_mut() else {
        return Some(cloned);
    };
    let trimmed_markers: Vec<&str> = opts
        .readonly_markers
        .iter()
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
        .collect();

    match obj.get_mut("content").and_then(Value::as_array_mut) {
        Some(children) => {
            children.retain_mut(|blk| {
                if blk.is_object() {
                    normalize_block_in_place(blk, opts, &trimmed_markers, true);
                    true
                } else {
                    false
                }
            });
            collapse_empty_paragraphs(children);
            if children.is_empty() {
                children.push(empty_paragraph_node("blk-norm-empty"));
            }
        }
        None => {
            obj.insert(
                "content".to_string(),
                Value::Array(vec![empty_paragraph_node("blk-norm-empty")]),
            );
        }
    }
    Some(cloned)
}

/// Strips exported non-locking soft read-only hints from text.
pub fn strip_readonly_markers(text: &str, markers: &[String]) -> String {
    let mut out = normalize_line_endings(text);
    for m in markers {
        let trimmed = m.trim();
        if !trimmed.is_empty() {
            out = out.replace(trimmed, "");
        }
    }
    out.replace('\u{00A0}', " ").trim().to_string()
}

/// Canonical signature of a section's normalized child blocks.
pub fn canonical_section_content_signature(sec: Option<&Value>, opts: &NormalizeOptions) -> String {
    let Some(norm) = normalize_section_for_compare(sec, opts) else {
        return String::new();
    };
    let sigs: Vec<String> = norm
        .get("content")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|v| v.is_object())
                .map(canonical_block_signature_value)
                .collect()
        })
        .unwrap_or_default();
    serde_json::to_string(&sigs).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    CodeBlock,
    ParagraphOrHeading,
    Image,
    Other,
}

fn classify_block_kind(typ: &str) -> BlockKind {
    match typ {
        "codeBlock" => BlockKind::CodeBlock,
        "paragraph" | "heading" => BlockKind::ParagraphOrHeading,
        "image" => BlockKind::Image,
        _ => BlockKind::Other,
    }
}

fn normalize_block_in_place(
    blk: &mut Value,
    opts: &NormalizeOptions,
    trimmed_markers: &[&str],
    is_top_child: bool,
) {
    let Some(obj) = blk.as_object_mut() else {
        return;
    };
    let kind = classify_block_kind(obj.get("type").and_then(Value::as_str).unwrap_or(""));
    if kind == BlockKind::CodeBlock {
        if let Some(ch) = obj.get_mut("content").and_then(Value::as_array_mut) {
            for raw in ch {
                if let Some(m) = raw.as_object_mut()
                    && m.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(Value::String(s)) = m.get_mut("text")
                {
                    normalize_line_endings_in_place(s);
                }
            }
        }
        return;
    }

    let mut drop_attrs = false;
    if let Some(attrs) = obj.get_mut("attrs").and_then(Value::as_object_mut) {
        if is_top_child && opts.req_nesting_level > 0 && kind == BlockKind::ParagraphOrHeading {
            let ind = int_val(attrs.get("indent"));
            if ind > 0 {
                let next = ind - opts.req_nesting_level;
                if next <= 0 {
                    attrs.remove("indent");
                } else {
                    attrs.insert("indent".to_string(), json!(next));
                }
            }
        }
        if kind == BlockKind::Image
            && !opts.asset_dims_by_id.is_empty()
            && let Some(aid) = attrs.get("assetId").and_then(Value::as_str)
            && let Some(&[dw, dh]) = opts.asset_dims_by_id.get(aid)
            && dw > 0
            && dh > 0
        {
            let w = int_val(attrs.get("width"));
            let h = int_val(attrs.get("height"));
            if w > 0 && h > 0 && (w - dw).abs() <= 2 && (h - dh).abs() <= 2 {
                attrs.remove("width");
                attrs.remove("height");
            }
        }
        if attrs.is_empty() {
            drop_attrs = true;
        }
    }
    if drop_attrs {
        obj.remove("attrs");
    }

    if let Some(children) = obj.get_mut("content").and_then(Value::as_array_mut) {
        if kind == BlockKind::ParagraphOrHeading {
            normalize_inline_runs_in_place(children, trimmed_markers);
        } else {
            children.retain_mut(|c| {
                if c.is_object() {
                    normalize_block_in_place(c, opts, trimmed_markers, false);
                    true
                } else {
                    false
                }
            });
        }
    }
}

fn normalize_inline_runs_in_place(runs: &mut Vec<Value>, trimmed_markers: &[&str]) {
    runs.retain_mut(|item| {
        let Some(m) = item.as_object_mut() else {
            return false;
        };
        if m.get("type").and_then(Value::as_str) != Some("text") {
            return true;
        }
        let Some(Value::String(s)) = m.get_mut("text") else {
            return false;
        };
        normalize_line_endings_in_place(s);
        if s.contains('\u{00A0}') {
            *s = s.replace('\u{00A0}', " ");
        }
        for &mk in trimmed_markers {
            if s.contains(mk) {
                *s = s.replace(mk, "");
            }
        }
        !s.is_empty()
    });

    if let Some(first) = runs.first_mut().and_then(Value::as_object_mut)
        && first.get("type").and_then(Value::as_str) == Some("text")
        && let Some(Value::String(s)) = first.get_mut("text")
    {
        let trimmed = s.trim_start_matches([' ', '\t', '\n']);
        let lead = s.len() - trimmed.len();
        if lead > 0 {
            s.drain(..lead);
        }
    }
    if let Some(last) = runs.last_mut().and_then(Value::as_object_mut)
        && last.get("type").and_then(Value::as_str) == Some("text")
        && let Some(Value::String(s)) = last.get_mut("text")
    {
        let new_len = s.trim_end_matches([' ', '\t', '\n']).len();
        if new_len < s.len() {
            s.truncate(new_len);
        }
    }

    runs.retain(|item| {
        !(item.get("type").and_then(Value::as_str) == Some("text")
            && item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .is_empty())
    });
}

fn collapse_empty_paragraphs(blocks: &mut Vec<Value>) {
    let mut prev_empty = false;
    blocks.retain(|blk| {
        let empty = is_empty_paragraph_block(blk);
        if empty && prev_empty {
            return false;
        }
        prev_empty = empty;
        true
    });
    if blocks.len() <= 1 {
        return;
    }
    let mut start = 0usize;
    let mut end = blocks.len();
    while end - start > 1 && is_empty_paragraph_block(&blocks[start]) {
        start += 1;
    }
    while end - start > 1 && is_empty_paragraph_block(&blocks[end - 1]) {
        end -= 1;
    }
    if end < blocks.len() {
        blocks.truncate(end);
    }
    if start > 0 {
        blocks.drain(..start);
    }
}

fn is_empty_paragraph_block(blk: &Value) -> bool {
    if blk.get("type").and_then(Value::as_str) != Some("paragraph") {
        return false;
    }
    let Some(children) = blk.get("content").and_then(Value::as_array) else {
        return true;
    };
    for raw in children {
        let Some(m) = raw.as_object() else {
            continue;
        };
        if m.get("type").and_then(Value::as_str) != Some("text") {
            return false;
        }
        if !m
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .is_empty()
        {
            return false;
        }
    }
    true
}

fn normalize_line_endings_in_place(s: &mut String) {
    if !s.as_bytes().contains(&b'\r') {
        return;
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if start < i {
                out.push_str(&s[start..i]);
            }
            out.push('\n');
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        out.push_str(&s[start..]);
    }
    *s = out;
}

pub(crate) fn normalize_line_endings(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn empty_paragraph_node(id: &str) -> Value {
    json!({
        "type": "paragraph",
        "id": id,
        "content": []
    })
}

pub(crate) fn int_val(v: Option<&Value>) -> i32 {
    let Some(v) = v else { return 0 };
    if let Some(i) = v.as_i64() {
        i as i32
    } else if let Some(u) = v.as_u64() {
        u as i32
    } else if let Some(f) = v.as_f64() {
        f as i32
    } else {
        0
    }
}

pub(crate) fn block_plain_text(blk: &Value) -> String {
    blk.as_object()
        .map(|m| block_readable_text(m).trim().to_string())
        .unwrap_or_default()
}

pub(crate) fn section_plain_text(sec: Option<&Value>) -> String {
    let Some(children) = sec.and_then(|s| s.get("content")).and_then(Value::as_array) else {
        return String::new();
    };
    let mut parts = Vec::with_capacity(children.len());
    for raw in children {
        if raw.is_object() {
            let txt = block_plain_text(raw);
            if !txt.is_empty() {
                parts.push(txt);
            }
        }
    }
    parts.join("\n")
}

pub(crate) fn asset_natural_dims(
    fps: &HashMap<String, AssetFingerprint>,
) -> HashMap<String, [i32; 2]> {
    let mut out = HashMap::new();
    for (id, fp) in fps {
        if fp.width > 0 && fp.height > 0 {
            out.insert(id.clone(), [fp.width, fp.height]);
        }
    }
    out
}

pub(crate) fn normalize_comment_dedupe_text(s: &str) -> String {
    let norm = normalize_line_endings(s).replace('\u{00A0}', " ");
    norm.split_whitespace().collect::<Vec<_>>().join(" ")
}
