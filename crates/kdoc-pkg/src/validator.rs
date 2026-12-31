use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{Map, Value};

use kdoc_core::{
    FORMAL_SCHEMA_ID, Issue, ValidationResult, Validator, Verdict, escape_token,
    formal_schema_resource, sort_issues,
};

pub const MANIFEST_SCHEMA_ID: &str =
    "https://docfabric.dev/schemas/package/v1/manifest.schema.json";
pub const SPACE_SCHEMA_ID: &str = "https://docfabric.dev/schemas/package/v1/space.schema.json";
pub const DOCUMENT_SCHEMA_ID: &str =
    "https://docfabric.dev/schemas/package/v1/document.schema.json";
pub const VARIANT_SCHEMA_ID: &str = "https://docfabric.dev/schemas/package/v1/variant.schema.json";
pub const RESOURCES_SCHEMA_ID: &str =
    "https://docfabric.dev/schemas/package/v1/resources.schema.json";

const MANIFEST_SCHEMA_JSON: &str =
    include_str!("../../../schema/dfpkg/manifest.schema.json");
const SPACE_SCHEMA_JSON: &str = include_str!("../../../schema/dfpkg/space.schema.json");
const DOCUMENT_SCHEMA_JSON: &str =
    include_str!("../../../schema/dfpkg/document.schema.json");
const VARIANT_SCHEMA_JSON: &str = include_str!("../../../schema/dfpkg/variant.schema.json");
const RESOURCES_SCHEMA_JSON: &str =
    include_str!("../../../schema/dfpkg/resources.schema.json");

struct PackageValidators {
    by_target: HashMap<&'static str, Validator>,
}

fn compile_subschema(
    refs: &HashMap<String, Value>,
    id: &str,
    def_name: &str,
) -> Validator {
    let root = refs[id].as_object().expect("embedded dfpkg schema must be object");
    let mut sub = Map::new();
    sub.insert("$ref".to_string(), Value::String(format!("#/$defs/{def_name}")));
    if let Some(defs) = root.get("$defs") {
        sub.insert("$defs".to_string(), defs.clone());
    }
    Validator::new_with_references(&Value::Object(sub), refs)
        .expect("embedded dfpkg subschema must compile")
}

fn validators() -> &'static PackageValidators {
    static INSTANCE: OnceLock<PackageValidators> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        let mut refs: HashMap<String, Value> = HashMap::new();
        for (id, raw) in [
            (MANIFEST_SCHEMA_ID, MANIFEST_SCHEMA_JSON),
            (SPACE_SCHEMA_ID, SPACE_SCHEMA_JSON),
            (DOCUMENT_SCHEMA_ID, DOCUMENT_SCHEMA_JSON),
            (VARIANT_SCHEMA_ID, VARIANT_SCHEMA_JSON),
            (RESOURCES_SCHEMA_ID, RESOURCES_SCHEMA_JSON),
        ] {
            let parsed: Value =
                serde_json::from_str(raw).expect("embedded dfpkg schema JSON must parse");
            refs.insert(id.to_string(), parsed);
        }
        refs.insert(
            FORMAL_SCHEMA_ID.to_string(),
            formal_schema_resource().clone(),
        );

        let mut by_target = HashMap::new();
        for (target, id) in [
            ("manifest", MANIFEST_SCHEMA_ID),
            ("space", SPACE_SCHEMA_ID),
            ("document", DOCUMENT_SCHEMA_ID),
            ("variant", VARIANT_SCHEMA_ID),
        ] {
            let v = Validator::new_with_references(&refs[id], &refs)
                .expect("embedded dfpkg schema must compile");
            by_target.insert(target, v);
        }
        for target in ["assets", "drawings", "snippets", "files", "boards"] {
            by_target.insert(target, compile_subschema(&refs, RESOURCES_SCHEMA_ID, target));
        }

        PackageValidators { by_target }
    })
}

fn safe_path_segment_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9._-]+$").unwrap())
}

fn locale_pattern_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$").unwrap())
}

fn validate_package_rel_path(p: &str) -> &'static str {
    if p.is_empty() || p.starts_with('/') || p.contains('\\') || p.ends_with('/') {
        return "unsafe_path";
    }
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || !safe_path_segment_re().is_match(seg) {
            return "unsafe_path";
        }
    }
    if p == "manifest.json" {
        return "reserved_path";
    }
    ""
}

