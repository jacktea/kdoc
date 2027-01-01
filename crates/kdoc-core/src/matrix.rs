use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Issue, Verdict};
use crate::json_util::json_equal;
use crate::migration::{CURRENT_VERSION, MigrationResult, MigrationStatus, Migrator};
use crate::validator::Validator;

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    file: String,
    expect: Verdict,
    #[serde(default)]
    issues: Vec<Issue>,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    entries: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryResult {
    pub file: String,
    pub verdict: Verdict,
    pub issues: Vec<Issue>,
    pub matches_manifest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixReport {
    pub results: Vec<EntryResult>,
    pub ok: bool,
}

#[derive(Debug, Deserialize)]
struct MigrationManifestEntry {
    name: String,
    input: Option<Value>,
    status: String,
    issues: Option<Vec<Issue>>,
}

#[derive(Debug, Deserialize)]
struct MigrationManifest {
    entries: Vec<MigrationManifestEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationEntryResult {
    pub name: String,
    pub status: MigrationStatus,
    pub document: Option<Value>,
    pub issues: Vec<Issue>,
    pub matches_manifest: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub current_version: u64,
    pub results: Vec<MigrationEntryResult>,
    pub ok: bool,
}

fn collect_json_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
        let path = entry.path();
        if path.is_dir() {
            collect_json_files(root, &path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| format!("strip_prefix: {e}"))?;
            let normalized = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(normalized);
        }
    }
    Ok(())
}

/// Runs the shared KDoc validation fixture matrix and fails closed on orphan files.
pub fn run_matrix(manifest_path: &Path, schema_path: &Path) -> Result<MatrixReport, String> {
    let manifest_bytes =
        fs::read_to_string(manifest_path).map_err(|e| format!("read cases.json: {e}"))?;
    let manifest: Manifest =
        serde_json::from_str(&manifest_bytes).map_err(|e| format!("cases.json: {e}"))?;
    let root = manifest_path
        .parent()
        .ok_or_else(|| "manifest path has no parent directory".to_string())?;
    let schema_bytes =
        fs::read_to_string(schema_path).map_err(|e| format!("read schema.json: {e}"))?;
    let schema: Value =
        serde_json::from_str(&schema_bytes).map_err(|e| format!("schema.json: {e}"))?;
    let validator = Validator::new(&schema).map_err(|e| e.to_string())?;

    let referenced: HashSet<&str> = manifest.entries.iter().map(|e| e.file.as_str()).collect();
    let mut present = Vec::new();
    collect_json_files(root, root, &mut present)?;
    present.sort();
    for file in present {
        if file != "cases.json" && !referenced.contains(file.as_str()) {
            return Err(format!("fixture file not registered in cases.json: {file}"));
        }
    }

    let mut report = MatrixReport {
        results: Vec::with_capacity(manifest.entries.len()),
        ok: true,
    };
    for entry in &manifest.entries {
        let doc_path = entry.file.split('/').fold(root.to_path_buf(), |p, s| p.join(s));
        let doc_bytes =
            fs::read_to_string(&doc_path).map_err(|e| format!("read {}: {e}", entry.file))?;
        let doc: Value =
            serde_json::from_str(&doc_bytes).map_err(|e| format!("{}: {e}", entry.file))?;
        let result = validator.validate(&doc);
        let matches = result.verdict == entry.expect && result.issues == entry.issues;
        if !matches {
            report.ok = false;
        }
        report.results.push(EntryResult {
            file: entry.file.clone(),
            verdict: result.verdict,
            issues: result.issues,
            matches_manifest: matches,
        });
    }
    Ok(report)
}

/// Runs the shared KDoc migration fixture matrix and verifies immutability & exactness.
pub fn run_migration_matrix(
    manifest_path: &Path,
    schema_path: &Path,
) -> Result<MigrationReport, String> {
    let raw = fs::read_to_string(manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let raw_value: Value =
        serde_json::from_str(&raw).map_err(|e| format!("parse manifest: {e}"))?;
    let raw_entries = raw_value
        .as_object()
        .and_then(|o| o.get("entries"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Migration matrix must contain entries".to_string())?;
    let manifest: MigrationManifest =
        serde_json::from_str(&raw).map_err(|e| format!("decode manifest: {e}"))?;
    if manifest.entries.is_empty() {
        return Err("Migration matrix must contain entries".to_string());
    }
    let schema_bytes =
        fs::read_to_string(schema_path).map_err(|e| format!("read schema.json: {e}"))?;
    let schema: Value =
        serde_json::from_str(&schema_bytes).map_err(|e| format!("parse schema.json: {e}"))?;
    let migrator = Migrator::new(&schema)?;

    let mut names = HashSet::new();
    let mut results = Vec::with_capacity(manifest.entries.len());
    let mut ok = true;

    for (entry, raw_entry) in manifest.entries.iter().zip(raw_entries.iter()) {
        let has_input = raw_entry
            .as_object()
            .is_some_and(|o| o.contains_key("input"));
        let status = match entry.status.as_str() {
            "current" => MigrationStatus::Current,
            "invalid" => MigrationStatus::Invalid,
            "unsupported_version" => MigrationStatus::UnsupportedVersion,
            _ => return Err("Invalid or duplicate migration matrix entry".to_string()),
        };
        let Some(expected_issues) = entry.issues.as_ref() else {
            return Err("Invalid or duplicate migration matrix entry".to_string());
        };
        if entry.name.is_empty() || !names.insert(entry.name.as_str()) || !has_input {
            return Err("Invalid or duplicate migration matrix entry".to_string());
        }
        let input = entry.input.clone().unwrap_or(Value::Null);
        let before = input.clone();
        let actual: MigrationResult = migrator.migrate(&input);
        let expected_doc = if status == MigrationStatus::Current {
            Some(before.clone())
        } else {
            None
        };
        let doc_matches = match (&actual.document, &expected_doc) {
            (Some(a), Some(b)) => json_equal(a, b),
            (None, None) => true,
            _ => false,
        };
        let matches = actual.status == status
            && doc_matches
            && actual.issues == *expected_issues
            && json_equal(&input, &before);
        if !matches {
            ok = false;
        }
        results.push(MigrationEntryResult {
            name: entry.name.clone(),
            status: actual.status,
            document: actual.document,
            issues: actual.issues,
            matches_manifest: matches,
        });
    }

    Ok(MigrationReport {
        current_version: CURRENT_VERSION,
        results,
        ok,
    })
}
