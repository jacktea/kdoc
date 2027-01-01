use std::collections::{BTreeMap, BTreeSet, HashMap};

use kdoc_core::permissions::{
    BlockPermissionConfig, BlockPermissionOverride, BlockPermissionPatch, ValidatePermissionOptions,
};
use kdoc_docx::roundtrip::ImportReport as DocxImportReport;
use kdoc_reqif::diff::{
    ApplyAction, ApplyDecision, ApplyOptions, CODE_PINNED_SOURCE_READONLY, ChangeKind, DiffOptions,
    ExportScopeFilter, IncludeMode, ReqIFExportSnapshot, SectionMeta, SourceScope,
    build_and_validate_next_document, diff,
};
use kdoc_reqif::mapping::{
    BuildDocumentOptions, MappedDocument, MappedHierarchyNode, MappedObject, MappedRelation,
    MappedSpecification, PresetKind, build_document, default_counts_in_coverage, detect_preset,
    map_document, omg_standard_profile, polarion_doors_compat_profile,
};
use kdoc_reqif::{
    DecodeOptions, EncodeOptions, Header, ReadPackageOptions, RoleKind, decode_xml, encode_xml,
    read_package,
};
use serde_json::{Value, json};

#[test]
fn polarion_sanitized_fixtures_and_three_way_diff() {
    let base_bytes = include_bytes!("../../../transfer/reqif/testdata/polarion_sanitized_baseline.reqifz");
    let off_bytes = include_bytes!("../../../transfer/reqif/testdata/polarion_sanitized_offline.reqifz");

    let base_pkg = read_package(base_bytes, ReadPackageOptions::default()).unwrap();
    assert_eq!(
        detect_preset(&base_pkg.document),
        PresetKind::PolarionDoorsCompat
    );
    let profile = polarion_doors_compat_profile();
    let base_mapped = map_document(&base_pkg.document, &profile, Some(&base_pkg.files)).unwrap();
    assert_eq!(base_mapped.objects.len(), 2);
    assert_eq!(base_mapped.readonly_attr_refs.len(), 10);
    assert_eq!(base_mapped.tool_extensions.len(), 1);
    let ext_xml = &base_mapped.tool_extensions[0].inner_xml;
    for needle in [
        "DOORS-RIF-DEFINITION",
        "READONLY-ATTRIBUTES",
        "POLARION-REQIF-DEFINITION",
    ] {
        assert!(ext_xml.contains(needle), "missing {needle}");
    }

    let off_pkg = read_package(off_bytes, ReadPackageOptions::default()).unwrap();
    let off_mapped = map_document(&off_pkg.document, &profile, Some(&off_pkg.files)).unwrap();
    assert_eq!(off_mapped.objects.len(), 3);
    assert!(
        off_mapped
            .objects
            .iter()
            .any(|o| o.id == "rmf-sample-new-0001" && o.foreign_key == "SYN-NEW-1")
    );

    // Three-way conflict when current concurrently edits SYN-101.
    let mut current_mapped = base_mapped.clone();
    if let Some(obj) = current_mapped
        .objects
        .iter_mut()
        .find(|o| o.foreign_key == "SYN-101")
    {
        obj.title = "Concurrent server edit".to_string();
    }
    let report = diff(DiffOptions {
        base: &base_mapped,
        imported: &off_mapped,
        current: Some(&current_mapped),
        snapshot: None,
        profile: Some(&profile),
        scope_id: "spec-pol".to_string(),
        current_revision: 2,
        current_document: None,
        live_policy: None,
        permission_options: ValidatePermissionOptions::default(),
    })
    .unwrap();
    assert!(
        report
            .items
            .iter()
            .any(|it| it.foreign_key == "SYN-NEW-1" && it.kind == ChangeKind::Added)
    );
    assert!(
        report
            .items
            .iter()
            .any(|it| it.foreign_key == "SYN-101" && it.kind == ChangeKind::Conflict && !it.default_selected)
    );

    // JSON top-level key isomorphism with DOCX ImportReport.
    let reqif_json: Value = serde_json::to_value(&report).unwrap();
    let docx_json: Value = serde_json::to_value(DocxImportReport::default()).unwrap();
    let rk: BTreeSet<&str> = reqif_json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let dk: BTreeSet<&str> = docx_json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(rk, dk);
}

