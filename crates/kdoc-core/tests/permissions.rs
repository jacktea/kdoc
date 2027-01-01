use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use kdoc_core::{
    BlockPermissionBits, BlockPermissionConfig, BlockPermissionOverride, BlockPermissionPatch,
    EDITABLE_PERMISSION, NewBlockPolicy, READONLY_PERMISSION, ResolveOptions, StructureViolation,
    ValidatePermissionOptions, canonical_self_signature, resolve_block_permissions,
    validate_block_permission_changes,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root must exist")
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
struct ExpectedPermissionViolation {
    #[serde(rename = "blockId")]
    block_id: Option<String>,
    code: String,
    path: String,
}

#[derive(Debug, Deserialize)]
struct PermissionFixtureEntry {
    name: String,
    policy: BlockPermissionConfig,
    #[serde(rename = "baseDoc")]
    base_doc: Value,
    #[serde(rename = "nextDoc")]
    next_doc: Value,
    #[serde(rename = "expectResolved")]
    expect_resolved: Option<HashMap<String, BlockPermissionBits>>,
    #[serde(rename = "expectViolations")]
    expect_violations: Option<Vec<ExpectedPermissionViolation>>,
}

#[derive(Debug, Deserialize)]
struct PermissionFixtureMatrix {
    entries: Vec<PermissionFixtureEntry>,
}

#[test]
fn shared_permissions_fixture_matrix() {
    let path = repo_root().join("packages/kdoc-tiptap/fixtures/permissions-cases.json");
    let raw = fs::read_to_string(&path).expect("read permissions-cases.json");
    let matrix: PermissionFixtureMatrix =
        serde_json::from_str(&raw).expect("parse permissions-cases.json");
    assert!(!matrix.entries.is_empty(), "permissions matrix is empty");
    assert_eq!(matrix.entries.len(), 19, "expected 19 permission entries");

    for entry in &matrix.entries {
        if let Some(expected_resolved) = &entry.expect_resolved {
            let got_resolved =
                resolve_block_permissions(&entry.base_doc, &entry.policy, &ResolveOptions::default());
            assert_eq!(
                &got_resolved, expected_resolved,
                "{}: resolved mismatch",
                entry.name
            );
        }
        let result = validate_block_permission_changes(
            &entry.base_doc,
            &entry.next_doc,
            &entry.policy,
            &ValidatePermissionOptions::default(),
        );
        let want = entry.expect_violations.as_deref().unwrap_or(&[]);
        assert_eq!(
            result.ok,
            want.is_empty(),
            "{}: ok mismatch (violations={:?})",
            entry.name,
            result.violations
        );
        let got: Vec<ExpectedPermissionViolation> = result
            .violations
            .into_iter()
            .map(|v| ExpectedPermissionViolation {
                block_id: v.block_id,
                code: v.code,
                path: v.path,
            })
            .collect();
        assert_eq!(got, want, "{}: violations mismatch", entry.name);
    }
}

#[derive(Debug, Deserialize)]
struct CanonicalNormEntry {
    name: String,
    #[serde(rename = "kdocValid")]
    kdoc_valid: bool,
    #[serde(rename = "expectEqual")]
    expect_equal: bool,
    #[serde(rename = "leftBlock")]
    left_block: Value,
    #[serde(rename = "rightBlock")]
    right_block: Value,
}

#[derive(Debug, Deserialize)]
struct CanonicalNormMatrix {
    entries: Vec<CanonicalNormEntry>,
}

#[test]
fn shared_canonical_normalization_fixture() {
    let path = repo_root().join("packages/kdoc-tiptap/fixtures/canonical-normalization-cases.json");
    let raw = fs::read_to_string(&path).expect("read canonical-normalization-cases.json");
    let matrix: CanonicalNormMatrix =
        serde_json::from_str(&raw).expect("parse canonical-normalization-cases.json");
    assert!(
        !matrix.entries.is_empty(),
        "canonical normalization matrix is empty"
    );
    assert_eq!(
        matrix.entries.len(),
        21,
        "expected 21 canonical normalization entries"
    );

    for entry in &matrix.entries {
        let left_sig = canonical_self_signature(&entry.left_block);
        let right_sig = canonical_self_signature(&entry.right_block);
        assert_eq!(
            left_sig == right_sig,
            entry.expect_equal,
            "{}: signature equality mismatch\nleft:  {left_sig}\nright: {right_sig}",
            entry.name
        );
        if entry.kdoc_valid {
            let base_doc = json!({
                "schema": "kdoc",
                "version": 1,
                "type": "document",
                "content": [entry.left_block],
            });
            let next_doc = json!({
                "schema": "kdoc",
                "version": 1,
                "type": "document",
                "content": [entry.right_block],
            });
            let config = BlockPermissionConfig {
                default_permission: BlockPermissionOverride::readonly(),
                ..Default::default()
            };
            let res = validate_block_permission_changes(
                &base_doc,
                &next_doc,
                &config,
                &ValidatePermissionOptions::default(),
            );
            assert_eq!(
                res.ok, entry.expect_equal,
                "{}: validate ok mismatch (violations={:?})",
                entry.name, res.violations
            );
        }
    }
}

#[test]
fn resolver_session_policy_invalid_docs_and_structure_validator() {
    let doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p_static_then_dyn", "content": [{ "type": "text", "text": "a" }] },
            { "type": "paragraph", "id": "p_session_new", "content": [{ "type": "text", "text": "b" }] }
        ]
    });

    let mut blocks = HashMap::new();
    blocks.insert(
        "p_static_then_dyn".to_string(),
        BlockPermissionOverride::readonly(),
    );
    let config = BlockPermissionConfig {
        default_permission: BlockPermissionOverride::readonly(),
        blocks,
        ..Default::default()
    };
    let resolver = |ctx: &kdoc_core::BlockPermissionContext| {
        if ctx.block_id == "p_static_then_dyn" {
            Some(BlockPermissionOverride::partial(BlockPermissionPatch {
                edit: Some(true),
                ..Default::default()
            }))
        } else {
            None
        }
    };
    let session_ids: HashSet<String> = ["p_session_new".to_string()].into_iter().collect();

    let resolved_inherit = resolve_block_permissions(
        &doc,
        &config,
        &ResolveOptions {
            session_created_root_ids: session_ids.clone(),
            resolver: Some(&resolver),
        },
    );
    assert!(resolved_inherit["p_static_then_dyn"].edit);
    assert!(!resolved_inherit["p_static_then_dyn"].delete);
    assert_eq!(
        resolved_inherit["p_session_new"],
        BlockPermissionBits {
            edit: false,
            delete: true,
            move_block: true,
            insert_before: true,
            insert_after: true,
            insert_child: false,
        }
    );

    let editable_config = BlockPermissionConfig {
        default_permission: BlockPermissionOverride::readonly(),
        new_block_policy: Some(NewBlockPolicy::Editable),
        ..Default::default()
    };
    let resolved_editable = resolve_block_permissions(
        &doc,
        &editable_config,
        &ResolveOptions {
            session_created_root_ids: session_ids.clone(),
            resolver: None,
        },
    );
    assert_eq!(resolved_editable["p_session_new"], EDITABLE_PERMISSION);

    let default_config = BlockPermissionConfig {
        default_permission: BlockPermissionOverride::readonly(),
        new_block_policy: Some(NewBlockPolicy::Default),
        ..Default::default()
    };
    let resolved_default = resolve_block_permissions(
        &doc,
        &default_config,
        &ResolveOptions {
            session_created_root_ids: session_ids.clone(),
            resolver: None,
        },
    );
    assert_eq!(resolved_default["p_session_new"], READONLY_PERMISSION);

    // Explicit override immediately revokes session exemption.
    let mut cancelled_blocks = HashMap::new();
    cancelled_blocks.insert(
        "p_session_new".to_string(),
        BlockPermissionOverride::readonly(),
    );
    let cancelled_config = BlockPermissionConfig {
        default_permission: BlockPermissionOverride::readonly(),
        new_block_policy: Some(NewBlockPolicy::Editable),
        blocks: cancelled_blocks,
        ..Default::default()
    };
    let resolved_cancelled = resolve_block_permissions(
        &doc,
        &cancelled_config,
        &ResolveOptions {
            session_created_root_ids: session_ids,
            resolver: None,
        },
    );
    assert_eq!(resolved_cancelled["p_session_new"], READONLY_PERMISSION);

    // Invalid KDoc and duplicate IDs rejected before permission diff.
    let dup_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "dup", "content": [] },
            { "type": "paragraph", "id": "dup", "content": [] }
        ]
    });
    let dup_res = validate_block_permission_changes(
        &dup_doc,
        &doc,
        &BlockPermissionConfig::default(),
        &ValidatePermissionOptions::default(),
    );
    assert!(!dup_res.ok);
    assert_eq!(dup_res.violations[0].code, "duplicate_block_id");

    let invalid_res = validate_block_permission_changes(
        &json!({ "bad": true }),
        &doc,
        &BlockPermissionConfig::default(),
        &ValidatePermissionOptions::default(),
    );
    assert!(!invalid_res.ok);
    assert!(!invalid_res.violations.is_empty());

    // Structure validator callback merges deterministically.
    let sec_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "section",
                "id": "s1",
                "content": [
                    { "type": "heading", "id": "h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "One" }] },
                    { "type": "heading", "id": "h2", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Two" }] }
                ]
            }
        ]
    });
    let structure_validator = |_next: &Value| {
        vec![StructureViolation {
            code: "custom_heading_limit".to_string(),
            message: "too many headings in section".to_string(),
            path: "/content/0/content/1".to_string(),
            block_id: Some("h2".to_string()),
        }]
    };
    let checked = validate_block_permission_changes(
        &sec_doc,
        &sec_doc,
        &BlockPermissionConfig::default(),
        &ValidatePermissionOptions {
            structure_validator: Some(&structure_validator),
            ..Default::default()
        },
    );
    assert!(!checked.ok);
    assert_eq!(checked.violations.len(), 1);
    assert_eq!(checked.violations[0].code, "custom_heading_limit");
    assert_eq!(checked.violations[0].path, "/content/0/content/1");
    assert_eq!(checked.violations[0].block_id.as_deref(), Some("h2"));
}
