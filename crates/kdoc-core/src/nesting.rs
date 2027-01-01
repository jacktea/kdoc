use serde_json::Value;

use crate::error::Issue;
use crate::json_util::PathStack;

/// Maximum allowed depth of nested structural containers.
pub const MAX_STRUCTURAL_NESTING_DEPTH: usize = 3;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NestingState {
    pub in_table: bool,
    pub in_tabs: bool,
    pub in_columns: bool,
    pub depth: usize,
}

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
    let mut path = PathStack::new();
    walk(document, NestingState::default(), &mut path, &mut issues);
    issues
}

pub(crate) fn check_nesting_node(
    state: NestingState,
    node_type: &str,
    path: &PathStack,
    issues: &mut Vec<Issue>,
) -> NestingState {
    let is_structural = is_structural_container(node_type);
    let next_depth = if is_structural {
        state.depth + 1
    } else {
        state.depth
    };

    if node_type == "table" && state.in_table {
        issues.push(Issue::new(
            path.render(),
            "nested_table",
            "tables cannot be nested inside another table",
        ));
    }
    if node_type == "tabs" && state.in_tabs {
        issues.push(Issue::new(
            path.render(),
            "nested_tabs",
            "tabs cannot be nested inside another tabs block",
        ));
    }
    if node_type == "columns" && state.in_columns {
        issues.push(Issue::new(
            path.render(),
            "nested_columns",
            "columns cannot be nested inside another columns block",
        ));
    }
    if node_type == "columns" && state.in_table {
        issues.push(Issue::new(
            path.render(),
            "columns_in_table",
            "columns cannot be nested inside a table",
        ));
    }
    if is_structural && next_depth > MAX_STRUCTURAL_NESTING_DEPTH {
        issues.push(Issue::new(
            path.render(),
            "max_nesting_depth",
            format!(
                "structural containers cannot be nested deeper than {MAX_STRUCTURAL_NESTING_DEPTH} levels"
            ),
        ));
    }

    NestingState {
        in_table: state.in_table || node_type == "table",
        in_tabs: state.in_tabs || node_type == "tabs",
        in_columns: state.in_columns || node_type == "columns",
        depth: next_depth,
    }
}

fn walk(value: &Value, state: NestingState, path: &mut PathStack, issues: &mut Vec<Issue>) {
    let Some(node) = value.as_object() else {
        return;
    };
    let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
    let next_state = check_nesting_node(state, node_type, path, issues);
    let Some(content) = node.get("content").and_then(Value::as_array) else {
        return;
    };
    for (index, child) in content.iter().enumerate() {
        path.push_content_index(index);
        walk(child, next_state, path, issues);
        path.pop();
    }
}
