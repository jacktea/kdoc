//! Server-side authoritative CRDT update gate and atomic block-patch bridge.

use kdoc_core::{
    BlockPatchOp, BlockPermissionConfig, PatchResult, ValidatePermissionOptions,
    apply_block_ops_without_markdown, validate_block_permission_changes,
};
use serde_json::Value;
use yrs::Doc;

use crate::YrsError;
use crate::codec::{
    apply_update_v1, encode_diff_v1, encode_state_as_update_v1, encode_state_vector, new_kdoc_doc,
    read_kdoc_from_fragment, write_kdoc_to_fragment,
};
use crate::repair::{SelfHealReport, self_heal_fragment};
use crate::schema::DEFAULT_FRAGMENT_NAME;

/// Configuration for [`apply_remote_update_authorized`].
pub struct RemoteUpdateOptions<'a> {
    pub fragment_name: &'a str,
    pub self_heal: bool,
    pub permission_config: Option<&'a BlockPermissionConfig>,
    pub permission_opts: ValidatePermissionOptions<'a>,
}

impl Default for RemoteUpdateOptions<'_> {
    fn default() -> Self {
        Self {
            fragment_name: DEFAULT_FRAGMENT_NAME,
            self_heal: true,
            permission_config: None,
            permission_opts: ValidatePermissionOptions::default(),
        }
    }
}

/// Result returned when an incoming CRDT update passes validation and permission checks.
#[derive(Debug, Clone)]
pub struct AuthorizedUpdateResult {
    pub doc_json: Value,
    pub heal_report: SelfHealReport,
    /// Differential Yjs v1 update covering the applied remote update plus any self-healing.
    pub applied_diff_v1: Vec<u8>,
}

/// Applies a remote Yjs v1 update to an isolated candidate copy, optionally runs
/// deterministic CRDT self-healing, validates KDoc V1 schema/semantics, and enforces
/// Fail-Closed `kdoc_core::validate_block_permission_changes`.
///
/// The authoritative `doc` is mutated ONLY after every check passes.
pub fn apply_remote_update_authorized(
    doc: &Doc,
    update_v1: &[u8],
    opts: &RemoteUpdateOptions<'_>,
) -> Result<AuthorizedUpdateResult, YrsError> {
    let base_doc = if opts.permission_config.is_some() {
        Some(read_kdoc_from_fragment(doc, opts.fragment_name)?)
    } else {
        None
    };

    // Isolate incoming update on a candidate replica with identical client ID so
    // any self-healing coordinates match the authoritative document deterministically.
    let candidate = new_kdoc_doc(Some(doc.client_id().get()));
    let snapshot = encode_state_as_update_v1(doc);
    apply_update_v1(&candidate, &snapshot)?;
    apply_update_v1(&candidate, update_v1)?;

    let heal_report = if opts.self_heal {
        self_heal_fragment(&candidate, opts.fragment_name)
    } else {
        SelfHealReport::default()
    };

    let next_doc = read_kdoc_from_fragment(&candidate, opts.fragment_name)?;

    if let (Some(cfg), Some(base)) = (opts.permission_config, base_doc.as_ref()) {
        let perm_res =
            validate_block_permission_changes(base, &next_doc, cfg, &opts.permission_opts);
        if !perm_res.ok {
            return Err(YrsError::PermissionDenied(perm_res.violations));
        }
    }

    let before_sv = encode_state_vector(doc);
    apply_update_v1(doc, update_v1)?;
    let applied_heal = if opts.self_heal {
        self_heal_fragment(doc, opts.fragment_name)
    } else {
        heal_report
    };
    let applied_diff_v1 = encode_diff_v1(doc, &before_sv)?;

    Ok(AuthorizedUpdateResult {
        doc_json: next_doc,
        heal_report: applied_heal,
        applied_diff_v1,
    })
}

/// Applies atomic `kdoc_core` block patch operations directly onto a collaborative `yrs::Doc`,
/// returning the validated `PatchResult` and the Yjs v1 diff update to broadcast to peers.
pub fn apply_block_ops_to_doc(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    let current = read_kdoc_from_fragment(doc, fragment_name)?;
    let patch_res = apply_block_ops_without_markdown(&current, ops)?;
    let before_sv = encode_state_vector(doc);
    write_kdoc_to_fragment(doc, fragment_name, &patch_res.doc)?;
    let diff_v1 = encode_diff_v1(doc, &before_sv)?;
    Ok((patch_res, diff_v1))
}

/// Applies atomic `kdoc_core` block patch operations (including Markdown payloads)
/// directly onto a collaborative `yrs::Doc`, returning the validated `PatchResult`
/// and the Yjs v1 diff update to broadcast to peers.
#[cfg(feature = "markdown")]
pub fn apply_block_ops_with_markdown_to_doc(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    let current = read_kdoc_from_fragment(doc, fragment_name)?;
    let patch_res = kdoc_core::apply_block_ops(
        &current,
        ops,
        Some(|md: &str| kdoc_markdown::parse_blocks(md).map_err(|e| e.to_string())),
    )?;
    let before_sv = encode_state_vector(doc);
    write_kdoc_to_fragment(doc, fragment_name, &patch_res.doc)?;
    let diff_v1 = encode_diff_v1(doc, &before_sv)?;
    Ok((patch_res, diff_v1))
}
