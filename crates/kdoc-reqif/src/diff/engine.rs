//! Three-way ReqIF alignment and diff engine mirroring `transfer/reqif/diff.go`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use kdoc_core::permissions::{BlockPermissionConfig, ValidatePermissionOptions};
use kdoc_transfer::{
    IndexPair, canonical_block_signature_value, longest_increasing_index_pairs,
};
use serde_json::{Value, json};

use crate::AssetFingerprint;
use crate::ReqIFError;
use crate::date::normalize_date_utc;
use crate::mapping::{MappedDocument, MappedHierarchyNode, MappedObject, MappedRelation, MappingProfile, empty_paragraph};
use crate::model::DatatypeKind;

use super::permissions::{apply_reqif_permission_pre_checks, is_object_pinned, is_section_pinned};
use super::{
    AttributeDiff, CODE_PINNED_SOURCE_READONLY, ChangeKind, FingerprintSource, HierarchyChange,
    ImportReportSummary, IncludeMode, MatchMethod, PROTOCOL_VERSION, PermissionViolation,
    RelationDiff, ReqIFExportSnapshot, RoleKind, RoundTripImportReport, RoundTripItemDiff,
    SectionMeta,
};

pub struct DiffOptions<'a> {
    pub base: &'a MappedDocument,
    pub imported: &'a MappedDocument,
    pub current: Option<&'a MappedDocument>,
    pub snapshot: Option<&'a ReqIFExportSnapshot>,
    pub profile: Option<&'a MappingProfile>,
    pub scope_id: String,
    pub current_revision: i32,
    pub current_document: Option<&'a Value>,
    pub live_policy: Option<&'a BlockPermissionConfig>,
    pub permission_options: ValidatePermissionOptions<'a>,
}

#[derive(Clone)]
struct FlatHier {
    id: String,
    object_id: String,
    parent_id: Option<String>,
    position: usize,
    instance_key: String,
}

fn flatten_hierarchy(doc: &MappedDocument) -> Vec<FlatHier> {
    fn walk(
        nodes: &[MappedHierarchyNode],
        parent_id: Option<&str>,
        out: &mut Vec<FlatHier>,
    ) {
        for (idx, n) in nodes.iter().enumerate() {
            out.push(FlatHier {
                id: n.id.clone(),
                object_id: n.object_id.clone(),
                parent_id: parent_id.map(str::to_string),
                position: idx,
                instance_key: n.instance_key.clone(),
            });
            walk(&n.children, Some(&n.id), out);
        }
    }
    let mut out = Vec::new();
    for spec in &doc.specifications {
        walk(&spec.children, None, &mut out);
    }
    out
}

