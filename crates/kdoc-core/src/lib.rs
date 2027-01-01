//! Zero-IO, WASM-compatible Rust core engine for KDoc V1/V1.x validation,
//! migration, block patching, index extraction, and RAG chunking.

use std::sync::OnceLock;

use serde_json::Value;

pub mod chunk;
pub mod document_links;
pub mod document_refs;
pub mod error;
pub mod extract;
pub mod json_util;
pub mod migration;
pub mod nesting;
pub mod patch;
pub mod permissions;
pub mod schema;
pub mod validator;

#[cfg(not(target_arch = "wasm32"))]
pub mod matrix;

pub use chunk::{ChunkOptions, DocumentChunk, chunk_document, estimate_tokens};
pub use document_links::{DocumentLink, inspect_document_links};
pub use document_refs::document_ref_issues;
pub use error::{Issue, SchemaError, ValidationResult, Verdict};
pub use extract::{
    DocumentLinkRef, DrawingRef, ExtractOptions, ExtractedBlock, ExtractedIndex, HeadingItem,
    extract_index, extract_index_with_options,
};
pub use json_util::{compare_paths, escape_token, sort_issues, unescape_token};
pub use migration::{CURRENT_VERSION, MigrationResult, MigrationStatus, Migrator};
pub use nesting::{MAX_STRUCTURAL_NESTING_DEPTH, is_structural_container, nesting_issues};
pub use patch::{
    BlockPatchOp, BlockPatchOpType, PatchError, PatchErrorCode, PatchResult, apply_block_ops,
    apply_block_ops_without_markdown,
};
pub use permissions::{
    BlockPermissionBits, BlockPermissionConfig, BlockPermissionContext, BlockPermissionOverride,
    BlockPermissionPatch, BlockPermissionPreset, BlockPermissionResolver, DocumentRootPermission,
    EDITABLE_PERMISSION, NewBlockPolicy, PermissionValidationResult, PermissionViolation,
    READONLY_PERMISSION, ResolveOptions, StructureValidatorFn, StructureViolation,
    VIOLATION_DELETE_FORBIDDEN, VIOLATION_EDIT_FORBIDDEN, VIOLATION_INSERT_AFTER_FORBIDDEN,
    VIOLATION_INSERT_BEFORE_FORBIDDEN, VIOLATION_INSERT_CHILD_FORBIDDEN, VIOLATION_MOVE_FORBIDDEN,
    ValidatePermissionOptions, canonical_self_signature, resolve_block_permissions,
    validate_block_permission_changes, validate_block_permission_changes_prevalidated,
};
pub use validator::{Validator, duplicate_block_issues};

/// Canonical JSON Schema resource ID for KDoc V1/V1.x.
pub const FORMAL_SCHEMA_ID: &str = "https://github.com/jacktea/DocFabric/kdoc/v1/schema.json";

/// Embedded formal KDoc JSON Schema source read directly from `schema/kdoc/schema.json`.
pub const FORMAL_SCHEMA_JSON: &str = include_str!("../../../schema/kdoc/schema.json");

/// Parsed singleton KDoc JSON Schema resource for downstream `$ref` registries.
pub fn formal_schema_resource() -> &'static Value {
    static RESOURCE: OnceLock<Value> = OnceLock::new();
    RESOURCE.get_or_init(|| {
        serde_json::from_str(FORMAL_SCHEMA_JSON).expect("embedded schema/kdoc/schema.json is valid")
    })
}
