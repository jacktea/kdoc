//! Cross-language parity tests between Rust `kdoc-docx` and Go `cmd/kdoc`.

use std::path::PathBuf;
use std::process::Command;

use kdoc_docx::parse::{ParseOptions, parse_docx};
use kdoc_docx::space::export_single_document;
use kdoc_docx::writer::RenderOptions;
use kdoc_transfer::{DocumentContent, MemoryResolver, build_single_document_bundle};
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("kdoc-docx-parity-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("create temp dir");
    p
}

#[test]
fn go_and_rust_bidirectional_docx_parity() {
    let root = repo_root();
    let fixture = root.join("schema/kdoc/fixtures/rich-document.json");
    let body: Value =
        serde_json::from_str(&std::fs::read_to_string(&fixture).expect("read rich fixture"))
            .expect("parse rich fixture");
    let tmp = temp_dir("bidir");
    let go_docx_path = tmp.join("go.docx");
    let rust_docx_path = tmp.join("rust.docx");
    let go_parsed_json = tmp.join("go_parsed_rust.json");

    // 1. Go exports rich-document.json -> go.docx, Rust parses go.docx.
    let go_exp = Command::new("go")
        .current_dir(&root)
        .args([
            "run",
            "./cmd/kdoc",
            "export",
            "--to",
            "docx",
            "-o",
            go_docx_path.to_str().unwrap(),
            fixture.to_str().unwrap(),
        ])
        .output()
        .expect("run go export docx");
    assert!(
        go_exp.status.success(),
        "go export failed: {}",
        String::from_utf8_lossy(&go_exp.stderr)
    );
    let go_docx = std::fs::read(&go_docx_path).expect("read go.docx");
    let rust_parsed_go = parse_docx(&go_docx, &ParseOptions::default()).expect("rust parse go.docx");
    assert_eq!(rust_parsed_go.body["schema"], "kdoc");
    assert_eq!(rust_parsed_go.body["type"], "document");

    // 2. Rust exports rich-document.json -> rust.docx, Go parses rust.docx.
    let resolver = MemoryResolver::default();
    let doc = DocumentContent {
        document_id: "doc-rich".to_string(),
        locale: "zh-CN".to_string(),
        title: "Rich".to_string(),
        slug: "rich".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &resolver).expect("bundle");
    let rust_exp = export_single_document(&mut bundle, &RenderOptions::default()).expect("rust export");
    std::fs::write(&rust_docx_path, &rust_exp.data).expect("write rust.docx");

    let go_conv = Command::new("go")
        .current_dir(&root)
        .args([
            "run",
            "./cmd/kdoc",
            "convert",
            "--from",
            "docx",
            "-o",
            go_parsed_json.to_str().unwrap(),
            rust_docx_path.to_str().unwrap(),
        ])
        .output()
        .expect("run go convert docx");
    assert!(
        go_conv.status.success(),
        "go convert rust.docx failed: {}",
        String::from_utf8_lossy(&go_conv.stderr)
    );
    let go_body: Value =
        serde_json::from_str(&std::fs::read_to_string(&go_parsed_json).expect("read parsed json"))
            .expect("parse go json");

    let rust_parsed_rust = parse_docx(&rust_exp.data, &ParseOptions::default()).expect("rust parse rust.docx");
    let count_types = |v: &Value| -> std::collections::BTreeMap<String, usize> {
        let mut counts = std::collections::BTreeMap::new();
        if let Some(arr) = v.get("content").and_then(Value::as_array) {
            for blk in arr {
                if let Some(t) = blk.get("type").and_then(Value::as_str) {
                    *counts.entry(t.to_string()).or_insert(0) += 1;
                }
            }
        }
        counts
    };

    assert_eq!(
        count_types(&rust_parsed_go.body),
        count_types(&rust_parsed_rust.body),
        "top-level block distribution mismatch between Go-exported and Rust-exported DOCX"
    );
    assert_eq!(
        count_types(&go_body),
        count_types(&rust_parsed_rust.body),
        "Go parser and Rust parser disagree on top-level block distribution of rust.docx"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