fn section_for_object(
    obj: &MappedObject,
    sec_id: &str,
) -> Value {
    let mut content = obj
        .body_kdoc
        .as_ref()
        .and_then(|b| b.get("content"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if content.is_empty() {
        content.push(empty_paragraph(format!("{sec_id}-empty")));
    }
    json!({
        "type": "section",
        "id": sec_id,
        "content": content
    })
}

/// Runs three-way alignment, attribute/hierarchy/relation diffing, scope-filter
/// subset protection, pinned lock enforcement, and optional permission pre-checks.
pub fn diff(opts: DiffOptions<'_>) -> Result<RoundTripImportReport, ReqIFError> {
    let base = opts.base;
    let imported = opts.imported;
    let current = opts.current.unwrap_or(base);
    let snap = opts.snapshot;

    let mut warnings = Vec::new();
    let scope_filter = snap.and_then(|s| s.scope_filter.as_ref());
    let exported_obj_set: Option<HashSet<&str>> = scope_filter
        .filter(|f| !f.exported_object_ids.is_empty())
        .map(|f| {
            warnings.push("scope_filter_active".to_string());
            f.exported_object_ids.iter().map(String::as_str).collect()
        });

    let base_by_id: HashMap<&str, &MappedObject> = base
        .objects
        .iter()
        .map(|o| (o.id.as_str(), o))
        .collect();
    let cur_by_id: HashMap<&str, &MappedObject> = current
        .objects
        .iter()
        .map(|o| (o.id.as_str(), o))
        .collect();
    let imp_by_id: HashMap<&str, &MappedObject> = imported
        .objects
        .iter()
        .map(|o| (o.id.as_str(), o))
        .collect();

    let base_hier = flatten_hierarchy(base);
    let imp_hier = flatten_hierarchy(imported);
    let mut base_primary_hier: HashMap<&str, &FlatHier> = HashMap::new();
    let mut base_hier_by_id: HashMap<&str, &FlatHier> = HashMap::new();
    for h in &base_hier {
        base_hier_by_id.insert(h.id.as_str(), h);
        base_primary_hier.entry(h.object_id.as_str()).or_insert(h);
    }
    let mut imp_primary_hier: HashMap<&str, &FlatHier> = HashMap::new();
    let mut imp_hier_by_id: HashMap<&str, &FlatHier> = HashMap::new();
    for h in &imp_hier {
        imp_hier_by_id.insert(h.id.as_str(), h);
        imp_primary_hier.entry(h.object_id.as_str()).or_insert(h);
    }

    let sec_meta_by_obj: HashMap<&str, &SectionMeta> = snap
        .map(|s| {
            s.section_meta
                .values()
                .map(|m| (m.object_id.as_str(), m))
                .collect()
        })
        .unwrap_or_default();

    let mut matched_base: HashSet<&str> = HashSet::new();
    let mut matched_imp: HashSet<&str> = HashSet::new();
    let mut pairs: Vec<(&MappedObject, &MappedObject, MatchMethod, bool)> = Vec::new();

    // P1: exact anchor via snapshot objectIdMap or direct SpecObject.ID.
    for imp_obj in &imported.objects {
        let mapped_base_id = snap
            .and_then(|s| s.object_id_map.get(&imp_obj.id))
            .map(String::as_str)
            .unwrap_or(imp_obj.id.as_str());
        if let Some(&base_obj) = base_by_id.get(mapped_base_id)
            && matched_base.insert(base_obj.id.as_str())
        {
            matched_imp.insert(imp_obj.id.as_str());
            pairs.push((base_obj, imp_obj, MatchMethod::ExactAnchor, false));
        }
    }

    // P2: unique non-empty ForeignKey on both unmatched sides.
    let mut base_fk_counts: BTreeMap<&str, Vec<&MappedObject>> = BTreeMap::new();
    for b in &base.objects {
        if !matched_base.contains(b.id.as_str()) && !b.foreign_key.is_empty() {
            base_fk_counts.entry(b.foreign_key.as_str()).or_default().push(b);
        }
    }
    let mut imp_fk_counts: BTreeMap<&str, Vec<&MappedObject>> = BTreeMap::new();
    for i in &imported.objects {
        if !matched_imp.contains(i.id.as_str()) && !i.foreign_key.is_empty() {
            imp_fk_counts.entry(i.foreign_key.as_str()).or_default().push(i);
        }
    }
    for (fk, b_list) in base_fk_counts {
        if b_list.len() == 1
            && let Some(i_list) = imp_fk_counts.get(fk)
            && i_list.len() == 1
        {
            let b = b_list[0];
            let i = i_list[0];
            if matched_base.insert(b.id.as_str()) && matched_imp.insert(i.id.as_str()) {
                pairs.push((b, i, MatchMethod::ExactKey, false));
            }
        }
    }

    // P3: unmatched SpecHierarchy.ID fallback (forces conflict if object changed).
    for ih in &imp_hier {
        if matched_imp.contains(ih.object_id.as_str()) {
            continue;
        }
        let mapped_hid = snap
            .and_then(|s| s.hierarchy_id_map.get(&ih.id))
            .map(String::as_str)
            .unwrap_or(ih.id.as_str());
        let Some(&bh) = base_hier_by_id.get(mapped_hid) else {
            continue;
        };
        if matched_base.contains(bh.object_id.as_str()) {
            continue;
        }
        let (Some(&b_obj), Some(&i_obj)) = (
            base_by_id.get(bh.object_id.as_str()),
            imp_by_id.get(ih.object_id.as_str()),
        ) else {
            continue;
        };
        let rebound = bh.object_id != ih.object_id;
        if rebound {
            warnings.push(format!(
                "hierarchy_rebound:{}:{}->{}",
                ih.id, bh.object_id, ih.object_id
            ));
        }
        matched_base.insert(b_obj.id.as_str());
        matched_imp.insert(i_obj.id.as_str());
        pairs.push((b_obj, i_obj, MatchMethod::ExactAnchor, rebound));
    }

    // Detect relative order moves via LIS across paired primary hierarchies.
    let mut lis_pairs: Vec<IndexPair> = Vec::new();
    for (b_obj, i_obj, _, _) in &pairs {
        if let (Some(&bh), Some(&ih)) = (
            base_primary_hier.get(b_obj.id.as_str()),
            imp_primary_hier.get(i_obj.id.as_str()),
        ) && bh.parent_id == ih.parent_id
        {
            lis_pairs.push(IndexPair {
                left: bh.position,
                right: ih.position,
                score: 1.0,
                dist: 0,
            });
        }
    }
    let in_lis: HashSet<(usize, usize)> = longest_increasing_index_pairs(&lis_pairs)
        .into_iter()
        .map(|p| (p.left, p.right))
        .collect();

    let asset_fps = snap.map(|s| &s.asset_fingerprints);
    let mut items: Vec<RoundTripItemDiff> = Vec::new();

    // Base object ordered list for neighbor anchors.
    let base_order: Vec<&str> = base.objects.iter().map(|o| o.id.as_str()).collect();
    let base_pos_by_id: HashMap<&str, usize> = base_order
        .iter()
        .enumerate()
        .map(|(i, id)| (*id, i))
        .collect();

    for (b_obj, i_obj, method, rebound) in &pairs {
        let cur_obj = cur_by_id.get(b_obj.id.as_str()).copied().unwrap_or(b_obj);
        let meta = sec_meta_by_obj.get(b_obj.id.as_str()).copied();
        let sec_id = meta
            .map(|m| m.section_id.clone())
            .unwrap_or_else(|| b_obj.id.clone());
        let pinned = meta.is_some_and(|m| is_section_pinned(snap, m))
            || is_object_pinned(snap, &b_obj.id, &sec_id);

        let attr_diffs = diff_object_attributes(
            b_obj,
            i_obj,
            cur_obj,
            base,
            imported,
            opts.profile,
            scope_filter,
            asset_fps,
            &mut warnings,
        );

        let has_conflict = attr_diffs.iter().any(|d| d.status == "conflict");
        let has_mod = attr_diffs.iter().any(|d| d.status == "modified");
        let has_ro = attr_diffs.iter().any(|d| d.status == "read_only");
        let has_converged = attr_diffs.iter().any(|d| d.status == "converged");

        let bh = base_primary_hier.get(b_obj.id.as_str()).copied();
        let ih = imp_primary_hier.get(i_obj.id.as_str()).copied();
        let (hierarchy_change, moved) = match (bh, ih) {
            (Some(b), Some(i)) => {
                let parent_changed = b.parent_id != i.parent_id;
                let pos_changed = b.position != i.position
                    || b.instance_key != i.instance_key
                    || (!parent_changed && !in_lis.contains(&(b.position, i.position)));
                let kind = if parent_changed {
                    "reparented"
                } else if pos_changed {
                    "moved"
                } else {
                    "unchanged"
                };
                (
                    Some(HierarchyChange {
                        hierarchy_id: b.id.clone(),
                        base_parent_id: b.parent_id.clone(),
                        imported_parent_id: i.parent_id.clone(),
                        base_position: b.position,
                        imported_position: i.position,
                        instance_key: i.instance_key.clone(),
                        kind: kind.to_string(),
                    }),
                    parent_changed || pos_changed,
                )
            }
            _ => (None, false),
        };

        let kind = if *rebound || has_conflict {
            ChangeKind::Conflict
        } else if has_mod {
            ChangeKind::Modified
        } else if has_converged {
            ChangeKind::Converged
        } else {
            ChangeKind::Unchanged
        };

        let mut perm_violations = Vec::new();
        if pinned && (has_mod || has_conflict || has_ro || *rebound) {
            perm_violations.push(PermissionViolation {
                block_id: Some(sec_id.clone()),
                code: CODE_PINNED_SOURCE_READONLY.to_string(),
                path: format!("/section/{sec_id}"),
                message: "Pinned source section is unconditionally read-only".to_string(),
            });
        }

        let default_selected =
            kind == ChangeKind::Modified && !pinned && !has_ro && perm_violations.is_empty();

        // Compute neighbor anchors for apply_move.
        let (insert_after, insert_before) = if moved
            && let Some(i_node) = ih
        {
            compute_move_anchors(&imp_hier, i_node, &base_by_id, sec_meta_by_obj.clone())
        } else {
            (String::new(), String::new())
        };

        items.push(RoundTripItemDiff {
            item_id: format!("reqif:{sec_id}"),
            kind,
            match_method: *method,
            base_section_id: sec_id.clone(),
            base_object_id: b_obj.id.clone(),
            role_kind: b_obj.role_kind.clone(),
            foreign_key: if !i_obj.foreign_key.is_empty() {
                i_obj.foreign_key.clone()
            } else {
                b_obj.foreign_key.clone()
            },
            target_spec_id: meta
                .map(|m| m.source_spec_id.clone())
                .unwrap_or_default(),
            source_id: meta.map(|m| m.source_id.clone()).unwrap_or_default(),
            include_mode: meta
                .map(|m| m.include_mode.clone())
                .unwrap_or(IncludeMode::Unset),
            moved,
            permission_violations: perm_violations,
            base_section: Some(section_for_object(b_obj, &sec_id)),
            imported_section: Some(section_for_object(i_obj, &sec_id)),
            current_section: Some(section_for_object(cur_obj, &sec_id)),
            attribute_diffs: attr_diffs,
            hierarchy_change,
            default_selected,
            insert_after_base_id: insert_after,
            insert_before_base_id: insert_before,
            ..Default::default()
        });
    }

    // Unmatched imported objects -> Added.
    for (imp_idx, imp_obj) in imported.objects.iter().enumerate() {
        if matched_imp.contains(imp_obj.id.as_str()) {
            continue;
        }
        let mut insert_after = String::new();
        let mut insert_before = String::new();
        for prev in imported.objects[..imp_idx].iter().rev() {
            if let Some(m) = pairs.iter().find(|p| p.1.id == prev.id) {
                insert_after = sec_meta_by_obj
                    .get(m.0.id.as_str())
                    .map(|sm| sm.section_id.clone())
                    .unwrap_or_else(|| m.0.id.clone());
                break;
            }
        }
        for next in &imported.objects[imp_idx + 1..] {
            if let Some(m) = pairs.iter().find(|p| p.1.id == next.id) {
                insert_before = sec_meta_by_obj
                    .get(m.0.id.as_str())
                    .map(|sm| sm.section_id.clone())
                    .unwrap_or_else(|| m.0.id.clone());
                break;
            }
        }
        items.push(RoundTripItemDiff {
            item_id: format!("reqif:add:{}", imp_obj.id),
            kind: ChangeKind::Added,
            role_kind: imp_obj.role_kind.clone(),
            foreign_key: imp_obj.foreign_key.clone(),
            imported_section: Some(section_for_object(imp_obj, &imp_obj.id)),
            default_selected: false,
            insert_after_base_id: insert_after,
            insert_before_base_id: insert_before,
            ..Default::default()
        });
    }

    // Unmatched base objects -> Missing (filtered by ExportScopeFilter).
    for base_obj in &base.objects {
        if matched_base.contains(base_obj.id.as_str()) {
            continue;
        }
        let meta = sec_meta_by_obj.get(base_obj.id.as_str()).copied();
        let sec_id = meta
            .map(|m| m.section_id.clone())
            .unwrap_or_else(|| base_obj.id.clone());
        if let Some(allowed) = &exported_obj_set
            && !allowed.contains(base_obj.id.as_str())
            && !allowed.contains(sec_id.as_str())
        {
            continue;
        }
        let _ = base_pos_by_id.get(base_obj.id.as_str());
        items.push(RoundTripItemDiff {
            item_id: format!("reqif:missing:{sec_id}"),
            kind: ChangeKind::Missing,
            base_section_id: sec_id.clone(),
            base_object_id: base_obj.id.clone(),
            role_kind: base_obj.role_kind.clone(),
            foreign_key: base_obj.foreign_key.clone(),
            base_section: Some(section_for_object(base_obj, &sec_id)),
            default_selected: false,
            ..Default::default()
        });
    }

    // Additional architecture view instances for reused components.
    diff_additional_arch_instances(
        &base_hier,
        &imp_hier,
        &exported_obj_set,
        &mut items,
    );

    // Map imported object IDs to matched baseline object IDs so relation diffing
    // aligns endpoints and enforces pinned-source locks across ID remappings.
    let imp_to_base_obj: HashMap<&str, &str> = pairs
        .iter()
        .map(|(b_obj, i_obj, _, _)| (i_obj.id.as_str(), b_obj.id.as_str()))
        .collect();

    // Three-way relation diffs.
    let relation_diffs = diff_relations(
        base,
        imported,
        current,
        snap,
        &exported_obj_set,
        &sec_meta_by_obj,
        &imp_to_base_obj,
    );

    // Live BlockPermission pre-checks.
    if let (Some(cur_doc), Some(policy)) = (opts.current_document, opts.live_policy) {
        apply_reqif_permission_pre_checks(&mut items, cur_doc, policy, &opts.permission_options);
    }

    let mut summary = ImportReportSummary::default();
    for it in &items {
        match it.kind {
            ChangeKind::Unchanged | ChangeKind::Converged => summary.unchanged += 1,
            ChangeKind::Modified => summary.modified += 1,
            ChangeKind::Added => summary.added += 1,
            ChangeKind::Missing => summary.missing += 1,
            ChangeKind::Conflict => summary.conflict += 1,
            ChangeKind::SuggestedPair => summary.suggested_pair += 1,
            ChangeKind::MergedConflict => summary.merged_conflict += 1,
        }
        if it.moved {
            summary.moved += 1;
        }
        if !it.permission_violations.is_empty() {
            summary.permission_denied += 1;
        }
    }

    let fingerprint_source = if snap.is_some() {
        FingerprintSource::ReqIFHeader
    } else {
        FingerprintSource::ManualSelection
    };

    Ok(RoundTripImportReport {
        protocol_version: PROTOCOL_VERSION,
        source_format: "reqif".to_string(),
        export_mode: "reqif_roundtrip".to_string(),
        export_id: snap.map(|s| s.export_id.clone()).unwrap_or_default(),
        scope_type: "specification".to_string(),
        is_composite: snap.is_some_and(|s| s.is_composite),
        scope_id: if !opts.scope_id.is_empty() {
            opts.scope_id
        } else {
            snap.map(|s| s.scope_id.clone()).unwrap_or_default()
        },
        base_revision: snap.map(|s| s.base_revision),
        current_revision: opts.current_revision,
        fingerprint_source,
        warnings,
        items,
        comments: Vec::new(),
        relation_diffs,
        summary,
        snapshot: snap.cloned(),
    })
}

fn compute_move_anchors(
    imp_hier: &[FlatHier],
    target: &FlatHier,
    base_by_id: &HashMap<&str, &MappedObject>,
    sec_meta_by_obj: HashMap<&str, &SectionMeta>,
) -> (String, String) {
    let siblings: Vec<&FlatHier> = imp_hier
        .iter()
        .filter(|h| h.parent_id == target.parent_id)
        .collect();
    let Some(pos) = siblings.iter().position(|h| h.id == target.id) else {
        return (String::new(), String::new());
    };
    let mut after = String::new();
    for s in siblings[..pos].iter().rev() {
        if base_by_id.contains_key(s.object_id.as_str()) {
            after = sec_meta_by_obj
                .get(s.object_id.as_str())
                .map(|m| m.section_id.clone())
                .unwrap_or_else(|| s.object_id.clone());
            break;
        }
    }
    let mut before = String::new();
    for s in &siblings[pos + 1..] {
        if base_by_id.contains_key(s.object_id.as_str()) {
            before = sec_meta_by_obj
                .get(s.object_id.as_str())
                .map(|m| m.section_id.clone())
                .unwrap_or_else(|| s.object_id.clone());
            break;
        }
    }
    (after, before)
}

#[allow(clippy::too_many_arguments)]
fn diff_object_attributes(
    b_obj: &MappedObject,
    i_obj: &MappedObject,
    c_obj: &MappedObject,
    base_doc: &MappedDocument,
    imp_doc: &MappedDocument,
    profile: Option<&MappingProfile>,
    scope_filter: Option<&kdoc_transfer::ExportScopeFilter>,
    asset_fps: Option<&BTreeMap<String, AssetFingerprint>>,
    warnings: &mut Vec<String>,
) -> Vec<AttributeDiff> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for k in ["title", "foreignKey", "bodyKdoc"] {
        names.insert(k.to_string());
    }
    for obj in [b_obj, i_obj, c_obj] {
        for k in obj.attributes.keys() {
            names.insert(k.clone());
        }
    }

    let whitelist = scope_filter
        .filter(|f| !f.exported_attributes_by_type.is_empty())
        .map(|f| lookup_attr_whitelist(f, b_obj));

    let mut out = Vec::new();
    for name in names {
        if let Some(wl) = &whitelist
            && !wl.contains(name.as_str())
        {
            continue;
        }
        let bv = object_field_value(b_obj, &name);
        let iv = object_field_value(i_obj, &name);
        let cv = object_field_value(c_obj, &name);
        let meta = base_doc
            .attr_meta_by_type
            .get(&b_obj.type_id)
            .and_then(|m| m.get(&name))
            .or_else(|| {
                imp_doc
                    .attr_meta_by_type
                    .get(&i_obj.type_id)
                    .and_then(|m| m.get(&name))
            });
        let kind = meta
            .map(|m| m.kind)
            .unwrap_or_else(|| infer_datatype(&name, &bv, &iv, &cv));
        let accuracy = meta.and_then(|m| m.accuracy);

        if attr_values_equal(&bv, &iv, kind, accuracy, asset_fps) {
            continue;
        }
        let is_ro = is_read_only_attr(&name, b_obj, base_doc, imp_doc, profile);
        let status = if is_ro {
            warnings.push(format!("readonly_attribute_modified:{}", b_obj.id));
            "read_only"
        } else if attr_values_equal(&cv, &bv, kind, accuracy, asset_fps) {
            "modified"
        } else if attr_values_equal(&cv, &iv, kind, accuracy, asset_fps) {
            "converged"
        } else {
            "conflict"
        };
        out.push(AttributeDiff {
            attribute_name: name,
            reqif_datatype: kind,
            base_value: (!bv.is_null()).then_some(bv),
            imported_value: (!iv.is_null()).then_some(iv),
            current_value: (!cv.is_null()).then_some(cv),
            status: status.to_string(),
        });
    }
    out
}

fn object_field_value(obj: &MappedObject, name: &str) -> Value {
    match name {
        "title" => Value::String(obj.title.clone()),
        "foreignKey" => Value::String(obj.foreign_key.clone()),
        "bodyKdoc" => obj.body_kdoc.clone().unwrap_or(Value::Null),
        other => obj.attributes.get(other).cloned().unwrap_or(Value::Null),
    }
}

fn lookup_attr_whitelist<'a>(
    filter: &'a kdoc_transfer::ExportScopeFilter,
    obj: &MappedObject,
) -> HashSet<&'a str> {
    for key in [
        obj.type_id.as_str(),
        obj.type_name.as_str(),
        obj.role_kind.as_str(),
        "*",
    ] {
        if !key.is_empty()
            && let Some(list) = filter.exported_attributes_by_type.get(key)
        {
            return list.iter().map(String::as_str).collect();
        }
    }
    HashSet::new()
}

