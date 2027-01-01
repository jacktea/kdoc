use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use kdoc_core::json_util::json_equal;
use kdoc_core::matrix::{run_matrix, run_migration_matrix};
use kdoc_core::{
    BlockPatchOp, CURRENT_VERSION, ChunkOptions, ExtractOptions, MigrationStatus, Migrator,
    Validator, Verdict, apply_block_ops, apply_block_ops_without_markdown, chunk_document,
    compare_paths, extract_index_with_options, formal_schema_resource,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root must exist")
}

fn run_go_json(args: &[&str]) -> Value {
    let output = Command::new("go")
        .args(args)
        .current_dir(repo_root())
        .env("GOTOOLCHAIN", "local")
        .env("CGO_ENABLED", "0")
        .output()
        .expect("failed to execute go command");
    assert!(
        output.status.success(),
        "go {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("go command must emit valid JSON")
}

#[test]
fn kdoc_shared_fixture_matrix_matches_manifest_and_go() {
    let root = repo_root();
    let manifest = root.join("schema/kdoc/fixtures/cases.json");
    let schema = root.join("schema/kdoc/schema.json");
    let report = run_matrix(&manifest, &schema).expect("run_matrix failed");
    assert_eq!(report.results.len(), 170, "fixture count changed");
    for r in &report.results {
        assert!(
            r.matches_manifest,
            "{}: verdict={:?} issues={:?}",
            r.file, r.verdict, r.issues
        );
    }
    assert!(report.ok);

    let go_json = run_go_json(&[
        "run",
        "./cmd/kdocvalidate",
        manifest.to_str().unwrap(),
        schema.to_str().unwrap(),
    ]);
    let rs_json = serde_json::to_value(&report).expect("serialize matrix report");
    assert_eq!(rs_json, go_json, "Rust matrix report must match Go 1:1");
}

#[test]
fn kdoc_validator_edge_cases() {
    let root = repo_root();
    let validator = Validator::formal();

    // 1. ValidateIntegrity keeps historical nested fixtures readable while Validate rejects them.
    for name in [
        "invalid-nested-table-direct.json",
        "invalid-nested-table-indirect.json",
        "invalid-nested-tabs-direct.json",
        "invalid-nested-tabs-indirect.json",
        "invalid-nested-depth-exceeded.json",
        "invalid-nested-combined-order.json",
        "invalid-nested-columns-direct.json",
        "invalid-nested-columns-indirect.json",
        "invalid-columns-in-table.json",
        "invalid-columns-depth-exceeded.json",
    ] {
        let path = root.join("schema/kdoc/fixtures/cases").join(name);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(validator.validate(&doc).verdict, Verdict::Invalid, "{name}");
        assert_eq!(
            validator.validate_integrity(&doc).verdict,
            Verdict::Valid,
            "{name} must stay readable in validate_integrity"
        );
    }

    // 2. 8-level nested lists inside depth-3 structural containers pass validate.
    let mut list_node = json!({
        "type": "bulletList",
        "id": "list-8",
        "content": [{
            "type": "listItem",
            "id": "li-8",
            "content": [{ "type": "paragraph", "id": "leaf-p", "content": [] }]
        }]
    });
    for level in (1..=7).rev() {
        list_node = json!({
            "type": "bulletList",
            "id": format!("list-{level}"),
            "content": [{
                "type": "listItem",
                "id": format!("li-{level}"),
                "content": [list_node]
            }]
        });
    }
    let deep_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [{
            "type": "details",
            "id": "d1",
            "attrs": { "summary": "D1" },
            "content": [{
                "type": "callout",
                "id": "c2",
                "attrs": { "kind": "info" },
                "content": [{
                    "type": "blockquote",
                    "id": "b3",
                    "content": [list_node]
                }]
            }]
        }]
    });
    assert_eq!(validator.validate(&deep_doc).verdict, Verdict::Valid);
    assert!(validator.validate(&deep_doc).issues.is_empty());

    // 3. href rejects ECMA-262 / Unicode whitespace chars.
    for href in [
        "https://example.org/\u{00a0}x",
        "https://example.org/\u{2003}x",
        "https://example.org/\u{feff}",
        "https://example.org/\u{000b}x",
    ] {
        let doc = json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [{
                "type": "paragraph",
                "id": "p",
                "content": [{
                    "type": "text",
                    "text": "x",
                    "marks": [{ "type": "link", "attrs": { "href": href } }]
                }]
            }]
        });
        let res = validator.validate(&doc);
        assert_eq!(res.verdict, Verdict::Invalid, "href {href:?}");
        assert_eq!(res.issues.len(), 1);
        assert!(res.issues[0].message.contains("must match pattern"));
    }

    // 4. Unknown schema keyword fails closed.
    let mut bad_schema = formal_schema_resource().clone();
    bad_schema["$defs"]["paragraph"]["deprecatedKeyword"] = json!({ "type": "string" });
    let bad_validator = Validator::new(&bad_schema).unwrap();
    let sample = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [{ "type": "paragraph", "id": "p", "content": [] }]
    });
    let res = bad_validator.validate(&sample);
    assert_eq!(res.verdict, Verdict::Invalid);
    assert_eq!(res.issues.len(), 1);
    assert_eq!(
        res.issues[0].message,
        "unsupported schema keyword 'deprecatedKeyword'"
    );

    // 5. minLength counts UTF-16 code units; maxLength counts Unicode scalar values.
    let len_schema = json!({
        "type": "string",
        "minLength": 2,
        "maxLength": 1
    });
    let len_validator = Validator::new(&len_schema).unwrap();
    assert!(len_validator.validate_structure(&json!("😀")).is_empty());
    assert_eq!(len_validator.validate_structure(&json!("a")).len(), 1);
    assert_eq!(len_validator.validate_structure(&json!("ab")).len(), 1);

    // 6. compare_paths orders numeric segments numerically before non-numeric segments.
    let ordered = [
        "/content/2",
        "/content/10",
        "/content/10/attrs",
        "/content/10/attrs/src",
        "/title",
    ];
    for w in ordered.windows(2) {
        assert!(compare_paths(w[0], w[1]).is_lt(), "{} < {}", w[0], w[1]);
        assert!(compare_paths(w[1], w[0]).is_gt(), "{} > {}", w[1], w[0]);
    }

    // 7. Numeric equivalence: 1 == 1.0 for integer, const, enum, uniqueItems.
    let num_schema = json!({
        "type": "object",
        "properties": {
            "i": { "type": "integer", "const": 1 },
            "e": { "enum": [1, 2] },
            "u": { "type": "array", "uniqueItems": true }
        }
    });
    let num_val = Validator::new(&num_schema).unwrap();
    assert!(
        num_val
            .validate_structure(&json!({ "i": 1.0, "e": 2.0, "u": [1, 2.0] }))
            .is_empty()
    );
    assert_eq!(
        num_val
            .validate_structure(&json!({ "i": 1.0, "e": 2.0, "u": [1, 1.0] }))
            .len(),
        1
    );

    // 8. Regex \d rejects non-ASCII Unicode digits (e.g. Arabic-Indic '٢').
    let digit_schema = json!({ "type": "string", "pattern": "^\\d+$" });
    let digit_val = Validator::new(&digit_schema).unwrap();
    assert!(digit_val.validate_structure(&json!("123")).is_empty());
    assert_eq!(digit_val.validate_structure(&json!("٢")).len(), 1);
    let err_issues = digit_val.validate_structure(&json!("abc"));
    assert_eq!(err_issues[0].message, "must match pattern '^\\d+$'");
}

