//! Block-level 6-bit permission resolution and change validation.
//! Mirrors `kdoc/permissions.go` and `@jacktea/kdoc-tiptap/permissions`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use serde_json::{Map, Value};

use crate::error::Verdict;
use crate::json_util::compare_paths;
use crate::validator::Validator;

/// Built-in full permission preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockPermissionPreset {
    Editable,
    Readonly,
}

/// Controls how session-created, unregistered root blocks behave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NewBlockPolicy {
    #[default]
    Inherit,
    Editable,
    Default,
}

/// Six runtime capability bits for a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockPermissionBits {
    pub edit: bool,
    pub delete: bool,
    #[serde(rename = "move")]
    pub move_block: bool,
    pub insert_before: bool,
    pub insert_after: bool,
    pub insert_child: bool,
}

/// Enables all 6 block capability bits.
pub const EDITABLE_PERMISSION: BlockPermissionBits = BlockPermissionBits {
    edit: true,
    delete: true,
    move_block: true,
    insert_before: true,
    insert_after: true,
    insert_child: true,
};

/// Disables all 6 block capability bits.
pub const READONLY_PERMISSION: BlockPermissionBits = BlockPermissionBits {
    edit: false,
    delete: false,
    move_block: false,
    insert_before: false,
    insert_after: false,
    insert_child: false,
};

/// Partial capability bit override.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockPermissionPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete: Option<bool>,
    #[serde(rename = "move", skip_serializing_if = "Option::is_none")]
    pub move_block: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_before: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_after: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_child: Option<bool>,
}

impl BlockPermissionPatch {
    fn from_bits(bits: BlockPermissionBits) -> Self {
        Self {
            edit: Some(bits.edit),
            delete: Some(bits.delete),
            move_block: Some(bits.move_block),
            insert_before: Some(bits.insert_before),
            insert_after: Some(bits.insert_after),
            insert_child: Some(bits.insert_child),
        }
    }

    fn merge(self, overlay: Self) -> Self {
        Self {
            edit: overlay.edit.or(self.edit),
            delete: overlay.delete.or(self.delete),
            move_block: overlay.move_block.or(self.move_block),
            insert_before: overlay.insert_before.or(self.insert_before),
            insert_after: overlay.insert_after.or(self.insert_after),
            insert_child: overlay.insert_child.or(self.insert_child),
        }
    }
}

/// Accepts JSON `null` (`Absent`), `"editable" | "readonly"` (`Preset`), or a partial object (`Partial`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlockPermissionOverride {
    #[default]
    Absent,
    Preset(BlockPermissionPreset),
    Partial(BlockPermissionPatch),
}

impl BlockPermissionOverride {
    pub const fn absent() -> Self {
        Self::Absent
    }

    pub const fn editable() -> Self {
        Self::Preset(BlockPermissionPreset::Editable)
    }

    pub const fn readonly() -> Self {
        Self::Preset(BlockPermissionPreset::Readonly)
    }

    pub const fn partial(patch: BlockPermissionPatch) -> Self {
        Self::Partial(patch)
    }

    pub const fn is_present(self) -> bool {
        !matches!(self, Self::Absent)
    }

    fn expand(self) -> BlockPermissionPatch {
        match self {
            Self::Absent => BlockPermissionPatch::default(),
            Self::Preset(BlockPermissionPreset::Editable) => {
                BlockPermissionPatch::from_bits(EDITABLE_PERMISSION)
            }
            Self::Preset(BlockPermissionPreset::Readonly) => {
                BlockPermissionPatch::from_bits(READONLY_PERMISSION)
            }
            Self::Partial(patch) => patch,
        }
    }
}

impl Serialize for BlockPermissionOverride {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Absent => serializer.serialize_none(),
            Self::Preset(p) => p.serialize(serializer),
            Self::Partial(patch) => patch.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for BlockPermissionOverride {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::Null => Ok(Self::Absent),
            Value::String(s) => match s.as_str() {
                "editable" => Ok(Self::Preset(BlockPermissionPreset::Editable)),
                "readonly" => Ok(Self::Preset(BlockPermissionPreset::Readonly)),
                other => Err(de::Error::custom(format!(
                    "unknown block permission preset \"{other}\""
                ))),
            },
            Value::Object(_) => {
                let patch: BlockPermissionPatch =
                    serde_json::from_value(value).map_err(de::Error::custom)?;
                Ok(Self::Partial(patch))
            }
            other => Err(de::Error::custom(format!(
                "invalid block permission override: {other}"
            ))),
        }
    }
}