fn is_read_only_attr(
    name: &str,
    obj: &MappedObject,
    base_doc: &MappedDocument,
    imp_doc: &MappedDocument,
    profile: Option<&MappingProfile>,
) -> bool {
    if matches!(
        name,
        "createdBy"
            | "createdOn"
            | "modifiedBy"
            | "modifiedOn"
            | "ReqIF.ForeignCreatedBy"
            | "ReqIF.ForeignCreatedOn"
            | "ReqIF.ForeignModifiedBy"
            | "ReqIF.ForeignModifiedOn"
    ) {
        return true;
    }
    let aliases: &[&str] = match name {
        "title" => &["title", "ReqIF.Name", "ReqIF.ChapterName"],
        "foreignKey" => &["foreignKey", "ReqIF.ForeignID"],
        "bodyKdoc" => &["bodyKdoc", "ReqIF.Text"],
        _ => &[name],
    };
    for &alias in aliases {
        if let Some(m) = base_doc
            .attr_meta_by_type
            .get(&obj.type_id)
            .and_then(|map| map.get(alias))
            && !m.is_editable
        {
            return true;
        }
        if let Some(m) = imp_doc
            .attr_meta_by_type
            .get(&obj.type_id)
            .and_then(|map| map.get(alias))
            && !m.is_editable
        {
            return true;
        }
        if let Some(p) = profile {
            for tkey in [obj.type_id.as_str(), "*"] {
                if let Some(am) = p.attribute_map_by_type.get(tkey).and_then(|m| m.get(alias))
                    && am.read_only
                {
                    return true;
                }
            }
        }
    }
    false
}

