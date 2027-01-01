//! Two-step real-time `BlockPermission` gate for ReqIF round-trip imports.

use std::collections::{HashMap, HashSet};

use kdoc_core::permissions::{
    BlockPermissionConfig, PermissionViolation as CorePermissionViolation,
    ValidatePermissionOptions, validate_block_permission_changes,
};
use kdoc_transfer::{
    BlockIdAllocator, InheritBlockIdOptions, inherit_block_ids_with_options,
};
use serde_json::Value;

use crate::ReqIFError;

use super::{
    ApplyAction, ApplyDecision, ApplyItemResult, ApplyValidationResult,
    CODE_PINNED_SOURCE_READONLY, ChangeKind, IncludeMode, PermissionViolation,
    ReqIFExportSnapshot, RoundTripImportReport, RoundTripItemDiff, SectionMeta,
};

pub struct ApplyOptions<'a> {
    pub snapshot: Option<&'a ReqIFExportSnapshot>,
    pub live_policy: &'a BlockPermissionConfig,
    pub permission_options: ValidatePermissionOptions<'a>,
}

pub(crate) fn is_section_pinned(snap: Option<&ReqIFExportSnapshot>, meta: &SectionMeta) -> bool {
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

pub(crate) fn is_object_pinned(
    snap: Option<&ReqIFExportSnapshot>,
    obj_id: &str,
    sec_id: &str,
) -> bool {
    let Some(s) = snap else {
        return false;
    };
    if !sec_id.is_empty()
        && let Some(meta) = s.section_meta.get(sec_id)
        && is_section_pinned(Some(s), meta)
    {
        return true;
    }
    if !obj_id.is_empty() {
        for meta in s.section_meta.values() {
            if meta.object_id == obj_id && is_section_pinned(Some(s), meta) {
                return true;
            }
        }
    }
    false
}

fn item_is_pinned(
    snap: Option<&ReqIFExportSnapshot>,
    it: &RoundTripItemDiff,
    override_base_id: &str,
) -> bool {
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
    if !it.source_id.is_empty()
        && let Some(src) = s.source_scopes.get(&it.source_id)
        && src.include_mode == IncludeMode::Pinned
    {
        return true;
    }
    is_object_pinned(Some(s), &it.base_object_id, &it.base_section_id)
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

pub(crate) fn apply_reqif_permission_pre_checks(
    items: &mut [RoundTripItemDiff],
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
            ChangeKind::Modified => {
                if it.imported_section.is_none() {
                    continue;
                }
                ApplyAction::ApplyImported
            }
            ChangeKind::Added => {
                if it.imported_section.is_none() {
                    continue;
                }
                ApplyAction::CreateNew
            }
            ChangeKind::Missing => {
                if it.base_section_id.is_empty() {
                    continue;
                }
                ApplyAction::DetachHierarchy
            }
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
                let res = validate_block_permission_changes(
                    current_doc,
                    &candidate,
                    live_policy,
                    perm_opts,
                );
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

/// Executes the two-step real-time permission gate:
/// 1. Hard-blocks pinned composite sources regardless of HEAD permissions.
/// 2. Inherits child block IDs inside paired sections BEFORE validating,
///    isolates per-item outcomes, merges accepted items, and re-validates.
pub fn build_and_validate_next_document(
    report: &RoundTripImportReport,
    current_doc: &Value,
    decisions: &[ApplyDecision],
    opts: &ApplyOptions<'_>,
) -> Result<ApplyValidationResult, ReqIFError> {
    if !current_doc.is_object() {
        return Err(ReqIFError::InvalidInput(
            "currentDoc must be an object".to_string(),
        ));
    }
    let snap = opts.snapshot.or(report.snapshot.as_ref());
    let item_by_id: HashMap<&str, &RoundTripItemDiff> = report
        .items
        .iter()
        .map(|it| (it.item_id.as_str(), it))
        .collect();

    let mut out = ApplyValidationResult {
        ok: true,
        final_next_doc: None,
        item_results: Vec::with_capacity(decisions.len()),
        final_violations: Vec::new(),
    };
    let base_ids = collect_all_doc_ids(current_doc);
    let mut accepted: Vec<(&RoundTripItemDiff, &ApplyDecision)> = Vec::new();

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
                    message: "Pinned source sections are unconditionally read-only".to_string(),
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

fn build_single_candidate_doc(
    current_doc: &Value,
    it: &RoundTripItemDiff,
    dec: &ApplyDecision,
    reserved_ids: &HashSet<String>,
) -> Result<Value, ReqIFError> {
    let mut candidate = current_doc.clone();
    apply_item_mutation(&mut candidate, it, dec, reserved_ids)?;
    Ok(candidate)
}

fn apply_item_mutation(
    doc: &mut Value,
    it: &RoundTripItemDiff,
    dec: &ApplyDecision,
    used_ids: &HashSet<String>,
) -> Result<(), ReqIFError> {
    let Some(content) = doc.get_mut("content").and_then(Value::as_array_mut) else {
        return Err(ReqIFError::InvalidInput(
            "document missing content array".to_string(),
        ));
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
                    ReqIFError::InvalidInput(format!(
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
                return Err(ReqIFError::InvalidInput(format!(
                    "target section {target_id:?} not found in currentDoc"
                )));
            };
            let cur_sec = content[idx].clone();
            let mut src_sec = dec
                .merged_section
                .clone()
                .or_else(|| it.imported_section.clone())
                .ok_or_else(|| {
                    ReqIFError::InvalidInput(format!(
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
                    external_used_ids: used_ids.clone(),
                    positional_fallback: true,
                    ..Default::default()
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
            } else if let Some(hc) = &it.hierarchy_change {
                dest_idx = hc.imported_position;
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
