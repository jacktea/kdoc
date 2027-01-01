//! Yjs v13 / `y-prosemirror@1.3.7` wire-compatible KDoc V1 codec, deterministic
//! CRDT self-healing, and fail-closed server-side permission gate.
//!
//! Zero `std::fs`, zero `SystemTime::now()`, WASM-compatible.

pub mod codec;
pub mod repair;
pub mod schema;
pub mod server;
pub mod sync;

use std::fmt;

use kdoc_core::{Issue, PatchError, PermissionViolation};

pub use codec::{
    CodecLimits, MAX_JS_SAFE_CLIENT_ID, any_to_json, apply_update_v1, encode_diff_v1,
    encode_state_as_update_v1, encode_state_vector, json_to_any, new_kdoc_doc,
    patch_kdoc_fragment, read_kdoc_from_fragment, read_kdoc_from_fragment_with_limits,
    read_raw_kdoc_from_fragment, read_raw_kdoc_from_fragment_with_limits, seed_kdoc_fragment,
    validate_allowed_roots, write_kdoc_to_fragment,
};
pub use repair::{
    SelfHealReport, fnv1a_base36_utf16, heal_illegal_nesting, heal_illegal_nesting_in_txn,
    repair_block_ids, repair_block_ids_in_txn, repair_empty_containers,
    repair_empty_containers_in_txn, self_heal_fragment, self_heal_fragment_checked,
    self_heal_fragment_in_txn,
};
pub use schema::{
    DEFAULT_FRAGMENT_NAME, NodeSpec, is_attrless_mark, is_container_item, is_inline_atom,
    is_known_mark, is_non_empty_container, is_structural_container, is_valid_block_id,
    is_wrapper_container, kdoc_type_to_yxml_tag, node_spec, strip_mark_hash_suffix,
    yxml_tag_to_kdoc_type,
};
pub use server::{
    AuthorizedUpdateResult, FastUpdateResult, RemoteUpdateOptions, UpdateLimits, ValidationMode,
    apply_block_ops_authorized, apply_block_ops_to_doc, apply_remote_update_authorized,
    apply_remote_update_fast, apply_remote_updates_batch_authorized, compact_doc,
};
#[cfg(feature = "markdown")]
pub use server::{apply_block_ops_with_markdown_authorized, apply_block_ops_with_markdown_to_doc};
pub use sync::{BlockOpsBroadcast, CollabSession, CompactReport, SyncStepOutcome};

/// Errors produced by `kdoc-yrs` codec, validation, patching, and permission gates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YrsError {
    /// Document failed KDoc V1 formal schema or semantic validation.
    InvalidKdoc(Vec<Issue>),
    /// Incoming CRDT update violated one or more authoritative block permissions.
    PermissionDenied(Vec<PermissionViolation>),
    /// Atomic block patch operation failed.
    Patch(Box<PatchError>),
    /// Failed to decode a Yjs v1 update or state vector payload.
    WireDecode(String),
    /// Structural encoding/decoding mismatch on a Y.XmlFragment node or attribute.
    Encoding(String),
    /// Input byte size, XML nesting depth, node count, or pending buffer exceeded limits.
    LimitExceeded(String),
    /// Remote update arrived out of causal order with missing predecessor clocks
    /// while pending-update buffering is disabled.
    PendingUpdateRejected(String),
}

impl fmt::Display for YrsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKdoc(issues) => {
                let first = issues
                    .first()
                    .map(|i| format!("{} [{}] {}", i.path, i.code, i.message))
                    .unwrap_or_else(|| "validation failed".to_string());
                write!(f, "invalid kdoc document ({} issues): {first}", issues.len())
            }
            Self::PermissionDenied(violations) => {
                let first = violations
                    .first()
                    .map(|v| format!("{} [{}] {}", v.path, v.code, v.message))
                    .unwrap_or_else(|| "permission denied".to_string());
                write!(
                    f,
                    "remote update denied ({} violations): {first}",
                    violations.len()
                )
            }
            Self::Patch(err) => write!(f, "{err}"),
            Self::WireDecode(msg) => write!(f, "yjs wire decode error: {msg}"),
            Self::Encoding(msg) => write!(f, "kdoc-yrs encoding error: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "kdoc-yrs limit exceeded: {msg}"),
            Self::PendingUpdateRejected(msg) => {
                write!(f, "kdoc-yrs pending update rejected: {msg}")
            }
        }
    }
}

impl std::error::Error for YrsError {}

impl From<PatchError> for YrsError {
    fn from(err: PatchError) -> Self {
        Self::Patch(Box::new(err))
    }
}
