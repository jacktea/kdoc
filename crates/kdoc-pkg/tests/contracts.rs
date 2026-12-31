use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use serde_json::{Value, json};

use kdoc_core::Verdict;
use kdoc_pkg::matrix::run_matrix;
use kdoc_pkg::validate;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root must exist")
}

#[test]
fn dfpkg_matrix_matches_go_1_to_1() {
    let root = repo_root();
    let cases_path = root.join("schema/dfpkg/fixtures/cases.json");
    let rs_report = run_matrix(&cases_path).expect("dfpkg run_matrix failed");
    assert_eq!(rs_report.results.len(), 48, "dfpkg fixture count changed");
    for r in &rs_report.results {
        assert!(r.matches, "case {} ({}): {:?}", r.id, r.target, r.issues);
    }
    assert!(rs_report.ok);

    let output = Command::new("go")
        .args(["run", "./cmd/pkgvalidate", cases_path.to_str().unwrap()])
        .current_dir(&root)
        .env("GOTOOLCHAIN", "local")
        .env("CGO_ENABLED", "0")
        .output()
        .expect("failed to run go pkgvalidate");
    assert!(
        output.status.success(),
        "pkgvalidate failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let go_json: Value = serde_json::from_slice(&output.stdout).expect("invalid Go JSON");
    let rs_json = serde_json::to_value(&rs_report).expect("serialize dfpkg report");
    assert_eq!(rs_json, go_json, "Rust dfpkg report must match Go 1:1");
}

#[test]
fn dfpkg_forward_compat_and_concurrency() {
    let root = repo_root();
    let raw = std::fs::read_to_string(root.join("schema/dfpkg/fixtures/cases.json")).unwrap();
    let matrix: Value = serde_json::from_str(&raw).unwrap();
    let entries = matrix["entries"].as_array().unwrap();

    let find_input = |id: &str| -> Value {
        entries
            .iter()
            .find(|e| e["id"].as_str() == Some(id))
            .unwrap()["input"]
            .clone()
    };

    let mut space = find_input("space-valid-nested-labels");
    space["xUnknownRootField"] = json!({ "future": true });
    space["space"]["xFutureSpaceFlag"] = json!(42);
    space["nodes"][0]["xFutureNodeAttr"] = json!("keep-forward-compatible");
    let res = validate("space", &space).unwrap();
    assert_eq!(res.verdict, Verdict::Valid);
    assert!(res.issues.is_empty());

    let mut doc = find_input("document-valid-full");
    doc["xCustomMetadata"] = json!(["ignored-in-v1"]);
    let res = validate("document", &doc).unwrap();
    assert_eq!(res.verdict, Verdict::Valid);
    assert!(res.issues.is_empty());

    let mut manifest_v2 = find_input("manifest-space-full-valid");
    manifest_v2["formatVersion"] = json!(2);
    assert_eq!(
        validate("manifest", &manifest_v2).unwrap().verdict,
        Verdict::Valid
    );

    let mut manifest_v3 = manifest_v2;
    manifest_v3["formatVersion"] = json!(3);
    let rejected = validate("manifest", &manifest_v3).unwrap();
    assert_eq!(rejected.verdict, Verdict::Invalid);
    assert!(rejected.issues.iter().any(|i| i.code == "schema"));

    assert!(validate("unknown", &Value::Null).is_err());

    let shared = Arc::new(entries.clone());
    let mut handles = Vec::new();
    for _ in 0..8 {
        let data = Arc::clone(&shared);
        handles.push(thread::spawn(move || {
            for entry in data.iter() {
                let target = entry["target"].as_str().unwrap();
                let expect = entry["expect"].as_str().unwrap();
                let res = validate(target, &entry["input"]).unwrap();
                assert_eq!(res.verdict.as_str(), expect, "{}", entry["id"]);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
}
