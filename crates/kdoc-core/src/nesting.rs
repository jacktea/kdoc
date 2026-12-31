use serde_json::Value;

use crate::error::Issue;

/// Maximum allowed depth of nested structural containers.
pub const MAX_STRUCTURAL_NESTING_DEPTH: usize = 3;

/// Reports whether `node_type` counts toward structural container nesting depth
/// (lists do not increment depth).
pub fn is_structural_container(node_type: &str) -> bool {
    matches!(
        node_type,
        "details" | "tabs" | "callout" | "steps" | "table" | "blockquote" | "columns"
    )
}

/// Enforces the P2-T127 / P2-T145 authoring nesting rules on a structurally
/// valid document. Mirrors `kdoc/nesting.go`.
pub fn nesting_issues(document: &Value) -> Vec<Issue> {
    let mut issues = Vec::new();
    walk(document, "", false, false, false, 0, &mut issues);
    issues
}

fn walk(
    value: &Value,
    path: &str,
    in_table: bool,
    in_tabs: bool,
    in_columns: bool,
    depth: usize,
    issues: &mut Vec<Issue>,
) {
    let Some(node) = value.as_object() else {
        return;
    };
    let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
    let is_structural = is_structural_container(node_type);
    let next_depth = if is_structural { depth + 1 } else { depth };

    if node_type == "table" && in_table {
        issues.push(Issue::new(
            path,
            "nested_table",
            "tables cannot be nested inside another table",
        ));
    }
    if node_type == "tabs" && in_tabs {
        issues.push(Issue::new(
            path,
            "nested_tabs",
            "tabs cannot be nested inside another tabs block",
        ));
    }
    if node_type == "columns" && in_columns {
        issues.push(Issue::new(
            path,
            "nested_columns",
            "columns cannot be nested inside another columns block",
        ));
    }
    if node_type == "columns" && in_table {
        issues.push(Issue::new(
            path,
            "columns_in_table",
            "columns cannot be nested inside a table",
        ));
    }
    if is_structural && next_depth > MAX_STRUCTURAL_NESTING_DEPTH {
        issues.push(Issue::new(
            path,
            "max_nesting_depth",
            format!(
                "structural containers cannot be nested deeper than {MAX_STRUCTURAL_NESTING_DEPTH} levels"
            ),
        ));
    }
    let Some(content) = node.get("content").and_then(Value::as_array) else {
        return;
    };
    let next_in_table = in_table || node_type == "table";
    let next_in_tabs = in_tabs || node_type == "tabs";
    let next_in_columns = in_columns || node_type == "columns";
    for (index, child) in content.iter().enumerate() {
        let child_path = format!("{path}/content/{index}");
        walk(
            child,
            &child_path,
            next_in_table,
            next_in_tabs,
            next_in_columns,
            next_depth,
            issues,
        );
    }
}
