use serde_json::{Map, Value};

use crate::error::Issue;
use crate::json_util::PathStack;

/// Enforces the authoring rule that every `documentRef` carries a non-empty `blockId`.
/// Mirrors `kdoc/document_refs.go`.
pub fn document_ref_issues(document: &Value) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut path = PathStack::new();
    walk(document, &mut path, &mut issues);
    issues
}

pub(crate) fn check_document_ref_node(
    node: &Map<String, Value>,
    path: &PathStack,
    issues: &mut Vec<Issue>,
) {
    if node.get("type").and_then(Value::as_str) == Some("documentRef") {
        let block_id = node
            .get("attrs")
            .and_then(Value::as_object)
            .and_then(|a| a.get("blockId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if block_id.is_empty() {
            issues.push(Issue::new(
                path.render_with_suffix("/attrs/blockId"),
                "document_ref_block_id_required",
                "documentRef must carry a non-empty blockId",
            ));
        }
    }
}

fn walk(value: &Value, path: &mut PathStack, issues: &mut Vec<Issue>) {
    let Some(node) = value.as_object() else {
        return;
    };
    check_document_ref_node(node, path, issues);
    if let Some(content) = node.get("content").and_then(Value::as_array) {
        for (index, child) in content.iter().enumerate() {
            path.push_content_index(index);
            walk(child, path, issues);
            path.pop();
        }
    }
}
