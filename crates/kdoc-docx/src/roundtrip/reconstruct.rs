//! Freely edited Word document section reconstruction mirroring
//! `transfer/docxroundtrip/reconstruct.go`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use kdoc_transfer::bigram_dice_similarity;
use regex::Regex;
use serde_json::{Value, json};

use crate::parse::ParsedDocument;
use crate::parse::roundtrip_events::RoundTripBlockMeta;

use super::model::{
    BOOKMARK_PREFIX_BLOCK, BOOKMARK_PREFIX_SECTION, DEFAULT_REVIEW_BANNER_TEXT, ExportSnapshot,
    IncludeMode, RoleKind, SectionMeta,
};
use super::normalize::{
    NormalizeOptions, block_plain_text, canonical_section_content_signature, empty_paragraph_node,
    int_val, normalize_comment_dedupe_text, normalize_section_for_compare, section_plain_text,
    strip_readonly_markers,
};

static DEFAULT_SECTION_KEY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[([A-Za-z][A-Za-z0-9_-]*[0-9A-Za-z])\]\s*(.*)$")
        .expect("valid default section key regex")
});

pub type ExtractSectionKeyFn = dyn Fn(&str) -> Option<(String, String)>;

/// Parses standard `"[KEY] Title"` or `"[KEY]"` item headers.
pub fn default_extract_section_key(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let caps = DEFAULT_SECTION_KEY_RE.captures(trimmed)?;
    let fk = caps.get(1)?.as_str().trim().to_string();
    let title = caps.get(2)?.as_str().trim().to_string();
    Some((fk, title))
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ReconstructedSection {
    pub anchor_section_id: String,
    pub collided_section_ids: Vec<String>,
    pub role_kind: RoleKind,
    pub foreign_key: String,
    pub title: String,
    pub has_title_header: bool,
    pub req_nesting_level: i32,
    pub blocks: Vec<Value>,
    pub block_indices: Vec<usize>,
    pub block_bookmarks: HashMap<usize, String>,
    pub _cloned_from: String,
    pub _source_spec_id: String,
    pub _source_id: String,
    pub _include_mode: IncludeMode,
    pub is_split_tail: bool,
}

impl ReconstructedSection {
    pub fn to_kdoc_section(&self, id: &str, opts: &NormalizeOptions) -> Value {
        let mut content = self.blocks.clone();
        if content.is_empty() {
            content.push(empty_paragraph_node(&format!("{id}-empty")));
        }
        let sec = json!({
            "type": "section",
            "id": id,
            "content": content
        });
        normalize_section_for_compare(Some(&sec), opts).unwrap_or(sec)
    }
}

pub(crate) fn reconstruct_sections(
    parsed: &ParsedDocument,
    snapshot: Option<&ExportSnapshot>,
    extract_key: Option<&ExtractSectionKeyFn>,
    norm_opts: &NormalizeOptions,
) -> (Vec<ReconstructedSection>, HashMap<usize, usize>, Vec<String>) {
    let mut warnings = Vec::new();
    let raw_blocks = parsed
        .body
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let Some(rt) = parsed.round_trip.as_ref() else {
        return (Vec::new(), HashMap::new(), warnings);
    };
    if raw_blocks.is_empty() {
        return (Vec::new(), HashMap::new(), warnings);
    }

    let mut meta_by_idx: HashMap<usize, &RoundTripBlockMeta> = HashMap::new();
    for bm in &rt.block_meta {
        meta_by_idx.insert(bm.block_index, bm);
    }

    // Build block -> covering section IDs and block -> child block bookmark target IDs.
    let mut sec_covers: Vec<Vec<String>> = vec![Vec::new(); raw_blocks.len()];
    let mut block_bookmark_by_idx: HashMap<usize, String> = HashMap::new();
    for bm in &rt.bookmarks {
        if bm.empty || bm.start_block < 0 || bm.end_block < bm.start_block {
            continue;
        }
        if bm.name.starts_with(BOOKMARK_PREFIX_SECTION) {
            if let Some(target) = resolve_bookmark_target(snapshot, &bm.name, "section") {
                let start = bm.start_block as usize;
                let end = (bm.end_block as usize).min(raw_blocks.len().saturating_sub(1));
                for cover in &mut sec_covers[start..=end] {
                    if !cover.contains(&target) {
                        cover.push(target.clone());
                    }
                }
            }
        } else if bm.name.starts_with(BOOKMARK_PREFIX_BLOCK)
            && let Some(target) = resolve_bookmark_target(snapshot, &bm.name, "block")
        {
            let start = bm.start_block as usize;
            if start < raw_blocks.len() {
                block_bookmark_by_idx.entry(start).or_insert(target);
            }
        }
    }

    // Filter out non-locking review banner paragraph.
    let mut skipped = vec![false; raw_blocks.len()];
    let norm_banner = normalize_comment_dedupe_text(DEFAULT_REVIEW_BANNER_TEXT);
    for (i, raw) in raw_blocks.iter().enumerate() {
        if !raw.is_object() {
            skipped[i] = true;
            continue;
        }
        if raw.get("type").and_then(Value::as_str) == Some("paragraph")
            && normalize_comment_dedupe_text(&block_plain_text(raw)) == norm_banner
        {
            skipped[i] = true;
        }
    }

    // Partition into contiguous runs sharing the same cover-set signature.
    struct BlockRun {
        cover_ids: Vec<String>,
        indices: Vec<usize>,
    }
    let mut runs: Vec<BlockRun> = Vec::new();
    for (i, cov) in sec_covers.iter().enumerate() {
        if skipped[i] {
            continue;
        }
        if let Some(last) = runs.last_mut()
            && same_string_set(&last.cover_ids, cov)
        {
            last.indices.push(i);
            continue;
        }
        runs.push(BlockRun {
            cover_ids: cov.clone(),
            indices: vec![i],
        });
    }

    let is_section_header_block = |idx: usize| -> (bool, bool, String, String, i32) {
        let m = &raw_blocks[idx];
        if !m.is_object() {
            return (false, false, String::new(), String::new(), 0);
        }
        if m.get("type").and_then(Value::as_str) == Some("heading") {
            return (true, false, String::new(), block_plain_text(m), 0);
        }
        let bm = meta_by_idx.get(&idx).copied();
        let raw_text = strip_readonly_markers(&block_plain_text(m), &norm_opts.readonly_markers);
        let extract = |s: &str| match extract_key {
            Some(f) => f(s),
            None => default_extract_section_key(s),
        };
        if bm.is_some_and(|b| b.is_req_title_style) {
            let (k, t) = extract(&raw_text).unwrap_or_else(|| (String::new(), raw_text));
            let mut n = bm.map(|b| b.indent_twips / 360).unwrap_or(0);
            if n <= 0 {
                n = int_val(m.get("attrs").and_then(|a| a.get("indent")));
            }
            return (false, true, k, t, n);
        }
        if m.get("type").and_then(Value::as_str) == Some("paragraph")
            && let Some((k, t)) = extract(&raw_text)
        {
            let mut n = bm.map(|b| b.indent_twips / 360).unwrap_or(0);
            if n <= 0 {
                n = int_val(m.get("attrs").and_then(|a| a.get("indent")));
            }
            return (false, true, k, t, n);
        }
        (false, false, String::new(), String::new(), 0)
    };

    let build_from_indices =
        |idxs: &[usize], anchor_id: &str, collided: Vec<String>, is_split_tail: bool| {
            let mut rs = ReconstructedSection {
                anchor_section_id: anchor_id.to_string(),
                collided_section_ids: collided.clone(),
                is_split_tail,
                ..ReconstructedSection::default()
            };
            let base_meta = if !anchor_id.is_empty() {
                snapshot.and_then(|s| s.section_meta.get(anchor_id))
            } else {
                None
            };
            if let Some(bm) = base_meta {
                rs.role_kind = bm.role_kind.clone();
                rs.foreign_key = bm.foreign_key.clone();
                rs.title = bm.title.clone();
                rs.req_nesting_level = bm.req_nesting_level;
                rs._source_spec_id = bm.source_spec_id.clone();
                rs._source_id = bm.source_id.clone();
                rs._include_mode = bm.include_mode.clone();
            }
            let Some(&first_idx) = idxs.first() else {
                return rs;
            };
            let (is_h, is_rt, fk, title, nest) = is_section_header_block(first_idx);
            let mut start_offset = 0usize;
            if let Some(bm) = base_meta {
                if bm.role_kind.is_item_title_role() && is_rt {
                    rs.has_title_header = true;
                    rs.foreign_key = fk;
                    rs.title = title;
                    if nest > 0 {
                        rs.req_nesting_level = nest;
                    }
                    start_offset = 1;
                } else if bm.role_kind == RoleKind::Heading && is_h {
                    rs.title = title;
                }
            } else if collided.is_empty() {
                if is_h {
                    rs.role_kind = RoleKind::Heading;
                    rs.title = title;
                } else if is_rt {
                    rs.role_kind = RoleKind::Requirement;
                    rs.has_title_header = true;
                    rs.foreign_key = fk;
                    rs.title = title;
                    rs.req_nesting_level = nest;
                    start_offset = 1;
                } else {
                    rs.role_kind = RoleKind::Information;
                }
            }

            for &b_idx in &idxs[start_offset..] {
                let blk = &raw_blocks[b_idx];
                if !blk.is_object() {
                    continue;
                }
                let out_idx = rs.blocks.len();
                rs.blocks.push(blk.clone());
                rs.block_indices.push(b_idx);
                if !anchor_id.is_empty()
                    && collided.is_empty()
                    && let Some(target) = block_bookmark_by_idx.get(&b_idx)
                {
                    rs.block_bookmarks.insert(out_idx, target.clone());
                }
            }
            if rs.blocks.is_empty() && start_offset > 0 {
                rs.block_indices.push(first_idx);
            } else if start_offset > 0 {
                rs.block_indices.insert(0, first_idx);
            }
            rs
        };

    let base_section_by_id = snapshot
        .and_then(|s| s.base_document.as_ref())
        .map(extract_sections_by_id)
        .unwrap_or_default();

    let mut candidates: Vec<ReconstructedSection> = Vec::new();
    for run in runs {
        if run.cover_ids.len() >= 2 {
            let mut collided = run.cover_ids;
            collided.sort();
            warnings.push(format!("merged_conflict:{}", collided.join(",")));
            candidates.push(build_from_indices(&run.indices, "", collided, false));
        } else if run.cover_ids.len() == 1 {
            let anchor_id = &run.cover_ids[0];
            let mut groups: Vec<Vec<usize>> = Vec::new();
            let mut cur: Vec<usize> = Vec::new();
            for (k, &b_idx) in run.indices.iter().enumerate() {
                let (is_h, is_rt, fk, _, _) = is_section_header_block(b_idx);
                let mut should_split = false;
                if k > 0 && (is_h || is_rt) {
                    if is_rt
                        && let Some(bm) = snapshot.and_then(|s| s.section_meta.get(anchor_id))
                        && bm.role_kind.is_item_title_role()
                        && !fk.is_empty()
                        && fk == bm.foreign_key
                    {
                        should_split = false;
                    } else {
                        should_split = true;
                    }
                }
                if should_split && !cur.is_empty() {
                    groups.push(std::mem::take(&mut cur));
                }
                cur.push(b_idx);
            }
            if !cur.is_empty() {
                groups.push(cur);
            }
            for (g_idx, grp) in groups.iter().enumerate() {
                if g_idx == 0 {
                    candidates.push(build_from_indices(grp, anchor_id, Vec::new(), false));
                } else {
                    candidates.push(build_from_indices(grp, "", Vec::new(), true));
                }
            }
        } else {
            let mut current: Option<ReconstructedSection> = None;
            let flush = |cur: &mut Option<ReconstructedSection>,
                         cands: &mut Vec<ReconstructedSection>| {
                if let Some(sec) = cur.take() {
                    cands.push(sec);
                }
            };
            for b_idx in run.indices {
                let blk = &raw_blocks[b_idx];
                if !blk.is_object() {
                    continue;
                }
                let (is_h, is_rt, fk, title, nest) = is_section_header_block(b_idx);
                if is_h {
                    flush(&mut current, &mut candidates);
                    candidates.push(ReconstructedSection {
                        role_kind: RoleKind::Heading,
                        title,
                        blocks: vec![blk.clone()],
                        block_indices: vec![b_idx],
                        ..ReconstructedSection::default()
                    });
                } else if is_rt {
                    flush(&mut current, &mut candidates);
                    current = Some(ReconstructedSection {
                        role_kind: RoleKind::Requirement,
                        has_title_header: true,
                        foreign_key: fk,
                        title,
                        req_nesting_level: nest,
                        block_indices: vec![b_idx],
                        ..ReconstructedSection::default()
                    });
                } else if let Some(cur_sec) = current.as_mut() {
                    cur_sec.blocks.push(blk.clone());
                    cur_sec.block_indices.push(b_idx);
                } else if let Some(last) = candidates.last_mut()
                    && last.role_kind.is_item_title_role()
                    && last.anchor_section_id.is_empty()
                    && last.collided_section_ids.is_empty()
                    && !last.is_split_tail
                {
                    last.blocks.push(blk.clone());
                    last.block_indices.push(b_idx);
                } else {
                    candidates.push(ReconstructedSection {
                        role_kind: RoleKind::Information,
                        blocks: vec![blk.clone()],
                        block_indices: vec![b_idx],
                        ..ReconstructedSection::default()
                    });
                }
            }
            flush(&mut current, &mut candidates);
        }
    }

    // Deduplicate copy-paste clones sharing the same anchor_section_id.
    let mut by_anchor: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, c) in candidates.iter().enumerate() {
        if !c.anchor_section_id.is_empty() {
            by_anchor
                .entry(c.anchor_section_id.clone())
                .or_default()
                .push(i);
        }
    }
    let mut anchor_keys: Vec<String> = by_anchor.keys().cloned().collect();
    anchor_keys.sort();
    for anchor_id in anchor_keys {
        let idxs = &by_anchor[&anchor_id];
        if idxs.len() <= 1 {
            continue;
        }
        let base_sec = base_section_by_id.get(&anchor_id);
        let base_meta = snapshot
            .and_then(|s| s.section_meta.get(&anchor_id))
            .cloned()
            .unwrap_or_default();
        let mut best_pos = idxs[0];
        let mut best_score = -1.0f64;
        for &ci in idxs {
            let sc = score_section_similarity(&candidates[ci], base_sec, &base_meta, norm_opts);
            if sc > best_score {
                best_score = sc;
                best_pos = ci;
            }
        }
        for &ci in idxs {
            if ci == best_pos {
                continue;
            }
            let c = &mut candidates[ci];
            c._cloned_from = anchor_id.clone();
            c.anchor_section_id.clear();
            c.block_bookmarks.clear();
            c._source_spec_id.clear();
            c._source_id.clear();
            c._include_mode = IncludeMode::Unset;
            warnings.push(format!("cloned_bookmark_stripped:{anchor_id}"));
        }
    }

    let mut block_to_cand: HashMap<usize, usize> = HashMap::new();
    for (ci, cand) in candidates.iter().enumerate() {
        for &bi in &cand.block_indices {
            block_to_cand.entry(bi).or_insert(ci);
        }
    }
    (candidates, block_to_cand, warnings)
}

