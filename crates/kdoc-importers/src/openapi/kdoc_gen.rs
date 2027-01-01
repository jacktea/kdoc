//! OpenAPI `Registry`, `ExportResolver` adapter, and KDoc V1 doc generator
//! mirroring `transfer/openapi/openapi.go`.

use std::collections::HashMap;

use kdoc_transfer::{
    ApiRefInfo, BlockIdAllocator, DocumentRefContent, ExportAsset, ExportDrawing, ExportResolver,
    MermaidRender, SnippetContent, is_valid_kdoc_id, normalize_kdoc_arrays, validate_kdoc_body,
};
use serde_json::{Map, Value, json};

use super::{OpenApiError, ParseOptions, Spec, parse};

/// Options controlling `generate_kdoc`.
#[derive(Debug, Clone, Default)]
pub struct GenerateOptions {
    pub api_definition_id: String,
}

/// In-memory registry of parsed OpenAPI specs keyed by `apiDefinitionId`.
#[derive(Debug, Default, Clone)]
pub struct Registry {
    specs: HashMap<String, Spec>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, api_definition_id: &str, mut spec: Spec) {
        let id = api_definition_id.trim();
        if id.is_empty() {
            return;
        }
        spec.id = id.to_string();
        self.specs.insert(id.to_string(), spec);
    }

    pub fn register_bytes(
        &mut self,
        api_definition_id: &str,
        raw: &[u8],
    ) -> Result<(), OpenApiError> {
        let spec = parse(raw, &ParseOptions::default())?;
        self.register(api_definition_id, spec);
        Ok(())
    }

    pub fn resolve_api(&self, api_definition_id: &str, operation_id: &str) -> Option<ApiRefInfo> {
        let spec = self.specs.get(api_definition_id.trim())?;
        let op_id = operation_id.trim();
        if op_id.is_empty() {
            return Some(ApiRefInfo {
                api_definition_id: spec.id.clone(),
                title: spec.title.clone(),
                description: spec.description.clone(),
                server_url: spec.server_url.clone(),
                ..Default::default()
            });
        }
        let op = spec.operation_by_id(op_id)?;
        Some(ApiRefInfo {
            api_definition_id: spec.id.clone(),
            title: spec.title.clone(),
            operation_id: op.operation_id.clone(),
            method: op.method.clone(),
            path: op.path.clone(),
            summary: op.summary.clone(),
            description: op.description.clone(),
            deprecated: op.deprecated,
            tags: op.tags.clone(),
            server_url: spec.server_url.clone(),
        })
    }

    pub fn as_resolver<'a>(
        &'a self,
        base: Option<&'a dyn ExportResolver>,
    ) -> CombinedResolver<'a> {
        CombinedResolver {
            registry: self,
            base,
        }
    }
}

/// `ExportResolver` adapter layering `Registry::resolve_api` over an optional base resolver.
pub struct CombinedResolver<'a> {
    registry: &'a Registry,
    base: Option<&'a dyn ExportResolver>,
}

impl<'a> ExportResolver for CombinedResolver<'a> {
    fn resolve_snippet(&self, snippet_id: &str, revision: i64) -> Option<SnippetContent> {
        self.base?.resolve_snippet(snippet_id, revision)
    }

    fn resolve_document_ref(
        &self,
        document_id: &str,
        block_id: &str,
    ) -> Option<DocumentRefContent> {
        self.base?.resolve_document_ref(document_id, block_id)
    }

    fn resolve_asset(&self, asset_id: &str) -> Option<ExportAsset> {
        self.base?.resolve_asset(asset_id)
    }

    fn resolve_user(&self, user_id: &str) -> Option<String> {
        self.base?.resolve_user(user_id)
    }

    fn resolve_api(&self, api_definition_id: &str, operation_id: &str) -> Option<ApiRefInfo> {
        self.registry
            .resolve_api(api_definition_id, operation_id)
            .or_else(|| self.base?.resolve_api(api_definition_id, operation_id))
    }

    fn resolve_mermaid(&self, code_sha256: &str) -> Option<MermaidRender> {
        self.base?.resolve_mermaid(code_sha256)
    }

    fn resolve_drawing(&self, drawing_id: &str, version: i64) -> Option<ExportDrawing> {
        self.base?.resolve_drawing(drawing_id, version)
    }
}

