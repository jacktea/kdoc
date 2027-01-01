//! Canonical KDoc block signature, bigram Dice similarity, Fenwick-tree LIS,
//! and 4-stage Block ID inheritance mirroring `transfer/id_inherit.go`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Map, Number, Value};

use crate::import_model::{BlockIdAllocator, is_valid_kdoc_hex6, is_valid_kdoc_id};

const INHERIT_SIMILARITY_THRESHOLD: f64 = 0.45;
const INHERIT_SIMILARITY_WINDOW: isize = 8;
const INHERIT_MAX_LCS_CELLS: usize = 250_000;

/// Matched `(left, right)` index pair with optional similarity metadata.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IndexPair {
    pub left: usize,
    pub right: usize,
    pub score: f64,
    pub dist: usize,
}

/// Configuration for `inherit_block_ids_with_options`.
#[derive(Debug, Clone, Default)]
pub struct InheritBlockIdOptions {
    /// Maps a top-level imported child index to an existing child block ID
    /// (e.g., from `_df_b_*` OOXML bookmarks).
    pub pinned_right_to_left_id: HashMap<usize, String>,
    /// IDs used elsewhere in the host document so newly minted IDs never collide.
    pub external_used_ids: HashSet<String>,
    /// Pairs remaining compatible unmatched blocks in order inside skeleton gaps.
    pub positional_fallback: bool,
}

fn is_container_type(t: &str) -> bool {
    matches!(
        t,
        "section"
            | "blockquote"
            | "callout"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "listItem"
            | "taskItem"
            | "table"
            | "tableRow"
            | "tableCell"
            | "tableHeader"
            | "steps"
            | "step"
            | "tabs"
            | "tab"
            | "columns"
            | "column"
            | "details"
    )
}

fn is_inline_host_type(t: &str) -> bool {
    matches!(t, "paragraph" | "heading" | "codeBlock")
}

fn is_opacity_attr(k: &str) -> bool {
    matches!(k, "opacity" | "backgroundOpacity" | "borderOpacity")
}

fn is_hex_color_attr(k: &str) -> bool {
    matches!(k, "color" | "backgroundColor" | "borderColor")
}

fn is_compatible_text_type(t: &str) -> bool {
    matches!(t, "paragraph" | "heading" | "blockquote")
}

fn canonical_block_type(node: &Map<String, Value>) -> &str {
    match node.get("type").and_then(Value::as_str).unwrap_or("") {
        "horizontalRule" => "divider",
        other => other,
    }
}

fn inherit_types_compatible(l_type: &str, r_type: &str) -> bool {
    if l_type.is_empty() || r_type.is_empty() {
        return false;
    }
    if l_type == r_type {
        return l_type != "divider";
    }
    is_compatible_text_type(l_type) && is_compatible_text_type(r_type)
}

