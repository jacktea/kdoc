//! Two-step real-time block permission gate mirroring
//! `transfer/docxroundtrip/permissions.go`.

use std::collections::HashSet;

use kdoc_core::permissions::{
    BlockPermissionConfig, PermissionViolation as CorePermissionViolation,
    ValidatePermissionOptions, validate_block_permission_changes,
};
use kdoc_transfer::{
    BlockIdAllocator, InheritBlockIdOptions, inherit_block_ids_with_options,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::DocxError;

use super::model::{
    ApplyAction, ApplyDecision, CODE_PINNED_SOURCE_READONLY, CODE_REVIEW_MODE_READONLY, ChangeKind,
    ExportMode, ExportSnapshot, ImportReport, IncludeMode, ItemDiff, PermissionViolation,
    SectionMeta,
};

/// Options for `build_and_validate_next_document`.
pub struct ApplyOptions<'a> {
    pub snapshot: Option<&'a ExportSnapshot>,
    pub live_policy: &'a BlockPermissionConfig,
    pub permission_options: ValidatePermissionOptions<'a>,
}

/// Per-item isolated permission validation outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyItemResult {
    pub item_id: String,
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<PermissionViolation>,
}

/// Aggregated result of the two-step apply & validation gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyValidationResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_next_doc: Option<Value>,
    pub item_results: Vec<ApplyItemResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub final_violations: Vec<PermissionViolation>,
}

pub(crate) fn effective_include_mode(
    snap: Option<&ExportSnapshot>,
    meta: &SectionMeta,
) -> IncludeMode {
    if let Some(s) = snap
        && !meta.source_id.is_empty()
        && let Some(src) = s.source_scopes.get(&meta.source_id)
        && !src.include_mode.is_empty()
    {
        return src.include_mode.clone();
    }
    meta.include_mode.clone()
}

pub(crate) fn is_section_pinned(snap: Option<&ExportSnapshot>, meta: &SectionMeta) -> bool {
    if meta.include_mode == IncludeMode::Pinned {
        return true;
    }
    let Some(s) = snap else {
        return false;
    };
    if !meta.source_id.is_empty()
        && let Some(src) = s.source_scopes.get(&meta.source_id)
        && src.include_mode == IncludeMode::Pinned
    {
        return true;
    }
    if !meta.source_spec_id.is_empty() && !s.source_scopes.is_empty() {
        let mut saw_pinned = false;
        let mut saw_writable = false;
        for src in s.source_scopes.values() {
            if src.spec_id == meta.source_spec_id {
                if src.include_mode == IncludeMode::Pinned {
                    saw_pinned = true;
                } else {
                    saw_writable = true;
                }
            }
        }
        if saw_pinned && !saw_writable {
            return true;
        }
    }
    false
}

fn collect_all_doc_ids(doc: &Value) -> HashSet<String> {
    let mut used = HashSet::new();
    fn walk(node: &Value, used: &mut HashSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(id) = map.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    used.insert(id.to_string());
                }
                if let Some(ch) = map.get("content") {
                    walk(ch, used);
                }
            }
            Value::Array(arr) => {
                for c in arr {
                    walk(c, used);
                }
            }
            _ => {}
        }
    }
    walk(doc, &mut used);
    used
}

fn convert_violations(in_v: Vec<CorePermissionViolation>) -> Vec<PermissionViolation> {
    in_v.into_iter()
        .map(|v| PermissionViolation {
            block_id: v.block_id,
            code: v.code,
            path: v.path,
            message: v.message,
        })
        .collect()
}