/// Metadata supplied to a dynamic block permission resolver callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockPermissionContext {
    pub block_id: String,
    pub node_type: String,
    pub depth: usize,
    pub parent_id: Option<String>,
    pub ancestor_ids: Vec<String>,
}

/// Dynamic resolver callback signature.
pub type BlockPermissionResolver<'a> =
    dyn Fn(&BlockPermissionContext) -> Option<BlockPermissionOverride> + 'a;

/// Insertion permission configuration at the document root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentRootPermission {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_child: Option<bool>,
}

/// Serializable block permission configuration mirroring Go `BlockPermissionConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockPermissionConfig {
    #[serde(default, skip_serializing_if = "is_absent_override")]
    pub default_permission: BlockPermissionOverride,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_root: Option<DocumentRootPermission>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub blocks: HashMap<String, BlockPermissionOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_block_policy: Option<NewBlockPolicy>,
}

fn is_absent_override(o: &BlockPermissionOverride) -> bool {
    !o.is_present()
}

/// Runtime options for `resolve_block_permissions`.
#[derive(Default)]
pub struct ResolveOptions<'a> {
    pub session_created_root_ids: HashSet<String>,
    pub resolver: Option<&'a BlockPermissionResolver<'a>>,
}

impl fmt::Debug for ResolveOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolveOptions")
            .field("session_created_root_ids", &self.session_created_root_ids)
            .field("resolver", &self.resolver.is_some())
            .finish()
    }
}

/// Host-supplied generic structure violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureViolation {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
}

/// Host-supplied structure validator callback signature.
pub type StructureValidatorFn<'a> = dyn Fn(&Value) -> Vec<StructureViolation> + 'a;

/// Runtime options for `validate_block_permission_changes`.
#[derive(Default)]
pub struct ValidatePermissionOptions<'a> {
    pub session_created_root_ids: HashSet<String>,
    pub resolver: Option<&'a BlockPermissionResolver<'a>>,
    pub structure_validator: Option<&'a StructureValidatorFn<'a>>,
}

impl fmt::Debug for ValidatePermissionOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ValidatePermissionOptions")
            .field("session_created_root_ids", &self.session_created_root_ids)
            .field("resolver", &self.resolver.is_some())
            .field("structure_validator", &self.structure_validator.is_some())
            .finish()
    }
}

pub const VIOLATION_EDIT_FORBIDDEN: &str = "edit_forbidden";
pub const VIOLATION_DELETE_FORBIDDEN: &str = "delete_forbidden";
pub const VIOLATION_MOVE_FORBIDDEN: &str = "move_forbidden";
pub const VIOLATION_INSERT_CHILD_FORBIDDEN: &str = "insert_child_forbidden";
pub const VIOLATION_INSERT_BEFORE_FORBIDDEN: &str = "insert_before_forbidden";
pub const VIOLATION_INSERT_AFTER_FORBIDDEN: &str = "insert_after_forbidden";

/// One block permission violation emitted by `validate_block_permission_changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionViolation {
    pub block_id: Option<String>,
    pub code: String,
    pub path: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Map<String, Value>>,
}

/// Combined outcome of `validate_block_permission_changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionValidationResult {
    pub ok: bool,
    pub violations: Vec<PermissionViolation>,
}

fn is_inline_host_block(node_type: &str) -> bool {
    matches!(node_type, "paragraph" | "heading" | "codeBlock")
}

fn is_hex_color_attr(key: &str) -> bool {
    matches!(key, "color" | "backgroundColor" | "borderColor")
}

fn is_opacity_attr(key: &str) -> bool {
    matches!(key, "opacity" | "backgroundOpacity" | "borderOpacity")
}