fn infer_datatype(name: &str, bv: &Value, iv: &Value, cv: &Value) -> DatatypeKind {
    if name == "bodyKdoc" {
        return DatatypeKind::Xhtml;
    }
    let vals: Vec<&Value> = [bv, iv, cv].into_iter().filter(|v| !v.is_null()).collect();
    if vals.is_empty() {
        return DatatypeKind::String;
    }
    if vals.iter().all(|v| v.is_boolean()) {
        return DatatypeKind::Boolean;
    }
    if vals.iter().all(|v| v.is_i64() || v.is_u64()) {
        return DatatypeKind::Integer;
    }
    if vals.iter().all(|v| v.is_number()) {
        return DatatypeKind::Real;
    }
    if vals.iter().all(|v| v.is_array()) {
        return DatatypeKind::Enumeration;
    }
    if vals.iter().all(|v| {
        v.as_str()
            .is_some_and(|s| s.trim().is_empty() || normalize_date_utc(s).is_ok())
    }) && vals.iter().any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
    {
        return DatatypeKind::Date;
    }
    DatatypeKind::String
}

fn attr_values_equal(
    a: &Value,
    b: &Value,
    kind: DatatypeKind,
    accuracy: Option<i32>,
    asset_fps: Option<&BTreeMap<String, AssetFingerprint>>,
) -> bool {
    if a.is_null() && b.is_null() {
        return true;
    }
    match kind {
        DatatypeKind::Date => {
            let sa = a.as_str().unwrap_or("");
            let sb = b.as_str().unwrap_or("");
            let na = normalize_date_utc(sa).unwrap_or_else(|_| sa.to_string());
            let nb = normalize_date_utc(sb).unwrap_or_else(|_| sb.to_string());
            na == nb
        }
        DatatypeKind::Integer => match (a.as_i64(), b.as_i64()) {
            (Some(x), Some(y)) => x == y,
            _ => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => (x - y).abs() <= 1e-9,
                _ => a == b,
            },
        },
        DatatypeKind::Real => {
            let tol = match accuracy {
                Some(acc) if (0..=15).contains(&acc) => 10f64.powi(-acc) * 0.5,
                _ => 1e-9,
            };
            match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => (x - y).abs() <= tol,
                _ => a == b,
            }
        }
        DatatypeKind::Enumeration => {
            let mut va = extract_sorted_enum_vec(a);
            let mut vb = extract_sorted_enum_vec(b);
            va.sort();
            vb.sort();
            va == vb
        }
        DatatypeKind::Xhtml => {
            let sa = kdoc_body_canonical_sigs(a, asset_fps);
            let sb = kdoc_body_canonical_sigs(b, asset_fps);
            sa == sb
        }
        DatatypeKind::Boolean | DatatypeKind::String => a == b,
    }
}