pub(crate) fn apply_permission_pre_checks(
    items: &mut [ItemDiff],
    current_doc: &Value,
    live_policy: &BlockPermissionConfig,
    perm_opts: &ValidatePermissionOptions<'_>,
) {
    let all_ids = collect_all_doc_ids(current_doc);
    for it in items {
        if !it.permission_violations.is_empty() {
            it.default_selected = false;
            continue;
        }
        let action = match it.kind {
            ChangeKind::Modified => ApplyAction::ApplyImported,
            ChangeKind::Added => ApplyAction::CreateNew,
            ChangeKind::Missing => ApplyAction::DetachHierarchy,
            _ => continue,
        };
        let dec = ApplyDecision {
            item_id: it.item_id.clone(),
            action,
            target_base_section_id: String::new(),
            target_spec_id: String::new(),
            apply_move: false,
            merged_section: None,
        };
        match build_single_candidate_doc(current_doc, it, &dec, &all_ids) {
            Ok(candidate) => {
                let res =
                    validate_block_permission_changes(current_doc, &candidate, live_policy, perm_opts);
                if !res.ok {
                    it.default_selected = false;
                    it.permission_violations = convert_violations(res.violations);
                }
            }
            Err(err) => {
                it.default_selected = false;
                it.permission_violations.push(PermissionViolation {
                    block_id: nullable_id(&it.base_section_id),
                    code: "candidate_build_error".to_string(),
                    path: format!("/section/{}", it.base_section_id),
                    message: err.to_string(),
                });
            }
        }
    }
}

/// Executes the mandatory two-step real-time permission gate:
/// 1. Hard-blocks review-mode body mutations and pinned composite sources.
/// 2. Inherits child block IDs inside every paired section BEFORE calling
///    `validate_block_permission_changes`, isolates per-item violations,
///    merges accepted items, and runs a final full-document validation check.
pub fn build_and_validate_next_document(
    report: &ImportReport,
    current_doc: &Value,
    decisions: &[ApplyDecision],
    opts: &ApplyOptions<'_>,
) -> Result<ApplyValidationResult, DocxError> {
    if !current_doc.is_object() {
        return Err(DocxError::RoundTrip(
            "currentDoc must be an object".to_string(),
        ));
    }
    let snap = opts.snapshot.or(report.snapshot.as_ref());
    let mut item_by_id = std::collections::HashMap::with_capacity(report.items.len());
    for it in &report.items {
        item_by_id.insert(it.item_id.as_str(), it);
    }

    let mut out = ApplyValidationResult {
        ok: true,
        final_next_doc: None,
        item_results: Vec::with_capacity(decisions.len()),
        final_violations: Vec::new(),
    };

    let base_ids = collect_all_doc_ids(current_doc);
    let mut accepted: Vec<(&ItemDiff, &ApplyDecision)> = Vec::new();

    for dec in decisions {
        if matches!(
            dec.action,
            ApplyAction::KeepCurrent
                | ApplyAction::ConvertToComment
                | ApplyAction::MarkDeprecated
        ) {
            out.item_results.push(ApplyItemResult {
                item_id: dec.item_id.clone(),
                accepted: true,
                violations: Vec::new(),
            });
            continue;
        }
        let Some(&it) = item_by_id.get(dec.item_id.as_str()) else {
            out.ok = false;
            out.item_results.push(ApplyItemResult {
                item_id: dec.item_id.clone(),
                accepted: false,
                violations: vec![PermissionViolation {
                    block_id: None,
                    code: "unknown_item".to_string(),
                    path: String::new(),
                    message: format!("item {:?} not found in report", dec.item_id),
                }],
            });
            continue;
        };
        if report.export_mode == ExportMode::Review {
            out.ok = false;
            out.item_results.push(ApplyItemResult {
                item_id: dec.item_id.clone(),
                accepted: false,
                violations: vec![PermissionViolation {
                    block_id: nullable_id(&it.base_section_id),
                    code: CODE_REVIEW_MODE_READONLY.to_string(),
                    path: format!("/section/{}", it.base_section_id),
                    message: "Review-mode imports forbid modifying document body or outline"
                        .to_string(),
                }],
            });
            continue;
        }
        if item_is_pinned(snap, it, &dec.target_base_section_id) {
            let target = first_non_empty(&dec.target_base_section_id, &it.base_section_id);
            out.ok = false;
            out.item_results.push(ApplyItemResult {
                item_id: dec.item_id.clone(),
                accepted: false,
                violations: vec![PermissionViolation {
                    block_id: nullable_id(target),
                    code: CODE_PINNED_SOURCE_READONLY.to_string(),
                    path: format!("/section/{target}"),
                    message: "Pinned source sections are unconditionally read-only regardless of HEAD permissions".to_string(),
                }],
            });
            continue;
        }
        if it.kind == ChangeKind::MergedConflict
            && dec.action == ApplyAction::ApplyImported
            && dec.merged_section.is_none()
        {
            let joined = it.collided_section_ids.join(",");
            out.ok = false;
            out.item_results.push(ApplyItemResult {
                item_id: dec.item_id.clone(),
                accepted: false,
                violations: vec![PermissionViolation {
                    block_id: nullable_id(&joined),
                    code: "merged_conflict_requires_resolution".to_string(),
                    path: "/content".to_string(),
                    message: "Merged bookmark conflict requires an explicit mergedSection"
                        .to_string(),
                }],
            });
            continue;
        }

        match build_single_candidate_doc(current_doc, it, dec, &base_ids) {
            Ok(candidate) => {
                let res = validate_block_permission_changes(
                    current_doc,
                    &candidate,
                    opts.live_policy,
                    &opts.permission_options,
                );
                if !res.ok {
                    out.ok = false;
                    out.item_results.push(ApplyItemResult {
                        item_id: dec.item_id.clone(),
                        accepted: false,
                        violations: convert_violations(res.violations),
                    });
                } else {
                    out.item_results.push(ApplyItemResult {
                        item_id: dec.item_id.clone(),
                        accepted: true,
                        violations: Vec::new(),
                    });
                    accepted.push((it, dec));
                }
            }
            Err(err) => {
                out.ok = false;
                out.item_results.push(ApplyItemResult {
                    item_id: dec.item_id.clone(),
                    accepted: false,
                    violations: vec![PermissionViolation {
                        block_id: nullable_id(&it.base_section_id),
                        code: "candidate_build_error".to_string(),
                        path: String::new(),
                        message: err.to_string(),
                    }],
                });
            }
        }
    }

    // Step 2: Merge all accepted mutations and run final full-document validation.
    let mut final_doc = current_doc.clone();
    let mut used_ids = collect_all_doc_ids(&final_doc);
    for (it, dec) in accepted {
        if let Err(err) = apply_item_mutation(&mut final_doc, it, dec, &used_ids) {
            out.ok = false;
            out.final_violations.push(PermissionViolation {
                block_id: nullable_id(&it.base_section_id),
                code: "apply_error".to_string(),
                path: String::new(),
                message: err.to_string(),
            });
            return Ok(out);
        }
        used_ids.extend(collect_all_doc_ids(&final_doc));
    }

    let final_check = validate_block_permission_changes(
        current_doc,
        &final_doc,
        opts.live_policy,
        &opts.permission_options,
    );
    if !final_check.ok {
        out.ok = false;
        out.final_violations = convert_violations(final_check.violations);
    }
    out.final_next_doc = Some(final_doc);
    Ok(out)
}

