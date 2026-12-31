//! L1->L2->L3(Fenwick LIS)->L4(bigram Dice) section alignment, three-way
//! diffing, review/pinned/scopeFilter guards, and idempotent comment dedupe
//! mirroring `transfer/docxroundtrip/align_diff.go`.

use std::collections::{HashMap, HashSet};

use kdoc_core::permissions::{BlockPermissionConfig, ValidatePermissionOptions};
use kdoc_transfer::{
    ImageRasterizer, IndexPair, InheritBlockIdOptions, bigram_dice_similarity,
    canonical_block_signature_value, inherit_block_ids_with_options,
    longest_increasing_index_pairs, sha256_hex,
};
use serde_json::Value;

use crate::DocxError;
use crate::parse::{ParseOptions, RoundTripComment, RoundTripParseOptions, parse_docx};

use super::model::{
    BlockDiffSummary, ChangeKind, CommentDelta, DEFAULT_READONLY_MARKER, ExportMode,
    ExportSnapshot, FingerprintSource, ImportReport, ImportReportSummary, IncludeMode, ItemDiff,
    MatchMethod, PROTOCOL_VERSION, PermissionViolation, RoleKind, ScopeType, SectionMeta,
    CODE_PINNED_SOURCE_READONLY, CODE_REVIEW_MODE_READONLY, extract_core_fallback,
};
use super::normalize::{
    NormalizeOptions, asset_natural_dims, canonical_section_content_signature,
    normalize_comment_dedupe_text, normalize_section_for_compare, restore_image_asset_ids,
    section_plain_text,
};
use super::permissions::{
    apply_permission_pre_checks, effective_include_mode, is_section_pinned,
};
use super::reconstruct::{
    ExtractSectionKeyFn, ReconstructedSection, extract_section_list, extract_sections_by_id,
    reconstruct_sections,
};

const SUGGESTED_HIGH_THRESHOLD: f64 = 0.75;
const SUGGESTED_MEDIUM_THRESHOLD: f64 = 0.45;
const SUGGESTED_LOCAL_WINDOW: usize = 8;

pub type IsSourceWritableFn<'a> = dyn Fn(&str, &str) -> bool + 'a;

/// Configuration for `analyze_roundtrip`.
#[derive(Default)]
pub struct AnalyzeOptions<'a> {
    pub snapshot: Option<&'a ExportSnapshot>,
    pub scope_id: String,
    pub base_revision: Option<i32>,
    pub current_document: Option<&'a Value>,
    pub current_revision: i32,
    pub current_section_meta: HashMap<String, SectionMeta>,
    pub extract_section_key: Option<&'a ExtractSectionKeyFn>,
    pub existing_comment_hashes: HashSet<String>,
    pub live_policy: Option<&'a BlockPermissionConfig>,
    pub permission_options: ValidatePermissionOptions<'a>,
    pub is_source_writable: Option<&'a IsSourceWritableFn<'a>>,
    pub svg_rasterizer: Option<&'a dyn ImageRasterizer>,
}

