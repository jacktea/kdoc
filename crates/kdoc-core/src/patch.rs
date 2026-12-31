use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Issue, Verdict};
use crate::validator::Validator;

/// Supported atomic block patch operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockPatchOpType {
    InsertAfter,
    InsertBefore,
    Replace,
    Delete,
    Move,
    Unknown(String),
}

impl BlockPatchOpType {
    pub fn as_str(&self) -> &str {
        match self {
            BlockPatchOpType::InsertAfter => "insert_after",
            BlockPatchOpType::InsertBefore => "insert_before",
            BlockPatchOpType::Replace => "replace",
            BlockPatchOpType::Delete => "delete",
            BlockPatchOpType::Move => "move",
            BlockPatchOpType::Unknown(s) => s.as_str(),
        }
    }
}

impl From<String> for BlockPatchOpType {
    fn from(s: String) -> Self {
        match s.as_str() {
            "insert_after" => BlockPatchOpType::InsertAfter,
            "insert_before" => BlockPatchOpType::InsertBefore,
            "replace" => BlockPatchOpType::Replace,
            "delete" => BlockPatchOpType::Delete,
            "move" => BlockPatchOpType::Move,
            _ => BlockPatchOpType::Unknown(s),
        }
    }
}

impl Serialize for BlockPatchOpType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for BlockPatchOpType {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(BlockPatchOpType::from(s))
    }
}

/// One atomic block-level edit operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlockPatchOp {
    pub op: BlockPatchOpType,
    #[serde(default)]
    pub target_block_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub after_block_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub markdown: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Value>,
}

/// Validated copy-on-write document and affected block IDs returned by [`apply_block_ops`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatchResult {
    pub doc: Value,
    pub affected_block_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Structured, self-healing error codes for [`apply_block_ops`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchErrorCode {
    InvalidDocument,
    InvalidOp,
    InvalidPayload,
    #[serde(rename = "markdown_parse_failed")]
    MarkdownParse,
    TargetNotFound,
    #[serde(rename = "protected_structural_node")]
    ProtectedNode,
    EmptyContainer,
    MoveCycle,
    NestingViolation,
    ValidationFailed,
}

impl PatchErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            PatchErrorCode::InvalidDocument => "invalid_document",
            PatchErrorCode::InvalidOp => "invalid_op",
            PatchErrorCode::InvalidPayload => "invalid_payload",
            PatchErrorCode::MarkdownParse => "markdown_parse_failed",
            PatchErrorCode::TargetNotFound => "target_not_found",
            PatchErrorCode::ProtectedNode => "protected_structural_node",
            PatchErrorCode::EmptyContainer => "empty_container",
            PatchErrorCode::MoveCycle => "move_cycle",
            PatchErrorCode::NestingViolation => "nesting_violation",
            PatchErrorCode::ValidationFailed => "validation_failed",
        }
    }
}

/// Structured patch failure carrying enclosing replaceable container hints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchError {
    pub op_index: isize,
    pub op: String,
    pub code: PatchErrorCode,
    pub target_block_id: String,
    pub enclosing_block_id: String,
    pub enclosing_block_type: String,
    pub path: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<Issue>,
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let prefix = if self.op.is_empty() {
            format!("patch[{}]", self.op_index)
        } else {
            format!("patch[{}] ({})", self.op_index, self.op)
        };
        if self.path.is_empty() {
            write!(f, "{prefix}: {}", self.message)
        } else {
            write!(f, "{prefix} at {}: {}", self.path, self.message)
        }
    }
}

impl std::error::Error for PatchError {}

fn kdoc_id_pattern() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$").unwrap())
}

fn is_protected_shell(node_type: &str) -> bool {
    matches!(
        node_type,
        "tableRow"
            | "tableCell"
            | "tableHeader"
            | "tab"
            | "step"
            | "column"
            | "listItem"
            | "taskItem"
    )
}

fn is_non_id_node(node_type: &str) -> bool {
    matches!(
        node_type,
        "document" | "text" | "hardBreak" | "mention" | "inlineMath"
    )
}

fn is_nesting_issue_code(code: &str) -> bool {
    matches!(
        code,
        "nested_table" | "nested_tabs" | "nested_columns" | "columns_in_table" | "max_nesting_depth"
    )
}