fn item_is_pinned(snap: Option<&ExportSnapshot>, it: &ItemDiff, override_base_id: &str) -> bool {
    if it.include_mode == IncludeMode::Pinned {
        return true;
    }
    let Some(s) = snap else {
        return false;
    };
    if !override_base_id.is_empty()
        && let Some(meta) = s.section_meta.get(override_base_id)
        && is_section_pinned(Some(s), meta)
    {
        return true;
    }
    if !it.base_section_id.is_empty()
        && let Some(meta) = s.section_meta.get(&it.base_section_id)
        && is_section_pinned(Some(s), meta)
    {
        return true;
    }
    if !it.source_id.is_empty()
        && let Some(src) = s.source_scopes.get(&it.source_id)
        && src.include_mode == IncludeMode::Pinned
    {
        return true;
    }
    for cid in &it.collided_section_ids {
        if let Some(meta) = s.section_meta.get(cid)
            && is_section_pinned(Some(s), meta)
        {
            return true;
        }
    }
    false
}

fn build_single_candidate_doc(
    current_doc: &Value,
    it: &ItemDiff,
    dec: &ApplyDecision,
    reserved_ids: &HashSet<String>,
) -> Result<Value, DocxError> {
    let mut candidate = current_doc.clone();
    apply_item_mutation(&mut candidate, it, dec, reserved_ids)?;
    Ok(candidate)
}