fn extract_sorted_enum_vec(v: &Value) -> Vec<String> {
    match v {
        Value::Array(arr) => arr
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn kdoc_body_canonical_sigs(
    body: &Value,
    asset_fps: Option<&BTreeMap<String, AssetFingerprint>>,
) -> Vec<String> {
    let Some(content) = body.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };
    content
        .iter()
        .map(|blk| {
            let mut denoised = blk.clone();
            if let Some(fps) = asset_fps {
                denoise_image_natural_dims(&mut denoised, fps);
            }
            canonical_block_signature_value(&denoised)
        })
        .collect()
}

fn denoise_image_natural_dims(node: &mut Value, fps: &BTreeMap<String, AssetFingerprint>) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    if obj.get("type").and_then(Value::as_str) == Some("image")
        && let Some(attrs) = obj.get_mut("attrs").and_then(Value::as_object_mut)
        && let Some(asset_id) = attrs.get("assetId").and_then(Value::as_str)
        && let Some(fp) = fps.get(asset_id)
    {
        if let Some(w) = attrs.get("width").and_then(Value::as_i64)
            && fp.width > 0
            && (w - i64::from(fp.width)).abs() <= 2
        {
            attrs.remove("width");
        }
        if let Some(h) = attrs.get("height").and_then(Value::as_i64)
            && fp.height > 0
            && (h - i64::from(fp.height)).abs() <= 2
        {
            attrs.remove("height");
        }
    }
    if let Some(children) = obj.get_mut("content").and_then(Value::as_array_mut) {
        for ch in children {
            denoise_image_natural_dims(ch, fps);
        }
    }
}

