use std::collections::HashMap;

use serde_json::Value;

use crate::error::Issue;

/// One contiguous `documentLink` mark occurrence inside a structurally valid body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLink {
    pub occurrence_id: String,
    pub source_block_id: String,
    pub document_id: String,
    pub block_id: String,
    pub pointer: String,
}

/// Groups adjacent text runs and reports invalid `occurrenceId` reuse or overlap.
/// Mirrors `kdoc/document_links.go`.
pub fn inspect_document_links(document: &Value) -> (HashMap<String, DocumentLink>, Vec<Issue>) {
    let mut occurrences: HashMap<String, DocumentLink> = HashMap::new();
    let mut issues = Vec::new();
    walk(document, "", &mut occurrences, &mut issues);
    (occurrences, issues)
}

fn walk(
    value: &Value,
    path: &str,
    occurrences: &mut HashMap<String, DocumentLink>,
    issues: &mut Vec<Issue>,
) {
    let Some(node) = value.as_object() else {
        return;
    };
    let source_block_id = node.get("id").and_then(Value::as_str).unwrap_or("");
    let Some(content) = node.get("content").and_then(Value::as_array) else {
        return;
    };
    let mut previous = "";
    for (i, child) in content.iter().enumerate() {
        let child_path = format!("{path}/content/{i}");
        let mut cur_occ = "";
        if let Some(marks) = child
            .as_object()
            .and_then(|c| c.get("marks"))
            .and_then(Value::as_array)
        {
            let mut link_index: Option<usize> = None;
            let mut link_count = 0usize;
            let mut attrs = None;
            for (j, item) in marks.iter().enumerate() {
                let Some(mark) = item.as_object() else {
                    continue;
                };
                match mark.get("type").and_then(Value::as_str) {
                    Some("link") => link_count += 1,
                    Some("documentLink") => {
                        link_count += 1;
                        if link_index.is_none() {
                            link_index = Some(j);
                            attrs = mark.get("attrs").and_then(Value::as_object);
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(idx), Some(attrs_map)) = (link_index, attrs) {
                let id = attrs_map
                    .get("occurrenceId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                cur_occ = id;
                if !source_block_id.is_empty() && !id.is_empty() {
                    let pointer = format!("{child_path}/marks/{idx}");
                    let document_id = attrs_map
                        .get("documentId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let block_id = attrs_map
                        .get("blockId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if link_count > 1 {
                        issues.push(Issue::new(
                            pointer.clone(),
                            "document_link_overlap",
                            "text cannot carry overlapping links",
                        ));
                    }
                    if let Some(seen) = occurrences.get(id) {
                        if previous != id
                            || seen.document_id != document_id
                            || seen.block_id != block_id
                        {
                            issues.push(Issue::new(
                                format!("{pointer}/attrs/occurrenceId"),
                                "document_link_occurrence",
                                "document link ID must identify one contiguous range with one target",
                            ));
                        }
                    } else {
                        occurrences.insert(
                            id.to_string(),
                            DocumentLink {
                                occurrence_id: id.to_string(),
                                source_block_id: source_block_id.to_string(),
                                document_id: document_id.to_string(),
                                block_id: block_id.to_string(),
                                pointer,
                            },
                        );
                    }
                }
            }
        }
        previous = cur_occ;
        walk(child, &child_path, occurrences, issues);
    }
}