#[test]
fn multi_view_arch_reuse_custom_attr_widening_and_chinese_hash_safety() {
    assert!(default_counts_in_coverage(&RoleKind::Requirement));
    assert!(default_counts_in_coverage(&RoleKind::InterfaceReq));
    assert!(!default_counts_in_coverage(&RoleKind::Component));
    assert!(!default_counts_in_coverage(&RoleKind::TestCase));

    let mut attrs1 = BTreeMap::new();
    attrs1.insert("score".to_string(), json!(10));
    attrs1.insert("mixed".to_string(), json!(1));
    attrs1.insert("tags".to_string(), json!(["ASIL-D", "HV"]));
    attrs1.insert("安全等级".to_string(), json!("ASIL-D"));
    attrs1.insert("验证方式".to_string(), json!("HIL"));

    let mut attrs2 = BTreeMap::new();
    attrs2.insert("score".to_string(), json!(12.5));
    attrs2.insert("mixed".to_string(), json!("text"));

    let mut rel_attrs = BTreeMap::new();
    rel_attrs.insert("df_source_arch_node_id".to_string(), json!("hn-1"));

    let sample = MappedDocument {
        header: Header {
            identifier: "h-arch".to_string(),
            title: "Arch".to_string(),
            ..Default::default()
        },
        objects: vec![
            MappedObject {
                id: "comp-1".to_string(),
                role_kind: RoleKind::Component,
                title: "MCU".to_string(),
                foreign_key: "CMP-1".to_string(),
                attributes: attrs1,
                body_kdoc: Some(json!({
                    "schema": "kdoc", "version": 1, "type": "document",
                    "content": [{ "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "ECU" }] }]
                })),
                ..Default::default()
            },
            MappedObject {
                id: "comp-2".to_string(),
                role_kind: RoleKind::Component,
                title: "BMS".to_string(),
                foreign_key: "CMP-2".to_string(),
                attributes: attrs2,
                ..Default::default()
            },
        ],
        relations: vec![MappedRelation {
            id: "rel-1".to_string(),
            type_id: "exposes".to_string(),
            source_id: "comp-1".to_string(),
            target_id: "comp-2".to_string(),
            attributes: rel_attrs,
            ..Default::default()
        }],
        specifications: vec![MappedSpecification {
            id: "spec-pbs".to_string(),
            long_name: "整车物理BOM视图".to_string(),
            view_kind: "physical".to_string(),
            children: vec![
                MappedHierarchyNode {
                    id: "hn-1".to_string(),
                    object_id: "comp-1".to_string(),
                    instance_key: "BMS.U1".to_string(),
                    ..Default::default()
                },
                MappedHierarchyNode {
                    id: "hn-2".to_string(),
                    object_id: "comp-1".to_string(),
                    instance_key: "MCU.U3".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };

    let omg = omg_standard_profile();
    let built = build_document(&sample, &omg, BuildDocumentOptions::default()).unwrap();
    assert!(
        built
            .warnings
            .iter()
            .any(|w| w.code == "attribute_type_widened_to_string")
    );
    let xml = encode_xml(&built.document, EncodeOptions::default()).unwrap();
    let xml_str = String::from_utf8(xml.clone()).unwrap();
    assert!(xml_str.contains(r#"LONG-NAME="ReqIF.Name""#));
    assert!(!xml_str.contains("EMBEDDED-VALUE"));

    let re_dec = decode_xml(&xml, DecodeOptions::default()).unwrap();
    let re_map = map_document(&re_dec, &omg, None).unwrap();
    assert_eq!(re_map.specifications[0].view_kind, "physical");
    assert_eq!(re_map.specifications[0].children.len(), 2);
    let c1 = re_map.objects.iter().find(|o| o.id == "comp-1").unwrap();
    assert_eq!(c1.attributes["安全等级"], json!("ASIL-D"));
    assert_eq!(c1.attributes["验证方式"], json!("HIL"));
    assert_eq!(c1.attributes["tags"], json!(["ASIL-D", "HV"]));

    // Polarion preset maps titles to ReqIF.ChapterName and emits READONLY-ATTRIBUTES.
    let pol = polarion_doors_compat_profile();
    let pol_built = build_document(&sample, &pol, BuildDocumentOptions::default()).unwrap();
    let pol_xml = String::from_utf8(encode_xml(&pol_built.document, EncodeOptions::default()).unwrap()).unwrap();
    assert!(pol_xml.contains(r#"LONG-NAME="ReqIF.ChapterName""#));
    assert!(pol_xml.contains("READONLY-ATTRIBUTES"));
}

#[test]
fn scope_filter_pinned_rebound_and_two_step_permission_gate() {
    let make_obj = |id: &str, title: &str, text: &str| MappedObject {
        id: id.to_string(),
        role_kind: RoleKind::Requirement,
        title: title.to_string(),
        body_kdoc: Some(json!({
            "schema": "kdoc", "version": 1, "type": "document",
            "content": [{ "type": "paragraph", "id": format!("p-{id}"), "content": [{ "type": "text", "text": text }] }]
        })),
        ..Default::default()
    };

    let base = MappedDocument {
        objects: vec![
            make_obj("o1", "One", "Original"),
            make_obj("o-hidden", "Hidden", "Secret"),
            make_obj("o-pin", "Pinned", "Locked"),
        ],
        specifications: vec![MappedSpecification {
            id: "s1".to_string(),
            children: vec![
                MappedHierarchyNode {
                    id: "h1".to_string(),
                    object_id: "o1".to_string(),
                    ..Default::default()
                },
                MappedHierarchyNode {
                    id: "h-pin".to_string(),
                    object_id: "o-pin".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let imported = MappedDocument {
        objects: vec![
            make_obj("o1", "One", "Updated"),
            make_obj("o-pin", "Pinned", "Hack"),
        ],
        specifications: base.specifications.clone(),
        ..Default::default()
    };

    let mut source_scopes = std::collections::BTreeMap::new();
    source_scopes.insert(
        "src-pin".to_string(),
        SourceScope {
            source_id: "src-pin".to_string(),
            spec_id: "spec-pin".to_string(),
            include_mode: IncludeMode::Pinned,
            base_revision: 1,
            ..Default::default()
        },
    );
    let mut section_meta = std::collections::BTreeMap::new();
    section_meta.insert(
        "o-pin".to_string(),
        SectionMeta {
            section_id: "o-pin".to_string(),
            object_id: "o-pin".to_string(),
            source_id: "src-pin".to_string(),
            include_mode: IncludeMode::Pinned,
            ..Default::default()
        },
    );
    let snap = ReqIFExportSnapshot {
        export_id: "exp-1".to_string(),
        protocol_version: 1,
        scope_id: "s1".to_string(),
        is_composite: true,
        base_revision: 1,
        source_scopes,
        scope_filter: Some(ExportScopeFilter {
            exported_object_ids: vec!["o1".to_string(), "o-pin".to_string()],
            ..Default::default()
        }),
        section_meta,
        ..Default::default()
    };

    let current_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "section", "id": "o1", "content": [{ "type": "paragraph", "id": "p-o1", "content": [{ "type": "text", "text": "Original" }] }] },
            { "type": "section", "id": "o-pin", "content": [{ "type": "paragraph", "id": "p-o-pin", "content": [{ "type": "text", "text": "Locked" }] }] }
        ]
    });

    // Block editing p-o1 while allowing insertChild: verifies ID inheritance blocks bypass.
    let mut blocks = HashMap::new();
    blocks.insert(
        "p-o1".to_string(),
        BlockPermissionOverride::partial(BlockPermissionPatch {
            edit: Some(false),
            insert_child: Some(true),
            ..Default::default()
        }),
    );
    let policy = BlockPermissionConfig {
        blocks,
        ..Default::default()
    };

    let report = diff(DiffOptions {
        base: &base,
        imported: &imported,
        current: None,
        snapshot: Some(&snap),
        profile: None,
        scope_id: "s1".to_string(),
        current_revision: 1,
        current_document: Some(&current_doc),
        live_policy: Some(&policy),
        permission_options: ValidatePermissionOptions::default(),
    })
    .unwrap();

    // Unexported object `o-hidden` must NOT be reported as missing.
    assert!(report.items.iter().all(|it| it.base_object_id != "o-hidden"));
    let pin_item = report.items.iter().find(|it| it.base_object_id == "o-pin").unwrap();
    assert!(
        pin_item
            .permission_violations
            .iter()
            .any(|v| v.code == CODE_PINNED_SOURCE_READONLY)
    );
    let o1_item = report.items.iter().find(|it| it.base_object_id == "o1").unwrap();
    assert!(!o1_item.default_selected);
    assert!(
        o1_item
            .permission_violations
            .iter()
            .any(|v| v.code == "edit_forbidden")
    );

    let res = build_and_validate_next_document(
        &report,
        &current_doc,
        &[ApplyDecision {
            item_id: o1_item.item_id.clone(),
            action: ApplyAction::ApplyImported,
            target_base_section_id: String::new(),
            target_spec_id: String::new(),
            apply_move: false,
            merged_section: None,
        }],
        &ApplyOptions {
            snapshot: Some(&snap),
            live_policy: &policy,
            permission_options: ValidatePermissionOptions::default(),
        },
    )
    .unwrap();
    assert!(!res.ok);
    assert!(!res.item_results[0].accepted);
}