fn inherit_image_asset_id(node: &Map<String, Value>) -> &str {
    node.get("attrs")
        .and_then(Value::as_object)
        .and_then(|a| a.get("assetId"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Returns the canonical content signature of a KDoc block (matches Go
/// `transfer.CanonicalBlockSignature` byte-for-byte including HTML escaping
/// and Go `encoding/json` float formatting).
pub fn canonical_block_signature(node: &Map<String, Value>) -> String {
    let mut enc = CanonicalEncoder::with_capacity(256);
    enc.write_node_map(node);
    enc.buf
}

/// Convenience wrapper accepting `&Value`.
pub fn canonical_block_signature_value(node: &Value) -> String {
    match node.as_object() {
        Some(obj) => canonical_block_signature(obj),
        None => String::new(),
    }
}

/// Returns a canonicalized clone of `value` using the shared normalization rules.
pub fn canonicalize_kdoc_node(value: &Value) -> Value {
    match value {
        Value::Array(items) => {
            let mut out: Vec<Value> = Vec::with_capacity(items.len());
            let mut prev_marks = String::new();
            let mut prev_is_text = false;
            let mut enc = CanonicalEncoder::default();
            for item in items {
                let c = canonicalize_kdoc_node(item);
                if let Value::Object(ref m) = c
                    && m.get("type").and_then(Value::as_str) == Some("text")
                {
                    let txt = m.get("text").and_then(Value::as_str).unwrap_or("");
                    if txt.is_empty() {
                        continue;
                    }
                    enc.buf.clear();
                    if let Some(marks) = m.get("marks").and_then(Value::as_array) {
                        enc.write_marks(marks);
                    }
                    if prev_is_text && enc.buf == prev_marks {
                        if let Some(Value::Object(prev)) = out.last_mut() {
                            let merged = format!(
                                "{}{txt}",
                                prev.get("text").and_then(Value::as_str).unwrap_or("")
                            );
                            prev.insert("text".to_string(), Value::String(merged));
                        }
                        continue;
                    }
                    prev_marks.clear();
                    prev_marks.push_str(&enc.buf);
                    prev_is_text = true;
                    out.push(c);
                    continue;
                }
                prev_is_text = false;
                prev_marks.clear();
                out.push(c);
            }
            Value::Array(out)
        }
        Value::Object(v) => {
            let typ = canonical_block_type(v);
            let mut out = Map::new();
            for (k, val) in v {
                if k == "id" || val.is_null() {
                    continue;
                }
                match k.as_str() {
                    "type" => {
                        out.insert("type".to_string(), Value::String(typ.to_string()));
                    }
                    "attrs" => {
                        if let Some(am) = val.as_object() {
                            let cleaned = canonicalize_attrs(typ, am);
                            if !cleaned.is_empty() {
                                out.insert("attrs".to_string(), Value::Object(cleaned));
                            }
                        }
                    }
                    "marks" if typ == "text" => {
                        if let Some(marks) = val.as_array() {
                            let cleaned = canonicalize_marks(marks);
                            if !cleaned.is_empty() {
                                out.insert("marks".to_string(), Value::Array(cleaned));
                            }
                        }
                    }
                    _ => {
                        out.insert(k.clone(), canonicalize_kdoc_node(val));
                    }
                }
            }
            if is_inline_host_type(typ)
                && !out.get("content").is_some_and(Value::is_array)
            {
                out.insert("content".to_string(), Value::Array(Vec::new()));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// Extracts whitespace-normalized readable plain text from a KDoc block.
pub fn block_readable_text(node: &Map<String, Value>) -> String {
    let mut out = String::new();
    collect_readable_text(node, &mut out);
    collapse_whitespace(&out)
}

fn collect_readable_text(node: &Map<String, Value>, out: &mut String) {
    let typ = node.get("type").and_then(Value::as_str).unwrap_or("");
    match typ {
        "text" => {
            if let Some(t) = node.get("text").and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        "hardBreak" => out.push(' '),
        "inlineMath" | "mathBlock" => {
            if let Some(l) = node
                .get("attrs")
                .and_then(Value::as_object)
                .and_then(|a| a.get("latex"))
                .and_then(Value::as_str)
            {
                out.push_str(l);
            }
        }
        "mermaidBlock" => {
            if let Some(c) = node
                .get("attrs")
                .and_then(Value::as_object)
                .and_then(|a| a.get("code"))
                .and_then(Value::as_str)
            {
                out.push_str(c);
            }
        }
        "image" => {
            if let Some(attrs) = node.get("attrs").and_then(Value::as_object) {
                if let Some(alt) = attrs.get("altText").and_then(Value::as_str) {
                    out.push_str(alt);
                }
                if let Some(aid) = attrs.get("assetId").and_then(Value::as_str) {
                    out.push(' ');
                    out.push_str(aid);
                }
            }
        }
        _ => {
            if let Some(children) = node.get("content").and_then(Value::as_array) {
                for child in children.iter().filter_map(Value::as_object) {
                    if !out.is_empty() && typ != "paragraph" && typ != "heading" {
                        out.push(' ');
                    }
                    collect_readable_text(child, out);
                }
            }
        }
    }
}

/// Computes whitespace-normalized Unicode bigram Dice similarity in `[0.0, 1.0]`.
pub fn bigram_dice_similarity(a: &str, b: &str) -> f64 {
    let na = collapse_whitespace(a);
    let nb = collapse_whitespace(b);
    if na.is_empty() && nb.is_empty() {
        return 1.0;
    }
    if na.is_empty() || nb.is_empty() {
        return 0.0;
    }
    if na == nb {
        return 1.0;
    }
    let (pa, len_a) = bigram_profile(&na);
    let (pb, len_b) = bigram_profile(&nb);
    dice_score(&pa, len_a, &pb, len_b)
}

/// Computes the strictly increasing subsequence of `(left, right)` pairs in
/// `O(N log N)` time using a Fenwick prefix-max tree.
pub fn longest_increasing_index_pairs(pairs: &[IndexPair]) -> Vec<IndexPair> {
    if pairs.len() <= 1 {
        return pairs.to_vec();
    }
    let mut sorted = pairs.to_vec();
    sorted.sort_by(|a, b| a.left.cmp(&b.left).then_with(|| b.right.cmp(&a.right)));

    let mut coords: Vec<usize> = sorted.iter().map(|p| p.right).collect();
    coords.sort_unstable();
    coords.dedup();

    #[derive(Clone, Copy)]
    struct FenwickNode {
        len: usize,
        idx: isize,
    }
    let mut tree = vec![FenwickNode { len: 0, idx: -1 }; coords.len() + 1];

    let query = |tree: &[FenwickNode], mut pos: usize| -> FenwickNode {
        let mut best = FenwickNode { len: 0, idx: -1 };
        while pos > 0 {
            let cur = tree[pos];
            if cur.len > best.len
                || (cur.len == best.len && cur.len > 0 && (best.idx == -1 || cur.idx < best.idx))
            {
                best = cur;
            }
            pos &= pos - 1;
        }
        best
    };
    let update = |tree: &mut [FenwickNode], mut pos: usize, cand: FenwickNode| {
        while pos < tree.len() {
            if cand.len > tree[pos].len {
                tree[pos] = cand;
            }
            pos += pos & (!pos + 1);
        }
    };

    let mut prev = vec![-1isize; sorted.len()];
    let mut best_len = 0usize;
    let mut best_end = -1isize;

    for (i, p) in sorted.iter().enumerate() {
        let rank = coords.binary_search(&p.right).expect("present") + 1;
        let before = query(&tree, rank - 1);
        let cur_len = before.len + 1;
        prev[i] = before.idx;
        update(
            &mut tree,
            rank,
            FenwickNode {
                len: cur_len,
                idx: i as isize,
            },
        );
        if cur_len > best_len {
            best_len = cur_len;
            best_end = i as isize;
        }
    }

    let mut out = Vec::with_capacity(best_len);
    let mut cur = best_end;
    while cur >= 0 {
        out.push(sorted[cur as usize]);
        cur = prev[cur as usize];
    }
    out.reverse();
    out
}

/// Aligns `imported_body` against `existing_body` without mutating either input.
pub fn inherit_block_ids(existing_body: &Value, imported_body: &Value) -> Value {
    inherit_block_ids_with_options(
        existing_body,
        imported_body,
        &InheritBlockIdOptions::default(),
    )
}

/// Aligns `imported_body` against `existing_body` honoring pinned anchors,
/// external reserved IDs, and gap-based positional fallback. Never mutates inputs.
pub fn inherit_block_ids_with_options(
    existing_body: &Value,
    imported_body: &Value,
    opts: &InheritBlockIdOptions,
) -> Value {
    let mut cloned = imported_body.clone();
    let Some(existing_content) = existing_body.get("content").and_then(Value::as_array) else {
        return cloned;
    };
    let Some(imported_content) = cloned.get_mut("content").and_then(Value::as_array_mut) else {
        return cloned;
    };
    if imported_content.is_empty() {
        return cloned;
    }

    let mut claimed = HashSet::new();
    let mut inherited = HashMap::new();
    if !existing_content.is_empty() {
        align_list(
            existing_content,
            imported_content,
            "",
            &mut claimed,
            &mut inherited,
            Some(&opts.pinned_right_to_left_id),
            opts.positional_fallback,
        );
    }

    let mut alloc_used = claimed;
    alloc_used.extend(opts.external_used_ids.iter().cloned());
    let mut alloc = BlockIdAllocator::with_used(alloc_used);
    assign_inherited_block_ids(imported_content, "", &inherited, &mut alloc);
    cloned
}

fn align_list(
    existing: &[Value],
    imported: &[Value],
    parent_path: &str,
    claimed: &mut HashSet<String>,
    inherited: &mut HashMap<String, String>,
    pinned_right_to_left_id: Option<&HashMap<usize, String>>,
    positional_fallback: bool,
) {
    let n_l = existing.len();
    let n_r = imported.len();
    if n_l == 0 || n_r == 0 {
        return;
    }

    let mut left_nodes: Vec<Option<&Map<String, Value>>> = Vec::with_capacity(n_l);
    let mut right_nodes: Vec<Option<&Map<String, Value>>> = Vec::with_capacity(n_r);
    let mut left_sig: Vec<String> = Vec::with_capacity(n_l);
    let mut right_sig: Vec<String> = Vec::with_capacity(n_r);
    let mut left_idx_by_id: HashMap<&str, usize> = HashMap::with_capacity(n_l);
    let mut enc = CanonicalEncoder::default();

    for (i, item) in existing.iter().enumerate() {
        if let Some(m) = item.as_object() {
            enc.buf.clear();
            enc.write_node_map(m);
            left_sig.push(enc.buf.clone());
            if let Some(eid) = m.get("id").and_then(Value::as_str)
                && !eid.is_empty()
            {
                left_idx_by_id.entry(eid).or_insert(i);
            }
            left_nodes.push(Some(m));
        } else {
            left_sig.push(String::new());
            left_nodes.push(None);
        }
    }
    for item in imported {
        if let Some(m) = item.as_object() {
            enc.buf.clear();
            enc.write_node_map(m);
            right_sig.push(enc.buf.clone());
            right_nodes.push(Some(m));
        } else {
            right_sig.push(String::new());
            right_nodes.push(None);
        }
    }

    let mut used_l = vec![false; n_l];
    let mut used_r = vec![false; n_r];
    let mut pairs: Vec<IndexPair> = Vec::new();

    // Stage 0: explicit pinned anchors.
    if let Some(pinned) = pinned_right_to_left_id
        && !pinned.is_empty()
    {
        let mut r_keys: Vec<usize> = pinned.keys().copied().collect();
        r_keys.sort_unstable();
        for r_idx in r_keys {
            if r_idx >= n_r || used_r[r_idx] || right_nodes[r_idx].is_none() {
                continue;
            }
            let target_id = pinned[&r_idx].as_str();
            if target_id.is_empty() || !is_valid_kdoc_id(target_id) || claimed.contains(target_id) {
                continue;
            }
            let Some(&l_idx) = left_idx_by_id.get(target_id) else {
                continue;
            };
            if used_l[l_idx] || left_nodes[l_idx].is_none() {
                continue;
            }
            used_l[l_idx] = true;
            used_r[r_idx] = true;
            pairs.push(IndexPair {
                left: l_idx,
                right: r_idx,
                score: 1.0,
                dist: 0,
            });
        }
    }

    // Stage A: exact canonical LCS over remaining unmatched nodes.
    let rem_l: Vec<usize> = (0..n_l)
        .filter(|&i| !used_l[i] && left_nodes[i].is_some())
        .collect();
    let rem_r: Vec<usize> = (0..n_r)
        .filter(|&j| !used_r[j] && right_nodes[j].is_some())
        .collect();
    if !rem_l.is_empty() && !rem_r.is_empty() {
        if rem_l.len().saturating_mul(rem_r.len()) <= INHERIT_MAX_LCS_CELLS {
            let cols = rem_r.len() + 1;
            let mut dp = vec![0i32; (rem_l.len() + 1) * cols];
            for i in (0..rem_l.len()).rev() {
                let row = i * cols;
                let next_row = (i + 1) * cols;
                let li = rem_l[i];
                for j in (0..rem_r.len()).rev() {
                    let rj = rem_r[j];
                    if left_sig[li] == right_sig[rj] {
                        dp[row + j] = dp[next_row + j + 1] + 1;
                    } else {
                        dp[row + j] = dp[next_row + j].max(dp[row + j + 1]);
                    }
                }
            }
            let (mut i, mut j) = (0usize, 0usize);
            while i < rem_l.len() && j < rem_r.len() {
                let li = rem_l[i];
                let rj = rem_r[j];
                if left_sig[li] == right_sig[rj] {
                    pairs.push(IndexPair {
                        left: li,
                        right: rj,
                        score: 1.0,
                        dist: 0,
                    });
                    used_l[li] = true;
                    used_r[rj] = true;
                    i += 1;
                    j += 1;
                } else if dp[(i + 1) * cols + j] >= dp[i * cols + j + 1] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
        } else {
            let mut right_buckets: HashMap<&str, Vec<usize>> = HashMap::with_capacity(rem_r.len());
            for &rj in &rem_r {
                right_buckets
                    .entry(right_sig[rj].as_str())
                    .or_default()
                    .push(rj);
            }
            let mut used_tmp = HashSet::new();
            let mut raw_matches = Vec::new();
            for &li in &rem_l {
                if let Some(bucket) = right_buckets.get(left_sig[li].as_str()) {
                    for &r_idx in bucket {
                        if used_tmp.insert(r_idx) {
                            raw_matches.push(IndexPair {
                                left: li,
                                right: r_idx,
                                score: 1.0,
                                dist: 0,
                            });
                            break;
                        }
                    }
                }
            }
            for p in longest_increasing_index_pairs(&raw_matches) {
                pairs.push(p);
                used_l[p.left] = true;
                used_r[p.right] = true;
            }
        }
    }

    // Moved unchanged exact matches (skipping divider and empty paragraph).
    let is_non_movable_exact = |node: &Map<String, Value>| -> bool {
        let t = canonical_block_type(node);
        t == "divider" || (t == "paragraph" && block_readable_text(node).is_empty())
    };
    let mut moved_buckets: HashMap<&str, Vec<usize>> = HashMap::new();
    for j in 0..n_r {
        if let Some(node) = right_nodes[j]
            && !used_r[j]
            && !is_non_movable_exact(node)
        {
            moved_buckets
                .entry(right_sig[j].as_str())
                .or_default()
                .push(j);
        }
    }
    for i in 0..n_l {
        let Some(node) = left_nodes[i] else {
            continue;
        };
        if used_l[i] || is_non_movable_exact(node) {
            continue;
        }
        if let Some(bucket) = moved_buckets.get(left_sig[i].as_str()) {
            for &r_idx in bucket {
                if !used_r[r_idx] {
                    pairs.push(IndexPair {
                        left: i,
                        right: r_idx,
                        score: 1.0,
                        dist: 0,
                    });
                    used_l[i] = true;
                    used_r[r_idx] = true;
                    break;
                }
            }
        }
    }

    // Stage B: local-window bigram Dice similarity + image assetId match.
    let skeleton = longest_increasing_index_pairs(&pairs);
    let project_right = |l_idx: usize| -> f64 {
        if skeleton.is_empty() {
            if n_l <= 1 || n_r <= 1 {
                return l_idx as f64;
            }
            return (l_idx as f64) / ((n_l - 1) as f64) * ((n_r - 1) as f64);
        }
        let mut prev_l: isize = -1;
        let mut prev_r: isize = -1;
        let mut next_l: isize = n_l as isize;
        let mut next_r: isize = n_r as isize;
        for p in &skeleton {
            if p.left < l_idx {
                prev_l = p.left as isize;
                prev_r = p.right as isize;
            } else {
                next_l = p.left as isize;
                next_r = p.right as isize;
                break;
            }
        }
        let span_l = (next_l - prev_l).max(1) as f64;
        (prev_r as f64) + ((l_idx as isize - prev_l) as f64) / span_l * ((next_r - prev_r) as f64)
    };

    let left_text: Vec<(HashMap<u64, usize>, usize)> = (0..n_l)
        .map(|i| match left_nodes[i] {
            Some(m) if !used_l[i] => bigram_profile(&block_readable_text(m)),
            _ => (HashMap::new(), 0),
        })
        .collect();
    let right_text: Vec<(HashMap<u64, usize>, usize)> = (0..n_r)
        .map(|j| match right_nodes[j] {
            Some(m) if !used_r[j] => bigram_profile(&block_readable_text(m)),
            _ => (HashMap::new(), 0),
        })
        .collect();

    let mut candidates: Vec<IndexPair> = Vec::new();
    for i in 0..n_l {
        let Some(l_node) = left_nodes[i] else {
            continue;
        };
        if used_l[i] {
            continue;
        }
        let l_type = canonical_block_type(l_node);
        let expected_r = project_right(i);
        let l_asset = inherit_image_asset_id(l_node);
        for j in 0..n_r {
            let Some(r_node) = right_nodes[j] else {
                continue;
            };
            if used_r[j] {
                continue;
            }
            // Match Go `int(expectedR - float64(j))` truncation toward zero.
            let dist = ((expected_r - (j as f64)) as isize).unsigned_abs() as isize;
            if dist > INHERIT_SIMILARITY_WINDOW {
                continue;
            }
            let r_type = canonical_block_type(r_node);
            if !inherit_types_compatible(l_type, r_type) {
                continue;
            }
            if l_type == "image" && r_type == "image" {
                let r_asset = inherit_image_asset_id(r_node);
                if !l_asset.is_empty() && l_asset == r_asset {
                    candidates.push(IndexPair {
                        left: i,
                        right: j,
                        score: 1.0,
                        dist: dist as usize,
                    });
                }
                continue;
            }
            let score = dice_score(
                &left_text[i].0,
                left_text[i].1,
                &right_text[j].0,
                right_text[j].1,
            );
            if score >= INHERIT_SIMILARITY_THRESHOLD {
                candidates.push(IndexPair {
                    left: i,
                    right: j,
                    score,
                    dist: dist as usize,
                });
            }
        }
    }

    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.dist.cmp(&b.dist))
            .then_with(|| a.left.cmp(&b.left))
            .then_with(|| a.right.cmp(&b.right))
    });
    for c in candidates {
        if used_l[c.left] || used_r[c.right] {
            continue;
        }
        used_l[c.left] = true;
        used_r[c.right] = true;
        pairs.push(c);
    }

    // Stage C: positional fallback inside skeleton gaps.
    if positional_fallback {
        let skel = longest_increasing_index_pairs(&pairs);
        let mut bounds: Vec<(isize, isize)> = Vec::with_capacity(skel.len() + 2);
        bounds.push((-1, -1));
        for p in skel {
            bounds.push((p.left as isize, p.right as isize));
        }
        bounds.push((n_l as isize, n_r as isize));
        for w in bounds.windows(2) {
            let lo_l = (w[0].0 + 1) as usize;
            let hi_l = w[1].0 as usize;
            let lo_r = (w[0].1 + 1) as usize;
            let hi_r = w[1].1 as usize;
            let gap_l: Vec<usize> = (lo_l..hi_l)
                .filter(|&i| !used_l[i] && left_nodes[i].is_some())
                .collect();
            let gap_r: Vec<usize> = (lo_r..hi_r)
                .filter(|&j| !used_r[j] && right_nodes[j].is_some())
                .collect();
            let mut ri = 0usize;
            for li in gap_l {
                let l_type = canonical_block_type(left_nodes[li].expect("checked"));
                for (k, &rj) in gap_r.iter().enumerate().skip(ri) {
                    let r_type = canonical_block_type(right_nodes[rj].expect("checked"));
                    if inherit_types_compatible(l_type, r_type) {
                        used_l[li] = true;
                        used_r[rj] = true;
                        pairs.push(IndexPair {
                            left: li,
                            right: rj,
                            score: 0.0,
                            dist: 0,
                        });
                        ri = k + 1;
                        break;
                    }
                }
            }
        }
    }

    for p in pairs {
        let Some(l_node) = left_nodes[p.left] else {
            continue;
        };
        let Some(r_node) = right_nodes[p.right] else {
            continue;
        };
        let child_path = join_inherit_path(parent_path, p.right);
        if let Some(eid) = l_node.get("id").and_then(Value::as_str)
            && is_valid_kdoc_id(eid)
            && claimed.insert(eid.to_string())
        {
            inherited.insert(child_path.clone(), eid.to_string());
        }
        let l_type = canonical_block_type(l_node);
        let r_type = canonical_block_type(r_node);
        if l_type == r_type
            && is_container_type(l_type)
            && let Some(l_children) = l_node.get("content").and_then(Value::as_array)
            && let Some(r_children) = r_node.get("content").and_then(Value::as_array)
        {
            align_list(
                l_children,
                r_children,
                &child_path,
                claimed,
                inherited,
                None,
                positional_fallback,
            );
        }
    }
}

fn assign_inherited_block_ids(
    nodes: &mut [Value],
    parent_path: &str,
    inherited: &HashMap<String, String>,
    alloc: &mut BlockIdAllocator,
) {
    for (idx, raw) in nodes.iter_mut().enumerate() {
        let Some(m) = raw.as_object_mut() else {
            continue;
        };
        let p = join_inherit_path(parent_path, idx);
        if m.get("id").is_some_and(Value::is_string) {
            let new_id = match inherited.get(&p) {
                Some(reused) if !reused.is_empty() => reused.clone(),
                _ => alloc.next_block_id(),
            };
            m.insert("id".to_string(), Value::String(new_id));
        }
        if let Some(children) = m.get_mut("content").and_then(Value::as_array_mut) {
            assign_inherited_block_ids(children, &p, inherited, alloc);
        }
    }
}

fn join_inherit_path(parent: &str, idx: usize) -> String {
    if parent.is_empty() {
        idx.to_string()
    } else {
        format!("{parent}/{idx}")
    }
}

#[derive(Default)]
struct CanonicalEncoder {
    buf: String,
}

impl CanonicalEncoder {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: String::with_capacity(cap),
        }
    }

    fn write_node_entry(&mut self, typ: &str, k: &str, val: &Value) -> bool {
        let saved_len = self.buf.len();
        if !self.buf.ends_with('{') {
            self.buf.push(',');
        }
        match k {
            "type" => {
                self.buf.push_str(r#""type":"#);
                write_json_string(&mut self.buf, typ);
            }
            "attrs" => {
                let Some(am) = val.as_object() else {
                    self.buf.truncate(saved_len);
                    return false;
                };
                self.buf.push_str(r#""attrs":"#);
                if !write_canonical_attrs(&mut self.buf, typ, am) {
                    self.buf.truncate(saved_len);
                    return false;
                }
            }
            "marks" if typ == "text" => {
                let Some(raw_marks) = val.as_array() else {
                    self.buf.truncate(saved_len);
                    return false;
                };
                self.buf.push_str(r#""marks":"#);
                let marks_start = self.buf.len();
                self.write_marks(raw_marks);
                if self.buf.len() == marks_start {
                    self.buf.truncate(saved_len);
                    return false;
                }
            }
            _ => {
                write_json_string(&mut self.buf, k);
                self.buf.push(':');
                self.write_node(val);
            }
        }
        true
    }

    fn write_node_map(&mut self, v: &Map<String, Value>) {
        let typ = canonical_block_type(v);
        let need_empty_content = is_inline_host_type(typ) && !v.get("content").is_some_and(Value::is_array);

        self.buf.push('{');
        if is_map_sorted(v) {
            let mut inserted_content = !need_empty_content;
            for (k, val) in v {
                let ks = k.as_str();
                if ks == "id" || val.is_null() {
                    continue;
                }
                if !inserted_content && ks == "content" {
                    continue;
                }
                if !inserted_content && ks > "content" {
                    if !self.buf.ends_with('{') {
                        self.buf.push(',');
                    }
                    self.buf.push_str(r#""content":[]"#);
                    inserted_content = true;
                }
                let _ = self.write_node_entry(typ, ks, val);
            }
            if !inserted_content {
                if !self.buf.ends_with('{') {
                    self.buf.push(',');
                }
                self.buf.push_str(r#""content":[]"#);
            }
            self.buf.push('}');
            return;
        }

        let mut keys: Vec<&str> = Vec::with_capacity(v.len() + usize::from(need_empty_content));
        for (k, val) in v {
            let ks = k.as_str();
            if ks == "id" || val.is_null() || (need_empty_content && ks == "content") {
                continue;
            }
            keys.push(ks);
        }
        if need_empty_content {
            keys.push("content");
        }
        keys.sort_unstable();

        for k in keys {
            if need_empty_content && k == "content" {
                if !self.buf.ends_with('{') {
                    self.buf.push(',');
                }
                self.buf.push_str(r#""content":[]"#);
                continue;
            }
            let _ = self.write_node_entry(typ, k, &v[k]);
        }
        self.buf.push('}');
    }

    fn write_node(&mut self, value: &Value) {
        match value {
            Value::Null => self.buf.push_str("null"),
            Value::Bool(b) => self.buf.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => write_json_number(&mut self.buf, n),
            Value::String(s) => write_json_string(&mut self.buf, s),
            Value::Array(items) => self.write_node_slice(items),
            Value::Object(map) => self.write_node_map(map),
        }
    }

    fn write_node_slice(&mut self, items: &[Value]) {
        self.buf.push('[');
        let mut wrote_any = false;
        let mut pending_node: Option<&Map<String, Value>> = None;
        let mut pending_text_ref: &str = "";
        let mut pending_text_buf = String::new();
        let mut pending_text_is_owned = false;
        let mut pending_marks = String::new();
        let mut tmp_marks = String::new();

        let flush = |out: &mut String,
                     wrote_any: &mut bool,
                     pending_node: &mut Option<&Map<String, Value>>,
                     pending_text_ref: &mut &str,
                     pending_text_buf: &mut String,
                     pending_text_is_owned: &mut bool,
                     pending_marks: &mut String| {
            let Some(node) = pending_node.take() else {
                return;
            };
            if *wrote_any {
                out.push(',');
            }
            let text = if *pending_text_is_owned {
                pending_text_buf.as_str()
            } else {
                *pending_text_ref
            };
            write_canonical_text_node(out, node, text, pending_marks);
            *wrote_any = true;
            *pending_text_ref = "";
            pending_text_buf.clear();
            *pending_text_is_owned = false;
            pending_marks.clear();
        };

        for item in items {
            if let Some(m) = item.as_object()
                && canonical_block_type(m) == "text"
            {
                let txt = m.get("text").and_then(Value::as_str).unwrap_or("");
                if txt.is_empty() {
                    continue;
                }
                tmp_marks.clear();
                if let Some(raw_marks) = m.get("marks").and_then(Value::as_array)
                    && !raw_marks.is_empty()
                {
                    write_canonical_marks(&mut tmp_marks, raw_marks);
                }
                if pending_node.is_some() && pending_marks == tmp_marks {
                    if !pending_text_is_owned {
                        pending_text_buf.reserve(pending_text_ref.len() + txt.len());
                        pending_text_buf.push_str(pending_text_ref);
                        pending_text_is_owned = true;
                    }
                    pending_text_buf.push_str(txt);
                    continue;
                }
                if pending_node.is_some() {
                    flush(
                        &mut self.buf,
                        &mut wrote_any,
                        &mut pending_node,
                        &mut pending_text_ref,
                        &mut pending_text_buf,
                        &mut pending_text_is_owned,
                        &mut pending_marks,
                    );
                }
                pending_node = Some(m);
                pending_text_ref = txt;
                pending_text_is_owned = false;
                std::mem::swap(&mut pending_marks, &mut tmp_marks);
                continue;
            }
            flush(
                &mut self.buf,
                &mut wrote_any,
                &mut pending_node,
                &mut pending_text_ref,
                &mut pending_text_buf,
                &mut pending_text_is_owned,
                &mut pending_marks,
            );
            if wrote_any {
                self.buf.push(',');
            }
            self.write_node(item);
            wrote_any = true;
        }
        flush(
            &mut self.buf,
            &mut wrote_any,
            &mut pending_node,
            &mut pending_text_ref,
            &mut pending_text_buf,
            &mut pending_text_is_owned,
            &mut pending_marks,
        );
        self.buf.push(']');
    }

    fn write_marks(&mut self, marks: &[Value]) {
        write_canonical_marks(&mut self.buf, marks);
    }
}

fn is_map_sorted(map: &Map<String, Value>) -> bool {
    let mut prev: Option<&str> = None;
    for k in map.keys() {
        let ks = k.as_str();
        if let Some(p) = prev
            && ks < p
        {
            return false;
        }
        prev = Some(ks);
    }
    true
}

fn write_canonical_text_node(
    out: &mut String,
    node: &Map<String, Value>,
    text: &str,
    marks_str: &str,
) {
    let has_extra = node
        .iter()
        .any(|(k, v)| k != "id" && !v.is_null() && k != "type" && k != "text" && k != "marks");
    if !has_extra {
        out.push('{');
        if !marks_str.is_empty() {
            out.push_str(r#""marks":"#);
            out.push_str(marks_str);
            out.push(',');
        }
        out.push_str(r#""text":"#);
        write_json_string(out, text);
        out.push_str(r#","type":"text"}"#);
        return;
    }

    let write_entry = |out: &mut String, k: &str, val: &Value| {
        let saved_len = out.len();
        if !out.ends_with('{') {
            out.push(',');
        }
        match k {
            "type" => out.push_str(r#""type":"text""#),
            "text" => {
                out.push_str(r#""text":"#);
                write_json_string(out, text);
            }
            "marks" => {
                out.push_str(r#""marks":"#);
                out.push_str(marks_str);
            }
            "attrs" => {
                if let Some(am) = val.as_object() {
                    out.push_str(r#""attrs":"#);
                    if !write_canonical_attrs(out, "text", am) {
                        out.truncate(saved_len);
                    }
                } else {
                    out.truncate(saved_len);
                }
            }
            _ => {
                write_json_string(out, k);
                out.push(':');
                let mut enc = CanonicalEncoder::default();
                enc.write_node(val);
                out.push_str(&enc.buf);
            }
        }
    };

    out.push('{');
    if is_map_sorted(node) {
        for (k, val) in node {
            let ks = k.as_str();
            if ks == "id" || val.is_null() || (ks == "marks" && marks_str.is_empty()) {
                continue;
            }
            write_entry(out, ks, val);
        }
    } else {
        let mut keys: Vec<&str> = node
            .iter()
            .filter(|(k, v)| {
                k.as_str() != "id" && !v.is_null() && !(k.as_str() == "marks" && marks_str.is_empty())
            })
            .map(|(k, _)| k.as_str())
            .collect();
        keys.sort_unstable();
        for k in keys {
            write_entry(out, k, &node[k]);
        }
    }
    out.push('}');
}

fn is_num_equal(v: &Value, target: i64) -> bool {
    if let Some(i) = v.as_i64() {
        i == target
    } else if let Some(u) = v.as_u64() {
        target >= 0 && u == target as u64
    } else if let Some(f) = v.as_f64() {
        f == target as f64
    } else {
        false
    }
}

fn is_default_attr(typ: &str, k: &str, v: &Value, numbering_enabled: bool) -> bool {
    if is_opacity_attr(k) && is_num_equal(v, 100) {
        return true;
    }
    match typ {
        "paragraph" => {
            (k == "align" && v.as_str() == Some("left"))
                || (k == "indent" && is_num_equal(v, 0))
        }
        "heading" => {
            (k == "align" && v.as_str() == Some("left"))
                || (k == "indent" && is_num_equal(v, 0))
                || (k == "numbering" && v.as_bool() == Some(false))
                || (k == "numberingStart" && !numbering_enabled)
        }
        "orderedList" => k == "start" && is_num_equal(v, 1),
        "codeBlock" => {
            (k == "wrap" && v.as_bool() == Some(false))
                || (k == "collapsed" && v.as_bool() == Some(false))
                || (k == "title" && v.as_str() == Some(""))
                || (k == "language" && v.as_str() == Some(""))
        }
        "documentInclude" => k == "headingOffset" && is_num_equal(v, 0),
        "tableCell" | "tableHeader" => {
            (k == "colspan" || k == "rowspan") && is_num_equal(v, 1)
        }
        "image" => k == "align" && v.as_str() == Some("left"),
        "mathBlock" | "mermaidBlock" | "drawingBlock" => {
            k == "align" && v.as_str() == Some("center")
        }
        _ => false,
    }
}

fn write_canonical_attrs(dst: &mut String, typ: &str, attrs: &Map<String, Value>) -> bool {
    let numbering_enabled = attrs
        .get("numbering")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_map_sorted(attrs) {
        let start = dst.len();
        let mut wrote_any = false;
        for (k, v) in attrs {
            let ks = k.as_str();
            if ks == "id" || v.is_null() || is_default_attr(typ, ks, v, numbering_enabled) {
                continue;
            }
            if wrote_any {
                dst.push(',');
            } else {
                dst.push('{');
                wrote_any = true;
            }
            write_json_string(dst, ks);
            dst.push(':');
            write_normalized_value(dst, v, ks);
        }
        if !wrote_any {
            dst.truncate(start);
            return false;
        }
        dst.push('}');
        return true;
    }

    let mut keys: Vec<&str> = attrs
        .iter()
        .filter(|(k, v)| k.as_str() != "id" && !v.is_null() && !is_default_attr(typ, k, v, numbering_enabled))
        .map(|(k, _)| k.as_str())
        .collect();
    if keys.is_empty() {
        return false;
    }
    keys.sort_unstable();
    dst.push('{');
    for (i, k) in keys.iter().enumerate() {
        if i > 0 {
            dst.push(',');
        }
        write_json_string(dst, k);
        dst.push(':');
        write_normalized_value(dst, &attrs[*k], k);
    }
    dst.push('}');
    true
}

fn write_normalized_value(dst: &mut String, value: &Value, key: &str) {
    match value {
        Value::Null => dst.push_str("null"),
        Value::Bool(b) => dst.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_json_number(dst, n),
        Value::String(s) => {
            if !key.is_empty() && is_hex_color_attr(key) && is_valid_kdoc_hex6(s) {
                let b = s.as_bytes();
                let upper = [
                    b[0],
                    b[1].to_ascii_uppercase(),
                    b[2].to_ascii_uppercase(),
                    b[3].to_ascii_uppercase(),
                    b[4].to_ascii_uppercase(),
                    b[5].to_ascii_uppercase(),
                    b[6].to_ascii_uppercase(),
                ];
                let hex = std::str::from_utf8(&upper).expect("valid ASCII hex6");
                write_json_string(dst, hex);
            } else {
                write_json_string(dst, s);
            }
        }
        Value::Array(items) => {
            dst.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    dst.push(',');
                }
                write_normalized_value(dst, item, "");
            }
            dst.push(']');
        }
        Value::Object(map) => {
            dst.push('{');
            if is_map_sorted(map) {
                let mut wrote_any = false;
                for (k, v) in map {
                    if v.is_null() {
                        continue;
                    }
                    if wrote_any {
                        dst.push(',');
                    }
                    write_json_string(dst, k);
                    dst.push(':');
                    write_normalized_value(dst, v, k);
                    wrote_any = true;
                }
            } else {
                let mut keys: Vec<&str> = map
                    .iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, _)| k.as_str())
                    .collect();
                keys.sort_unstable();
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        dst.push(',');
                    }
                    write_json_string(dst, k);
                    dst.push(':');
                    write_normalized_value(dst, &map[*k], k);
                }
            }
            dst.push('}');
        }
    }
}

fn write_single_canonical_mark(buf: &mut String, m: &Map<String, Value>) -> bool {
    let mut typ = m.get("type").and_then(Value::as_str).unwrap_or("");
    if typ.is_empty() {
        return false;
    }
    if typ == "strong" {
        typ = "bold";
    } else if typ == "em" {
        typ = "italic";
    }
    let start = buf.len();
    buf.push('{');
    let mut wrote_attrs = false;
    if let Some(am) = m.get("attrs").and_then(Value::as_object) {
        let saved = buf.len();
        buf.push_str(r#""attrs":"#);
        wrote_attrs = write_canonical_attrs(buf, typ, am);
        if wrote_attrs {
            buf.push(',');
        } else {
            buf.truncate(saved);
        }
    }
    if typ == "textStyle" && !wrote_attrs {
        buf.truncate(start);
        return false;
    }
    buf.push_str(r#""type":"#);
    write_json_string(buf, typ);
    buf.push('}');
    true
}

fn write_canonical_marks(dst: &mut String, marks: &[Value]) {
    if marks.is_empty() {
        return;
    }
    if marks.len() == 1 {
        let Some(m) = marks[0].as_object() else {
            return;
        };
        let saved = dst.len();
        dst.push('[');
        if write_single_canonical_mark(dst, m) {
            dst.push(']');
        } else {
            dst.truncate(saved);
        }
        return;
    }
    let mut rendered: Vec<String> = Vec::with_capacity(marks.len());
    for m in marks.iter().filter_map(Value::as_object) {
        let mut buf = String::with_capacity(32);
        if write_single_canonical_mark(&mut buf, m)
            && !rendered.iter().any(|existing| existing == &buf)
        {
            rendered.push(buf);
        }
    }
    if rendered.is_empty() {
        return;
    }
    rendered.sort();
    dst.push('[');
    for (i, s) in rendered.iter().enumerate() {
        if i > 0 {
            dst.push(',');
        }
        dst.push_str(s);
    }
    dst.push(']');
}

fn canonicalize_attrs(typ: &str, attrs: &Map<String, Value>) -> Map<String, Value> {
    let numbering_enabled = attrs
        .get("numbering")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut out = Map::new();
    for (k, v) in attrs {
        if k == "id" || v.is_null() || is_default_attr(typ, k, v, numbering_enabled) {
            continue;
        }
        out.insert(k.clone(), normalize_value_colors(v, k));
    }
    out
}

fn normalize_value_colors(value: &Value, key: &str) -> Value {
    match value {
        Value::String(s) if !key.is_empty() && is_hex_color_attr(key) && is_valid_kdoc_hex6(s) => {
            Value::String(s.to_ascii_uppercase())
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|it| normalize_value_colors(it, "")).collect())
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if !v.is_null() {
                    out.insert(k.clone(), normalize_value_colors(v, k));
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn canonicalize_marks(marks: &[Value]) -> Vec<Value> {
    let mut items: BTreeMap<String, Value> = BTreeMap::new();
    for m in marks.iter().filter_map(Value::as_object) {
        let mut typ = m.get("type").and_then(Value::as_str).unwrap_or("");
        if typ.is_empty() {
            continue;
        }
        if typ == "strong" {
            typ = "bold";
        } else if typ == "em" {
            typ = "italic";
        }
        let attrs = m
            .get("attrs")
            .and_then(Value::as_object)
            .map(|am| canonicalize_attrs(typ, am))
            .unwrap_or_default();
        if typ == "textStyle" && attrs.is_empty() {
            continue;
        }
        let mut out_mark = Map::new();
        let mut key_buf = String::from("{");
        if !attrs.is_empty() {
            key_buf.push_str(r#""attrs":"#);
            write_canonical_attrs(&mut key_buf, typ, &attrs);
            key_buf.push(',');
            out_mark.insert("attrs".to_string(), Value::Object(attrs));
        }
        out_mark.insert("type".to_string(), Value::String(typ.to_string()));
        key_buf.push_str(r#""type":"#);
        write_json_string(&mut key_buf, typ);
        key_buf.push('}');
        items.entry(key_buf).or_insert(Value::Object(out_mark));
    }
    items.into_values().collect()
}

/// JSON string escaping matching Go `encoding/json` (`<`, `>`, `&`, `\u2028`,
/// `\u2029`, control chars) using chunked byte scanning.
fn write_json_string(dst: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = s.as_bytes();
    dst.reserve(bytes.len() + 2);
    dst.push('"');
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        let esc: Option<&str> = match b {
            b'"' => Some(r#"\""#),
            b'\\' => Some(r#"\\"#),
            0x08 => Some(r#"\b"#),
            0x0c => Some(r#"\f"#),
            b'\n' => Some(r#"\n"#),
            b'\r' => Some(r#"\r"#),
            b'\t' => Some(r#"\t"#),
            b'<' => Some(r#"\u003c"#),
            b'>' => Some(r#"\u003e"#),
            b'&' => Some(r#"\u0026"#),
            0xE2 if i + 2 < bytes.len() && bytes[i + 1] == 0x80 && (bytes[i + 2] == 0xA8 || bytes[i + 2] == 0xA9) => {
                if start < i {
                    dst.push_str(&s[start..i]);
                }
                if bytes[i + 2] == 0xA8 {
                    dst.push_str(r#"\u2028"#);
                } else {
                    dst.push_str(r#"\u2029"#);
                }
                i += 3;
                start = i;
                continue;
            }
            0..=0x1f => {
                if start < i {
                    dst.push_str(&s[start..i]);
                }
                dst.push_str(r#"\u00"#);
                dst.push(HEX[(b >> 4) as usize] as char);
                dst.push(HEX[(b & 0x0f) as usize] as char);
                i += 1;
                start = i;
                continue;
            }
            _ => None,
        };
        if let Some(rep) = esc {
            if start < i {
                dst.push_str(&s[start..i]);
            }
            dst.push_str(rep);
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        dst.push_str(&s[start..]);
    }
    dst.push('"');
}

/// Float formatting matching Go `encoding/json` (`1e-6 <= |f| < 1e21` uses
/// fixed notation, otherwise scientific with single-digit negative exponent
/// stripped of leading zero).
fn write_json_number(dst: &mut String, n: &Number) {
    if let Some(i) = n.as_i64() {
        let _ = write!(dst, "{i}");
    } else if let Some(u) = n.as_u64() {
        let _ = write!(dst, "{u}");
    } else if let Some(f) = n.as_f64() {
        write_json_f64(dst, f);
    }
}

fn write_json_f64(dst: &mut String, f: f64) {
    if !f.is_finite() {
        dst.push_str("null");
        return;
    }
    if f == 0.0 {
        if f.is_sign_negative() {
            dst.push_str("-0");
        } else {
            dst.push('0');
        }
        return;
    }
    let abs = f.abs();
    if !(1e-6..1e21).contains(&abs) {
        let mut s = format!("{f:e}");
        // Rust omits `+` on positive exponents (`1e21`); add `+` to match Go `encoding/json`.
        if let Some(e_pos) = s.find('e') {
            let exp_part = &s[e_pos + 1..];
            if !exp_part.starts_with('-') && !exp_part.starts_with('+') {
                let mut fixed = String::with_capacity(s.len() + 2);
                fixed.push_str(&s[..=e_pos]);
                fixed.push('+');
                if exp_part.len() == 1 {
                    fixed.push('0');
                }
                fixed.push_str(exp_part);
                s = fixed;
            }
        }
        dst.push_str(&s);
    } else {
        dst.push_str(&format!("{f}"));
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending_space = false;
    let mut wrote = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if wrote {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        wrote = true;
    }
    out
}

fn bigram_profile(normalized: &str) -> (HashMap<u64, usize>, usize) {
    let mut chars = normalized.chars();
    let Some(mut prev) = chars.next() else {
        return (HashMap::new(), 0);
    };
    let mut count = 1usize;
    let mut grams: HashMap<u64, usize> = HashMap::new();
    for ch in chars {
        let key = (u64::from(prev as u32) << 32) | u64::from(ch as u32);
        *grams.entry(key).or_insert(0) += 1;
        prev = ch;
        count += 1;
    }
    (grams, count)
}

fn dice_score(
    a: &HashMap<u64, usize>,
    len_a: usize,
    b: &HashMap<u64, usize>,
    len_b: usize,
) -> f64 {
    if len_a < 2 || len_b < 2 || a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (smaller, larger) = if b.len() < a.len() { (b, a) } else { (a, b) };
    let mut intersection = 0usize;
    for (g, &cnt_a) in smaller {
        if let Some(&cnt_b) = larger.get(g) {
            intersection += cnt_a.min(cnt_b);
        }
    }
    let total = (len_a - 1) + (len_b - 1);
    if total == 0 {
        return 0.0;
    }
    (2 * intersection) as f64 / (total as f64)
}
