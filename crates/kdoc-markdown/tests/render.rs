use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use kdoc_core::{Validator, Verdict};
use kdoc_markdown::{
    ImportWarningCode, MarkdownError, ParseOptions, RenderOptions, parse_markdown,
    render_annotated_markdown, render_kdoc,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root must exist")
}

fn go_export_markdown(fixture_path: &Path) -> String {
    let output = Command::new("go")
        .args([
            "run",
            "./cmd/kdoc",
            "export",
            fixture_path.to_str().unwrap(),
            "--to",
            "markdown",
        ])
        .current_dir(repo_root())
        .env("GOTOOLCHAIN", "local")
        .env("CGO_ENABLED", "0")
        .output()
        .expect("failed to execute go export");
    assert!(
        output.status.success(),
        "go export {} failed:\nstdout: {}\nstderr: {}",
        fixture_path.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("go export output must be UTF-8")
}

#[test]
fn render_kdoc_matches_go_cli_export_byte_for_byte() {
    let root = repo_root();
    let fixtures = [
        "schema/kdoc/fixtures/rich-document.json",
        "schema/kdoc/fixtures/help-guide.json",
        "schema/kdoc/fixtures/minimal-document.json",
        "schema/kdoc/fixtures/cases/valid-heading-numbering.json",
        "schema/kdoc/fixtures/cases/valid-columns-layouts.json",
        "schema/kdoc/fixtures/cases/valid-table-cell-align.json",
        "schema/kdoc/fixtures/cases/valid-table-display-attrs.json",
        "schema/kdoc/fixtures/cases/valid-math-formulas.json",
        "schema/kdoc/fixtures/cases/valid-mermaid-blocks.json",
        "schema/kdoc/fixtures/cases/valid-sub-sup-marks.json",
        "schema/kdoc/fixtures/cases/valid-embed-extended-providers.json",
        "schema/kdoc/fixtures/cases/valid-nested-container-blocks.json",
        "schema/kdoc/fixtures/cases/valid-drawing-blocks.json",
        "schema/kdoc/fixtures/cases/valid-section-mixed-and-nested.json",
    ];

    for rel in fixtures {
        let path = root.join(rel);
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let go_md = go_export_markdown(&path);
        let rs_md = render_kdoc(&doc, &RenderOptions::default())
            .unwrap_or_else(|e| panic!("{rel}: render_kdoc failed: {e}"));
        assert_eq!(rs_md, go_md, "byte-for-byte mismatch on {rel}");
    }

    // valid-empty-document.json: markdown.RenderKDoc returns "" (cmd/kdoc errors via BuildSingleDocumentBundle).
    let empty_path = root.join("schema/kdoc/fixtures/cases/valid-empty-document.json");
    let empty_doc: Value = serde_json::from_str(&fs::read_to_string(&empty_path).unwrap()).unwrap();
    assert_eq!(render_kdoc(&empty_doc, &RenderOptions::default()).unwrap(), "");

    // valid-document-links.json has documentLink targeting "doc-1", which collides with
    // cmd/kdoc's hardcoded DocumentID="doc-1" (whereas markdown.RenderKDoc uses "doc_standalone"
    // and degrades out-of-scope documentLink to plain text).
    let links_path = root.join("schema/kdoc/fixtures/cases/valid-document-links.json");
    let links_doc: Value = serde_json::from_str(&fs::read_to_string(&links_path).unwrap()).unwrap();
    assert_eq!(
        render_kdoc(&links_doc, &RenderOptions::default()).unwrap(),
        "> 参**阅**指南\n"
    );
}

#[test]
fn render_annotated_markdown_filter_and_roundtrip() {
    let doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "heading",
                "id": "h_intro",
                "attrs": { "level": 1, "numbering": true },
                "content": [{ "type": "text", "text": "Intro" }]
            },
            {
                "type": "heading",
                "id": "h_detail",
                "attrs": { "level": 1, "numbering": true, "numberingStart": 5 },
                "content": [{ "type": "text", "text": "Detail" }]
            },
            {
                "type": "paragraph",
                "id": "p_links",
                "content": [
                    {
                        "type": "text",
                        "text": "Overview",
                        "marks": [{
                            "type": "documentLink",
                            "attrs": {
                                "occurrenceId": "occ_1",
                                "documentId": "doc_overview"
                            }
                        }]
                    },
                    { "type": "text", "text": " and " },
                    {
                        "type": "text",
                        "text": "Section",
                        "marks": [{
                            "type": "documentLink",
                            "attrs": {
                                "occurrenceId": "occ_2",
                                "documentId": "doc_arch",
                                "blockId": "blk_sec_2"
                            }
                        }]
                    }
                ]
            },
            { "type": "divider", "id": "div_mid" },
            {
                "type": "image",
                "id": "img_hero",
                "attrs": { "assetId": "ast_hero_01", "altText": "Hero Diagram" }
            },
            {
                "type": "callout",
                "id": "cal_outer",
                "attrs": { "kind": "tip" },
                "content": [{
                    "type": "paragraph",
                    "id": "p_nested_tip",
                    "content": [{ "type": "text", "text": "Nested tip text" }]
                }]
            },
            {
                "type": "columns",
                "id": "cols_1",
                "attrs": { "gap": 20 },
                "content": [
                    {
                        "type": "column",
                        "id": "col_a",
                        "attrs": { "width": 40 },
                        "content": [{
                            "type": "paragraph",
                            "id": "p_col_a",
                            "content": [{ "type": "text", "text": "Left" }]
                        }]
                    },
                    {
                        "type": "column",
                        "id": "col_b",
                        "attrs": { "width": 60 },
                        "content": [{
                            "type": "paragraph",
                            "id": "p_col_b",
                            "content": [{ "type": "text", "text": "Right" }]
                        }]
                    }
                ]
            }
        ]
    });

    let full_md = render_annotated_markdown(&doc, &RenderOptions::default()).unwrap();
    for needle in [
        "<!-- docfabric:heading {\"numbering\":true} -->\n# 1 Intro <!-- id=h_intro -->",
        "<!-- docfabric:heading {\"numbering\":true,\"numberingStart\":5} -->\n# 5 Detail <!-- id=h_detail -->",
        "[Overview](kdoc://doc/doc_overview)",
        "[Section](kdoc://doc/doc_arch#blk_sec_2)",
        "<!-- id=div_mid -->\n---",
        "<!-- id=img_hero -->\n![Hero Diagram](kdoc://asset/ast_hero_01)",
        "<!-- id=cal_outer -->\n> [!TIP]",
        "<!-- id=cols_1 -->\n:::columns{gap=20}",
        ":::column{width=40}",
    ] {
        assert!(
            full_md.contains(needle),
            "missing {needle:?} in annotated markdown:\n{full_md}"
        );
    }

    // Filter keeps real heading numbering and skips prepend_title_if_missing.
    let filtered = render_annotated_markdown(
        &doc,
        &RenderOptions {
            block_id_filter: vec!["h_detail".to_string(), "p_nested_tip".to_string(), "missing".to_string()],
            prepend_title_if_missing: true,
            title: Some("Synthetic Title".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(filtered.contains("# 5 Detail <!-- id=h_detail -->"));
    assert!(filtered.contains("Nested tip text <!-- id=p_nested_tip -->"));
    assert!(!filtered.contains("Synthetic Title"));
    assert!(!filtered.contains("cal_outer"));
    assert!(!filtered.contains("h_intro"));

    // Selecting parent and child renders child once.
    let parent_child = render_annotated_markdown(
        &doc,
        &RenderOptions {
            block_id_filter: vec!["cal_outer".to_string(), "p_nested_tip".to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(parent_child.matches("Nested tip text").count(), 1);

    // Non-matching filter returns empty string.
    let empty_filtered = render_annotated_markdown(
        &doc,
        &RenderOptions {
            block_id_filter: vec!["no_such_id".to_string()],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(empty_filtered, "");

    // Empty doc returns empty string; invalid KDoc returns InvalidKDoc error.
    let empty_doc = json!({ "schema": "kdoc", "version": 1, "type": "document", "content": [] });
    assert_eq!(
        render_annotated_markdown(&empty_doc, &RenderOptions::default()).unwrap(),
        ""
    );
    assert!(matches!(
        render_kdoc(&json!({ "schema": "kdoc", "version": 99 }), &RenderOptions::default()),
        Err(MarkdownError::InvalidKDoc(_))
    ));
    assert!(matches!(
        render_kdoc(&Value::Null, &RenderOptions::default()),
        Err(MarkdownError::InvalidKDoc(_))
    ));

    // Round-trip annotated markdown back to valid KDoc with preserved IDs and zero warnings.
    let reparsed = parse_markdown(full_md.as_bytes(), &ParseOptions::default()).unwrap();
    assert_eq!(
        Validator::formal().validate(&reparsed.document).verdict,
        Verdict::Valid
    );
    assert!(
        !reparsed
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::HtmlStripped),
        "unexpected html_stripped: {:?}",
        reparsed.warnings
    );
    assert!(
        !reparsed
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::ImageUnavailable),
        "unexpected image_unavailable: {:?}",
        reparsed.warnings
    );
    let mut ids = std::collections::HashMap::new();
    collect_ids(&reparsed.document, &mut ids);
    for expected in ["h_intro", "h_detail", "p_links", "div_mid", "img_hero", "cal_outer", "cols_1"] {
        assert_eq!(ids.get(expected).copied(), Some(1), "block id {expected} in {ids:?}");
    }
}

fn collect_ids(node: &Value, counts: &mut std::collections::HashMap<String, usize>) {
    let Some(obj) = node.as_object() else {
        return;
    };
    let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if !typ.is_empty()
        && !matches!(typ, "document" | "text" | "hardBreak" | "mention" | "inlineMath")
        && let Some(id) = obj.get("id").and_then(Value::as_str)
        && !id.is_empty()
    {
        *counts.entry(id.to_string()).or_insert(0) += 1;
    }
    if let Some(content) = obj.get("content").and_then(Value::as_array) {
        for ch in content {
            collect_ids(ch, counts);
        }
    }
}
