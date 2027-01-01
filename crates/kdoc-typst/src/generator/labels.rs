//! Label uniqueness tracking, per-block capture, and cross-document anchor resolution.

use std::collections::{HashMap, HashSet};

use kdoc_transfer::{ExportNode, LinkTarget, ResolvedBlock};
use percent_encoding::percent_decode_str;

use crate::escape::{block_label, doc_label};

use super::table::table_header_row_count;

/// Explicit per-top-level-block metadata collector (replaces implicit bool flags).
#[derive(Debug, Default)]
pub(crate) struct BlockCapture {
    pub labels: Vec<String>,
    pub uses_mitex: bool,
    pub uses_native_mitex: bool,
}

pub(crate) struct LabelRegistry {
    used_labels: HashSet<String>,
    pub all_labels: Vec<String>,
    pub referenced_labels: HashSet<String>,
    direct_block: HashMap<String, HashSet<String>>,
}

impl LabelRegistry {
    pub(crate) fn new() -> Self {
        Self {
            used_labels: HashSet::new(),
            all_labels: Vec::new(),
            referenced_labels: HashSet::new(),
            direct_block: HashMap::new(),
        }
    }

    pub(crate) fn index_doc_blocks(&mut self, doc_id: &str, blocks: &[ResolvedBlock]) {
        let mut set = HashSet::new();
        collect_direct_block_ids(blocks, &mut set);
        self.direct_block.insert(doc_id.to_string(), set);
    }

    pub(crate) fn claim_label(
        &mut self,
        candidate: &str,
        capture: Option<&mut BlockCapture>,
    ) -> Option<String> {
        if candidate.is_empty() || !self.used_labels.insert(candidate.to_string()) {
            return None;
        }
        self.all_labels.push(candidate.to_string());
        if let Some(cap) = capture {
            cap.labels.push(candidate.to_string());
        }
        Some(candidate.to_string())
    }

    pub(crate) fn emit_block_anchor(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        block_id: &str,
        allow_labels: bool,
        capture: Option<&mut BlockCapture>,
    ) {
        if !allow_labels || block_id.is_empty() {
            return;
        }
        if let Some(lbl) = self.claim_label(&block_label(&doc.document_id, block_id), capture) {
            b.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }

    pub(crate) fn record_reference(&mut self, label: &str) {
        self.referenced_labels.insert(label.to_string());
    }

    pub(crate) fn resolve_local_block_label(
        &self,
        doc: &ExportNode,
        target_id: &str,
    ) -> Option<String> {
        let block_set = self.direct_block.get(&doc.document_id)?;
        if block_set.is_empty() {
            return None;
        }
        let resolved_id = if block_set.contains(target_id) {
            target_id.to_string()
        } else {
            let decoded = percent_decode_str(target_id).decode_utf8().ok()?.into_owned();
            if !decoded.is_empty() && block_set.contains(&decoded) {
                decoded
            } else {
                return None;
            }
        };
        Some(block_label(&doc.document_id, &resolved_id))
    }

    pub(crate) fn resolve_link_label(
        &self,
        ordered_docs: &[ExportNode],
        doc_index_map: &HashMap<String, usize>,
        target: &LinkTarget,
    ) -> Option<String> {
        let target_doc_id = if !target.document_id.is_empty() {
            target.document_id.as_str()
        } else if let Some(idx) = target.target_doc_index {
            ordered_docs.get(idx)?.document_id.as_str()
        } else {
            return None;
        };
        if !doc_index_map.contains_key(target_doc_id) {
            return None;
        }
        if !target.block_id.is_empty()
            && self
                .direct_block
                .get(target_doc_id)
                .is_some_and(|set| set.contains(&target.block_id))
        {
            return Some(block_label(target_doc_id, &target.block_id));
        }
        Some(doc_label(target_doc_id))
    }
}

fn collect_direct_block_ids(blocks: &[ResolvedBlock], set: &mut HashSet<String>) {
    for blk in blocks {
        if blk.block_type == "columns" && !blk.content.iter().any(|c| c.block_type == "column") {
            continue;
        }
        if !blk.id.is_empty() && is_labelled_block_type(&blk.block_type) {
            set.insert(blk.id.clone());
        }
        match blk.block_type.as_str() {
            "snippetRef" | "documentRef" | "heading" | "paragraph" | "codeBlock" | "divider"
            | "image" | "drawingBlock" | "attachment" | "apiRef" | "embed" | "mathBlock"
            | "mermaidBlock" => continue,
            "columns" => {
                for c in &blk.content {
                    if c.block_type == "column" && !c.content.is_empty() {
                        collect_direct_block_ids(&c.content, set);
                    }
                }
            }
            "bulletList" | "orderedList" | "taskList" | "steps" | "tabs" => {
                for item in &blk.content {
                    if !item.content.is_empty() {
                        collect_direct_block_ids(&item.content, set);
                    }
                }
            }
            "table" => {
                let header_rows = table_header_row_count(&blk.content);
                for row in &blk.content[header_rows..] {
                    for cell in &row.content {
                        if !cell.content.is_empty() {
                            collect_direct_block_ids(&cell.content, set);
                        }
                    }
                }
            }
            _ => {
                if !blk.content.is_empty() {
                    collect_direct_block_ids(&blk.content, set);
                }
            }
        }
    }
}

fn is_labelled_block_type(block_type: &str) -> bool {
    matches!(
        block_type,
        "heading"
            | "paragraph"
            | "blockquote"
            | "codeBlock"
            | "divider"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "image"
            | "attachment"
            | "table"
            | "callout"
            | "steps"
            | "tabs"
            | "details"
            | "columns"
            | "snippetRef"
            | "documentRef"
            | "apiRef"
            | "embed"
            | "mathBlock"
            | "mermaidBlock"
            | "drawingBlock"
    )
}