fn diff_additional_arch_instances(
    base_hier: &[FlatHier],
    imp_hier: &[FlatHier],
    exported_obj_set: &Option<HashSet<&str>>,
    items: &mut Vec<RoundTripItemDiff>,
) {
    let mut base_seen: HashSet<&str> = HashSet::new();
    let mut base_extra: BTreeMap<&str, &FlatHier> = BTreeMap::new();
    for h in base_hier {
        if !base_seen.insert(h.object_id.as_str()) {
            base_extra.insert(h.id.as_str(), h);
        }
    }
    let mut imp_seen: HashSet<&str> = HashSet::new();
    let mut imp_extra: BTreeMap<&str, &FlatHier> = BTreeMap::new();
    for h in imp_hier {
        if !imp_seen.insert(h.object_id.as_str()) {
            imp_extra.insert(h.id.as_str(), h);
        }
    }

    for (hid, bh) in &base_extra {
        if let Some(allowed) = exported_obj_set
            && !allowed.contains(bh.object_id.as_str())
        {
            continue;
        }
        if let Some(ih) = imp_extra.get(hid) {
            let moved = bh.parent_id != ih.parent_id
                || bh.position != ih.position
                || bh.instance_key != ih.instance_key;
            if moved {
                let kind = if bh.parent_id != ih.parent_id {
                    "reparented"
                } else {
                    "moved"
                };
                items.push(RoundTripItemDiff {
                    item_id: format!("reqif:inst:{hid}"),
                    kind: ChangeKind::Modified,
                    base_object_id: bh.object_id.clone(),
                    role_kind: RoleKind::Component,
                    moved: true,
                    hierarchy_change: Some(HierarchyChange {
                        hierarchy_id: (*hid).to_string(),
                        base_parent_id: bh.parent_id.clone(),
                        imported_parent_id: ih.parent_id.clone(),
                        base_position: bh.position,
                        imported_position: ih.position,
                        instance_key: ih.instance_key.clone(),
                        kind: kind.to_string(),
                    }),
                    default_selected: true,
                    ..Default::default()
                });
            }
        } else {
            items.push(RoundTripItemDiff {
                item_id: format!("reqif:inst:{hid}"),
                kind: ChangeKind::Missing,
                base_object_id: bh.object_id.clone(),
                role_kind: RoleKind::Component,
                hierarchy_change: Some(HierarchyChange {
                    hierarchy_id: (*hid).to_string(),
                    base_parent_id: bh.parent_id.clone(),
                    base_position: bh.position,
                    instance_key: bh.instance_key.clone(),
                    kind: "detached".to_string(),
                    ..Default::default()
                }),
                default_selected: false,
                ..Default::default()
            });
        }
    }
    for (hid, ih) in &imp_extra {
        if !base_extra.contains_key(hid) {
            items.push(RoundTripItemDiff {
                item_id: format!("reqif:inst:add:{hid}"),
                kind: ChangeKind::Added,
                base_object_id: ih.object_id.clone(),
                role_kind: RoleKind::Component,
                hierarchy_change: Some(HierarchyChange {
                    hierarchy_id: (*hid).to_string(),
                    imported_parent_id: ih.parent_id.clone(),
                    imported_position: ih.position,
                    instance_key: ih.instance_key.clone(),
                    kind: "added".to_string(),
                    ..Default::default()
                }),
                default_selected: false,
                ..Default::default()
            });
        }
    }
}