#[derive(Clone)]
struct LocatedBlock {
    /// Sequence of child indices inside nested `content` arrays starting from root.
    path_indices: Vec<usize>,
    path: String,
    node_id: String,
    node_type: String,
    /// `(id, type)` pairs from root document (index 0) down to direct parent (last).
    ancestors: Vec<(String, String)>,
}

impl LocatedBlock {
    fn parent_indices(&self) -> &[usize] {
        &self.path_indices[..self.path_indices.len() - 1]
    }

    fn index(&self) -> usize {
        *self.path_indices.last().unwrap()
    }
}

fn locate_block(root: &Value, target_id: &str) -> Option<LocatedBlock> {
    let mut indices = Vec::new();
    let mut ancestors = Vec::new();
    locate_walk(root, "", target_id, &mut indices, &mut ancestors)
}

fn locate_walk(
    parent: &Value,
    parent_path: &str,
    target_id: &str,
    indices: &mut Vec<usize>,
    ancestors: &mut Vec<(String, String)>,
) -> Option<LocatedBlock> {
    let parent_obj = parent.as_object()?;
    let content = parent_obj.get("content")?.as_array()?;
    let parent_id = parent_obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let parent_type = parent_obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    ancestors.push((parent_id, parent_type));

    for (idx, child) in content.iter().enumerate() {
        let Some(child_obj) = child.as_object() else {
            continue;
        };
        let child_path = format!("{parent_path}/content/{idx}");
        indices.push(idx);
        let child_id = child_obj.get("id").and_then(Value::as_str).unwrap_or("");
        if child_id == target_id {
            let child_type = child_obj
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Some(LocatedBlock {
                path_indices: indices.clone(),
                path: child_path,
                node_id: child_id.to_string(),
                node_type: child_type,
                ancestors: ancestors.clone(),
            });
        }
        if let Some(found) = locate_walk(child, &child_path, target_id, indices, ancestors) {
            return Some(found);
        }
        indices.pop();
    }
    ancestors.pop();
    None
}

fn node_at<'a>(root: &'a Value, path_indices: &[usize]) -> Option<&'a Value> {
    let mut cur = root;
    for &idx in path_indices {
        cur = cur.as_object()?.get("content")?.as_array()?.get(idx)?;
    }
    Some(cur)
}

fn content_mut<'a>(root: &'a mut Value, parent_indices: &[usize]) -> Option<&'a mut Vec<Value>> {
    let mut cur = root;
    for &idx in parent_indices {
        cur = cur
            .as_object_mut()?
            .get_mut("content")?
            .as_array_mut()?
            .get_mut(idx)?;
    }
    cur.as_object_mut()?.get_mut("content")?.as_array_mut()
}

fn enclosing_replaceable(ancestors: &[(String, String)]) -> (String, String) {
    for (id, node_type) in ancestors.iter().rev() {
        if node_type.is_empty() || node_type == "document" || is_protected_shell(node_type) {
            continue;
        }
        return (id.clone(), node_type.clone());
    }
    (String::new(), String::new())
}

fn collect_used_ids(root: &Value, skip_path: Option<&[usize]>) -> HashSet<String> {
    let mut used = HashSet::new();
    let mut cur_path = Vec::new();
    collect_used_walk(root, skip_path, &mut cur_path, &mut used);
    used
}

fn collect_used_walk(
    node: &Value,
    skip_path: Option<&[usize]>,
    cur_path: &mut Vec<usize>,
    used: &mut HashSet<String>,
) {
    if skip_path == Some(cur_path.as_slice()) {
        return;
    }
    let Some(obj) = node.as_object() else {
        return;
    };
    if let Some(id) = obj.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            used.insert(id.to_string());
        }
    }
    if let Some(content) = obj.get("content").and_then(Value::as_array) {
        for (idx, child) in content.iter().enumerate() {
            cur_path.push(idx);
            collect_used_walk(child, skip_path, cur_path, used);
            cur_path.pop();
        }
    }
}

