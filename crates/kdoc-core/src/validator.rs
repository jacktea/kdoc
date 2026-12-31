use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

use crate::document_links::{LinkSeenRef, check_child_document_links};
use crate::document_refs::check_document_ref_node;
use crate::error::{Issue, SchemaError, ValidationResult, Verdict};
use crate::formal_schema_resource;
use crate::json_util::{PathStack, sort_issues};
use crate::nesting::{NestingState, check_nesting_node};
use crate::schema::CompiledSchema;

/// Compiled KDoc JSON Schema validator.
#[derive(Debug)]
pub struct Validator {
    compiled: CompiledSchema,
}

impl Validator {
    /// Compiles a validator bound to a parsed `schema.json` document.
    pub fn new(schema: &Value) -> Result<Self, SchemaError> {
        Ok(Self {
            compiled: CompiledSchema::compile(schema, None)?,
        })
    }

    /// Compiles a validator with known local JSON Schema resources (no network).
    pub fn new_with_references(
        schema: &Value,
        references: &HashMap<String, Value>,
    ) -> Result<Self, SchemaError> {
        Ok(Self {
            compiled: CompiledSchema::compile(schema, Some(references))?,
        })
    }

    /// Returns the lazily-compiled singleton formal KDoc V1/V1.x validator.
    pub fn formal() -> &'static Validator {
        static FORMAL: OnceLock<Validator> = OnceLock::new();
        FORMAL.get_or_init(|| {
            Validator::new(formal_schema_resource()).expect("embedded KDoc schema must compile")
        })
    }

    /// Validates only the closed JSON Schema structure without KDoc-specific rules.
    pub fn validate_structure(&self, value: &Value) -> Vec<Issue> {
        let mut issues = self.compiled.validate(value);
        sort_issues(&mut issues);
        issues
    }

    /// Validates stored content: structural shape, duplicate block IDs, and
    /// `documentLink` occurrence consistency (excludes authoring-only rules).
    pub fn validate_integrity(&self, document: &Value) -> ValidationResult {
        self.validate_with_mode(document, false)
    }

    /// Runs structural validation and, only when it passes, all semantic layers
    /// (duplicate block IDs, document links, `documentRef.blockId`, nesting rules).
    pub fn validate(&self, document: &Value) -> ValidationResult {
        self.validate_with_mode(document, true)
    }

    fn validate_with_mode(&self, document: &Value, authoring: bool) -> ValidationResult {
        let mut structural = self.compiled.validate(document);
        if !structural.is_empty() {
            sort_issues(&mut structural);
            return ValidationResult {
                verdict: Verdict::Invalid,
                issues: structural,
            };
        }
        let mut path = PathStack::new();
        let mut seen_ids: HashSet<&str> = HashSet::new();
        let mut seen_links: HashMap<&str, LinkSeenRef<'_>> = HashMap::new();
        let mut semantic = Vec::new();
        walk_semantic_rules(
            document,
            authoring,
            NestingState::default(),
            &mut path,
            &mut seen_ids,
            &mut seen_links,
            &mut semantic,
        );
        if !semantic.is_empty() {
            sort_issues(&mut semantic);
            return ValidationResult {
                verdict: Verdict::Invalid,
                issues: semantic,
            };
        }
        ValidationResult {
            verdict: Verdict::Valid,
            issues: Vec::new(),
        }
    }
}

fn walk_semantic_rules<'a>(
    node_val: &'a Value,
    authoring: bool,
    nesting: NestingState,
    path: &mut PathStack,
    seen_ids: &mut HashSet<&'a str>,
    seen_links: &mut HashMap<&'a str, LinkSeenRef<'a>>,
    issues: &mut Vec<Issue>,
) {
    let Some(node) = node_val.as_object() else {
        return;
    };
    let id_opt = node.get("id").and_then(Value::as_str);
    if let Some(id) = id_opt
        && !seen_ids.insert(id)
    {
        issues.push(Issue::new(
            path.render(),
            "duplicate_block_id",
            format!("duplicate block id '{id}'"),
        ));
    }
    let node_id = id_opt.unwrap_or("");
    let next_nesting = if authoring {
        check_document_ref_node(node, path, issues);
        let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
        check_nesting_node(nesting, node_type, path, issues)
    } else {
        nesting
    };
    let Some(content) = node.get("content").and_then(Value::as_array) else {
        return;
    };
    let mut previous_occ = "";
    for (index, child) in content.iter().enumerate() {
        path.push_content_index(index);
        check_child_document_links(
            child,
            node_id,
            &mut previous_occ,
            path,
            seen_links,
            issues,
        );
        walk_semantic_rules(child, authoring, next_nesting, path, seen_ids, seen_links, issues);
        path.pop();
    }
}

/// Reports every repeat occurrence of a block `id` with its exact JSON Pointer.
pub fn duplicate_block_issues(document: &Value) -> Vec<Issue> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut path = PathStack::new();
    let mut issues = Vec::new();
    walk_duplicate_ids(document, &mut path, &mut seen, &mut issues);
    issues
}

fn walk_duplicate_ids<'a>(
    node: &'a Value,
    path: &mut PathStack,
    seen: &mut HashSet<&'a str>,
    issues: &mut Vec<Issue>,
) {
    let Some(obj) = node.as_object() else {
        return;
    };
    if let Some(id) = obj.get("id").and_then(Value::as_str)
        && !seen.insert(id)
    {
        issues.push(Issue::new(
            path.render(),
            "duplicate_block_id",
            format!("duplicate block id '{id}'"),
        ));
    }
    let Some(content) = obj.get("content").and_then(Value::as_array) else {
        return;
    };
    for (index, child) in content.iter().enumerate() {
        path.push_content_index(index);
        walk_duplicate_ids(child, path, seen, issues);
        path.pop();
    }
}
