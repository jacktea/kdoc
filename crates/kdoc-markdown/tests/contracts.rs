use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use kdoc_core::{
    BlockPatchOp, Validator, Verdict, apply_block_ops, apply_block_ops_without_markdown,
};
use kdoc_markdown::{
    ImportImageKind, ParseOptions, ParsedDocument, ResolvedLocalDrawing, ResolvedLocalImage,
    ResolvedLocalImageMeta, parse_blocks, parse_markdown,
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

fn map_parsed_to_symmetry_json(name: &str, res: &ParsedDocument) -> Value {
    json!({
        "name": name,
        "suggested_title": res.suggested_title,
        "explicit_title": res.explicit_title,
        "document": res.document,
        "images": res.images,
        "warnings": res.warnings,
        "link_stats": res.link_stats,
        "heading_slug_to_block": res.heading_slug_to_block,
        "source_sha256": res.source_sha256,
        "byte_size": res.byte_size,
    })
}

fn normalize_go_markdown_result(raw: &Value) -> Value {
    json!({
        "name": raw["name"],
        "suggested_title": raw.get("suggested_title").and_then(Value::as_str).unwrap_or(""),
        "explicit_title": raw.get("explicit_title").and_then(Value::as_str).unwrap_or(""),
        "document": raw["document"],
        "images": raw.get("images").cloned().unwrap_or_else(|| json!([])),
        "warnings": raw.get("warnings").cloned().unwrap_or_else(|| json!([])),
        "link_stats": raw["link_stats"],
        "heading_slug_to_block": raw.get("heading_slug_to_block").cloned().unwrap_or_else(|| json!({})),
        "source_sha256": raw.get("source_sha256").and_then(Value::as_str).unwrap_or(""),
        "byte_size": raw.get("byte_size").and_then(Value::as_u64).unwrap_or(0),
    })
}

#[test]
fn markdown_symmetry_matrix_matches_go_1_to_1() {
    let fixture_path = repo_root().join("schema/kdoc/symmetry/markdown-cases.json");
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(&fixture_path).unwrap()).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 13);

    let go_results = run_go_json(&[
        "run",
        "./cmd/kdocsymmetry",
        "markdown",
        fixture_path.to_str().unwrap(),
    ]);
    let go_arr = go_results.as_array().unwrap();
    assert_eq!(go_arr.len(), cases.len());

    for (i, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let md = case["markdown"].as_str().unwrap();
        let opts = ParseOptions {
            file_name: case
                .get("file_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            entry_path: case
                .get("entry_path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            ..Default::default()
        };
        let go_item = &go_arr[i];
        assert!(
            go_item.get("error").is_none(),
            "{name}: unexpected Go error: {:?}",
            go_item.get("error")
        );
        let parsed = parse_markdown(md.as_bytes(), &opts)
            .unwrap_or_else(|e| panic!("{name}: parse_markdown failed: {e}"));
        let rs_val = map_parsed_to_symmetry_json(name, &parsed);
        let go_val = normalize_go_markdown_result(go_item);
        assert_eq!(rs_val, go_val, "markdown symmetry mismatch for case {name}");
    }
}

#[test]
fn patch_symmetry_matrix_with_real_kdoc_markdown_matches_go() {
    let fixture_path = repo_root().join("schema/kdoc/symmetry/patch-cases.json");
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(&fixture_path).unwrap()).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 17);

    let go_results = run_go_json(&[
        "run",
        "./cmd/kdocsymmetry",
        "patch",
        fixture_path.to_str().unwrap(),
    ]);
    let go_arr = go_results.as_array().unwrap();
    assert_eq!(go_arr.len(), cases.len());

    let md_parser = |src: &str| parse_blocks(src).map_err(|e| e.to_string());

    for (i, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().unwrap();
        let ops: Vec<BlockPatchOp> = serde_json::from_value(case["ops"].clone()).unwrap();
        let disable_md = case
            .get("disable_markdown_parser")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rs_res = if disable_md {
            apply_block_ops_without_markdown(&case["doc"], &ops)
        } else {
            apply_block_ops(&case["doc"], &ops, Some(md_parser))
        };
        let go_item = &go_arr[i];
        if go_item["ok"].as_bool() == Some(true) {
            let applied = rs_res.unwrap_or_else(|e| panic!("patch case {name} failed: {e}"));
            assert_eq!(applied.doc, go_item["doc"], "patch case {name}: doc mismatch");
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
            assert_eq!(err.op, go_err["op"].as_str().unwrap(), "patch case {name}: op");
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
            assert_eq!(err.path, go_err["path"].as_str().unwrap(), "patch case {name}: path");
            assert_eq!(
                err.message,
                go_err["message"].as_str().unwrap(),
                "patch case {name}: message"
            );
        }
    }
}