#[test]
fn kdoc_migration_matrix_and_all_170_fixtures_match_go() {
    let root = repo_root();
    let manifest = root.join("schema/kdoc/migration/cases.json");
    let schema = root.join("schema/kdoc/schema.json");
    let report = run_migration_matrix(&manifest, &schema).expect("run_migration_matrix failed");
    assert_eq!(report.results.len(), 24);
    assert!(report.ok, "{report:?}");

    let go_json = run_go_json(&[
        "run",
        "./cmd/kdocmigrate",
        manifest.to_str().unwrap(),
        schema.to_str().unwrap(),
    ]);
    let rs_json = serde_json::to_value(&report).expect("serialize migration report");
    assert_eq!(rs_json, go_json, "Rust migration report must match Go 1:1");

    // Verify all 170 validator fixtures through migrate().
    let fixtures_root = root.join("schema/kdoc/fixtures");
    let fixtures_manifest: Value =
        serde_json::from_str(&fs::read_to_string(fixtures_root.join("cases.json")).unwrap())
            .unwrap();
    let entries = fixtures_manifest["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 170);
    let migrator = Migrator::formal();
    for entry in entries {
        let file = entry["file"].as_str().unwrap();
        let expect = entry["expect"].as_str().unwrap();
        let input: Value =
            serde_json::from_str(&fs::read_to_string(fixtures_root.join(file)).unwrap()).unwrap();
        let before = input.clone();
        let actual = migrator.migrate(&input);
        assert!(json_equal(&input, &before), "{file}: input mutated");
        if expect == "valid" {
            assert_eq!(actual.status, MigrationStatus::Current, "{file}");
            assert_eq!(actual.document.as_ref(), Some(&before), "{file}");
            assert!(actual.issues.is_empty(), "{file}");
            let again = migrator.migrate(actual.document.as_ref().unwrap());
            assert_eq!(again, actual, "{file}: not idempotent");
        } else if input.get("version").and_then(Value::as_f64) == Some(2.0) {
            assert_eq!(actual.status, MigrationStatus::UnsupportedVersion, "{file}");
            assert!(actual.document.is_none(), "{file}");
            assert_eq!(actual.issues.len(), 1, "{file}");
            assert_eq!(actual.issues[0].code, "unsupported_version", "{file}");
            assert_eq!(
                actual.issues[0].message,
                format!("unsupported KDoc version; current version is {CURRENT_VERSION}")
            );
        } else {
            assert_eq!(actual.status, MigrationStatus::Invalid, "{file}");
            assert!(actual.document.is_none(), "{file}");
            assert_eq!(
                serde_json::to_value(&actual.issues).unwrap(),
                entry["issues"],
                "{file}"
            );
        }
    }

    // Schema version drift fails closed.
    let mut drifted = formal_schema_resource().clone();
    drifted["properties"]["version"]["const"] = json!(2);
    assert!(Migrator::new(&drifted).is_err());
    assert!(Migrator::new(&Value::Null).is_err());

    // Missing / empty / duplicate / wrong-expectation matrices fail cleanly.
    let tmp = std::env::temp_dir().join(format!("kdoc-rs-mig-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let tmp_manifest = tmp.join("cases.json");
    assert!(run_migration_matrix(&tmp_manifest, &schema).is_err());
    fs::write(&tmp_manifest, r#"{"entries":[]}"#).unwrap();
    assert!(run_migration_matrix(&tmp_manifest, &schema).is_err());
    fs::write(
        &tmp_manifest,
        r#"{"entries":[{"name":"dup","input":null,"status":"invalid","issues":[]},{"name":"dup","input":null,"status":"invalid","issues":[]}]}"#,
    )
    .unwrap();
    assert!(run_migration_matrix(&tmp_manifest, &schema).is_err());
    fs::write(
        &tmp_manifest,
        r#"{"entries":[{"name":"wrong","input":null,"status":"invalid","issues":[]}]}"#,
    )
    .unwrap();
    assert!(!run_migration_matrix(&tmp_manifest, &schema).unwrap().ok);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn kdoc_symmetry_extract_chunk_patch_match_go() {
    let root = repo_root();

    // 1. Extract index parity.
    let extract_path = root.join("schema/kdoc/symmetry/extract-cases.json");
    let extract_fixture: Value =
        serde_json::from_str(&fs::read_to_string(&extract_path).unwrap()).unwrap();
    let go_extract = run_go_json(&["run", "./cmd/kdocsymmetry", "extract", extract_path.to_str().unwrap()]);
    let extract_cases = extract_fixture["cases"].as_array().unwrap();
    assert_eq!(go_extract.as_array().unwrap().len(), extract_cases.len());
    for (i, case) in extract_cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let drawing_texts: Option<HashMap<String, String>> = case
            .get("drawing_texts")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let rs_idx = extract_index_with_options(
            &case["doc"],
            &ExtractOptions { drawing_texts },
        );
        let rs_val = serde_json::to_value(&rs_idx).unwrap();
        assert_eq!(rs_val, go_extract[i]["index"], "extract case {name}");
    }

    // 2. Chunk document parity.
    let chunk_path = root.join("schema/kdoc/symmetry/chunk-cases.json");
    let chunk_fixture: Value =
        serde_json::from_str(&fs::read_to_string(&chunk_path).unwrap()).unwrap();
    let go_chunk = run_go_json(&["run", "./cmd/kdocsymmetry", "chunk", chunk_path.to_str().unwrap()]);
    let chunk_cases = chunk_fixture["cases"].as_array().unwrap();
    assert_eq!(go_chunk.as_array().unwrap().len(), chunk_cases.len());
    for (i, case) in chunk_cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let drawing_texts: Option<HashMap<String, String>> = case
            .get("drawing_texts")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        let opts = ChunkOptions {
            document_id: case
                .get("document_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            max_tokens: case
                .get("max_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            min_tokens: case
                .get("min_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            overlap_blocks: case
                .get("overlap_blocks")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            drawing_texts,
            token_counter: None,
        };
        let rs_chunks = chunk_document(&case["doc"], &opts);
        let rs_val = serde_json::to_value(&rs_chunks).unwrap();
        assert_eq!(rs_val, go_chunk[i]["chunks"], "chunk case {name}");
    }

    // 3. Patch parity (all 17 cases; 2 markdown cases use an exact test stub until kdoc-markdown lands).
    let patch_path = root.join("schema/kdoc/symmetry/patch-cases.json");
    let patch_fixture: Value =
        serde_json::from_str(&fs::read_to_string(&patch_path).unwrap()).unwrap();
    let go_patch = run_go_json(&["run", "./cmd/kdocsymmetry", "patch", patch_path.to_str().unwrap()]);
    let patch_cases = patch_fixture["cases"].as_array().unwrap();
    assert_eq!(go_patch.as_array().unwrap().len(), patch_cases.len());

    // `kdoc-core` intentionally does not depend on `kdoc-markdown` to avoid a workspace cycle,
    // so the 2 markdown patch cases use a minimal stub here; full end-to-end parity with
    // `kdoc_markdown::parse_blocks` is covered in `crates/kdoc-markdown/tests/contracts.rs`.
    let stub_md_parser = |md: &str| -> Result<Vec<Value>, String> {
        match md {
            "Added **bold** text" => Ok(vec![json!({
                "type": "paragraph",
                "id": "b_imp_1",
                "content": [
                    { "type": "text", "text": "Added " },
                    { "type": "text", "text": "bold", "marks": [{ "type": "bold" }] },
                    { "type": "text", "text": " text" }
                ]
            })]),
            "<!-- id=only_comment -->" => Ok(vec![]),
            other => Err(format!("unexpected markdown input in test stub: {other}")),
        }
    };

    for (i, case) in patch_cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let ops: Vec<BlockPatchOp> = serde_json::from_value(case["ops"].clone()).unwrap();
        let disable_md = case
            .get("disable_markdown_parser")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rs_res = if disable_md {
            apply_block_ops_without_markdown(&case["doc"], &ops)
        } else {
            apply_block_ops(&case["doc"], &ops, Some(stub_md_parser))
        };
        let go_item = &go_patch[i];
        if go_item["ok"].as_bool() == Some(true) {
            let applied = rs_res.unwrap_or_else(|e| panic!("patch case {name} failed: {e}"));
            assert_eq!(
                applied.doc, go_item["doc"],
                "patch case {name}: doc mismatch"
            );
            let go_affected: Vec<String> = go_item
                .get("affected_block_ids")
                .cloned()
                .map(|v| serde_json::from_value(v).unwrap())
                .unwrap_or_default();
            assert_eq!(
                applied.affected_block_ids, go_affected,
                "patch case {name}: affected_block_ids mismatch"
            );
        } else {
            let err = rs_res.expect_err(&format!("patch case {name} should fail"));
            let go_err = &go_item["error"];
            assert_eq!(
                err.op_index,
                go_err["op_index"].as_i64().unwrap() as isize,
                "patch case {name}: op_index"
            );
            assert_eq!(
                err.op,
                go_err["op"].as_str().unwrap(),
                "patch case {name}: op"
            );
            assert_eq!(
                err.code.as_str(),
                go_err["code"].as_str().unwrap(),
                "patch case {name}: code"
            );
            assert_eq!(
                err.target_block_id,
                go_err["target_block_id"].as_str().unwrap(),
                "patch case {name}: target_block_id"
            );
            assert_eq!(
                err.enclosing_block_id,
                go_err["enclosing_block_id"].as_str().unwrap(),
                "patch case {name}: enclosing_block_id"
            );
            assert_eq!(
                err.enclosing_block_type,
                go_err["enclosing_block_type"].as_str().unwrap(),
                "patch case {name}: enclosing_block_type"
            );
            assert_eq!(
                err.path,
                go_err["path"].as_str().unwrap(),
                "patch case {name}: path"
            );
            assert_eq!(
                err.message,
                go_err["message"].as_str().unwrap(),
                "patch case {name}: message"
            );
        }
    }
}