/// Parses edited `.docx` bytes in round-trip mode and produces a unified
/// three-way `ImportReport`.
pub fn analyze_roundtrip(
    docx_bytes: &[u8],
    opts: &AnalyzeOptions<'_>,
) -> Result<ImportReport, DocxError> {
    let mut parsed = parse_docx(
        docx_bytes,
        &ParseOptions {
            round_trip: Some(RoundTripParseOptions {
                strip_heading_numbers: true,
                relaxed_code_block_detection: true,
                prefer_edited_image_caption: true,
            }),
            ..ParseOptions::default()
        },
    )?;

    let Some(rt) = parsed.round_trip.as_ref() else {
        return Err(DocxError::RoundTrip(
            "missing round-trip parse metadata".to_string(),
        ));
    };

    let mut warnings: Vec<String> = parsed
        .warnings
        .iter()
        .map(|w| format!("{}: {}", w.code.as_str(), w.message))
        .collect();

    // L0 fingerprint detection: custom.xml -> core.xml -> manual_selection.
    let mut fp_source = FingerprintSource::ManualSelection;
    let mut export_id = String::new();
    let mut export_mode = ExportMode::Collaboration;
    let mut is_composite = false;
    let mut scope_id = opts.scope_id.clone();
    let mut base_rev_opt = opts.base_revision;

    if let Some(id) = rt
        .custom_properties
        .get("df_rt_export_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        fp_source = FingerprintSource::CustomXML;
        export_id = id.to_string();
        if let Some(m) = rt
            .custom_properties
            .get("df_rt_mode")
            .and_then(|s| ExportMode::parse(s))
        {
            export_mode = m;
        }
        if rt
            .custom_properties
            .get("df_rt_is_composite")
            .is_some_and(|s| s == "true")
        {
            is_composite = true;
        }
        if scope_id.is_empty()
            && let Some(sid) = rt.custom_properties.get("df_rt_scope_id")
        {
            scope_id = sid.trim().to_string();
        }
        if base_rev_opt.is_none()
            && let Some(rev) = rt
                .custom_properties
                .get("df_rt_base_rev")
                .and_then(|s| s.trim().parse::<i32>().ok())
        {
            base_rev_opt = Some(rev);
        }
    } else if let Some(id) = extract_core_fallback(&rt.core_description) {
        fp_source = FingerprintSource::CoreFallback;
        export_id = id;
        warnings.push("fingerprint_recovered_from_core_xml".to_string());
    } else {
        warnings.push("roundtrip_fingerprint_missing".to_string());
    }

    let snap_copy: Option<ExportSnapshot> = opts.snapshot.cloned();
    if let Some(s) = snap_copy.as_ref() {
        if export_id.is_empty() {
            export_id = s.export_id.clone();
        }
        export_mode = s.export_mode;
        if s.is_composite || s.source_scopes.len() > 1 {
            is_composite = true;
        }
        if scope_id.is_empty() {
            scope_id = s.scope_id.clone();
        }
        if base_rev_opt.is_none() && s.base_revision > 0 {
            base_rev_opt = Some(s.base_revision);
        }
    }

    // Restore original assetIds for visually unchanged images before reconstructing sections.
    let mut asset_dims: HashMap<String, [i32; 2]> = HashMap::new();
    let mut readonly_markers: Vec<String> = Vec::new();
    let mut degraded_set: HashSet<String> = HashSet::new();
    if let Some(s) = snap_copy.as_ref() {
        asset_dims = asset_natural_dims(&s.asset_fingerprints);
        readonly_markers = s.readonly_markers.clone();
        if let Some(arr) = parsed.body.get_mut("content").and_then(Value::as_array_mut) {
            restore_image_asset_ids(arr, &parsed.image_bytes, &s.asset_fingerprints, opts.svg_rasterizer);
        }
        for id in &s.degraded_block_ids {
            degraded_set.insert(id.clone());
        }
    }
    if readonly_markers.is_empty() {
        readonly_markers.push(DEFAULT_READONLY_MARKER.to_string());
    }

    let norm_opts = NormalizeOptions {
        readonly_markers: readonly_markers.clone(),
        req_nesting_level: 0,
        asset_dims_by_id: asset_dims.clone(),
    };
    let (candidates, block_to_cand, rec_warnings) =
        reconstruct_sections(&parsed, snap_copy.as_ref(), opts.extract_section_key, &norm_opts);
    warnings.extend(rec_warnings);

    let base_sections: Vec<Value> = snap_copy
        .as_ref()
        .and_then(|s| s.base_document.as_ref())
        .map(extract_section_list)
        .unwrap_or_default();
    let current_doc: Option<&Value> = opts
        .current_document
        .or_else(|| snap_copy.as_ref().and_then(|s| s.base_document.as_ref()));
    let current_by_id = current_doc.map(extract_sections_by_id).unwrap_or_default();

    let mut base_idx_by_id: HashMap<String, usize> = HashMap::with_capacity(base_sections.len());
    let mut base_meta_by_id: HashMap<String, SectionMeta> =
        HashMap::with_capacity(base_sections.len());
    for (i, sec) in base_sections.iter().enumerate() {
        let id = sec
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        base_idx_by_id.insert(id.clone(), i);
        if let Some(s) = snap_copy.as_ref()
            && let Some(m) = s.section_meta.get(&id)
        {
            base_meta_by_id.insert(id, m.clone());
        }
    }

    let mut used_base = vec![false; base_sections.len()];
    let mut used_cand = vec![false; candidates.len()];
    let mut collided_consumed: HashSet<String> = HashSet::new();
    for (ci, cand) in candidates.iter().enumerate() {
        if cand.collided_section_ids.len() >= 2 {
            used_cand[ci] = true;
            for sid in &cand.collided_section_ids {
                collided_consumed.insert(sid.clone());
                if let Some(&bi) = base_idx_by_id.get(sid) {
                    used_base[bi] = true;
                }
            }
        }
    }

    let empty_opts = NormalizeOptions::default();
    let mut base_norm_by_idx: Vec<Value> = Vec::with_capacity(base_sections.len());
    let mut base_sig_by_idx: Vec<String> = Vec::with_capacity(base_sections.len());
    let mut base_text_by_idx: Vec<String> = Vec::with_capacity(base_sections.len());
    for sec in &base_sections {
        let id = sec.get("id").and_then(Value::as_str).unwrap_or_default();
        let meta = base_meta_by_id.get(id).cloned().unwrap_or_default();
        let n_opts = NormalizeOptions {
            readonly_markers: readonly_markers.clone(),
            req_nesting_level: meta.req_nesting_level,
            asset_dims_by_id: asset_dims.clone(),
        };
        let norm = normalize_section_for_compare(Some(sec), &n_opts).unwrap_or_else(|| sec.clone());
        base_sig_by_idx.push(canonical_section_content_signature(Some(&norm), &empty_opts));
        base_text_by_idx.push(
            format!("{} {}", meta.title, section_plain_text(Some(&norm)))
                .trim()
                .to_string(),
        );
        base_norm_by_idx.push(norm);
    }

    let mut cand_norm_by_idx: Vec<Value> = Vec::with_capacity(candidates.len());
    let mut cand_sig_by_idx: Vec<String> = Vec::with_capacity(candidates.len());
    let mut cand_text_by_idx: Vec<String> = Vec::with_capacity(candidates.len());
    for (j, c) in candidates.iter().enumerate() {
        let n_opts = NormalizeOptions {
            readonly_markers: readonly_markers.clone(),
            req_nesting_level: c.req_nesting_level,
            asset_dims_by_id: asset_dims.clone(),
        };
        let tmp_id = if c.anchor_section_id.is_empty() {
            format!("sec-imp-{}", j + 1)
        } else {
            c.anchor_section_id.clone()
        };
        let norm = c.to_kdoc_section(&tmp_id, &n_opts);
        cand_sig_by_idx.push(canonical_section_content_signature(Some(&norm), &empty_opts));
        cand_text_by_idx.push(
            format!("{} {}", c.title, section_plain_text(Some(&norm)))
                .trim()
                .to_string(),
        );
        cand_norm_by_idx.push(norm);
    }

    struct SecPair {
        base_idx: usize,
        cand_idx: usize,
        method: MatchMethod,
        score: f64,
    }
    let mut paired: Vec<SecPair> = Vec::new();

    // L1: exact _df_s_* bookmark anchor.
    for (j, cand) in candidates.iter().enumerate() {
        if used_cand[j] || cand.anchor_section_id.is_empty() {
            continue;
        }
        if let Some(&bi) = base_idx_by_id.get(&cand.anchor_section_id)
            && !used_base[bi]
        {
            used_base[bi] = true;
            used_cand[j] = true;
            paired.push(SecPair {
                base_idx: bi,
                cand_idx: j,
                method: MatchMethod::ExactAnchor,
                score: 1.0,
            });
        }
    }

    // L2: unique visible ForeignKey among unmatched sections.
    let mut base_key_count: HashMap<String, usize> = HashMap::new();
    let mut base_key_idx: HashMap<String, usize> = HashMap::new();
    for (i, sec) in base_sections.iter().enumerate() {
        if used_base[i] {
            continue;
        }
        let id = sec.get("id").and_then(Value::as_str).unwrap_or_default();
        if let Some(fk) = base_meta_by_id
            .get(id)
            .map(|m| m.foreign_key.trim())
            .filter(|s| !s.is_empty())
        {
            *base_key_count.entry(fk.to_string()).or_insert(0) += 1;
            base_key_idx.insert(fk.to_string(), i);
        }
    }
    let mut cand_key_count: HashMap<String, usize> = HashMap::new();
    let mut cand_key_idx: HashMap<String, usize> = HashMap::new();
    for (j, cand) in candidates.iter().enumerate() {
        if used_cand[j] {
            continue;
        }
        let fk = cand.foreign_key.trim();
        if !fk.is_empty() {
            *cand_key_count.entry(fk.to_string()).or_insert(0) += 1;
            cand_key_idx.insert(fk.to_string(), j);
        }
    }
    let mut fk_keys: Vec<String> = base_key_count.keys().cloned().collect();
    fk_keys.sort();
    for fk in fk_keys {
        if base_key_count.get(&fk) == Some(&1) && cand_key_count.get(&fk) == Some(&1) {
            let bi = base_key_idx[&fk];
            let ci = cand_key_idx[&fk];
            if !used_base[bi] && !used_cand[ci] {
                used_base[bi] = true;
                used_cand[ci] = true;
                paired.push(SecPair {
                    base_idx: bi,
                    cand_idx: ci,
                    method: MatchMethod::ExactKey,
                    score: 1.0,
                });
            }
        }
    }

    // L3: exact normalized content + title signature with Fenwick LIS skeleton.
    let mut exact_buckets: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, cand) in candidates.iter().enumerate() {
        if used_cand[j] {
            continue;
        }
        let sig = section_match_signature(&cand.role_kind, &cand.title, &cand_sig_by_idx[j]);
        exact_buckets.entry(sig).or_default().push(j);
    }
    let mut exact_raw: Vec<IndexPair> = Vec::new();
    for (i, sec) in base_sections.iter().enumerate() {
        if used_base[i] {
            continue;
        }
        let id = sec.get("id").and_then(Value::as_str).unwrap_or_default();
        let meta = base_meta_by_id.get(id).cloned().unwrap_or_default();
        let sig = section_match_signature(&meta.role_kind, &meta.title, &base_sig_by_idx[i]);
        if let Some(js) = exact_buckets.get(&sig) {
            for &j in js {
                exact_raw.push(IndexPair {
                    left: i,
                    right: j,
                    score: 1.0,
                    dist: 0,
                });
            }
        }
    }
    for p in longest_increasing_index_pairs(&exact_raw) {
        if !used_base[p.left] && !used_cand[p.right] {
            used_base[p.left] = true;
            used_cand[p.right] = true;
            paired.push(SecPair {
                base_idx: p.left,
                cand_idx: p.right,
                method: MatchMethod::ExactContent,
                score: 1.0,
            });
        }
    }
    for (i, sec) in base_sections.iter().enumerate() {
        if used_base[i] {
            continue;
        }
        let id = sec.get("id").and_then(Value::as_str).unwrap_or_default();
        let meta = base_meta_by_id.get(id).cloned().unwrap_or_default();
        let sig = section_match_signature(&meta.role_kind, &meta.title, &base_sig_by_idx[i]);
        if let Some(js) = exact_buckets.get(&sig) {
            for &j in js {
                if !used_cand[j] {
                    used_base[i] = true;
                    used_cand[j] = true;
                    paired.push(SecPair {
                        base_idx: i,
                        cand_idx: j,
                        method: MatchMethod::ExactContent,
                        score: 1.0,
                    });
                    break;
                }
            }
        }
    }

    // L4: bigram Dice similarity (local +-8 window first, then global Top-1).
    let skel_pairs: Vec<IndexPair> = paired
        .iter()
        .map(|p| IndexPair {
            left: p.base_idx,
            right: p.cand_idx,
            score: 0.0,
            dist: 0,
        })
        .collect();
    let skeleton = longest_increasing_index_pairs(&skel_pairs);
    let project_cand = |bi: usize| -> usize {
        if skeleton.is_empty() {
            if base_sections.len() <= 1 || candidates.len() <= 1 {
                return bi;
            }
            return bi * (candidates.len() - 1) / (base_sections.len() - 1);
        }
        let (mut prev_l, mut prev_r): (isize, isize) = (-1, -1);
        let (mut next_l, mut next_r): (isize, isize) =
            (base_sections.len() as isize, candidates.len() as isize);
        for s in &skeleton {
            if s.left < bi {
                prev_l = s.left as isize;
                prev_r = s.right as isize;
            } else {
                next_l = s.left as isize;
                next_r = s.right as isize;
                break;
            }
        }
        let span = (next_l - prev_l).max(1);
        let proj = prev_r + (bi as isize - prev_l) * (next_r - prev_r) / span;
        proj.max(0) as usize
    };

    #[derive(Clone, Copy)]
    struct DiceCand {
        base_idx: usize,
        cand_idx: usize,
        score: f64,
        dist: usize,
    }
    let mut l4_local: Vec<DiceCand> = Vec::new();
    let mut l4_global: Vec<DiceCand> = Vec::new();
    for i in 0..base_sections.len() {
        if used_base[i] {
            continue;
        }
        let proj = project_cand(i);
        for j in 0..candidates.len() {
            if used_cand[j] {
                continue;
            }
            let sim = bigram_dice_similarity(&base_text_by_idx[i], &cand_text_by_idx[j]);
            if sim < SUGGESTED_MEDIUM_THRESHOLD {
                continue;
            }
            let dist = proj.abs_diff(j);
            let dc = DiceCand {
                base_idx: i,
                cand_idx: j,
                score: sim,
                dist,
            };
            if dist <= SUGGESTED_LOCAL_WINDOW {
                l4_local.push(dc);
            } else {
                l4_global.push(dc);
            }
        }
    }
    let sort_dice = |list: &mut [DiceCand]| {
        list.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.dist.cmp(&b.dist))
                .then(a.base_idx.cmp(&b.base_idx))
                .then(a.cand_idx.cmp(&b.cand_idx))
        });
    };
    sort_dice(&mut l4_local);
    sort_dice(&mut l4_global);
    for list in [&l4_local, &l4_global] {
        for dc in list {
            if used_base[dc.base_idx] || used_cand[dc.cand_idx] {
                continue;
            }
            used_base[dc.base_idx] = true;
            used_cand[dc.cand_idx] = true;
            let method = if dc.score >= SUGGESTED_HIGH_THRESHOLD {
                MatchMethod::SuggestedHigh
            } else {
                MatchMethod::SuggestedMedium
            };
            paired.push(SecPair {
                base_idx: dc.base_idx,
                cand_idx: dc.cand_idx,
                method,
                score: dc.score,
            });
        }
    }

    // Moved sections strictly from stable L1/L2/L3 pairs via Fenwick LIS.
    let stable_pairs: Vec<IndexPair> = paired
        .iter()
        .filter(|p| {
            matches!(
                p.method,
                MatchMethod::ExactAnchor | MatchMethod::ExactKey | MatchMethod::ExactContent
            )
        })
        .map(|p| IndexPair {
            left: p.base_idx,
            right: p.cand_idx,
            score: 0.0,
            dist: 0,
        })
        .collect();
    let in_lis: HashSet<usize> = longest_increasing_index_pairs(&stable_pairs)
        .into_iter()
        .map(|p| p.left)
        .collect();

    let mut cand_to_base_id: HashMap<usize, String> = HashMap::with_capacity(paired.len());
    let mut pair_by_cand: HashMap<usize, &SecPair> = HashMap::with_capacity(paired.len());
    for p in &paired {
        let id = base_sections[p.base_idx]
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        cand_to_base_id.insert(p.cand_idx, id);
        pair_by_cand.insert(p.cand_idx, p);
    }

    let exported_obj_set: HashSet<String> = snap_copy
        .as_ref()
        .and_then(|s| s.scope_filter.as_ref())
        .map(|f| f.exported_object_ids.iter().cloned().collect())
        .unwrap_or_default();
    let has_object_filter = !exported_obj_set.is_empty();
    if has_object_filter {
        warnings.push("scope_filter_active".to_string());
    }

    let review_mode = export_mode == ExportMode::Review;
    if review_mode {
        warnings.push("review_mode_body_changes_ignored".to_string());
    }

    let mut items: Vec<ItemDiff> = Vec::new();
    let mut item_seq = 0usize;
    let mut next_item_id = || {
        item_seq += 1;
        format!("rt-item-{item_seq}")
    };

    for (ci, cand) in candidates.iter().enumerate() {
        if cand.collided_section_ids.len() >= 2 {
            let mut item = ItemDiff {
                item_id: next_item_id(),
                kind: ChangeKind::MergedConflict,
                collided_section_ids: cand.collided_section_ids.clone(),
                imported_section: Some(cand_norm_by_idx[ci].clone()),
                role_kind: cand.role_kind.clone(),
                default_selected: false,
                ..ItemDiff::default()
            };
            for sid in &cand.collided_section_ids {
                if let Some(meta) = base_meta_by_id.get(sid)
                    && is_section_pinned(snap_copy.as_ref(), meta)
                {
                    item.include_mode = IncludeMode::Pinned;
                    item.source_id = meta.source_id.clone();
                    item.target_spec_id = meta.source_spec_id.clone();
                    item.permission_violations.push(PermissionViolation {
                        block_id: Some(sid.clone()),
                        code: CODE_PINNED_SOURCE_READONLY.to_string(),
                        path: format!("/section/{sid}"),
                        message: format!("Section '{sid}' belongs to a pinned read-only source"),
                    });
                }
            }
            items.push(item);
            continue;
        }

        if let Some(p) = pair_by_cand.get(&ci) {
            let base_sec = &base_sections[p.base_idx];
            let base_id = base_sec
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let base_meta = base_meta_by_id.get(&base_id).cloned().unwrap_or_default();
            let cur_sec = current_by_id.get(&base_id);
            let cur_norm = normalize_section_for_compare(
                cur_sec,
                &NormalizeOptions {
                    readonly_markers: readonly_markers.clone(),
                    req_nesting_level: base_meta.req_nesting_level,
                    asset_dims_by_id: asset_dims.clone(),
                },
            );
            let cur_sig = canonical_section_content_signature(cur_norm.as_ref(), &empty_opts);
            let base_sig = &base_sig_by_idx[p.base_idx];
            let imp_sig = &cand_sig_by_idx[ci];

            let imp_title_changed = cand.has_title_header
                && (cand.title != base_meta.title
                    || (!cand.foreign_key.is_empty() && cand.foreign_key != base_meta.foreign_key));
            let cur_meta_opt = opts.current_section_meta.get(&base_id);
            let cur_title_changed = cur_meta_opt.is_some_and(|cm| {
                cm.title != base_meta.title || cm.foreign_key != base_meta.foreign_key
            });
            let (prev_base_id, next_base_id) =
                neighbor_base_ids(ci, candidates.len(), &cand_to_base_id);

            let imp_changed = imp_sig != base_sig || imp_title_changed;
            let cur_changed = (cur_sec.is_some() && cur_sig != *base_sig) || cur_title_changed;

            let titles_equal = if let Some(cm) = cur_meta_opt
                && cand.has_title_header
            {
                cm.title == cand.title
                    && (cand.foreign_key.is_empty() || cand.foreign_key == cm.foreign_key)
            } else {
                imp_title_changed == cur_title_changed
            };

            let kind = if matches!(
                p.method,
                MatchMethod::SuggestedHigh | MatchMethod::SuggestedMedium
            ) {
                ChangeKind::SuggestedPair
            } else if !imp_changed {
                ChangeKind::Unchanged
            } else if !cur_changed {
                ChangeKind::Modified
            } else if cur_sig == *imp_sig && titles_equal {
                ChangeKind::Converged
            } else {
                ChangeKind::Conflict
            };

            let moved = matches!(
                p.method,
                MatchMethod::ExactAnchor | MatchMethod::ExactKey | MatchMethod::ExactContent
            ) && !in_lis.contains(&p.base_idx);
            let degraded = section_has_degraded_block(base_sec, &degraded_set);
            let rewrite_ratio = if imp_changed {
                1.0 - bigram_dice_similarity(&base_text_by_idx[p.base_idx], &cand_text_by_idx[ci])
            } else {
                0.0
            };

            let mut imp_for_diff = cand_norm_by_idx[ci].clone();
            if let Some(obj) = imp_for_diff.as_object_mut() {
                obj.insert("id".to_string(), Value::String(base_id.clone()));
            }
            let mut imp_aligned_sec = inherit_block_ids_with_options(
                &base_norm_by_idx[p.base_idx],
                &imp_for_diff,
                &InheritBlockIdOptions {
                    pinned_right_to_left_id: cand.block_bookmarks.clone(),
                    external_used_ids: HashSet::new(),
                    positional_fallback: true,
                },
            );
            if let Some(obj) = imp_aligned_sec.as_object_mut() {
                obj.insert("id".to_string(), Value::String(base_id.clone()));
            }
            let summary = compute_block_diff_summary(&base_norm_by_idx[p.base_idx], &imp_aligned_sec);

            let pinned = is_section_pinned(snap_copy.as_ref(), &base_meta);
            let fk = if !base_meta.foreign_key.trim().is_empty() {
                base_meta.foreign_key.clone()
            } else {
                cand.foreign_key.clone()
            };
            let mut item = ItemDiff {
                item_id: next_item_id(),
                kind,
                match_method: p.method,
                similarity: p.score,
                base_section_id: base_id.clone(),
                base_object_id: base_meta.object_id.clone(),
                role_kind: base_meta.role_kind.clone(),
                foreign_key: fk,
                imported_title: cand.title.clone(),
                imported_foreign_key: cand.foreign_key.clone(),
                imported_block_pins: cand.block_bookmarks.clone(),
                target_spec_id: base_meta.source_spec_id.clone(),
                source_id: base_meta.source_id.clone(),
                include_mode: effective_include_mode(snap_copy.as_ref(), &base_meta),
                moved,
                rewrite_ratio,
                degraded_warning: degraded,
                base_section: Some(base_norm_by_idx[p.base_idx].clone()),
                imported_section: Some(imp_for_diff),
                current_section: cur_norm,
                block_diff_summary: Some(summary),
                default_selected: false,
                insert_after_base_id: prev_base_id,
                insert_before_base_id: next_base_id,
                ..ItemDiff::default()
            };

            if review_mode {
                item.default_selected = false;
                if kind != ChangeKind::Unchanged {
                    item.kind = ChangeKind::Unchanged;
                    item.moved = false;
                    item.permission_violations.push(PermissionViolation {
                        block_id: Some(base_id.clone()),
                        code: CODE_REVIEW_MODE_READONLY.to_string(),
                        path: format!("/section/{base_id}"),
                        message: "Review-mode imports ignore body and outline modifications"
                            .to_string(),
                    });
                }
            } else if pinned
                && (matches!(
                    kind,
                    ChangeKind::Modified | ChangeKind::Conflict | ChangeKind::SuggestedPair
                ) || moved)
            {
                item.default_selected = false;
                item.permission_violations.push(PermissionViolation {
                    block_id: Some(base_id.clone()),
                    code: CODE_PINNED_SOURCE_READONLY.to_string(),
                    path: format!("/section/{base_id}"),
                    message: format!("Section '{base_id}' belongs to a pinned read-only source"),
                });
            } else if kind == ChangeKind::Modified && !degraded {
                item.default_selected = true;
            }
            items.push(item);
            continue;
        }

        // Unmatched imported candidate -> added.
        let (prev_base_id, next_base_id) =
            neighbor_base_ids(ci, candidates.len(), &cand_to_base_id);
        let (target_spec_id, source_id, inc_mode, ambiguous) = resolve_added_boundary(
            ci,
            candidates.len(),
            &cand_to_base_id,
            &base_meta_by_id,
            snap_copy.as_ref(),
            is_composite,
            &scope_id,
            opts.is_source_writable,
        );
        let mut item = ItemDiff {
            item_id: next_item_id(),
            kind: ChangeKind::Added,
            role_kind: cand.role_kind.clone(),
            foreign_key: cand.foreign_key.clone(),
            imported_title: cand.title.clone(),
            imported_foreign_key: cand.foreign_key.clone(),
            target_spec_id,
            source_id,
            include_mode: inc_mode,
            boundary_ambiguous: ambiguous,
            imported_section: Some(cand_norm_by_idx[ci].clone()),
            default_selected: false,
            insert_after_base_id: prev_base_id,
            insert_before_base_id: next_base_id,
            ..ItemDiff::default()
        };
        if review_mode {
            item.permission_violations.push(PermissionViolation {
                block_id: None,
                code: CODE_REVIEW_MODE_READONLY.to_string(),
                path: "/content".to_string(),
                message: "Review-mode imports ignore newly added sections".to_string(),
            });
        }
        items.push(item);
    }

    // Emit missing base sections respecting ScopeFilter.
    for (bi, base_sec) in base_sections.iter().enumerate() {
        if used_base[bi] {
            continue;
        }
        let base_id = base_sec
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if collided_consumed.contains(&base_id) {
            continue;
        }
        let meta = base_meta_by_id.get(&base_id).cloned().unwrap_or_default();
        if has_object_filter
            && !exported_obj_set.contains(&meta.object_id)
            && !exported_obj_set.contains(&base_id)
        {
            continue;
        }
        let mut item = ItemDiff {
            item_id: next_item_id(),
            kind: ChangeKind::Missing,
            base_section_id: base_id.clone(),
            base_object_id: meta.object_id.clone(),
            role_kind: meta.role_kind.clone(),
            foreign_key: meta.foreign_key.clone(),
            target_spec_id: meta.source_spec_id.clone(),
            source_id: meta.source_id.clone(),
            include_mode: effective_include_mode(snap_copy.as_ref(), &meta),
            base_section: Some(base_norm_by_idx[bi].clone()),
            current_section: normalize_section_for_compare(
                current_by_id.get(&base_id),
                &NormalizeOptions {
                    readonly_markers: readonly_markers.clone(),
                    req_nesting_level: meta.req_nesting_level,
                    asset_dims_by_id: asset_dims.clone(),
                },
            ),
            degraded_warning: section_has_degraded_block(base_sec, &degraded_set),
            default_selected: false,
            ..ItemDiff::default()
        };
        if review_mode {
            item.permission_violations.push(PermissionViolation {
                block_id: Some(base_id.clone()),
                code: CODE_REVIEW_MODE_READONLY.to_string(),
                path: format!("/section/{base_id}"),
                message: "Review-mode imports ignore missing sections".to_string(),
            });
        } else if is_section_pinned(snap_copy.as_ref(), &meta) {
            item.permission_violations.push(PermissionViolation {
                block_id: Some(base_id.clone()),
                code: CODE_PINNED_SOURCE_READONLY.to_string(),
                path: format!("/section/{base_id}"),
                message: format!("Section '{base_id}' belongs to a pinned read-only source"),
            });
        }
        items.push(item);
    }

    let comments = build_comment_deltas(
        &rt.comments,
        &block_to_cand,
        &cand_to_base_id,
        &candidates,
        &base_meta_by_id,
        &opts.existing_comment_hashes,
    );

    if let (Some(policy), Some(cur_doc)) = (opts.live_policy, current_doc)
        && !review_mode
    {
        apply_permission_pre_checks(&mut items, cur_doc, policy, &opts.permission_options);
    }

    let mut summary = ImportReportSummary::default();
    for it in &items {
        match it.kind {
            ChangeKind::Unchanged => summary.unchanged += 1,
            ChangeKind::Modified => summary.modified += 1,
            ChangeKind::Added => summary.added += 1,
            ChangeKind::Missing => summary.missing += 1,
            ChangeKind::Conflict => summary.conflict += 1,
            ChangeKind::SuggestedPair => summary.suggested_pair += 1,
            ChangeKind::MergedConflict => summary.merged_conflict += 1,
            // Converged intentionally does not increment any summary counter (mirrors Go).
            ChangeKind::Converged => {}
        }
        if it.moved {
            summary.moved += 1;
        }
        if !it.permission_violations.is_empty() {
            summary.permission_denied += 1;
        }
    }
    for cm in &comments {
        if !cm.already_imported {
            summary.comments_new += 1;
        }
    }

    Ok(ImportReport {
        protocol_version: PROTOCOL_VERSION,
        source_format: "docx".to_string(),
        export_mode,
        export_id,
        scope_type: ScopeType::Specification,
        is_composite,
        scope_id,
        base_revision: base_rev_opt,
        current_revision: opts.current_revision,
        fingerprint_source: fp_source,
        warnings,
        items,
        comments,
        relation_diffs: Vec::new(),
        summary,
        snapshot: snap_copy,
    })
}