fn rel_attr_str(rel: &MappedRelation, key: &str) -> String {
    rel.attributes
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn rel_endpoints<'a>(rel: &'a MappedRelation, id_map: Option<&HashMap<&str, &'a str>>) -> (&'a str, &'a str) {
    let map_id = |raw: &'a str| -> &'a str {
        id_map
            .and_then(|m| m.get(raw).copied())
            .unwrap_or(raw)
    };
    (map_id(rel.source_id.as_str()), map_id(rel.target_id.as_str()))
}

fn rel_composite_key(rel: &MappedRelation, id_map: Option<&HashMap<&str, &str>>) -> String {
    let (so, do_id) = rel_endpoints(rel, id_map);
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        rel.type_id,
        rel_attr_str(rel, "df_source_endpoint_kind"),
        so,
        rel_attr_str(rel, "df_source_arch_node_id"),
        rel_attr_str(rel, "df_target_endpoint_kind"),
        do_id,
        rel_attr_str(rel, "df_target_arch_node_id"),
    )
}

fn rel_signature(rel: &MappedRelation, id_map: Option<&HashMap<&str, &str>>) -> String {
    let (so, do_id) = rel_endpoints(rel, id_map);
    json!({
        "type": rel.type_id,
        "source": so,
        "target": do_id,
        "attrs": rel.attributes,
    })
    .to_string()
}