fn is_hex6_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

fn is_exact_number(value: &Value, target: f64) -> bool {
    value.as_f64().is_some_and(|n| n == target)
}

fn resolve_doc_defaults(config: &BlockPermissionConfig) -> (BlockPermissionBits, bool) {
    let expanded = config.default_permission.expand();
    let doc_default = BlockPermissionBits {
        edit: expanded.edit.unwrap_or(EDITABLE_PERMISSION.edit),
        delete: expanded.delete.unwrap_or(EDITABLE_PERMISSION.delete),
        move_block: expanded
            .move_block
            .unwrap_or(EDITABLE_PERMISSION.move_block),
        insert_before: expanded
            .insert_before
            .unwrap_or(EDITABLE_PERMISSION.insert_before),
        insert_after: expanded
            .insert_after
            .unwrap_or(EDITABLE_PERMISSION.insert_after),
        insert_child: expanded
            .insert_child
            .unwrap_or(EDITABLE_PERMISSION.insert_child),
    };
    let root_insert_child = config
        .document_root
        .and_then(|r| r.insert_child)
        .unwrap_or(doc_default.insert_child);
    (doc_default, root_insert_child)
}

/// Resolves effective 6-bit permissions for every block with an `id` in `doc`.
pub fn resolve_block_permissions(
    doc: &Value,
    config: &BlockPermissionConfig,
    opts: &ResolveOptions<'_>,
) -> HashMap<String, BlockPermissionBits> {
    resolve_block_permissions_inner(doc, config, &opts.session_created_root_ids, opts.resolver)
}

fn resolve_block_permissions_inner(
    doc: &Value,
    config: &BlockPermissionConfig,
    session_created_root_ids: &HashSet<String>,
    resolver: Option<&BlockPermissionResolver<'_>>,
) -> HashMap<String, BlockPermissionBits> {
    let result = HashMap::new();
    let Some(root_content) = doc
        .as_object()
        .and_then(|o| o.get("content"))
        .and_then(Value::as_array)
    else {
        return result;
    };

    let (doc_default, root_insert_child) = resolve_doc_defaults(config);
    let policy = config.new_block_policy.unwrap_or_default();

    struct WalkCtx<'a> {
        config: &'a BlockPermissionConfig,
        session_ids: &'a HashSet<String>,
        resolver: Option<&'a BlockPermissionResolver<'a>>,
        doc_default: BlockPermissionBits,
        root_insert_child: bool,
        policy: NewBlockPolicy,
        result: HashMap<String, BlockPermissionBits>,
    }

    impl WalkCtx<'_> {
        fn walk(
            &mut self,
            raw: &Value,
            parent_effective: Option<BlockPermissionBits>,
            parent_id: Option<&str>,
            depth: usize,
            ancestor_ids: &[String],
        ) {
            let Some(node) = raw.as_object() else {
                return;
            };
            let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
            let Some(node_id) = node
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            else {
                return;
            };

            let static_ov = self
                .config
                .blocks
                .get(node_id)
                .copied()
                .unwrap_or(BlockPermissionOverride::Absent);
            let dynamic_ov = self.resolver.and_then(|r| {
                r(&BlockPermissionContext {
                    block_id: node_id.to_string(),
                    node_type: node_type.to_string(),
                    depth,
                    parent_id: parent_id.map(str::to_string),
                    ancestor_ids: ancestor_ids.to_vec(),
                })
            });
            let has_any_explicit =
                static_ov.is_present() || dynamic_ov.is_some_and(BlockPermissionOverride::is_present);

            let explicit = static_ov
                .expand()
                .merge(dynamic_ov.map_or_else(BlockPermissionPatch::default, BlockPermissionOverride::expand));

            let is_session_root = parent_effective.is_none()
                && !has_any_explicit
                && self.session_ids.contains(node_id);
            let session_editable_all = is_session_root && self.policy == NewBlockPolicy::Editable;
            let session_editable_struct = is_session_root
                && matches!(
                    self.policy,
                    NewBlockPolicy::Inherit | NewBlockPolicy::Editable
                );

            let parent_edit = parent_effective.map_or(self.doc_default.edit, |p| p.edit);
            let parent_insert_child =
                parent_effective.map_or(self.root_insert_child, |p| p.insert_child);

            let edit_fallback = if session_editable_all {
                true
            } else {
                parent_edit
            };
            let insert_child_fallback = if session_editable_all {
                true
            } else {
                parent_insert_child
            };

            let struct_fallback = parent_effective
                .map(|p| p.insert_child)
                .or(if session_editable_struct {
                    Some(true)
                } else {
                    None
                });

            let resolve_struct = |explicit_bit: Option<bool>, doc_fallback: bool| {
                explicit_bit.or(struct_fallback).unwrap_or(doc_fallback)
            };

            let effective = BlockPermissionBits {
                edit: explicit.edit.unwrap_or(edit_fallback),
                delete: resolve_struct(explicit.delete, self.doc_default.delete),
                move_block: resolve_struct(explicit.move_block, self.doc_default.move_block),
                insert_before: resolve_struct(
                    explicit.insert_before,
                    self.doc_default.insert_before,
                ),
                insert_after: resolve_struct(explicit.insert_after, self.doc_default.insert_after),
                insert_child: explicit.insert_child.unwrap_or(insert_child_fallback),
            };
            self.result.insert(node_id.to_string(), effective);

            if !is_inline_host_block(node_type)
                && let Some(children) = node.get("content").and_then(Value::as_array)
            {
                let mut next_ancestors = Vec::with_capacity(ancestor_ids.len() + 1);
                next_ancestors.extend_from_slice(ancestor_ids);
                next_ancestors.push(node_id.to_string());
                for child in children {
                    self.walk(child, Some(effective), Some(node_id), depth + 1, &next_ancestors);
                }
            }
        }
    }

    let mut ctx = WalkCtx {
        config,
        session_ids: session_created_root_ids,
        resolver,
        doc_default,
        root_insert_child,
        policy,
        result,
    };
    for child in root_content {
        ctx.walk(child, None, None, 0, &[]);
    }
    ctx.result
}

