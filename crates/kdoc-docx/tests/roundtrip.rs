use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use kdoc_core::permissions::{
    BlockPermissionConfig, BlockPermissionOverride, BlockPermissionPreset,
    ValidatePermissionOptions,
};
use kdoc_docx::roundtrip::{
    AnalyzeOptions, ApplyAction, ApplyDecision, ApplyOptions, AssetFingerprint, ChangeKind,
    CODE_PINNED_SOURCE_READONLY, CODE_REVIEW_MODE_READONLY, ExportMode, ExportRequest,
    ExportScopeFilter, ExportSnapshot, FingerprintSource, IncludeMode, MatchMethod, RoleKind,
    ScopeType, SectionMeta, SourceScope, analyze_roundtrip, build_and_validate_next_document,
    export_roundtrip, match_asset_fingerprint,
};
use kdoc_transfer::{
    DHashVersion, ImageRasterizer, MemoryResolver, RasterizedPng, RgbaImage, TransferError,
};
use serde_json::{Value, json};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_baseline(name: &str) -> (Vec<u8>, ExportSnapshot) {
    let base = repo_root().join("transfer/docxroundtrip/testdata/baseline");
    let docx = std::fs::read(base.join(format!("{name}.docx"))).expect("read baseline docx");
    let snap_str = std::fs::read_to_string(base.join(format!("{name}.snapshot.json")))
        .expect("read baseline snapshot");
    let snap: ExportSnapshot =
        serde_json::from_str(&snap_str).expect("deserialize baseline snapshot with deny_unknown_fields");
    (docx, snap)
}

#[test]
fn baseline_collaboration_and_review_zero_false_positives() {
    for name in ["sample-collaboration", "sample-review"] {
        let (docx, snap) = load_baseline(name);
        // Confirm required non-omitempty keys survive JSON serialization.
        let serialized = serde_json::to_value(&snap).unwrap();
        assert!(serialized.get("bookmarkMap").is_some());
        assert!(serialized.get("sectionMeta").is_some());
        assert!(serialized.get("assetFingerprints").is_some());
        let first_meta = serialized["sectionMeta"].as_object().unwrap().values().next().unwrap();
        assert!(first_meta.get("reqNestingLevel").is_some());

        let report = analyze_roundtrip(
            &docx,
            &AnalyzeOptions {
                snapshot: Some(&snap),
                current_document: snap.base_document.as_ref(),
                current_revision: snap.base_revision,
                ..AnalyzeOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("analyze {name} failed: {e}"));

        assert_eq!(report.fingerprint_source, FingerprintSource::CustomXML, "{name}");
        assert_eq!(report.export_id, snap.export_id, "{name}");
        assert_eq!(report.summary.modified, 0, "{name}: warnings={:?} items={:?}", report.warnings, report.items.iter().map(|i| (&i.base_section_id, i.kind, i.match_method)).collect::<Vec<_>>());
        assert_eq!(report.summary.added, 0, "{name}");
        assert_eq!(report.summary.missing, 0, "{name}");
        assert_eq!(report.summary.conflict, 0, "{name}");
        assert_eq!(report.summary.suggested_pair, 0, "{name}");
        assert_eq!(report.summary.merged_conflict, 0, "{name}");
        assert_eq!(report.summary.moved, 0, "{name}");
        assert_eq!(report.summary.unchanged, 8, "{name}");

        let rep_val = serde_json::to_value(&report).unwrap();
        assert!(rep_val["items"][0].get("defaultSelected").is_some());
    }
}

fn sample_doc() -> (Value, HashMap<String, SectionMeta>) {
    let doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "section",
                "id": "sec-h1",
                "content": [{ "type": "heading", "id": "b-h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "System Spec" }] }]
            },
            {
                "type": "section",
                "id": "sec-r1",
                "content": [{ "type": "paragraph", "id": "b-r1-p1", "content": [{ "type": "text", "text": "Alpha body text" }] }]
            },
            {
                "type": "section",
                "id": "sec-r2",
                "content": [{ "type": "paragraph", "id": "b-r2-p1", "content": [{ "type": "text", "text": "Beta pinned text" }] }]
            }
        ]
    });
    let mut meta = HashMap::new();
    meta.insert(
        "sec-h1".to_string(),
        SectionMeta {
            section_id: "sec-h1".to_string(),
            object_id: "obj-h1".to_string(),
            role_kind: RoleKind::Heading,
            source_spec_id: "spec-1".to_string(),
            hierarchy_depth: 1,
            title: "System Spec".to_string(),
            ..Default::default()
        },
    );
    meta.insert(
        "sec-r1".to_string(),
        SectionMeta {
            section_id: "sec-r1".to_string(),
            object_id: "obj-r1".to_string(),
            role_kind: RoleKind::Requirement,
            source_spec_id: "spec-1".to_string(),
            source_id: "src-own".to_string(),
            include_mode: IncludeMode::Own,
            foreign_key: "REQ-1".to_string(),
            title: "Alpha Requirement".to_string(),
            ..Default::default()
        },
    );
    meta.insert(
        "sec-r2".to_string(),
        SectionMeta {
            section_id: "sec-r2".to_string(),
            object_id: "obj-r2".to_string(),
            role_kind: RoleKind::Requirement,
            source_spec_id: "spec-ext".to_string(),
            source_id: "src-pin".to_string(),
            include_mode: IncludeMode::Pinned,
            foreign_key: "REQ-2".to_string(),
            title: "Beta Requirement".to_string(),
            read_only: true,
            ..Default::default()
        },
    );
    (doc, meta)
}