fn diff_relations(
    base: &MappedDocument,
    imported: &MappedDocument,
    current: &MappedDocument,
    snap: Option<&ReqIFExportSnapshot>,
    exported_obj_set: &Option<HashSet<&str>>,
    sec_meta_by_obj: &HashMap<&str, &SectionMeta>,
    imp_to_base_obj: &HashMap<&str, &str>,
) -> Vec<RelationDiff> {
    let mut base_by_id: HashMap<&str, &MappedRelation> = HashMap::new();
    let mut base_by_key: HashMap<String, &MappedRelation> = HashMap::new();
    for r in &base.relations {
        if !r.id.is_empty() {
            base_by_id.insert(r.id.as_str(), r);
        }
        base_by_key.insert(rel_composite_key(r, None), r);
    }
    let cur_by_id: HashMap<&str, &MappedRelation> = current
        .relations
        .iter()
        .filter(|r| !r.id.is_empty())
        .map(|r| (r.id.as_str(), r))
        .collect();

    let mut matched_base: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();

    for ir in &imported.relations {
        let (so, do_id) = rel_endpoints(ir, Some(imp_to_base_obj));
        let base_match = if !ir.id.is_empty() {
            base_by_id.get(ir.id.as_str()).copied()
        } else {
            None
        }
        .or_else(|| base_by_key.get(&rel_composite_key(ir, Some(imp_to_base_obj))).copied());

        let src_pinned = is_endpoint_pinned(snap, so, sec_meta_by_obj);
        let dst_pinned = is_endpoint_pinned(snap, do_id, sec_meta_by_obj);
        let pinned = src_pinned || dst_pinned;

        if let Some(br) = base_match {
            matched_base.insert(br.id.as_str());
            let cr = cur_by_id.get(br.id.as_str()).copied().unwrap_or(br);
            let bs = rel_signature(br, None);
            let is = rel_signature(ir, Some(imp_to_base_obj));
            let cs = rel_signature(cr, None);
            let kind = if bs == is || cs == is {
                "unchanged"
            } else if cs == bs {
                "modified"
            } else {
                "conflict"
            };
            out.push(RelationDiff {
                relation_id: br.id.clone(),
                relation_type_id: ir.type_id.clone(),
                source_endpoint_kind: rel_attr_str(ir, "df_source_endpoint_kind"),
                source_object_id: so.to_string(),
                source_arch_node_id: rel_attr_str(ir, "df_source_arch_node_id"),
                target_endpoint_kind: rel_attr_str(ir, "df_target_endpoint_kind"),
                target_object_id: do_id.to_string(),
                target_arch_node_id: rel_attr_str(ir, "df_target_arch_node_id"),
                kind: kind.to_string(),
                permission_denied: pinned && kind != "unchanged",
                default_selected: kind == "modified" && !pinned,
            });
        } else {
            out.push(RelationDiff {
                relation_id: ir.id.clone(),
                relation_type_id: ir.type_id.clone(),
                source_endpoint_kind: rel_attr_str(ir, "df_source_endpoint_kind"),
                source_object_id: so.to_string(),
                source_arch_node_id: rel_attr_str(ir, "df_source_arch_node_id"),
                target_endpoint_kind: rel_attr_str(ir, "df_target_endpoint_kind"),
                target_object_id: do_id.to_string(),
                target_arch_node_id: rel_attr_str(ir, "df_target_arch_node_id"),
                kind: "added".to_string(),
                permission_denied: pinned,
                default_selected: !pinned,
            });
        }
    }

    for br in &base.relations {
        if matched_base.contains(br.id.as_str()) {
            continue;
        }
        if let Some(allowed) = exported_obj_set
            && (!allowed.contains(br.source_id.as_str())
                || !allowed.contains(br.target_id.as_str()))
        {
            continue;
        }
        let pinned = is_endpoint_pinned(snap, &br.source_id, sec_meta_by_obj)
            || is_endpoint_pinned(snap, &br.target_id, sec_meta_by_obj);
        out.push(RelationDiff {
            relation_id: br.id.clone(),
            relation_type_id: br.type_id.clone(),
            source_endpoint_kind: rel_attr_str(br, "df_source_endpoint_kind"),
            source_object_id: br.source_id.clone(),
            source_arch_node_id: rel_attr_str(br, "df_source_arch_node_id"),
            target_endpoint_kind: rel_attr_str(br, "df_target_endpoint_kind"),
            target_object_id: br.target_id.clone(),
            target_arch_node_id: rel_attr_str(br, "df_target_arch_node_id"),
            kind: "removed".to_string(),
            permission_denied: pinned,
            default_selected: false,
        });
    }
    out
}

fn is_endpoint_pinned(
    snap: Option<&ReqIFExportSnapshot>,
    obj_id: &str,
    sec_meta_by_obj: &HashMap<&str, &SectionMeta>,
) -> bool {
    if let Some(meta) = sec_meta_by_obj.get(obj_id)
        && is_section_pinned(snap, meta)
    {
        return true;
    }
    is_object_pinned(snap, obj_id, "")
}