fn normalize_json_value(value: &Value, key: &str) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::String(s) => {
            if !key.is_empty() && is_hex_color_attr(key) && is_hex6_color(s) {
                Some(Value::String(s.to_ascii_uppercase()))
            } else {
                Some(Value::String(s.clone()))
            }
        }
        Value::Bool(_) | Value::Number(_) => Some(value.clone()),
        Value::Array(items) => {
            let out: Vec<Value> = items
                .iter()
                .map(|item| normalize_json_value(item, "").unwrap_or(Value::Null))
                .collect();
            Some(Value::Array(out))
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, item) in map {
                if let Some(norm) = normalize_json_value(item, k) {
                    out.insert(k.clone(), norm);
                }
            }
            Some(Value::Object(out))
        }
    }
}

fn normalize_attrs(node_type: &str, raw: &Map<String, Value>) -> Option<Map<String, Value>> {
    if raw.is_empty() {
        return None;
    }
    let numbering_enabled = raw.get("numbering").and_then(Value::as_bool) == Some(true);
    let mut out = Map::new();
    for (key, value) in raw {
        if value.is_null() {
            continue;
        }
        if is_opacity_attr(key) && is_exact_number(value, 100.0) {
            continue;
        }
        if matches!(node_type, "paragraph" | "heading") {
            if key == "align" && value.as_str() == Some("left") {
                continue;
            }
            if key == "indent" && is_exact_number(value, 0.0) {
                continue;
            }
        }
        if node_type == "heading" {
            if key == "numbering" && value.as_bool() == Some(false) {
                continue;
            }
            if key == "numberingStart" && !numbering_enabled {
                continue;
            }
        }
        if node_type == "orderedList" && key == "start" && is_exact_number(value, 1.0) {
            continue;
        }
        if node_type == "codeBlock"
            && ((key == "wrap" && value.as_bool() == Some(false))
                || (key == "collapsed" && value.as_bool() == Some(false))
                || (key == "title" && value.as_str() == Some(""))
                || (key == "language" && value.as_str() == Some("")))
        {
            continue;
        }
        if node_type == "image" && key == "align" && value.as_str() == Some("left") {
            continue;
        }
        if matches!(node_type, "tableCell" | "tableHeader")
            && ((key == "colspan" && is_exact_number(value, 1.0))
                || (key == "rowspan" && is_exact_number(value, 1.0)))
        {
            continue;
        }
        if matches!(node_type, "mathBlock" | "mermaidBlock" | "drawingBlock")
            && key == "align"
            && value.as_str() == Some("center")
        {
            continue;
        }
        if node_type == "documentInclude" && key == "headingOffset" && is_exact_number(value, 0.0) {
            continue;
        }
        if let Some(norm) = normalize_json_value(value, key) {
            out.insert(key.clone(), norm);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn canonical_stringify(value: &Value) -> String {
    let mut out = String::new();
    write_canonical_json(value, &mut out);
    out
}

fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::String(s) => {
            out.push_str(&serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string()));
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push_str(&i.to_string());
            } else if let Some(u) = n.as_u64() {
                out.push_str(&u.to_string());
            } else if let Some(f) = n.as_f64() {
                if f.trunc() == f && f.abs() < 1e21 {
                    if f == 0.0 {
                        out.push('0');
                    } else {
                        out.push_str(&format!("{f:.0}"));
                    }
                } else {
                    out.push_str(&format!("{f}"));
                }
            }
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let sorted: BTreeMap<&String, &Value> = map.iter().collect();
            out.push('{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(k).unwrap_or_else(|_| "\"\"".to_string()));
                out.push(':');
                write_canonical_json(v, out);
            }
            out.push('}');
        }
    }
}

