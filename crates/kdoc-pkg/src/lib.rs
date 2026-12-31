//! Zero-IO, WASM-compatible Rust validator for DocFabric Native Package (`.dfpkg`) V1/V2 schemas.

pub mod validator;

#[cfg(not(target_arch = "wasm32"))]
pub mod matrix {
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    use serde::{Deserialize, Serialize};
    use serde_json::Value;

    use kdoc_core::{Issue, Verdict};

    use crate::validator::validate;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct MatrixEntry {
        id: String,
        target: String,
        expect: Verdict,
        #[serde(default)]
        expected_issue_codes: Vec<String>,
        input: Value,
    }

    #[derive(Debug, Deserialize)]
    struct MatrixManifest {
        entries: Vec<MatrixEntry>,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct EntryResult {
        pub id: String,
        pub target: String,
        pub verdict: Verdict,
        pub issues: Vec<Issue>,
        pub matches: bool,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct MatrixReport {
        pub ok: bool,
        pub results: Vec<EntryResult>,
    }

    /// Runs `schema/dfpkg/fixtures/cases.json` and fails closed on unregistered files or duplicate IDs.
    pub fn run_matrix(cases_path: &Path) -> Result<MatrixReport, String> {
        let dir = cases_path
            .parent()
            .ok_or_else(|| "cases path has no parent directory".to_string())?;
        for entry in fs::read_dir(dir).map_err(|e| format!("read_dir: {e}"))? {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
                let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name != "cases.json" {
                    return Err(format!(
                        "pkgschema: unregistered fixture file in fixtures/: {name}"
                    ));
                }
            }
        }
        let raw = fs::read_to_string(cases_path).map_err(|e| format!("read cases.json: {e}"))?;
        let manifest: MatrixManifest =
            serde_json::from_str(&raw).map_err(|e| format!("pkgschema cases.json: {e}"))?;

        let mut seen_ids = HashSet::with_capacity(manifest.entries.len());
        let mut results = Vec::with_capacity(manifest.entries.len());
        let mut ok = true;
        for entry in manifest.entries {
            if !seen_ids.insert(entry.id.clone()) {
                return Err(format!("pkgschema: duplicate case id \"{}\"", entry.id));
            }
            let res = validate(&entry.target, &entry.input)
                .map_err(|e| format!("case {}: {e}", entry.id))?;
            let matches_verdict = res.verdict == entry.expect;
            let mut matches_codes = true;
            if entry.expect == Verdict::Invalid && !entry.expected_issue_codes.is_empty() {
                let got: HashSet<&str> = res.issues.iter().map(|i| i.code.as_str()).collect();
                for want in &entry.expected_issue_codes {
                    if !got.contains(want.as_str()) {
                        matches_codes = false;
                        break;
                    }
                }
            }
            let matches = matches_verdict && matches_codes;
            if !matches {
                ok = false;
            }
            results.push(EntryResult {
                id: entry.id,
                target: entry.target,
                verdict: res.verdict,
                issues: res.issues,
                matches,
            });
        }

        Ok(MatrixReport { ok, results })
    }
}

pub use validator::{
    DOCUMENT_SCHEMA_ID, MANIFEST_SCHEMA_ID, RESOURCES_SCHEMA_ID, SPACE_SCHEMA_ID,
    VARIANT_SCHEMA_ID, validate,
};
