use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::Value;

use crate::document_links::inspect_document_links;
use crate::document_refs::document_ref_issues;
use crate::error::{Issue, SchemaError, ValidationResult, Verdict};
use crate::formal_schema_resource;
use crate::json_util::sort_issues;
use crate::nesting::nesting_issues;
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
        let mut structural = self.compiled.validate(document);
        if !structural.is_empty() {
            sort_issues(&mut structural);
            return ValidationResult {
                verdict: Verdict::Invalid,
                issues: structural,
            };
        }
        let (_, link_issues) = inspect_document_links(document);
        let mut semantic = duplicate_block_issues(document);
        semantic.extend(link_issues);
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

    /// Runs structural validation and, only when it passes, all semantic layers
    /// (duplicate block IDs, document links, `documentRef.blockId`, nesting rules).
    pub fn validate(&self, document: &Value) -> ValidationResult {
        let mut structural = self.compiled.validate(document);
        if !structural.is_empty() {
            sort_issues(&mut structural);
            return ValidationResult {
                verdict: Verdict::Invalid,
                issues: structural,
            };
        }
        let (_, link_issues) = inspect_document_links(document);
        let mut semantic = duplicate_block_issues(document);
        semantic.extend(link_issues);
        semantic.extend(document_ref_issues(document));
        semantic.extend(nesting_issues(document));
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

/// Reports every repeat occurrence of a block `id` with its exact JSON Pointer.
pub fn duplicate_block_issues(document: &Value) -> Vec<Issue> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut issues = Vec::new();
    walk_duplicate_ids(document, "", &mut seen, &mut issues);
    issues
}

fn walk_duplicate_ids<'a>(
    node: &'a Value,
    path: &str,
    seen: &mut HashSet<&'a str>,
    issues: &mut Vec<Issue>,
) {
    let Some(obj) = node.as_object() else {
        return;
    };
    if let Some(id) = obj.get("id").and_then(Value::as_str) {
        if !seen.insert(id) {
            issues.push(Issue::new(
                path,
                "duplicate_block_id",
                format!("duplicate block id '{id}'"),
            ));
        }
    }
    let Some(content) = obj.get("content").and_then(Value::as_array) else {
        return;
    };
    for (index, child) in content.iter().enumerate() {
        let child_path = format!("{path}/content/{index}");
        walk_duplicate_ids(child, &child_path, seen, issues);
    }
}