fn subtree_contains(root: &Value, target_id: &str) -> bool {
    let Some(content) = root
        .as_object()
        .and_then(|o| o.get("content"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    for child in content {
        let Some(child_obj) = child.as_object() else {
            continue;
        };
        if child_obj.get("id").and_then(Value::as_str) == Some(target_id) {
            return true;
        }
        if subtree_contains(child, target_id) {
            return true;
        }
    }
    false
}

struct BlockIdGen<'a> {
    used: &'a mut HashSet<String>,
    seq: usize,
}

impl<'a> BlockIdGen<'a> {
    fn next(&mut self) -> String {
        loop {
            self.seq += 1;
            let cand = format!("blk_{}", self.seq);
            if self.used.insert(cand.clone()) {
                return cand;
            }
        }
    }
}

fn assign_unique_block_ids(
    blocks: &mut [Value],
    used: &mut HashSet<String>,
    affected: &mut Vec<String>,
    seen_affected: &mut HashSet<String>,
) {
    let mut id_gen = BlockIdGen { used, seq: 0 };
    for blk in blocks {
        assign_walk(blk, true, &mut id_gen, affected, seen_affected);
    }
}

fn assign_walk(
    node: &mut Value,
    is_root: bool,
    id_gen: &mut BlockIdGen<'_>,
    affected: &mut Vec<String>,
    seen_affected: &mut HashSet<String>,
) {
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    let node_type = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if is_non_id_node(node_type) {
        obj.remove("id");
    } else {
        let cur_id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if cur_id.is_empty()
            || !kdoc_id_pattern().is_match(&cur_id)
            || id_gen.used.contains(&cur_id)
        {
            let new_id = id_gen.next();
            obj.insert("id".to_string(), Value::String(new_id.clone()));
            if seen_affected.insert(new_id.clone()) {
                affected.push(new_id);
            }
        } else {
            id_gen.used.insert(cur_id.clone());
            if is_root && seen_affected.insert(cur_id.clone()) {
                affected.push(cur_id);
            }
        }
    }
    if let Some(content) = obj.get_mut("content").and_then(Value::as_array_mut) {
        for child in content {
            assign_walk(child, false, id_gen, affected, seen_affected);
        }
    }
}

#[allow(clippy::result_large_err)]
fn resolve_op_blocks<F>(
    op_index: isize,
    op: &BlockPatchOp,
    md_parser: Option<&F>,
) -> Result<Vec<Value>, PatchError>
where
    F: Fn(&str) -> Result<Vec<Value>, String>,
{
    let has_md = !op.markdown.trim().is_empty();
    let has_blocks = !op.blocks.is_empty();
    if has_md == has_blocks {
        return Err(PatchError {
            op_index,
            op: op.op.as_str().to_string(),
            code: PatchErrorCode::InvalidPayload,
            target_block_id: op.target_block_id.clone(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: "operation requires exactly one of non-empty markdown or blocks".to_string(),
            issues: Vec::new(),
        });
    }
    let raw_blocks = if has_md {
        let Some(parser) = md_parser else {
            return Err(PatchError {
                op_index,
                op: op.op.as_str().to_string(),
                code: PatchErrorCode::InvalidPayload,
                target_block_id: op.target_block_id.clone(),
                enclosing_block_id: String::new(),
                enclosing_block_type: String::new(),
                path: String::new(),
                message: "markdown payload provided but mdParser is nil".to_string(),
                issues: Vec::new(),
            });
        };
        let parsed = parser(&op.markdown).map_err(|err| PatchError {
            op_index,
            op: op.op.as_str().to_string(),
            code: PatchErrorCode::MarkdownParse,
            target_block_id: op.target_block_id.clone(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: format!("failed to parse markdown: {err}"),
            issues: Vec::new(),
        })?;
        if parsed.is_empty() {
            return Err(PatchError {
                op_index,
                op: op.op.as_str().to_string(),
                code: PatchErrorCode::MarkdownParse,
                target_block_id: op.target_block_id.clone(),
                enclosing_block_id: String::new(),
                enclosing_block_type: String::new(),
                path: String::new(),
                message: "markdown parsed into zero blocks".to_string(),
                issues: Vec::new(),
            });
        }
        parsed
    } else {
        op.blocks.clone()
    };

    for (i, blk) in raw_blocks.iter().enumerate() {
        if blk.is_null() {
            return Err(PatchError {
                op_index,
                op: op.op.as_str().to_string(),
                code: PatchErrorCode::InvalidPayload,
                target_block_id: op.target_block_id.clone(),
                enclosing_block_id: String::new(),
                enclosing_block_type: String::new(),
                path: String::new(),
                message: format!("blocks[{i}] must not be nil"),
                issues: Vec::new(),
            });
        }
        if !blk.is_object() {
            return Err(PatchError {
                op_index,
                op: op.op.as_str().to_string(),
                code: PatchErrorCode::InvalidPayload,
                target_block_id: op.target_block_id.clone(),
                enclosing_block_id: String::new(),
                enclosing_block_type: String::new(),
                path: String::new(),
                message: format!("blocks[{i}] must be an object"),
                issues: Vec::new(),
            });
        }
    }
    Ok(raw_blocks)
}

#[allow(clippy::result_large_err)]
fn resolve_editable_target(
    op_index: isize,
    op: &BlockPatchOp,
    root: &Value,
) -> Result<LocatedBlock, PatchError> {
    if op.target_block_id.is_empty() {
        return Err(PatchError {
            op_index,
            op: op.op.as_str().to_string(),
            code: PatchErrorCode::TargetNotFound,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: format!("{} requires a non-empty target_block_id", op.op.as_str()),
            issues: Vec::new(),
        });
    }
    let Some(loc) = locate_block(root, &op.target_block_id) else {
        return Err(PatchError {
            op_index,
            op: op.op.as_str().to_string(),
            code: PatchErrorCode::TargetNotFound,
            target_block_id: op.target_block_id.clone(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: format!("target block '{}' not found", op.target_block_id),
            issues: Vec::new(),
        });
    };
    if is_protected_shell(&loc.node_type) {
        return Err(protected_node_error(op_index, op, &loc));
    }
    Ok(loc)
}

fn protected_node_error(op_index: isize, op: &BlockPatchOp, loc: &LocatedBlock) -> PatchError {
    let (enc_id, enc_type) = enclosing_replaceable(&loc.ancestors);
    let message = if enc_id.is_empty() {
        format!(
            "block '{}' is a structural {} and cannot be modified directly",
            loc.node_id, loc.node_type
        )
    } else {
        format!(
            "block '{}' is a structural {}; modify the enclosing {} '{}' instead",
            loc.node_id, loc.node_type, enc_type, enc_id
        )
    };
    PatchError {
        op_index,
        op: op.op.as_str().to_string(),
        code: PatchErrorCode::ProtectedNode,
        target_block_id: loc.node_id.clone(),
        enclosing_block_id: enc_id,
        enclosing_block_type: enc_type,
        path: loc.path.clone(),
        message,
        issues: Vec::new(),
    }
}

fn empty_container_error(op_index: isize, op: &BlockPatchOp, loc: &LocatedBlock) -> PatchError {
    let (parent_id, parent_type) = loc
        .ancestors
        .last()
        .cloned()
        .unwrap_or_else(|| (String::new(), String::new()));
    let (enc_id, enc_type) = enclosing_replaceable(&loc.ancestors);
    let message = if enc_id.is_empty() {
        format!("cannot remove the last block from {parent_type} '{parent_id}'")
    } else if enc_id == parent_id {
        format!(
            "cannot remove the last block from {parent_type} '{parent_id}'; replace '{enc_id}' instead"
        )
    } else {
        format!(
            "cannot remove the last block from {parent_type} '{parent_id}'; replace the enclosing {enc_type} '{enc_id}' instead"
        )
    };
    PatchError {
        op_index,
        op: op.op.as_str().to_string(),
        code: PatchErrorCode::EmptyContainer,
        target_block_id: op.target_block_id.clone(),
        enclosing_block_id: enc_id,
        enclosing_block_type: enc_type,
        path: loc.path.clone(),
        message,
        issues: Vec::new(),
    }
}

/// Convenience wrapper for [`apply_block_ops`] when no Markdown parser is supplied.
#[allow(clippy::result_large_err)]
pub fn apply_block_ops_without_markdown(
    doc: &Value,
    ops: &[BlockPatchOp],
) -> Result<PatchResult, PatchError> {
    apply_block_ops::<fn(&str) -> Result<Vec<Value>, String>>(doc, ops, None)
}

/// Applies `ops` sequentially on a cloned copy of `doc`, enforcing structural
/// shell protection, empty-container rejection, unique non-inline block ID
/// assignment, nesting rules, and full KDoc V1 schema validation.
/// Mirrors `kdoc/patch.go` identically.
#[allow(clippy::result_large_err)]
pub fn apply_block_ops<F>(
    doc: &Value,
    ops: &[BlockPatchOp],
    md_parser: Option<F>,
) -> Result<PatchResult, PatchError>
where
    F: Fn(&str) -> Result<Vec<Value>, String>,
{
    if doc.is_null() {
        return Err(PatchError {
            op_index: -1,
            op: String::new(),
            code: PatchErrorCode::InvalidDocument,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: "document must not be nil".to_string(),
            issues: Vec::new(),
        });
    }
    let Some(doc_obj) = doc.as_object() else {
        return Err(PatchError {
            op_index: -1,
            op: String::new(),
            code: PatchErrorCode::InvalidDocument,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: "document must be a KDoc document object".to_string(),
            issues: Vec::new(),
        });
    };
    if doc_obj.get("type").and_then(Value::as_str) != Some("document") {
        return Err(PatchError {
            op_index: -1,
            op: String::new(),
            code: PatchErrorCode::InvalidDocument,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: String::new(),
            message: "document must be a KDoc document object".to_string(),
            issues: Vec::new(),
        });
    }
    if !doc_obj.get("content").is_some_and(Value::is_array) {
        return Err(PatchError {
            op_index: -1,
            op: String::new(),
            code: PatchErrorCode::InvalidDocument,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path: "/content".to_string(),
            message: "document content must be an array".to_string(),
            issues: Vec::new(),
        });
    }

    let mut cloned = doc.clone();
    let mut affected: Vec<String> = Vec::new();
    let mut seen_affected: HashSet<String> = HashSet::new();
    let record_affected =
        |id: &str, affected: &mut Vec<String>, seen_affected: &mut HashSet<String>| {
            if !id.is_empty() && seen_affected.insert(id.to_string()) {
                affected.push(id.to_string());
            }
        };

    for (idx, op) in ops.iter().enumerate() {
        let op_index = idx as isize;
        match &op.op {
            BlockPatchOpType::InsertAfter => {
                let mut blocks = resolve_op_blocks(op_index, op, md_parser.as_ref())?;
                let mut used = collect_used_ids(&cloned, None);
                assign_unique_block_ids(&mut blocks, &mut used, &mut affected, &mut seen_affected);
                if op.target_block_id.is_empty() {
                    if let Some(root_content) = content_mut(&mut cloned, &[]) {
                        root_content.extend(blocks);
                    }
                    continue;
                }
                let loc = resolve_editable_target(op_index, op, &cloned)?;
                let insert_at = loc.index() + 1;
                if let Some(parent_content) = content_mut(&mut cloned, loc.parent_indices()) {
                    parent_content.splice(insert_at..insert_at, blocks);
                }
            }
            BlockPatchOpType::InsertBefore => {
                let mut blocks = resolve_op_blocks(op_index, op, md_parser.as_ref())?;
                let mut used = collect_used_ids(&cloned, None);
                assign_unique_block_ids(&mut blocks, &mut used, &mut affected, &mut seen_affected);
                if op.target_block_id.is_empty() {
                    if let Some(root_content) = content_mut(&mut cloned, &[]) {
                        root_content.splice(0..0, blocks);
                    }
                    continue;
                }
                let loc = resolve_editable_target(op_index, op, &cloned)?;
                let insert_at = loc.index();
                if let Some(parent_content) = content_mut(&mut cloned, loc.parent_indices()) {
                    parent_content.splice(insert_at..insert_at, blocks);
                }
            }
            BlockPatchOpType::Replace => {
                let loc = resolve_editable_target(op_index, op, &cloned)?;
                let mut blocks = resolve_op_blocks(op_index, op, md_parser.as_ref())?;
                let mut used = collect_used_ids(&cloned, Some(&loc.path_indices));
                assign_unique_block_ids(&mut blocks, &mut used, &mut affected, &mut seen_affected);
                let replace_at = loc.index();
                if let Some(parent_content) = content_mut(&mut cloned, loc.parent_indices()) {
                    parent_content.splice(replace_at..=replace_at, blocks);
                }
            }
            BlockPatchOpType::Delete => {
                let loc = resolve_editable_target(op_index, op, &cloned)?;
                let parent_len = content_mut(&mut cloned, loc.parent_indices())
                    .map_or(0, |c| c.len());
                if !loc.parent_indices().is_empty() && parent_len <= 1 {
                    return Err(empty_container_error(op_index, op, &loc));
                }
                let remove_at = loc.index();
                if let Some(parent_content) = content_mut(&mut cloned, loc.parent_indices()) {
                    parent_content.remove(remove_at);
                }
                record_affected(&op.target_block_id, &mut affected, &mut seen_affected);
            }
            BlockPatchOpType::Move => {
                let src = resolve_editable_target(op_index, op, &cloned)?;
                if op.after_block_id == op.target_block_id {
                    record_affected(&op.target_block_id, &mut affected, &mut seen_affected);
                    continue;
                }
                let same_container = if op.after_block_id.is_empty() {
                    src.parent_indices().is_empty()
                } else {
                    let Some(dst) = locate_block(&cloned, &op.after_block_id) else {
                        return Err(PatchError {
                            op_index,
                            op: op.op.as_str().to_string(),
                            code: PatchErrorCode::TargetNotFound,
                            target_block_id: op.after_block_id.clone(),
                            enclosing_block_id: String::new(),
                            enclosing_block_type: String::new(),
                            path: String::new(),
                            message: format!("after_block_id '{}' not found", op.after_block_id),
                            issues: Vec::new(),
                        });
                    };
                    if is_protected_shell(&dst.node_type) {
                        return Err(protected_node_error(op_index, op, &dst));
                    }
                    if let Some(src_node) = node_at(&cloned, &src.path_indices) {
                        if subtree_contains(src_node, &op.after_block_id) {
                            return Err(PatchError {
                                op_index,
                                op: op.op.as_str().to_string(),
                                code: PatchErrorCode::MoveCycle,
                                target_block_id: op.target_block_id.clone(),
                                enclosing_block_id: String::new(),
                                enclosing_block_type: String::new(),
                                path: dst.path,
                                message: format!(
                                    "cannot move block '{}' after its own descendant '{}'",
                                    op.target_block_id, op.after_block_id
                                ),
                                issues: Vec::new(),
                            });
                        }
                    }
                    src.parent_indices() == dst.parent_indices()
                };
                let src_len = content_mut(&mut cloned, src.parent_indices())
                    .map_or(0, |c| c.len());
                if !same_container && !src.parent_indices().is_empty() && src_len <= 1 {
                    return Err(empty_container_error(op_index, op, &src));
                }
                let removed = content_mut(&mut cloned, src.parent_indices())
                    .map(|c| c.remove(src.index()))
                    .expect("located block must exist in parent content");
                if op.after_block_id.is_empty() {
                    if let Some(root_content) = content_mut(&mut cloned, &[]) {
                        root_content.insert(0, removed);
                    }
                } else {
                    let dst_after = locate_block(&cloned, &op.after_block_id)
                        .expect("after_block_id verified non-descendant");
                    let insert_at = dst_after.index() + 1;
                    if let Some(dst_content) = content_mut(&mut cloned, dst_after.parent_indices())
                    {
                        dst_content.insert(insert_at, removed);
                    }
                }
                record_affected(&op.target_block_id, &mut affected, &mut seen_affected);
            }
            BlockPatchOpType::Unknown(raw) => {
                return Err(PatchError {
                    op_index,
                    op: raw.clone(),
                    code: PatchErrorCode::InvalidOp,
                    target_block_id: op.target_block_id.clone(),
                    enclosing_block_id: String::new(),
                    enclosing_block_type: String::new(),
                    path: String::new(),
                    message: format!("unsupported patch op '{raw}'"),
                    issues: Vec::new(),
                });
            }
        }
    }

    let validation = Validator::formal().validate(&cloned);
    if validation.verdict != Verdict::Valid {
        let code = if validation
            .issues
            .iter()
            .any(|iss| is_nesting_issue_code(&iss.code))
        {
            PatchErrorCode::NestingViolation
        } else {
            PatchErrorCode::ValidationFailed
        };
        let (path, message) = if let Some(first) = validation.issues.first() {
            (
                first.path.clone(),
                format!(
                    "patched document failed validation ({}): {}",
                    first.code, first.message
                ),
            )
        } else {
            (
                String::new(),
                "patched document failed KDoc V1 validation".to_string(),
            )
        };
        return Err(PatchError {
            op_index: (ops.len() as isize) - 1,
            op: String::new(),
            code,
            target_block_id: String::new(),
            enclosing_block_id: String::new(),
            enclosing_block_type: String::new(),
            path,
            message,
            issues: validation.issues,
        });
    }

    Ok(PatchResult {
        doc: cloned,
        affected_block_ids: affected,
        warnings: Vec::new(),
    })
}