fn format_int_key(v: Option<&Value>) -> String {
    let f = v.and_then(Value::as_f64).unwrap_or(0.0);
    format!("{f:.0}")
}

/// Validates a decoded JSON value against one `.dfpkg` V1/V2 target contract:
/// `"manifest"`, `"space"`, `"document"`, `"variant"`, `"assets"`, `"drawings"`,
/// `"snippets"`, `"files"`, or `"boards"`.
/// Mirrors `transfer/pkgschema/validator.go` identically.
pub fn validate(target: &str, input: &Value) -> Result<ValidationResult, String> {
    let structural = validators()
        .by_target
        .get(target)
        .ok_or_else(|| format!("pkgschema: unknown target \"{target}\""))?;
    let mut issues = structural.validate_structure(input);
    if !issues.is_empty() {
        sort_issues(&mut issues);
        return Ok(ValidationResult {
            verdict: Verdict::Invalid,
            issues,
        });
    }

    let mut semantic: Vec<Issue> = Vec::new();
    let mut add = |path: String, code: &str, message: String| {
        semantic.push(Issue::new(path, code, message));
    };

    match target {
        "manifest" => {
            let m = input.as_object().expect("schema ensured object");
            let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
            let scope = m.get("scope").and_then(Value::as_str).unwrap_or("");
            if kind == "document" && scope != "document" {
                add(
                    "/scope".to_string(),
                    "invalid_scope",
                    "document package must declare scope 'document'".to_string(),
                );
            }
            if kind == "space" && scope == "document" {
                add(
                    "/scope".to_string(),
                    "invalid_scope",
                    "space package cannot declare scope 'document'".to_string(),
                );
            }
            if m.get("formatVersion").and_then(Value::as_f64) == Some(1.0) {
                let locales_empty = m
                    .get("locales")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty);
                if locales_empty {
                    add(
                        "/locales".to_string(),
                        "v1_requires_locale",
                        "formatVersion 1 packages must declare at least one locale".to_string(),
                    );
                }
                if let Some(stats) = m.get("stats").and_then(Value::as_object) {
                    if stats
                        .get("fileCount")
                        .and_then(Value::as_f64)
                        .is_some_and(|fc| fc > 0.0)
                    {
                        add(
                            "/stats/fileCount".to_string(),
                            "invalid_format_version",
                            "fileCount requires formatVersion 2".to_string(),
                        );
                    }
                    if stats
                        .get("boardCount")
                        .and_then(Value::as_f64)
                        .is_some_and(|bc| bc > 0.0)
                    {
                        add(
                            "/stats/boardCount".to_string(),
                            "invalid_format_version",
                            "boardCount requires formatVersion 2".to_string(),
                        );
                    }
                }
            }
            if let Some(files) = m.get("files").and_then(Value::as_array) {
                let mut seen_paths = HashSet::with_capacity(files.len());
                for (idx, raw) in files.iter().enumerate() {
                    let p = raw
                        .as_object()
                        .and_then(|o| o.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    match validate_package_rel_path(p) {
                        "unsafe_path" => add(
                            format!("/files/{idx}/path"),
                            "unsafe_path",
                            format!("unsafe package file path '{p}'"),
                        ),
                        "reserved_path" => add(
                            format!("/files/{idx}/path"),
                            "reserved_path",
                            "manifest.json cannot list itself in files[]".to_string(),
                        ),
                        _ => {
                            if seen_paths.contains(p) {
                                add(
                                    format!("/files/{idx}/path"),
                                    "duplicate_path",
                                    format!("duplicate package file path '{p}'"),
                                );
                            }
                        }
                    }
                    seen_paths.insert(p);
                }
            }
        }
        "space" => {
            let sp = input.as_object().expect("schema ensured object");
            if let Some(nodes) = sp.get("nodes").and_then(Value::as_array) {
                let mut seen_nodes = HashSet::with_capacity(nodes.len());
                let mut doc_kinds: HashMap<&str, &str> = HashMap::with_capacity(nodes.len());
                for (idx, raw) in nodes.iter().enumerate() {
                    let Some(n) = raw.as_object() else {
                        continue;
                    };
                    let orig_id = n.get("originalId").and_then(Value::as_str).unwrap_or("");
                    if seen_nodes.contains(orig_id) {
                        add(
                            format!("/nodes/{idx}/originalId"),
                            "duplicate_node_id",
                            format!("duplicate space node originalId '{orig_id}'"),
                        );
                    }
                    if let Some(parent_raw) = n.get("parentOriginalId") {
                        if !parent_raw.is_null() {
                            let parent_id = parent_raw.as_str().unwrap_or("");
                            if !seen_nodes.contains(parent_id) {
                                add(
                                    format!("/nodes/{idx}/parentOriginalId"),
                                    "non_preorder_node",
                                    format!(
                                        "parent node '{parent_id}' must appear before child '{orig_id}'"
                                    ),
                                );
                            } else if let Some(&parent_dk) = doc_kinds.get(parent_id) {
                                if parent_dk == "file" || parent_dk == "board" {
                                    add(
                                        format!("/nodes/{idx}/parentOriginalId"),
                                        "child_under_leaf_document",
                                        format!(
                                            "leaf {parent_dk} document '{parent_id}' cannot have child nodes"
                                        ),
                                    );
                                }
                            }
                        }
                    }
                    seen_nodes.insert(orig_id);
                    match n.get("kind").and_then(Value::as_str).unwrap_or("") {
                        "folder" => {
                            if n.get("documentKind").is_some_and(|v| !v.is_null()) {
                                add(
                                    format!("/nodes/{idx}/documentKind"),
                                    "invalid_document_kind",
                                    "folder node cannot declare documentKind".to_string(),
                                );
                            }
                            if n.get("name")
                                .and_then(Value::as_str)
                                .is_none_or(str::is_empty)
                            {
                                add(
                                    format!("/nodes/{idx}/name"),
                                    "missing_folder_name",
                                    "folder node requires non-empty name".to_string(),
                                );
                            }
                            if let Some(labels) = n.get("labels").and_then(Value::as_object) {
                                for (loc, raw_label) in labels {
                                    let valid_label = raw_label
                                        .as_str()
                                        .is_some_and(|s| !s.trim().is_empty());
                                    if !locale_pattern_re().is_match(loc) || !valid_label {
                                        add(
                                            format!(
                                                "/nodes/{idx}/labels/{}",
                                                escape_token(loc)
                                            ),
                                            "invalid_folder_label",
                                            format!(
                                                "invalid folder label entry for locale '{loc}'"
                                            ),
                                        );
                                    }
                                }
                            }
                        }
                        "document" => {
                            let dk = n
                                .get("documentKind")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("kdoc");
                            doc_kinds.insert(orig_id, dk);
                            let doc_id = n.get("documentId").and_then(Value::as_str).unwrap_or("");
                            if doc_id != orig_id {
                                add(
                                    format!("/nodes/{idx}/documentId"),
                                    "document_node_id_mismatch",
                                    "document node requires documentId equal to originalId"
                                        .to_string(),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        "variant" => {
            let v = input.as_object().expect("schema ensured object");
            let state = v.get("sourceState").and_then(Value::as_str).unwrap_or("");
            let has_non_null_rev = v.get("sourceRevisionNo").is_some_and(|r| !r.is_null());
            if state == "approved" && !has_non_null_rev {
                add(
                    "/sourceRevisionNo".to_string(),
                    "missing_source_revision",
                    "approved variant requires sourceRevisionNo".to_string(),
                );
            }
            if state == "working_copy" && has_non_null_rev {
                add(
                    "/sourceRevisionNo".to_string(),
                    "unexpected_source_revision",
                    "working_copy variant must omit or null sourceRevisionNo".to_string(),
                );
            }
            if let Some(body) = v.get("body") {
                let kdoc_res = Validator::formal().validate(body);
                for mut iss in kdoc_res.issues {
                    iss.path = format!("/body{}", iss.path);
                    add(iss.path, &iss.code, iss.message);
                }
            }
        }
        "assets" => {
            let arr = input.as_array().expect("schema ensured array");
            let mut seen = HashSet::with_capacity(arr.len());
            for (idx, raw) in arr.iter().enumerate() {
                let Some(a) = raw.as_object() else {
                    continue;
                };
                let orig_id = a.get("originalId").and_then(Value::as_str).unwrap_or("");
                if !seen.insert(orig_id) {
                    add(
                        format!("/{idx}/originalId"),
                        "duplicate_asset_id",
                        format!("duplicate asset originalId '{orig_id}'"),
                    );
                }
                let sha = a.get("sha256").and_then(Value::as_str).unwrap_or("");
                let bp = a.get("blobPath").and_then(Value::as_str).unwrap_or("");
                if bp != format!("blobs/{sha}") {
                    add(
                        format!("/{idx}/blobPath"),
                        "blob_path_mismatch",
                        "blobPath must equal blobs/<sha256>".to_string(),
                    );
                }
            }
        }
        "drawings" => {
            let arr = input.as_array().expect("schema ensured array");
            let mut seen = HashSet::with_capacity(arr.len());
            for (idx, raw) in arr.iter().enumerate() {
                let Some(d) = raw.as_object() else {
                    continue;
                };
                let orig_id = d.get("originalId").and_then(Value::as_str).unwrap_or("");
                let key = format!("{orig_id}:{}", format_int_key(d.get("version")));
                if !seen.insert(key.clone()) {
                    add(
                        format!("/{idx}/version"),
                        "duplicate_drawing_version",
                        format!("duplicate drawing '{key}'"),
                    );
                }
                let schema_sha = d.get("schemaSha256").and_then(Value::as_str).unwrap_or("");
                let schema_path = d
                    .get("schemaBlobPath")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if schema_path != format!("blobs/{schema_sha}") {
                    add(
                        format!("/{idx}/schemaBlobPath"),
                        "blob_path_mismatch",
                        "schemaBlobPath must equal blobs/<schemaSha256>".to_string(),
                    );
                }
                let svg_sha = d.get("svgSha256").and_then(Value::as_str).unwrap_or("");
                let svg_path = d.get("svgBlobPath").and_then(Value::as_str).unwrap_or("");
                if svg_path != format!("blobs/{svg_sha}") {
                    add(
                        format!("/{idx}/svgBlobPath"),
                        "blob_path_mismatch",
                        "svgBlobPath must equal blobs/<svgSha256>".to_string(),
                    );
                }
                let png_sha = d.get("pngSha256").and_then(Value::as_str);
                let has_png_bytes = d.get("pngBytes").is_some_and(Value::is_number);
                let png_path = d.get("pngBlobPath").and_then(Value::as_str);
                if png_sha.is_some() || has_png_bytes || png_path.is_some() {
                    match (png_sha, has_png_bytes, png_path) {
                        (Some(sha), true, Some(path)) => {
                            if path != format!("blobs/{sha}") {
                                add(
                                    format!("/{idx}/pngBlobPath"),
                                    "blob_path_mismatch",
                                    "pngBlobPath must equal blobs/<pngSha256>".to_string(),
                                );
                            }
                        }
                        _ => add(
                            format!("/{idx}"),
                            "incomplete_png_triple",
                            "pngSha256, pngBytes and pngBlobPath must all be present or all omitted/null".to_string(),
                        ),
                    }
                }
            }
        }
        "snippets" => {
            let arr = input.as_array().expect("schema ensured array");
            let mut seen = HashSet::with_capacity(arr.len());
            for (s_idx, raw) in arr.iter().enumerate() {
                let Some(s) = raw.as_object() else {
                    continue;
                };
                let orig_id = s.get("originalId").and_then(Value::as_str).unwrap_or("");
                let key = format!("{orig_id}:{}", format_int_key(s.get("revision")));
                if !seen.insert(key.clone()) {
                    add(
                        format!("/{s_idx}/revision"),
                        "duplicate_snippet_revision",
                        format!("duplicate snippet '{key}'"),
                    );
                }
                if let Some(variants) = s.get("variants").and_then(Value::as_array) {
                    let mut seen_locales = HashSet::with_capacity(variants.len());
                    for (v_idx, v_raw) in variants.iter().enumerate() {
                        let Some(v) = v_raw.as_object() else {
                            continue;
                        };
                        let loc = v.get("locale").and_then(Value::as_str).unwrap_or("");
                        if !seen_locales.insert(loc) {
                            add(
                                format!("/{s_idx}/variants/{v_idx}/locale"),
                                "duplicate_snippet_locale",
                                format!("duplicate snippet locale '{loc}'"),
                            );
                        }
                        if let Some(body) = v.get("body") {
                            let kdoc_res = Validator::formal().validate(body);
                            for mut iss in kdoc_res.issues {
                                iss.path = format!("/{s_idx}/variants/{v_idx}/body{}", iss.path);
                                add(iss.path, &iss.code, iss.message);
                            }
                        }
                    }
                }
            }
        }
        "files" => {
            let arr = input.as_array().expect("schema ensured array");
            let mut seen = HashSet::with_capacity(arr.len());
            for (idx, raw) in arr.iter().enumerate() {
                let Some(f) = raw.as_object() else {
                    continue;
                };
                let doc_id = f.get("documentId").and_then(Value::as_str).unwrap_or("");
                if !seen.insert(doc_id) {
                    add(
                        format!("/{idx}/documentId"),
                        "duplicate_file_document_id",
                        format!("duplicate file documentId '{doc_id}'"),
                    );
                }
                let sha = f.get("sha256").and_then(Value::as_str).unwrap_or("");
                let bp = f.get("blobPath").and_then(Value::as_str).unwrap_or("");
                if bp != format!("blobs/{sha}") {
                    add(
                        format!("/{idx}/blobPath"),
                        "blob_path_mismatch",
                        "blobPath must equal blobs/<sha256>".to_string(),
                    );
                }
            }
        }
        "boards" => {
            let arr = input.as_array().expect("schema ensured array");
            let mut seen = HashSet::with_capacity(arr.len());
            for (idx, raw) in arr.iter().enumerate() {
                let Some(b) = raw.as_object() else {
                    continue;
                };
                let doc_id = b.get("documentId").and_then(Value::as_str).unwrap_or("");
                if !seen.insert(doc_id) {
                    add(
                        format!("/{idx}/documentId"),
                        "duplicate_board_document_id",
                        format!("duplicate board documentId '{doc_id}'"),
                    );
                }
                let state = b.get("sourceState").and_then(Value::as_str).unwrap_or("");
                let has_non_null_ver = b.get("sourceVersion").is_some_and(|v| !v.is_null());
                if state == "approved" && !has_non_null_ver {
                    add(
                        format!("/{idx}/sourceVersion"),
                        "missing_source_version",
                        "approved board requires sourceVersion".to_string(),
                    );
                }
                let schema_sha = b.get("schemaSha256").and_then(Value::as_str).unwrap_or("");
                let schema_path = b
                    .get("schemaBlobPath")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if schema_path != format!("blobs/{schema_sha}") {
                    add(
                        format!("/{idx}/schemaBlobPath"),
                        "blob_path_mismatch",
                        "schemaBlobPath must equal blobs/<schemaSha256>".to_string(),
                    );
                }
                let svg_sha = b.get("svgSha256").and_then(Value::as_str).unwrap_or("");
                let svg_path = b.get("svgBlobPath").and_then(Value::as_str).unwrap_or("");
                if svg_path != format!("blobs/{svg_sha}") {
                    add(
                        format!("/{idx}/svgBlobPath"),
                        "blob_path_mismatch",
                        "svgBlobPath must equal blobs/<svgSha256>".to_string(),
                    );
                }
                let png_sha = b.get("pngSha256").and_then(Value::as_str);
                let has_png_bytes = b.get("pngBytes").is_some_and(Value::is_number);
                let png_path = b.get("pngBlobPath").and_then(Value::as_str);
                if png_sha.is_some() || has_png_bytes || png_path.is_some() {
                    match (png_sha, has_png_bytes, png_path) {
                        (Some(sha), true, Some(path)) => {
                            if path != format!("blobs/{sha}") {
                                add(
                                    format!("/{idx}/pngBlobPath"),
                                    "blob_path_mismatch",
                                    "pngBlobPath must equal blobs/<pngSha256>".to_string(),
                                );
                            }
                        }
                        _ => add(
                            format!("/{idx}"),
                            "incomplete_png_triple",
                            "pngSha256, pngBytes and pngBlobPath must all be present or all omitted/null".to_string(),
                        ),
                    }
                }
            }
        }
        _ => {}
    }

    if !semantic.is_empty() {
        sort_issues(&mut semantic);
        return Ok(ValidationResult {
            verdict: Verdict::Invalid,
            issues: semantic,
        });
    }
    Ok(ValidationResult {
        verdict: Verdict::Valid,
        issues: Vec::new(),
    })
}