#[test]
fn markdown_parser_edge_cases() {
    // 1. Invalid UTF-8 rejected.
    assert!(parse_markdown(&[0xff, 0xfe], &ParseOptions::default()).is_err());

    // 2. Single-line math block followed immediately by paragraph; currency stays plain text.
    let src = "Price is $10 and $20.\n\n$$ E = mc^2 $$\nAfter single-line math.\n";
    let parsed = parse_markdown(src.as_bytes(), &ParseOptions::default()).unwrap();
    assert_eq!(Validator::formal().validate(&parsed.document).verdict, Verdict::Valid);
    let blocks = parsed.document["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0]["type"], "paragraph");
    assert_eq!(blocks[1]["type"], "mathBlock");
    assert_eq!(blocks[1]["attrs"]["latex"], "E = mc^2");
    assert_eq!(blocks[2]["type"], "paragraph");
    assert_eq!(blocks[2]["content"][0]["text"], "After single-line math.");

    // 3. ResolveLocalImage / ResolveLocalImageMeta / ResolveLocalDrawing callbacks.
    let img_resolver = |dest: &str| {
        if dest == "./pic.png" {
            Some(ResolvedLocalImage {
                resolved_source_ref: "assets/pic.png".to_string(),
                data: vec![0x89, 0x50, 0x4e, 0x47],
                media_type: "image/png".to_string(),
            })
        } else {
            None
        }
    };
    let parsed_img = parse_markdown(
        b"![Local](./pic.png)",
        &ParseOptions {
            resolve_local_image: Some(&img_resolver),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(parsed_img.images.len(), 1);
    assert_eq!(parsed_img.images[0].kind, ImportImageKind::Local);
    assert_eq!(parsed_img.images[0].source_ref, "assets/pic.png");
    assert_eq!(parsed_img.images[0].byte_size, Some(4));
    assert_eq!(parsed_img.image_bytes.len(), 1);

    let meta_resolver = |dest: &str| {
        if dest == "./meta.png" {
            Some(ResolvedLocalImageMeta {
                resolved_source_ref: "assets/meta.png".to_string(),
                byte_size: 42,
                media_type: "image/png".to_string(),
            })
        } else {
            None
        }
    };
    let parsed_meta = parse_markdown(
        b"![Meta](./meta.png)",
        &ParseOptions {
            resolve_local_image_meta: Some(&meta_resolver),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(parsed_meta.images[0].byte_size, Some(42));
    assert!(parsed_meta.image_bytes.is_empty());

    let drw_resolver = |dest: &str| match dest {
        "./ok.svg" => Some(ResolvedLocalDrawing {
            valid: true,
            reason: String::new(),
            source_svg_path: "drawings/ok.svg".to_string(),
            source_schema_path: "drawings/ok.drawing.json".to_string(),
            title: "Fallback Title".to_string(),
            width_px: 400,
            height_px: 300,
            svg_bytes: b"<svg/>".to_vec(),
            schema_bytes: b"{}".to_vec(),
        }),
        "./bad.svg" => Some(ResolvedLocalDrawing {
            valid: false,
            reason: "corrupt svg".to_string(),
            source_svg_path: "drawings/bad.svg".to_string(),
            source_schema_path: String::new(),
            title: String::new(),
            width_px: 0,
            height_px: 0,
            svg_bytes: Vec::new(),
            schema_bytes: Vec::new(),
        }),
        _ => None,
    };
    let drw_md = "<!-- docfabric:drawing {\"drawingId\":\"d1\",\"version\":1,\"width\":500,\"align\":\"right\"} -->\n![Arch](./ok.svg)\n\n![Broken](./bad.svg)\n";
    let parsed_drw = parse_markdown(
        drw_md.as_bytes(),
        &ParseOptions {
            resolve_local_drawing: Some(&drw_resolver),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(Validator::formal().validate(&parsed_drw.document).verdict, Verdict::Valid);
    assert_eq!(parsed_drw.drawings.len(), 1);
    assert_eq!(parsed_drw.document["content"][0]["type"], "drawingBlock");
    assert_eq!(parsed_drw.document["content"][0]["attrs"]["width"], 500);
    assert_eq!(parsed_drw.document["content"][0]["attrs"]["align"], "right");
    assert_eq!(parsed_drw.document["content"][1]["type"], "paragraph");
    assert_eq!(
        parsed_drw.document["content"][1]["content"][0]["text"],
        "[画板不可用: Broken]"
    );

    // 4. defer_links keeps __pendingLink without emitting relative warning.
    let deferred = parse_markdown(
        b"[Other](./other.md)",
        &ParseOptions {
            defer_links: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(deferred.warnings.is_empty());
    assert_eq!(
        deferred.document["content"][0]["content"][0]["marks"][0]["type"],
        "__pendingLink"
    );

    // 5. <!-- id=... --> attaches cleanly onto standalone image, code, columns, table, heading, paragraph.
    let id_md = "<!-- id=img_1 -->\n![A](https://example.com/a.png)\n\n<!-- id=cb_1 -->\n```rust\nfn main() {}\n```\n\n<!-- id=p_end -->\nTail text <!-- id=p_inline -->\n";
    let parsed_ids = parse_markdown(id_md.as_bytes(), &ParseOptions::default()).unwrap();
    assert_eq!(Validator::formal().validate(&parsed_ids.document).verdict, Verdict::Valid);
    assert_eq!(parsed_ids.document["content"][0]["id"], "img_1");
    assert_eq!(parsed_ids.document["content"][1]["id"], "cb_1");
    assert_eq!(parsed_ids.document["content"][2]["id"], "p_inline");
    assert_eq!(parsed_ids.document["content"][2]["content"][0]["text"], "Tail text");
}
