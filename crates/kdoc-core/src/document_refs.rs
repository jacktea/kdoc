use serde_json::Value;

use crate::error::Issue;

/// Enforces the authoring rule that every `documentRef` carries a non-empty `blockId`.
/// Mirrors `kdoc/document_refs.go`.
pub fn document_ref_issues(document: &Value) -> Vec<Issue> {
    let mut issues = Vec::new();
    walk(document, "", &mut issues);
    issues
}

fn walk(value: &Value, path: &str, issues: &mut Vec<Issue>) {
    let Some(node) = value.as_object() else {
        return;
    };
    if node.get("type").and_then(Value::as_str) == Some("documentRef") {
        let block_id = node
            .get("attrs")
            .and_then(Value::as_object)
            .and_then(|a| a.get("blockId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if block_id.is_empty() {
            issues.push(Issue::new(
                format!("{path}/attrs/blockId"),
                "document_ref_block_id_required",
                "documentRef must carry a non-empty blockId",
            ));
        }
    }
    if let Some(content) = node.get("content").and_then(Value::as_array) {
        for (index, child) in content.iter().enumerate() {
            let child_path = format!("{path}/content/{index}");
            walk(child, &child_path, issues);
        }
    }
}