fn apply_item_mutation(
    doc: &mut Value,
    it: &ItemDiff,
    dec: &ApplyDecision,
    used_ids: &HashSet<String>,
) -> Result<(), DocxError> {
    let Some(content) = doc.get_mut("content").and_then(Value::as_array_mut) else {
        return Err(DocxError::RoundTrip("document missing content array".to_string()));
    };
    let find_idx = |arr: &[Value], target_id: &str| -> Option<usize> {
        arr.iter()
            .position(|v| v.get("id").and_then(Value::as_str) == Some(target_id))
    };

    match dec.action {
        ApplyAction::DetachHierarchy => {
            let target_id = first_non_empty(&dec.target_base_section_id, &it.base_section_id);
            if let Some(idx) = find_idx(content, target_id) {
                content.remove(idx);
            }
            Ok(())
        }
        ApplyAction::CreateNew => {
            let mut new_sec = dec
                .merged_section
                .clone()
                .or_else(|| it.imported_section.clone())
                .ok_or_else(|| {
                    DocxError::RoundTrip(format!(
                        "missing importedSection for added item {:?}",
                        it.item_id
                    ))
                })?;
            let mut alloc = BlockIdAllocator::with_used(used_ids.clone());
            assign_fresh_section_ids(&mut new_sec, &mut alloc);
            let mut insert_at = content.len();
            if !it.insert_after_base_id.is_empty() {
                if let Some(idx) = find_idx(content, &it.insert_after_base_id) {
                    insert_at = idx + 1;
                } else if !it.insert_before_base_id.is_empty()
                    && let Some(bi) = find_idx(content, &it.insert_before_base_id)
                {
                    insert_at = bi;
                }
            } else if !it.insert_before_base_id.is_empty()
                && let Some(bi) = find_idx(content, &it.insert_before_base_id)
            {
                insert_at = bi;
            }
            content.insert(insert_at, new_sec);
            Ok(())
        }
        ApplyAction::ApplyImported | ApplyAction::PairWithBase => {
            let target_id = first_non_empty(&dec.target_base_section_id, &it.base_section_id);
            let Some(idx) = find_idx(content, target_id) else {
                return Err(DocxError::RoundTrip(format!(
                    "target section {target_id:?} not found in currentDoc"
                )));
            };
            let cur_sec = content[idx].clone();
            let mut src_sec = dec
                .merged_section
                .clone()
                .or_else(|| it.imported_section.clone())
                .ok_or_else(|| {
                    DocxError::RoundTrip(format!(
                        "missing importedSection for item {:?}",
                        it.item_id
                    ))
                })?;
            if let Some(obj) = src_sec.as_object_mut() {
                obj.insert("id".to_string(), Value::String(target_id.to_string()));
            }
            let mut inherited = inherit_block_ids_with_options(
                &cur_sec,
                &src_sec,
                &InheritBlockIdOptions {
                    pinned_right_to_left_id: it.imported_block_pins.clone(),
                    external_used_ids: used_ids.clone(),
                    positional_fallback: true,
                },
            );
            if let Some(obj) = inherited.as_object_mut() {
                obj.insert("id".to_string(), Value::String(target_id.to_string()));
            }
            if !dec.apply_move {
                content[idx] = inherited;
                return Ok(());
            }
            content.remove(idx);
            let mut dest_idx = idx;
            if !it.insert_after_base_id.is_empty() {
                if let Some(k) = find_idx(content, &it.insert_after_base_id) {
                    dest_idx = k + 1;
                }
            } else if !it.insert_before_base_id.is_empty() {
                if let Some(k) = find_idx(content, &it.insert_before_base_id) {
                    dest_idx = k;
                }
            } else if it.moved && idx == 0 && !content.is_empty() {
                dest_idx = content.len();
            } else if it.moved && idx > 0 {
                dest_idx = idx - 1;
            }
            if dest_idx > content.len() {
                dest_idx = content.len();
            }
            content.insert(dest_idx, inherited);
            Ok(())
        }
        _ => Ok(()),
    }
}

fn assign_fresh_section_ids(node: &mut Value, alloc: &mut BlockIdAllocator) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    if obj.get("id").and_then(Value::as_str).is_some() {
        obj.insert("id".to_string(), Value::String(alloc.next_block_id()));
    }
    if let Some(children) = obj.get_mut("content").and_then(Value::as_array_mut) {
        for cm in children {
            assign_fresh_section_ids(cm, alloc);
        }
    }
}

fn first_non_empty<'a>(a: &'a str, b: &'a str) -> &'a str {
    if !a.trim().is_empty() { a } else { b }
}

fn nullable_id(id: &str) -> Option<String> {
    if id.trim().is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}
