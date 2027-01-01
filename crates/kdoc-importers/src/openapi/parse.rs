//! Strict OpenAPI 3.x JSON/YAML parser with local-only JSON Pointer `$ref`
//! resolution and cycle protection mirroring `transfer/openapi/openapi.go`.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Map, Value};
use yaml_rust2::{Yaml, YamlLoader};

use super::OpenApiError;

pub const DEFAULT_MAX_INPUT_BYTES: usize = 16 << 20;
const MAX_REF_DEPTH: usize = 32;
const HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    pub max_input_bytes: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parameter {
    pub name: String,
    pub location: String,
    pub description: String,
    pub required: bool,
    pub schema_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub status: String,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Operation {
    pub method: String,
    pub path: String,
    pub operation_id: String,
    pub summary: String,
    pub description: String,
    pub deprecated: bool,
    pub tags: Vec<String>,
    pub parameters: Vec<Parameter>,
    pub responses: Vec<Response>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Spec {
    pub id: String,
    pub title: String,
    pub version: String,
    pub description: String,
    pub server_url: String,
    pub operations: Vec<Operation>,
}

impl Spec {
    pub fn operation_by_id(&self, operation_id: &str) -> Option<&Operation> {
        let needle = operation_id.trim();
        if needle.is_empty() {
            return None;
        }
        self.operations.iter().find(|op| op.operation_id == needle)
    }
}

/// Parses an OpenAPI 3.x document from UTF-8 JSON or YAML bytes.
/// Explicitly rejects Swagger 2.0, remote/file `$ref`, and circular `$ref`.
pub fn parse(raw: &[u8], opts: &ParseOptions) -> Result<Spec, OpenApiError> {
    let max_bytes = if opts.max_input_bytes == 0 {
        DEFAULT_MAX_INPUT_BYTES
    } else {
        opts.max_input_bytes
    };
    if raw.len() > max_bytes {
        return Err(OpenApiError::InvalidSpec(format!(
            "input size {} exceeds limit {max_bytes}",
            raw.len()
        )));
    }
    let text = std::str::from_utf8(raw)
        .map_err(|_| OpenApiError::InvalidSpec("input must be valid UTF-8".to_string()))?;
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return Err(OpenApiError::InvalidSpec("empty input".to_string()));
    }

    let root_val: Value = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed)
            .map_err(|e| OpenApiError::InvalidSpec(format!("invalid JSON: {e}")))?
    } else {
        let docs = YamlLoader::load_from_str(trimmed)
            .map_err(|e| OpenApiError::InvalidSpec(format!("invalid YAML: {e}")))?;
        let Some(first) = docs.into_iter().next() else {
            return Err(OpenApiError::InvalidSpec("empty YAML document".to_string()));
        };
        yaml_to_json(first)?
    };

    let Some(root) = root_val.as_object() else {
        return Err(OpenApiError::InvalidSpec(
            "OpenAPI root must be an object".to_string(),
        ));
    };

    let version = root
        .get("openapi")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if !version.starts_with("3.") {
        return Err(OpenApiError::InvalidSpec(format!(
            "unsupported OpenAPI version {version:?}; only 3.x is supported"
        )));
    }

    let info = root.get("info").and_then(Value::as_object);
    let title = info
        .and_then(|i| i.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("API Specification")
        .to_string();
    let api_version = info
        .and_then(|i| i.get("version"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let description = info
        .and_then(|i| i.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let server_url = root
        .get("servers")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(Value::as_object)
        .and_then(|s| s.get("url"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let mut operations = Vec::new();
    if let Some(paths_obj) = root.get("paths").and_then(Value::as_object) {
        let mut path_keys: Vec<&String> = paths_obj.keys().collect();
        path_keys.sort();
        for pkey in path_keys {
            let item_val = &paths_obj[pkey];
            let path_item = resolve_ref(&root_val, item_val, 0, &mut HashSet::new())?;
            let Some(item_obj) = path_item.as_object() else {
                continue;
            };
            let path_params = collect_parameters(&root_val, item_obj.get("parameters"))?;
            for &method in HTTP_METHODS {
                let Some(op_raw) = item_obj.get(method) else {
                    continue;
                };
                let op_val = resolve_ref(&root_val, op_raw, 0, &mut HashSet::new())?;
                let Some(op_obj) = op_val.as_object() else {
                    continue;
                };
                let op_params = collect_parameters(&root_val, op_obj.get("parameters"))?;
                let merged_params = merge_parameters(&path_params, &op_params);

                let mut responses = Vec::new();
                if let Some(resp_obj) = op_obj.get("responses").and_then(Value::as_object) {
                    let mut codes: Vec<&String> = resp_obj.keys().collect();
                    codes.sort();
                    for code in codes {
                        let rv = resolve_ref(&root_val, &resp_obj[code], 0, &mut HashSet::new())?;
                        let desc = rv
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        responses.push(Response {
                            status: code.clone(),
                            description: desc,
                        });
                    }
                }

                let tags = op_obj
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();

                operations.push(Operation {
                    method: method.to_ascii_uppercase(),
                    path: pkey.clone(),
                    operation_id: str_field(op_obj, "operationId"),
                    summary: str_field(op_obj, "summary"),
                    description: str_field(op_obj, "description"),
                    deprecated: op_obj
                        .get("deprecated")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    tags,
                    parameters: merged_params,
                    responses,
                });
            }
        }
    }

    Ok(Spec {
        id: String::new(),
        title,
        version: api_version,
        description,
        server_url,
        operations,
    })
}

fn collect_parameters(
    root: &Value,
    raw: Option<&Value>,
) -> Result<Vec<Parameter>, OpenApiError> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let resolved = resolve_ref(root, entry, 0, &mut HashSet::new())?;
        let Some(obj) = resolved.as_object() else {
            continue;
        };
        let schema_type = obj
            .get("schema")
            .and_then(|s| resolve_ref(root, s, 0, &mut HashSet::new()).ok())
            .and_then(|s| {
                s.get("type")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        out.push(Parameter {
            name: str_field(obj, "name"),
            location: str_field(obj, "in"),
            description: str_field(obj, "description"),
            required: obj
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            schema_type,
        });
    }
    Ok(out)
}

fn merge_parameters(path_params: &[Parameter], op_params: &[Parameter]) -> Vec<Parameter> {
    let mut by_key: BTreeMap<String, Parameter> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for p in path_params.iter().chain(op_params.iter()) {
        let key = format!("{}:{}", p.location, p.name);
        if !by_key.contains_key(&key) {
            order.push(key.clone());
        }
        by_key.insert(key, p.clone());
    }
    order
        .into_iter()
        .filter_map(|k| by_key.remove(&k))
        .collect()
}

fn resolve_ref<'a>(
    root: &'a Value,
    current: &'a Value,
    depth: usize,
    seen: &mut HashSet<String>,
) -> Result<&'a Value, OpenApiError> {
    let Some(ref_str) = current
        .as_object()
        .and_then(|o| o.get("$ref"))
        .and_then(Value::as_str)
    else {
        return Ok(current);
    };
    if depth >= MAX_REF_DEPTH {
        return Err(OpenApiError::InvalidSpec(format!(
            "$ref depth limit ({MAX_REF_DEPTH}) exceeded at {ref_str:?}"
        )));
    }
    let Some(pointer) = ref_str.strip_prefix("#/") else {
        return Err(OpenApiError::InvalidSpec(format!(
            "only local JSON Pointer $ref (#/...) is allowed, got {ref_str:?}"
        )));
    };
    if !seen.insert(ref_str.to_string()) {
        return Err(OpenApiError::InvalidSpec(format!(
            "circular $ref detected at {ref_str:?}"
        )));
    }
    let mut cursor = root;
    for raw_seg in pointer.split('/') {
        // RFC 6901 unescaping: ~1 -> / before ~0 -> ~
        let seg = raw_seg.replace("~1", "/").replace("~0", "~");
        cursor = match cursor {
            Value::Object(map) => map.get(&seg).ok_or_else(|| {
                OpenApiError::InvalidSpec(format!("unresolved $ref {ref_str:?}"))
            })?,
            Value::Array(arr) => {
                let idx = seg.parse::<usize>().map_err(|_| {
                    OpenApiError::InvalidSpec(format!("invalid array index in $ref {ref_str:?}"))
                })?;
                arr.get(idx).ok_or_else(|| {
                    OpenApiError::InvalidSpec(format!("out-of-bounds $ref {ref_str:?}"))
                })?
            }
            _ => {
                return Err(OpenApiError::InvalidSpec(format!(
                    "unresolved $ref {ref_str:?}"
                )));
            }
        };
    }
    resolve_ref(root, cursor, depth + 1, seen)
}

fn yaml_to_json(y: Yaml) -> Result<Value, OpenApiError> {
    match y {
        Yaml::Null | Yaml::BadValue => Ok(Value::Null),
        Yaml::Boolean(b) => Ok(Value::Bool(b)),
        Yaml::Integer(i) => Ok(Value::Number(i.into())),
        Yaml::Real(s) => {
            let f = s
                .parse::<f64>()
                .map_err(|_| OpenApiError::InvalidSpec(format!("invalid YAML number {s:?}")))?;
            serde_json::Number::from_f64(f)
                .map(Value::Number)
                .ok_or_else(|| OpenApiError::InvalidSpec(format!("non-finite YAML number {s:?}")))
        }
        Yaml::String(s) => Ok(Value::String(s)),
        Yaml::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(yaml_to_json(item)?);
            }
            Ok(Value::Array(out))
        }
        Yaml::Hash(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                let key = match k {
                    Yaml::String(s) => s,
                    Yaml::Integer(i) => i.to_string(),
                    Yaml::Real(r) => r,
                    Yaml::Boolean(b) => b.to_string(),
                    Yaml::Null => "null".to_string(),
                    other => format!("{other:?}"),
                };
                out.insert(key, yaml_to_json(v)?);
            }
            Ok(Value::Object(out))
        }
        Yaml::Alias(_) => Err(OpenApiError::InvalidSpec(
            "YAML aliases are not supported".to_string(),
        )),
    }
}

fn str_field(obj: &Map<String, Value>, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}