#[test]
fn export_analyze_converged_title_conflict_pinned_review_and_permission_gate() {
    let (doc, meta) = sample_doc();
    let resolver = MemoryResolver::default();
    let mut sources = HashMap::new();
    sources.insert(
        "src-own".to_string(),
        SourceScope {
            source_id: "src-own".to_string(),
            spec_id: "spec-1".to_string(),
            include_mode: IncludeMode::Own,
            base_revision: 5,
            ..Default::default()
        },
    );
    sources.insert(
        "src-pin".to_string(),
        SourceScope {
            source_id: "src-pin".to_string(),
            spec_id: "spec-ext".to_string(),
            include_mode: IncludeMode::Pinned,
            base_revision: 2,
            ..Default::default()
        },
    );

    let out = export_roundtrip(&ExportRequest {
        export_id: "exp-rust-001".to_string(),
        mode: ExportMode::Collaboration,
        scope_type: ScopeType::Specification,
        is_composite: true,
        scope_id: "spec-1".to_string(),
        title: "Composite".to_string(),
        locale: "zh-CN".to_string(),
        base_revision: 5,
        cut_tx_seq: 0,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        created_by: "rust-test".to_string(),
        document: doc.clone(),
        section_meta: meta.clone(),
        source_scopes: sources,
        compose_source_map: None,
        scope_filter: None,
        resolver: &resolver,
        embed_core_fallback: Some(true),
        readonly_marker: String::new(),
        mark_heading_numbers: Some(true),
        include_block_bookmarks: Some(true),
        svg_rasterizer: None,
    })
    .expect("export roundtrip");

    // 1. Clean import -> all unchanged.
    let rep_clean = analyze_roundtrip(
        &out.docx_bytes,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 5,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze clean");
    assert_eq!(rep_clean.summary.unchanged, 3);
    assert_eq!(rep_clean.summary.modified, 0);

    // 2. Patch XML inside exported DOCX: edit both REQ-1 (writable) and REQ-2 (pinned).
    let edited_docx = replace_zip_text(
        &out.docx_bytes,
        "word/document.xml",
        &[
            ("Alpha body text", "Alpha updated text"),
            ("Beta pinned text", "Beta tampered text"),
        ],
    );
    let rep_edited = analyze_roundtrip(
        &edited_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 6,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze edited");

    let r1 = rep_edited.items.iter().find(|i| i.base_section_id == "sec-r1").unwrap();
    assert_eq!(r1.kind, ChangeKind::Modified);
    assert_eq!(r1.match_method, MatchMethod::ExactAnchor);
    assert!(r1.default_selected);

    let r2 = rep_edited.items.iter().find(|i| i.base_section_id == "sec-r2").unwrap();
    assert!(!r2.default_selected);
    assert!(r2.permission_violations.iter().any(|v| v.code == CODE_PINNED_SOURCE_READONLY));

    // 3. Two-step permission gate blocks pinned item while accepting writable item.
    let policy = BlockPermissionConfig::default();
    let gate = build_and_validate_next_document(
        &rep_edited,
        &doc,
        &[
            ApplyDecision {
                item_id: r1.item_id.clone(),
                action: ApplyAction::ApplyImported,
                target_base_section_id: String::new(),
                target_spec_id: String::new(),
                apply_move: false,
                merged_section: None,
            },
            ApplyDecision {
                item_id: r2.item_id.clone(),
                action: ApplyAction::ApplyImported,
                target_base_section_id: String::new(),
                target_spec_id: String::new(),
                apply_move: false,
                merged_section: None,
            },
        ],
        &ApplyOptions {
            snapshot: Some(&out.snapshot),
            live_policy: &policy,
            permission_options: ValidatePermissionOptions::default(),
        },
    )
    .expect("permission gate");
    assert!(!gate.ok);
    assert!(gate.item_results[0].accepted);
    assert!(!gate.item_results[1].accepted);
    assert_eq!(gate.item_results[1].violations[0].code, CODE_PINNED_SOURCE_READONLY);
    let next_str = serde_json::to_string(gate.final_next_doc.as_ref().unwrap()).unwrap();
    assert!(next_str.contains("Alpha updated text"));
    assert!(next_str.contains("Beta pinned text"));
    assert!(!next_str.contains("Beta tampered text"));

    // 4. Live policy readonly override isolates violation on sec-r1.
    let mut ro_policy = BlockPermissionConfig::default();
    ro_policy.blocks.insert(
        "sec-r1".to_string(),
        BlockPermissionOverride::Preset(BlockPermissionPreset::Readonly),
    );
    let rep_ro = analyze_roundtrip(
        &edited_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 6,
            live_policy: Some(&ro_policy),
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze live ro");
    let r1_ro = rep_ro.items.iter().find(|i| i.base_section_id == "sec-r1").unwrap();
    assert!(!r1_ro.default_selected);
    assert!(!r1_ro.permission_violations.is_empty());

    // 5. Converged body + single-side title change MUST be conflict (not converged).
    let mut cur_converged = doc.clone();
    cur_converged["content"][1]["content"][0]["content"][0]["text"] = json!("Alpha updated text");
    let mut cur_meta_same = meta.clone();
    let rep_conv = analyze_roundtrip(
        &edited_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&cur_converged),
            current_revision: 7,
            current_section_meta: cur_meta_same.clone(),
            ..AnalyzeOptions::default()
        },
    )
    .unwrap();
    let r1_conv = rep_conv.items.iter().find(|i| i.base_section_id == "sec-r1").unwrap();
    assert_eq!(r1_conv.kind, ChangeKind::Converged);
    // Converged intentionally does not increment any summary counter:
    // sec-h1 is unchanged (1), sec-r2 was tampered (modified=1, permission_denied=1), sec-r1 is converged (0).
    assert_eq!(rep_conv.summary.modified, 1);
    assert_eq!(rep_conv.summary.conflict, 0);
    assert_eq!(rep_conv.summary.unchanged, 1);

    cur_meta_same.get_mut("sec-r1").unwrap().title = "Current Renamed Title".to_string();
    let rep_title_conflict = analyze_roundtrip(
        &edited_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&cur_converged),
            current_revision: 7,
            current_section_meta: cur_meta_same,
            ..AnalyzeOptions::default()
        },
    )
    .unwrap();
    let r1_tc = rep_title_conflict
        .items
        .iter()
        .find(|i| i.base_section_id == "sec-r1")
        .unwrap();
    assert_eq!(r1_tc.kind, ChangeKind::Conflict);

    // 6. Review-mode body modification is unconditionally blocked.
    let mut rev_snap = out.snapshot.clone();
    rev_snap.export_mode = ExportMode::Review;
    let rep_rev = analyze_roundtrip(
        &edited_docx,
        &AnalyzeOptions {
            snapshot: Some(&rev_snap),
            current_document: Some(&doc),
            current_revision: 6,
            ..AnalyzeOptions::default()
        },
    )
    .unwrap();
    assert!(
        rep_rev
            .items
            .iter()
            .any(|i| i.permission_violations.iter().any(|v| v.code == CODE_REVIEW_MODE_READONLY))
    );

    // 7. Scope filter hides unexported sec-r2 from missing items.
    let doc_xml_orig = read_zip_entry_str(&out.docx_bytes, "word/document.xml");
    let sec_r2_bm = out
        .snapshot
        .bookmark_map
        .iter()
        .find(|(_, v)| v.kind == "section" && v.target_id == "sec-r2")
        .map(|(k, _)| k.clone())
        .expect("sec-r2 bookmark");
    let stripped_doc = remove_section_from_doc_xml(&out.docx_bytes, &doc_xml_orig, &sec_r2_bm, "Beta pinned text", "REQ-2");
    let rep_missing = analyze_roundtrip(
        &stripped_doc,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 6,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze missing without filter");
    assert_eq!(rep_missing.summary.missing, 1);

    let mut filtered_snap = out.snapshot.clone();
    filtered_snap.scope_filter = Some(ExportScopeFilter {
        exported_object_ids: vec!["obj-h1".to_string(), "obj-r1".to_string()],
        exported_attributes_by_type: std::collections::BTreeMap::new(),
    });
    let rep_filtered = analyze_roundtrip(
        &stripped_doc,
        &AnalyzeOptions {
            snapshot: Some(&filtered_snap),
            current_document: Some(&doc),
            current_revision: 6,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze missing with scope filter");
    assert_eq!(rep_filtered.summary.missing, 0);
}

#[test]
fn client_compat_core_fallback_clone_strip_merged_conflict_and_comment_dedupe() {
    let (doc, meta) = sample_doc();
    let resolver = MemoryResolver::default();
    let out = export_roundtrip(&ExportRequest {
        export_id: "exp-compat-001".to_string(),
        mode: ExportMode::Collaboration,
        scope_type: ScopeType::Specification,
        is_composite: false,
        scope_id: "spec-1".to_string(),
        title: "Compat".to_string(),
        locale: "zh-CN".to_string(),
        base_revision: 3,
        cut_tx_seq: 0,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        created_by: "rust-test".to_string(),
        document: doc.clone(),
        section_meta: meta,
        source_scopes: HashMap::new(),
        compose_source_map: None,
        scope_filter: None,
        resolver: &resolver,
        embed_core_fallback: Some(true),
        readonly_marker: String::new(),
        mark_heading_numbers: Some(true),
        include_block_bookmarks: Some(true),
        svg_rasterizer: None,
    })
    .expect("export compat");

    // 1. Removing docProps/custom.xml recovers exportId from docProps/core.xml.
    let no_custom = modify_zip(&out.docx_bytes, &["docProps/custom.xml"], &[]);
    let rep_core = analyze_roundtrip(
        &no_custom,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 3,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze core fallback");
    assert_eq!(rep_core.fingerprint_source, FingerprintSource::CoreFallback);
    assert_eq!(rep_core.export_id, "exp-compat-001");

    // 2. Duplicated _df_s_* bookmark (copy-paste clone) keeps best match anchored and converts clone to added.
    let sec_r1_bm = out
        .snapshot
        .bookmark_map
        .iter()
        .find(|(_, v)| v.kind == "section" && v.target_id == "sec-r1")
        .map(|(k, _)| k.clone())
        .expect("sec-r1 bm");
    let clone_xml = format!(
        r#"<w:bookmarkStart w:id="901" w:name="{sec_r1_bm}"/><w:p><w:r><w:t>Cloned paragraph extra text</w:t></w:r></w:p><w:bookmarkEnd w:id="901"/></w:body>"#
    );
    let cloned_docx = replace_zip_text(
        &out.docx_bytes,
        "word/document.xml",
        &[("</w:body>", &clone_xml)],
    );
    let rep_cloned = analyze_roundtrip(
        &cloned_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 3,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze cloned");
    assert!(
        rep_cloned
            .warnings
            .iter()
            .any(|w| w.starts_with("cloned_bookmark_stripped:sec-r1"))
    );
    assert_eq!(rep_cloned.summary.added, 1);

    // 3. Two _df_s_* bookmarks overlapping one paragraph emit ChangeKind::MergedConflict.
    let sec_r2_bm = out
        .snapshot
        .bookmark_map
        .iter()
        .find(|(_, v)| v.kind == "section" && v.target_id == "sec-r2")
        .map(|(k, _)| k.clone())
        .expect("sec-r2 bm");
    let merged_xml = format!(
        r#"<w:bookmarkStart w:id="910" w:name="{sec_r1_bm}"/><w:bookmarkStart w:id="911" w:name="{sec_r2_bm}"/><w:p><w:r><w:t>Overlapped block</w:t></w:r></w:p><w:bookmarkEnd w:id="910"/><w:bookmarkEnd w:id="911"/></w:body>"#
    );
    let merged_docx = replace_zip_text(
        &out.docx_bytes,
        "word/document.xml",
        &[("</w:body>", &merged_xml)],
    );
    let rep_merged = analyze_roundtrip(
        &merged_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 3,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze merged");
    assert!(rep_merged.summary.merged_conflict >= 1);
    assert!(
        rep_merged
            .items
            .iter()
            .any(|i| i.kind == ChangeKind::MergedConflict)
    );

    // 4. Comments in word/comments.xml anchored via commentRangeStart/End with idempotent dedupeHash.
    let comments_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:comment w:id="1" w:author="Alice" w:initials="AL" w:date="2026-01-02T03:04:05Z">
    <w:p><w:r><w:t>Please verify voltage margin</w:t></w:r></w:p>
  </w:comment>
</w:comments>"#;
    let doc_with_cm_xml = replace_zip_text(
        &out.docx_bytes,
        "word/document.xml",
        &[(
            r#"<w:r><w:t xml:space="preserve">Alpha body text</w:t></w:r>"#,
            r#"<w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">Alpha body text</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#,
        )],
    );
    let cm_docx = modify_zip(
        &doc_with_cm_xml,
        &[],
        &[("word/comments.xml", comments_xml.as_bytes())],
    );
    let rep_cm1 = analyze_roundtrip(
        &cm_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 3,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze comments first");
    assert_eq!(rep_cm1.comments.len(), 1);
    assert_eq!(rep_cm1.summary.comments_new, 1);
    assert_eq!(rep_cm1.comments[0].target_section_id, "sec-r1");
    assert!(!rep_cm1.comments[0].already_imported);

    let mut seen_hashes = HashSet::new();
    seen_hashes.insert(rep_cm1.comments[0].dedupe_hash.clone());
    let rep_cm2 = analyze_roundtrip(
        &cm_docx,
        &AnalyzeOptions {
            snapshot: Some(&out.snapshot),
            current_document: Some(&doc),
            current_revision: 3,
            existing_comment_hashes: seen_hashes,
            ..AnalyzeOptions::default()
        },
    )
    .expect("analyze comments dedupe");
    assert_eq!(rep_cm2.comments.len(), 1);
    assert!(rep_cm2.comments[0].already_imported);
    assert_eq!(rep_cm2.summary.comments_new, 0);
}

struct FakeSvgRasterizer {
    version: DHashVersion,
    pattern_bits: u64,
}

impl ImageRasterizer for FakeSvgRasterizer {
    fn svg_dhash_version(&self) -> DHashVersion {
        self.version.clone()
    }
    fn decode_image_to_rgba(&self, _: &[u8], _: &str) -> Result<RgbaImage, TransferError> {
        Err(TransferError::UnsupportedRasterizer("unused".to_string()))
    }
    fn rasterize_svg_to_rgba(&self, _: &[u8]) -> Result<RgbaImage, TransferError> {
        // Synthesize a 9x8 premultiplied RGBA image whose row-wise gradients match `pattern_bits`.
        let w = 9u32;
        let h = 8u32;
        let mut data = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let mut val: u8 = 200;
            for x in 0..w {
                if x > 0 {
                    let bit_idx = 63 - (y * 8 + (x - 1));
                    let bit = (self.pattern_bits >> bit_idx) & 1;
                    val = if bit == 1 {
                        val.saturating_sub(20)
                    } else {
                        val.saturating_add(20)
                    };
                }
                let off = ((y * w + x) * 4) as usize;
                data[off] = val;
                data[off + 1] = val;
                data[off + 2] = val;
                data[off + 3] = 255;
            }
        }
        Ok(RgbaImage { width: w, height: h, data })
    }
    fn rasterize_svg_to_png(&self, _: &[u8]) -> Result<RasterizedPng, TransferError> {
        Err(TransferError::UnsupportedRasterizer("unused".to_string()))
    }
}

#[test]
fn svg_dhash_three_tier_matching() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60"><rect width="120" height="60"/></svg>"#;
    let base_bits: u64 = 0b1010_1100_0011_0101_1010_1100_0011_0101_1010_1100_0011_0101_1010_1100_0011_0101;
    let r = FakeSvgRasterizer {
        version: DHashVersion::V2Resvg,
        pattern_bits: base_bits,
    };

    // Tier 1: exact SHA-256.
    let mut known_sha = HashMap::new();
    known_sha.insert(
        "a-sha".to_string(),
        AssetFingerprint {
            sha256: kdoc_transfer::sha256_hex(svg),
            mime_type: "image/svg+xml".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(
        match_asset_fingerprint(svg, "image/svg+xml", &known_sha, Some(&r)),
        Some(("a-sha".to_string(), "sha256"))
    );

    // Tier 2: same-engine V2Resvg (Hamming distance 2 <= 4).
    let actual_fp = kdoc_docx::roundtrip::compute_asset_fingerprint(svg, "image/svg+xml", Some(&r));
    assert!(actual_fp.d_hash.starts_with("v2:resvg:"));
    let actual_hash = kdoc_transfer::parse_dhash(&actual_fp.d_hash).unwrap().hash;
    let mut known_same = HashMap::new();
    known_same.insert(
        "a-same".to_string(),
        AssetFingerprint {
            sha256: "different".to_string(),
            mime_type: "image/svg+xml".to_string(),
            width: 120,
            height: 60,
            d_hash: kdoc_transfer::format_dhash(&DHashVersion::V2Resvg, actual_hash ^ 0b11),
        },
    );
    assert_eq!(
        match_asset_fingerprint(svg, "image/svg+xml", &known_same, Some(&r)),
        Some(("a-same".to_string(), "dhash"))
    );

    // Tier 3: cross-engine V1 vs V2Resvg (Hamming 7 <= 10, unique candidate -> dhash_cross_engine).
    let mut known_cross = HashMap::new();
    known_cross.insert(
        "a-v1".to_string(),
        AssetFingerprint {
            sha256: "different".to_string(),
            mime_type: "image/svg+xml".to_string(),
            width: 120,
            height: 60,
            d_hash: kdoc_transfer::format_dhash(&DHashVersion::V1, actual_hash ^ 0b111_1111),
        },
    );
    assert_eq!(
        match_asset_fingerprint(svg, "image/svg+xml", &known_cross, Some(&r)),
        Some(("a-v1".to_string(), "dhash_cross_engine"))
    );

    // Tier 3 ambiguous: second candidate within margin < 4 (dist 6 vs 8 -> margin 2) rejects match.
    let mut known_ambig = HashMap::new();
    known_ambig.insert(
        "c1".to_string(),
        AssetFingerprint {
            sha256: "d1".to_string(),
            mime_type: "image/svg+xml".to_string(),
            width: 120,
            height: 60,
            d_hash: kdoc_transfer::format_dhash(&DHashVersion::V1, actual_hash ^ 0b11_1111),
        },
    );
    known_ambig.insert(
        "c2".to_string(),
        AssetFingerprint {
            sha256: "d2".to_string(),
            mime_type: "image/svg+xml".to_string(),
            width: 120,
            height: 60,
            d_hash: kdoc_transfer::format_dhash(&DHashVersion::V1, actual_hash ^ 0b1111_1111),
        },
    );
    assert_eq!(
        match_asset_fingerprint(svg, "image/svg+xml", &known_ambig, Some(&r)),
        None
    );
}

fn read_zip_entry_str(zip_bytes: &[u8], name: &str) -> String {
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    let mut zr = ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    let mut f = zr.by_name(name).unwrap();
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    s
}

fn remove_section_from_doc_xml(
    zip_bytes: &[u8],
    doc_xml: &str,
    bm_name: &str,
    body_needle: &str,
    key_needle: &str,
) -> Vec<u8> {
    // Strip the DFReqTitle + body paragraphs and bookmark tags matching the section.
    let mut s = doc_xml.to_string();
    let bm_start_pat = format!(r#"w:name="{bm_name}""#);
    if let Some(pos) = s.find(&bm_start_pat) {
        let open = s[..pos].rfind("<w:bookmarkStart").unwrap();
        let close = s[pos..].find("/>").unwrap() + pos + 2;
        let id_attr = &s[open..close];
        let bm_id = id_attr
            .split("w:id=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .unwrap_or("")
            .to_string();
        s.replace_range(open..close, "");
        if !bm_id.is_empty() {
            let end_tag = format!(r#"<w:bookmarkEnd w:id="{bm_id}"/>"#);
            s = s.replace(&end_tag, "");
        }
    }
    for needle in [key_needle, body_needle] {
        while let Some(pos) = s.find(needle) {
            let Some(p_open) = s[..pos].rfind("<w:p>") else {
                break;
            };
            let Some(p_close_rel) = s[pos..].find("</w:p>") else {
                break;
            };
            s.replace_range(p_open..pos + p_close_rel + "</w:p>".len(), "");
        }
    }
    modify_zip(zip_bytes, &[], &[("word/document.xml", s.as_bytes())])
}

fn modify_zip(
    zip_bytes: &[u8],
    remove: &[&str],
    upsert: &[(&str, &[u8])],
) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    let mut zr = ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    let mut out = Cursor::new(Vec::new());
    let mut written = HashSet::new();
    {
        let mut zw = ZipWriter::new(&mut out);
        for i in 0..zr.len() {
            let mut f = zr.by_index(i).unwrap();
            let name = f.name().to_string();
            if remove.contains(&name.as_str()) {
                continue;
            }
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).unwrap();
            if let Some(&(_, data)) = upsert.iter().find(|(k, _)| *k == name.as_str()) {
                buf = data.to_vec();
            }
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file(&name, opts).unwrap();
            zw.write_all(&buf).unwrap();
            written.insert(name);
        }
        for &(name, data) in upsert {
            if !written.contains(name) {
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
        }
        zw.finish().unwrap();
    }
    out.into_inner()
}

fn replace_zip_text(zip_bytes: &[u8], target_entry: &str, replacements: &[(&str, &str)]) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    let mut zr = ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
    let mut out = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut out);
        for i in 0..zr.len() {
            let mut f = zr.by_index(i).unwrap();
            let name = f.name().to_string();
            let mut buf = Vec::new();
            f.read_to_end(&mut buf).unwrap();
            if name == target_entry {
                let mut s = String::from_utf8(buf).unwrap();
                for &(from, to) in replacements {
                    s = s.replace(from, to);
                }
                buf = s.into_bytes();
            }
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file(&name, opts).unwrap();
            zw.write_all(&buf).unwrap();
        }
        zw.finish().unwrap();
    }
    out.into_inner()
}