fn section_match_signature(role: &RoleKind, title: &str, body_sig: &str) -> String {
    format!("{}|{}|{body_sig}", role.as_str(), title.trim())
}

fn section_has_degraded_block(sec: &Value, degraded: &HashSet<String>) -> bool {
    if degraded.is_empty() {
        return false;
    }
    fn walk(node: &Value, degraded: &HashSet<String>) -> bool {
        match node {
            Value::Object(map) => {
                if let Some(id) = map.get("id").and_then(Value::as_str)
                    && degraded.contains(id)
                {
                    return true;
                }
                map.get("content").is_some_and(|ch| walk(ch, degraded))
            }
            Value::Array(arr) => arr.iter().any(|c| walk(c, degraded)),
            _ => false,
        }
    }
    walk(sec, degraded)
}

fn compute_block_diff_summary(base_sec: &Value, imp_sec: &Value) -> BlockDiffSummary {
    let base_children = base_sec
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let imp_children = imp_sec
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut base_by_id: HashMap<&str, usize> = HashMap::with_capacity(base_children.len());
    let mut base_sig: HashMap<&str, String> = HashMap::with_capacity(base_children.len());
    for (i, raw) in base_children.iter().enumerate() {
        if let Some(id) = raw.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            base_by_id.insert(id, i);
            base_sig.insert(id, canonical_block_signature_value(raw));
        }
    }

    let mut summary = BlockDiffSummary::default();
    let mut seen: HashSet<&str> = HashSet::with_capacity(imp_children.len());
    let mut order_pairs: Vec<IndexPair> = Vec::new();
    for (j, raw) in imp_children.iter().enumerate() {
        let Some(id) = raw.get("id").and_then(Value::as_str) else {
            summary.added += 1;
            continue;
        };
        let Some(&bi) = base_by_id.get(id) else {
            summary.added += 1;
            continue;
        };
        seen.insert(id);
        order_pairs.push(IndexPair {
            left: bi,
            right: j,
            score: 0.0,
            dist: 0,
        });
        if canonical_block_signature_value(raw) != base_sig[id] {
            summary.modified += 1;
        }
    }
    for id in base_by_id.keys() {
        if !seen.contains(id) {
            summary.removed += 1;
        }
    }
    let lis = longest_increasing_index_pairs(&order_pairs);
    summary.moved = order_pairs.len().saturating_sub(lis.len());
    summary
}