fn normalize_marks(raw: &[Value]) -> Vec<Value> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut entries: Vec<(String, Value)> = Vec::with_capacity(raw.len());
    let mut seen = HashSet::with_capacity(raw.len());
    for item in raw {
        let Some(mark) = item.as_object() else {
            continue;
        };
        let mut mark_type = mark.get("type").and_then(Value::as_str).unwrap_or("");
        if mark_type == "strong" {
            mark_type = "bold";
        } else if mark_type == "em" {
            mark_type = "italic";
        }
        let attrs = mark
            .get("attrs")
            .and_then(Value::as_object)
            .and_then(|raw_attrs| normalize_attrs(mark_type, raw_attrs));
        if mark_type == "textStyle" && attrs.is_none() {
            continue;
        }
        let mut normalized = Map::new();
        normalized.insert("type".to_string(), Value::String(mark_type.to_string()));
        if let Some(a) = attrs {
            normalized.insert("attrs".to_string(), Value::Object(a));
        }
        let val = Value::Object(normalized);
        let key = canonical_stringify(&val);
        if seen.insert(key.clone()) {
            entries.push((key, val));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries.into_iter().map(|(_, v)| v).collect()
}

fn normalize_inline_content(raw: &[Value]) -> Vec<Value> {
    if raw.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Value> = Vec::with_capacity(raw.len());
    let mut prev_marks_key: Option<String> = None;

    for item in raw {
        let Some(inline) = item.as_object() else {
            continue;
        };
        let inline_type = inline.get("type").and_then(Value::as_str).unwrap_or("");
        if inline_type == "text" {
            let text = inline.get("text").and_then(Value::as_str).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let raw_marks = inline
                .get("marks")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let marks = normalize_marks(raw_marks);
            let marks_key = canonical_stringify(&Value::Array(marks.clone()));
            if prev_marks_key.as_deref() == Some(marks_key.as_str())
                && let Some(Value::Object(last)) = out.last_mut()
                && last.get("type").and_then(Value::as_str) == Some("text")
                && let Some(Value::String(prev_text)) = last.get_mut("text")
            {
                prev_text.push_str(text);
                continue;
            }
            let mut next_text = Map::new();
            next_text.insert("type".to_string(), Value::String("text".to_string()));
            next_text.insert("text".to_string(), Value::String(text.to_string()));
            if !marks.is_empty() {
                next_text.insert("marks".to_string(), Value::Array(marks));
            }
            out.push(Value::Object(next_text));
            prev_marks_key = Some(marks_key);
            continue;
        }

        let attrs = inline
            .get("attrs")
            .and_then(Value::as_object)
            .and_then(|raw_attrs| normalize_attrs(inline_type, raw_attrs));
        let mut next_inline = Map::new();
        next_inline.insert("type".to_string(), Value::String(inline_type.to_string()));
        if let Some(a) = attrs {
            next_inline.insert("attrs".to_string(), Value::Object(a));
        }
        out.push(Value::Object(next_inline));
        prev_marks_key = None;
    }
    out
}

/// Computes a canonical JSON signature for a single block's own type, normalized
/// attributes, and (for inline hosts) normalized inline content.
pub fn canonical_self_signature(node: &Value) -> String {
    let Some(map) = node.as_object() else {
        return canonical_stringify(&Value::Object(Map::new()));
    };
    let mut node_type = map.get("type").and_then(Value::as_str).unwrap_or("");
    if node_type == "horizontalRule" {
        node_type = "divider";
    }
    let mut payload = Map::new();
    payload.insert("type".to_string(), Value::String(node_type.to_string()));
    if let Some(raw_attrs) = map.get("attrs").and_then(Value::as_object)
        && let Some(attrs) = normalize_attrs(node_type, raw_attrs)
    {
        payload.insert("attrs".to_string(), Value::Object(attrs));
    }
    if is_inline_host_block(node_type) {
        let raw_content = map
            .get("content")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        payload.insert(
            "content".to_string(),
            Value::Array(normalize_inline_content(raw_content)),
        );
    }
    canonical_stringify(&Value::Object(payload))
}

struct IndexedBlock {
    path: String,
    parent_id: Option<String>,
    index_in_parent: usize,
    direct_child_ids: Vec<String>,
    self_signature: String,
}

struct IndexedDocument {
    blocks: HashMap<String, IndexedBlock>,
    order: Vec<String>,
    root_child_ids: Vec<String>,
}

fn index_document(doc: &Value) -> IndexedDocument {
    let mut idx = IndexedDocument {
        blocks: HashMap::new(),
        order: Vec::new(),
        root_child_ids: Vec::new(),
    };

    fn visit(
        raw: &Value,
        path: String,
        parent_id: Option<&str>,
        index_in_parent: usize,
        idx: &mut IndexedDocument,
    ) {
        let Some(node) = raw.as_object() else {
            return;
        };
        let Some(block_id) = node
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
        let mut direct_child_ids = Vec::new();
        if !is_inline_host_block(node_type)
            && let Some(children) = node.get("content").and_then(Value::as_array)
        {
            for (child_idx, child) in children.iter().enumerate() {
                if let Some(child_id) = child
                    .as_object()
                    .and_then(|o| o.get("id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    direct_child_ids.push(child_id.to_string());
                }
                visit(
                    child,
                    format!("{path}/content/{child_idx}"),
                    Some(block_id),
                    child_idx,
                    idx,
                );
            }
        }
        idx.order.push(block_id.to_string());
        idx.blocks.insert(
            block_id.to_string(),
            IndexedBlock {
                path,
                parent_id: parent_id.map(str::to_string),
                index_in_parent,
                direct_child_ids,
                self_signature: canonical_self_signature(raw),
            },
        );
    }

    if let Some(root_children) = doc
        .as_object()
        .and_then(|o| o.get("content"))
        .and_then(Value::as_array)
    {
        for (i, child) in root_children.iter().enumerate() {
            if let Some(child_id) = child
                .as_object()
                .and_then(|o| o.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                idx.root_child_ids.push(child_id.to_string());
            }
            visit(child, format!("/content/{i}"), None, i, &mut idx);
        }
    }
    idx
}

fn sort_permission_violations(violations: &mut [PermissionViolation]) {
    violations.sort_by(|a, b| {
        compare_paths(&a.path, &b.path)
            .then_with(|| a.code.cmp(&b.code))
            .then_with(|| {
                a.block_id
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.block_id.as_deref().unwrap_or(""))
            })
            .then_with(|| a.message.cmp(&b.message))
    });
}

#[allow(clippy::too_many_arguments)]
fn check_sibling_container(
    parent_id: Option<&str>,
    parent_allows_insert_child: bool,
    base_child_ids: &[String],
    next_child_ids: &[String],
    base_perms: &HashMap<String, BlockPermissionBits>,
    next_blocks: &HashMap<String, IndexedBlock>,
    reported_move_ids: &mut HashSet<String>,
    violations: &mut Vec<PermissionViolation>,
) {
    let base_set: HashSet<&str> = base_child_ids.iter().map(String::as_str).collect();

    // 1. Protected sibling relative order must stay strictly increasing.
    let mut prev_next_idx: isize = -1;
    for id in base_child_ids {
        let Some(perm) = base_perms.get(id) else {
            continue;
        };
        if perm.move_block {
            continue;
        }
        let Some(next_entry) = next_blocks.get(id) else {
            continue;
        };
        if next_entry.parent_id.as_deref() != parent_id {
            continue;
        }
        let next_idx = next_entry.index_in_parent as isize;
        if next_idx <= prev_next_idx {
            if reported_move_ids.insert(id.clone()) {
                violations.push(PermissionViolation {
                    block_id: Some(id.clone()),
                    code: VIOLATION_MOVE_FORBIDDEN.to_string(),
                    path: next_entry.path.clone(),
                    message: format!("Block '{id}' cannot be reordered"),
                    detail: None,
                });
            }
        } else {
            prev_next_idx = next_idx;
        }
    }

    // 2. Newly inserted or reparented direct children check insertChild + anchor insertBefore/insertAfter.
    for (i, child_id) in next_child_ids.iter().enumerate() {
        if base_set.contains(child_id.as_str()) {
            continue;
        }
        let Some(next_entry) = next_blocks.get(child_id) else {
            continue;
        };
        if !parent_allows_insert_child {
            let message = match parent_id {
                Some(pid) => format!("Inserting child blocks into '{pid}' is forbidden"),
                None => "Inserting top-level blocks is forbidden".to_string(),
            };
            violations.push(PermissionViolation {
                block_id: Some(child_id.clone()),
                code: VIOLATION_INSERT_CHILD_FORBIDDEN.to_string(),
                path: next_entry.path.clone(),
                message,
                detail: None,
            });
        }

        let left_anchor = next_child_ids[..i]
            .iter()
            .rev()
            .find(|id| base_set.contains(id.as_str()));
        let right_anchor = next_child_ids[i + 1..]
            .iter()
            .find(|id| base_set.contains(id.as_str()));

        if let Some(left) = left_anchor
            && base_perms.get(left).is_some_and(|p| !p.insert_after)
        {
            violations.push(PermissionViolation {
                block_id: Some(child_id.clone()),
                code: VIOLATION_INSERT_AFTER_FORBIDDEN.to_string(),
                path: next_entry.path.clone(),
                message: format!("Inserting a block after '{left}' is forbidden"),
                detail: None,
            });
        }
        if let Some(right) = right_anchor
            && base_perms.get(right).is_some_and(|p| !p.insert_before)
        {
            violations.push(PermissionViolation {
                block_id: Some(child_id.clone()),
                code: VIOLATION_INSERT_BEFORE_FORBIDDEN.to_string(),
                path: next_entry.path.clone(),
                message: format!("Inserting a block before '{right}' is forbidden"),
                detail: None,
            });
        }
    }
}

/// Deterministically verifies all 6 block permission invariants between `base_doc`
/// and `next_doc`, plus optional host-supplied structure constraints.
pub fn validate_block_permission_changes(
    base_doc: &Value,
    next_doc: &Value,
    policy: &BlockPermissionConfig,
    opts: &ValidatePermissionOptions<'_>,
) -> PermissionValidationResult {
    let validator = Validator::formal();
    let base_res = validator.validate(base_doc);
    let next_res = validator.validate(next_doc);
    if base_res.verdict != Verdict::Valid || next_res.verdict != Verdict::Valid {
        let mut violations = Vec::with_capacity(base_res.issues.len() + next_res.issues.len());
        for issue in base_res.issues {
            violations.push(PermissionViolation {
                block_id: None,
                code: issue.code,
                path: issue.path,
                message: format!("baseDoc: {}", issue.message),
                detail: None,
            });
        }
        for issue in next_res.issues {
            violations.push(PermissionViolation {
                block_id: None,
                code: issue.code,
                path: issue.path,
                message: format!("nextDoc: {}", issue.message),
                detail: None,
            });
        }
        sort_permission_violations(&mut violations);
        return PermissionValidationResult {
            ok: false,
            violations,
        };
    }

    validate_block_permission_changes_prevalidated(base_doc, next_doc, policy, opts)
}

/// Verifies all 6 block permission invariants assuming callers have already
/// validated both `base_doc` and `next_doc` with `Validator::formal()`.
pub fn validate_block_permission_changes_prevalidated(
    base_doc: &Value,
    next_doc: &Value,
    policy: &BlockPermissionConfig,
    opts: &ValidatePermissionOptions<'_>,
) -> PermissionValidationResult {
    let base_perms = resolve_block_permissions_inner(
        base_doc,
        policy,
        &opts.session_created_root_ids,
        opts.resolver,
    );
    let (_, root_insert_child) = resolve_doc_defaults(policy);

    let base_index = index_document(base_doc);
    let next_index = index_document(next_doc);
    let mut violations = Vec::new();
    let mut reported_move_ids = HashSet::new();

    for block_id in &base_index.order {
        let base_block = &base_index.blocks[block_id];
        let Some(perm) = base_perms.get(block_id) else {
            continue;
        };
        let Some(next_block) = next_index.blocks.get(block_id) else {
            if !perm.delete {
                violations.push(PermissionViolation {
                    block_id: Some(block_id.clone()),
                    code: VIOLATION_DELETE_FORBIDDEN.to_string(),
                    path: base_block.path.clone(),
                    message: format!("Block '{block_id}' cannot be deleted"),
                    detail: None,
                });
            }
            continue;
        };
        if !perm.edit && base_block.self_signature != next_block.self_signature {
            violations.push(PermissionViolation {
                block_id: Some(block_id.clone()),
                code: VIOLATION_EDIT_FORBIDDEN.to_string(),
                path: next_block.path.clone(),
                message: format!("Block '{block_id}' cannot be edited"),
                detail: None,
            });
        }
        if !perm.move_block && base_block.parent_id != next_block.parent_id {
            reported_move_ids.insert(block_id.clone());
            violations.push(PermissionViolation {
                block_id: Some(block_id.clone()),
                code: VIOLATION_MOVE_FORBIDDEN.to_string(),
                path: next_block.path.clone(),
                message: format!("Block '{block_id}' cannot be moved to another container"),
                detail: None,
            });
        }
    }

    check_sibling_container(
        None,
        root_insert_child,
        &base_index.root_child_ids,
        &next_index.root_child_ids,
        &base_perms,
        &next_index.blocks,
        &mut reported_move_ids,
        &mut violations,
    );

    for block_id in &base_index.order {
        let base_block = &base_index.blocks[block_id];
        let Some(next_block) = next_index.blocks.get(block_id) else {
            continue;
        };
        if base_block.direct_child_ids.is_empty() && next_block.direct_child_ids.is_empty() {
            continue;
        }
        let allows_insert_child = base_perms.get(block_id).is_none_or(|p| p.insert_child);
        check_sibling_container(
            Some(block_id.as_str()),
            allows_insert_child,
            &base_block.direct_child_ids,
            &next_block.direct_child_ids,
            &base_perms,
            &next_index.blocks,
            &mut reported_move_ids,
            &mut violations,
        );
    }

    if let Some(structure_validator) = opts.structure_validator {
        for item in structure_validator(next_doc) {
            violations.push(PermissionViolation {
                block_id: item.block_id,
                code: item.code,
                path: item.path,
                message: item.message,
                detail: None,
            });
        }
    }

    sort_permission_violations(&mut violations);
    PermissionValidationResult {
        ok: violations.is_empty(),
        violations,
    }
}