/// Converts a parsed OpenAPI 3.x `Spec` into a validated KDoc V1 document.
pub fn generate_kdoc(spec: &Spec, opts: &GenerateOptions) -> Result<Value, OpenApiError> {
    let explicit_id = opts.api_definition_id.trim();
    let api_def_id = if !explicit_id.is_empty() {
        if !is_valid_kdoc_id(explicit_id) {
            return Err(OpenApiError::InvalidSpec(format!(
                "invalid explicit apiDefinitionId {explicit_id:?}"
            )));
        }
        explicit_id.to_string()
    } else if !spec.id.trim().is_empty() && is_valid_kdoc_id(spec.id.trim()) {
        spec.id.trim().to_string()
    } else {
        "api-spec".to_string()
    };

    let mut alloc = BlockIdAllocator::new();
    let mut content: Vec<Value> = Vec::new();

    let h1_title = if spec.version.is_empty() {
        spec.title.clone()
    } else {
        format!("{} (v{})", spec.title, spec.version)
    };
    content.push(json!({
        "type": "heading",
        "id": alloc.next_block_id(),
        "attrs": { "level": 1 },
        "content": [{ "type": "text", "text": h1_title }]
    }));

    if !spec.description.is_empty() {
        content.push(json!({
            "type": "paragraph",
            "id": alloc.next_block_id(),
            "content": [{ "type": "text", "text": spec.description }]
        }));
    }

    if !spec.server_url.is_empty() {
        content.push(json!({
            "type": "paragraph",
            "id": alloc.next_block_id(),
            "content": [
                { "type": "text", "text": "Base URL: " },
                { "type": "text", "text": spec.server_url, "marks": [{ "type": "code" }] }
            ]
        }));
    }

    // Overview table.
    if !spec.operations.is_empty() {
        let mut rows = Vec::with_capacity(spec.operations.len() + 1);
        rows.push(build_table_row(
            &mut alloc,
            &[
                (true, "center", false, "Method"),
                (true, "left", false, "Path"),
                (true, "left", false, "Operation"),
                (true, "left", false, "Summary"),
            ],
        ));
        for op in &spec.operations {
            let op_label = if op.operation_id.is_empty() {
                "-"
            } else {
                op.operation_id.as_str()
            };
            let summary = if op.deprecated {
                if op.summary.is_empty() {
                    "[DEPRECATED]".to_string()
                } else {
                    format!("[DEPRECATED] {}", op.summary)
                }
            } else {
                op.summary.clone()
            };
            rows.push(build_table_row(
                &mut alloc,
                &[
                    (false, "center", false, &op.method),
                    (false, "left", true, &op.path),
                    (false, "left", false, op_label),
                    (false, "left", false, &summary),
                ],
            ));
        }
        content.push(json!({
            "type": "table",
            "id": alloc.next_block_id(),
            "content": rows
        }));
    }

    for op in &spec.operations {
        content.push(json!({
            "type": "heading",
            "id": alloc.next_block_id(),
            "attrs": { "level": 2 },
            "content": [{ "type": "text", "text": format!("{} {}", op.method, op.path) }]
        }));

        let mut ref_attrs = Map::new();
        ref_attrs.insert("apiDefinitionId".to_string(), Value::String(api_def_id.clone()));
        if !op.operation_id.is_empty() && is_valid_kdoc_id(&op.operation_id) {
            ref_attrs.insert(
                "operationId".to_string(),
                Value::String(op.operation_id.clone()),
            );
        }
        content.push(json!({
            "type": "apiRef",
            "id": alloc.next_block_id(),
            "attrs": ref_attrs
        }));

        if !op.description.is_empty() {
            content.push(plain_para(&mut alloc, &op.description));
        }

        if !op.parameters.is_empty() {
            let mut rows = Vec::with_capacity(op.parameters.len() + 1);
            rows.push(build_table_row(
                &mut alloc,
                &[
                    (true, "left", false, "Name"),
                    (true, "center", false, "In"),
                    (true, "center", false, "Required"),
                    (true, "left", false, "Type"),
                    (true, "left", false, "Description"),
                ],
            ));
            for p in &op.parameters {
                rows.push(build_table_row(
                    &mut alloc,
                    &[
                        (false, "left", true, &p.name),
                        (false, "center", false, &p.location),
                        (false, "center", false, if p.required { "Yes" } else { "No" }),
                        (false, "left", false, &p.schema_type),
                        (false, "left", false, &p.description),
                    ],
                ));
            }
            content.push(json!({
                "type": "table",
                "id": alloc.next_block_id(),
                "content": rows
            }));
        }

        if !op.responses.is_empty() {
            let mut rows = Vec::with_capacity(op.responses.len() + 1);
            rows.push(build_table_row(
                &mut alloc,
                &[
                    (true, "center", false, "Status"),
                    (true, "left", false, "Description"),
                ],
            ));
            for r in &op.responses {
                rows.push(build_table_row(
                    &mut alloc,
                    &[
                        (false, "center", true, &r.status),
                        (false, "left", false, &r.description),
                    ],
                ));
            }
            content.push(json!({
                "type": "table",
                "id": alloc.next_block_id(),
                "content": rows
            }));
        }
    }

    let mut body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": content
    });
    normalize_kdoc_arrays(&mut body);
    validate_kdoc_body(&body).map_err(|e| OpenApiError::InvalidSpec(e.to_string()))?;
    Ok(body)
}

fn plain_para(alloc: &mut BlockIdAllocator, text: &str) -> Value {
    let content = if text.is_empty() {
        vec![]
    } else {
        vec![json!({ "type": "text", "text": text })]
    };
    json!({
        "type": "paragraph",
        "id": alloc.next_block_id(),
        "content": content
    })
}

fn code_para(alloc: &mut BlockIdAllocator, text: &str) -> Value {
    let content = if text.is_empty() {
        vec![]
    } else {
        vec![json!({ "type": "text", "text": text, "marks": [{ "type": "code" }] })]
    };
    json!({
        "type": "paragraph",
        "id": alloc.next_block_id(),
        "content": content
    })
}

fn build_table_row(alloc: &mut BlockIdAllocator, cells: &[(bool, &str, bool, &str)]) -> Value {
    let mut built_cells = Vec::with_capacity(cells.len());
    for &(is_header, align, is_code, text) in cells {
        let para = if is_code {
            code_para(alloc, text)
        } else {
            plain_para(alloc, text)
        };
        let typ = if is_header { "tableHeader" } else { "tableCell" };
        let mut obj = Map::new();
        obj.insert("type".to_string(), Value::String(typ.to_string()));
        obj.insert("id".to_string(), Value::String(alloc.next_block_id()));
        obj.insert("attrs".to_string(), json!({ "align": align }));
        obj.insert("content".to_string(), Value::Array(vec![para]));
        built_cells.push(Value::Object(obj));
    }
    json!({
        "type": "tableRow",
        "id": alloc.next_block_id(),
        "content": built_cells
    })
}