fn neighbor_base_ids(
    ci: usize,
    total: usize,
    cand_to_base: &HashMap<usize, String>,
) -> (String, String) {
    let mut prev_id = String::new();
    for i in (0..ci).rev() {
        if let Some(id) = cand_to_base.get(&i).filter(|s| !s.is_empty()) {
            prev_id = id.clone();
            break;
        }
    }
    let mut next_id = String::new();
    for i in (ci + 1)..total {
        if let Some(id) = cand_to_base.get(&i).filter(|s| !s.is_empty()) {
            next_id = id.clone();
            break;
        }
    }
    (prev_id, next_id)
}

#[allow(clippy::too_many_arguments)]
fn resolve_added_boundary(
    ci: usize,
    total: usize,
    cand_to_base: &HashMap<usize, String>,
    base_meta: &HashMap<String, SectionMeta>,
    snap: Option<&ExportSnapshot>,
    is_composite: bool,
    default_spec_id: &str,
    is_writable: Option<&IsSourceWritableFn<'_>>,
) -> (String, String, IncludeMode, bool) {
    if !is_composite {
        return (
            default_spec_id.to_string(),
            String::new(),
            IncludeMode::Own,
            false,
        );
    }
    let check_meta = |meta: &SectionMeta| -> Option<(String, String, IncludeMode)> {
        if meta.source_spec_id.is_empty() || is_section_pinned(snap, meta) {
            return None;
        }
        if let Some(cb) = is_writable
            && !cb(&meta.source_id, &meta.source_spec_id)
        {
            return None;
        }
        Some((
            meta.source_spec_id.clone(),
            meta.source_id.clone(),
            effective_include_mode(snap, meta),
        ))
    };
    for i in (0..ci).rev() {
        if let Some(id) = cand_to_base.get(&i) {
            if let Some(meta) = base_meta.get(id)
                && let Some((spec_id, src_id, mode)) = check_meta(meta)
            {
                return (spec_id, src_id, mode, false);
            }
            break;
        }
    }
    for i in (ci + 1)..total {
        if let Some(id) = cand_to_base.get(&i) {
            if let Some(meta) = base_meta.get(id)
                && let Some((spec_id, src_id, mode)) = check_meta(meta)
            {
                return (spec_id, src_id, mode, false);
            }
            break;
        }
    }
    (String::new(), String::new(), IncludeMode::Unset, true)
}