fn resolve_bookmark_target(
    snapshot: Option<&ExportSnapshot>,
    name: &str,
    want_kind: &str,
) -> Option<String> {
    if let Some(snap) = snapshot
        && !snap.bookmark_map.is_empty()
    {
        let bt = snap.bookmark_map.get(name)?;
        if bt.kind == want_kind && !bt.target_id.is_empty() {
            return Some(bt.target_id.clone());
        }
        return None;
    }
    Some(name.to_string())
}

fn score_section_similarity(
    cand: &ReconstructedSection,
    base_sec: Option<&Value>,
    base_meta: &SectionMeta,
    norm_opts: &NormalizeOptions,
) -> f64 {
    let Some(base) = base_sec else {
        return 0.0;
    };
    let cand_sec = cand.to_kdoc_section("tmp-cand", norm_opts);
    let base_norm = normalize_section_for_compare(
        Some(base),
        &NormalizeOptions {
            readonly_markers: norm_opts.readonly_markers.clone(),
            req_nesting_level: base_meta.req_nesting_level,
            asset_dims_by_id: norm_opts.asset_dims_by_id.clone(),
        },
    );
    let empty_opts = NormalizeOptions::default();
    if canonical_section_content_signature(Some(&cand_sec), norm_opts)
        == canonical_section_content_signature(base_norm.as_ref(), &empty_opts)
    {
        if !cand.has_title_header
            || (cand.title == base_meta.title && cand.foreign_key == base_meta.foreign_key)
        {
            return 2.0;
        }
        return 1.5;
    }
    let cand_text = format!("{} {}", cand.title, section_plain_text(Some(&cand_sec)));
    let base_text = format!("{} {}", base_meta.title, section_plain_text(base_norm.as_ref()));
    bigram_dice_similarity(cand_text.trim(), base_text.trim())
}

pub(crate) fn extract_sections_by_id(doc: &Value) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let Some(content) = doc.get("content").and_then(Value::as_array) else {
        return out;
    };
    for raw in content {
        if raw.get("type").and_then(Value::as_str) == Some("section")
            && let Some(id) = raw.get("id").and_then(Value::as_str).filter(|s| !s.is_empty())
        {
            out.insert(id.to_string(), raw.clone());
        }
    }
    out
}

pub(crate) fn extract_section_list(doc: &Value) -> Vec<Value> {
    doc.get("content")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|raw| raw.get("type").and_then(Value::as_str) == Some("section"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn same_string_set(a: &[String], b: &[String]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if a.is_empty() {
        return true;
    }
    let set: HashSet<&str> = a.iter().map(String::as_str).collect();
    b.iter().all(|s| set.contains(s.as_str()))
}