fn build_comment_deltas(
    raw_comments: &[RoundTripComment],
    block_to_cand: &HashMap<usize, usize>,
    cand_to_base_id: &HashMap<usize, String>,
    candidates: &[ReconstructedSection],
    base_meta_by_id: &HashMap<String, SectionMeta>,
    existing_hashes: &HashSet<String>,
) -> Vec<CommentDelta> {
    let mut out = Vec::with_capacity(raw_comments.len());
    for cm in raw_comments {
        let mut target_sec_id = String::new();
        let mut target_obj_id = String::new();
        if cm.anchored
            && cm.start_block >= 0
            && let Some(&ci) = block_to_cand.get(&(cm.start_block as usize))
        {
            if let Some(sid) = cand_to_base_id.get(&ci).filter(|s| !s.is_empty()) {
                target_sec_id = sid.clone();
                if let Some(m) = base_meta_by_id.get(sid) {
                    target_obj_id = m.object_id.clone();
                }
            } else if let Some(cand) = candidates.get(ci)
                && let Some(sid) = cand.collided_section_ids.first()
            {
                target_sec_id = sid.clone();
                if let Some(m) = base_meta_by_id.get(sid) {
                    target_obj_id = m.object_id.clone();
                }
            }
        }
        let target_key = if !target_obj_id.is_empty() {
            target_obj_id.as_str()
        } else if !target_sec_id.is_empty() {
            target_sec_id.as_str()
        } else {
            "document"
        };
        let hash = compute_comment_dedupe_hash(target_key, &cm.author, &cm.date, &cm.text);
        let already = existing_hashes.contains(&hash);
        out.push(CommentDelta {
            external_comment_id: cm.id.clone(),
            imported_author: cm.author.clone(),
            imported_initials: cm.initials.clone(),
            imported_created_at: cm.date.clone(),
            text: cm.text.clone(),
            target_section_id: target_sec_id,
            target_object_id: target_obj_id,
            dedupe_hash: hash,
            already_imported: already,
        });
    }
    out
}

/// Builds an idempotent SHA-256 hash over `(targetID, author, createdAt, normalizedText)`.
pub fn compute_comment_dedupe_hash(
    target_id: &str,
    author: &str,
    created_at: &str,
    text: &str,
) -> String {
    let payload = [
        "df-rt-comment-v1",
        target_id.trim(),
        author.trim(),
        created_at.trim(),
        &normalize_comment_dedupe_text(text),
    ]
    .join("|");
    sha256_hex(payload.as_bytes())
}
