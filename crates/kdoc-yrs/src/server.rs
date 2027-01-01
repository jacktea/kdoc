//! Server-side authoritative CRDT update gate, fast path, batch validation,
//! compaction, and incremental block-patch bridge.

use kdoc_core::{
    BlockPatchOp, BlockPermissionConfig, PatchResult, ValidatePermissionOptions,
    apply_block_ops_without_markdown, validate_block_permission_changes_prevalidated,
};
use serde_json::Value;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{Doc, ReadTxn, StateVector, Transact, Update, WriteTxn, merge_updates_v1};

use crate::YrsError;
use crate::codec::{
    CodecLimits, MAX_JS_SAFE_CLIENT_ID, apply_update_v1, encode_state_as_update_v1, new_kdoc_doc,
    patch_kdoc_fragment_in_txn, read_kdoc_from_fragment_with_limits, seed_kdoc_fragment,
    validate_allowed_roots,
};
use crate::repair::{SelfHealReport, self_heal_fragment_checked, self_heal_fragment_in_txn};
use crate::schema::DEFAULT_FRAGMENT_NAME;

/// Input byte size, traversal, and out-of-order pending-buffer limits enforced by the server gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpdateLimits {
    pub max_update_bytes: usize,
    pub codec: CodecLimits,
    pub allow_pending_updates: bool,
    pub max_pending_bytes: usize,
}

impl Default for UpdateLimits {
    fn default() -> Self {
        Self {
            max_update_bytes: 4 * 1024 * 1024,
            codec: CodecLimits::default(),
            allow_pending_updates: false,
            max_pending_bytes: 256 * 1024,
        }
    }
}

/// Server-side validation mode for incoming CRDT updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValidationMode {
    /// Full isolated candidate replay, schema validation, and optional permission gate.
    #[default]
    Strict,
    /// Lightweight zero-clone path when no block-level `BlockPermissionConfig` is active.
    /// Automatically falls back to `Strict` whenever `permission_config` is `Some`.
    FastPath,
}

/// Configuration for [`apply_remote_update_authorized`].
pub struct RemoteUpdateOptions<'a> {
    pub fragment_name: &'a str,
    pub self_heal: bool,
    pub permission_config: Option<&'a BlockPermissionConfig>,
    pub permission_opts: ValidatePermissionOptions<'a>,
    pub limits: UpdateLimits,
    /// Optional already-validated KDoc snapshot of the authoritative doc to avoid re-reading
    /// and re-validating `base_doc` when enforcing block permissions.
    pub cached_base_doc: Option<&'a Value>,
}

impl Default for RemoteUpdateOptions<'_> {
    fn default() -> Self {
        Self {
            fragment_name: DEFAULT_FRAGMENT_NAME,
            self_heal: true,
            permission_config: None,
            permission_opts: ValidatePermissionOptions::default(),
            limits: UpdateLimits::default(),
            cached_base_doc: None,
        }
    }
}

/// Result returned when an incoming CRDT update passes validation and permission checks.
#[derive(Debug, Clone)]
pub struct AuthorizedUpdateResult {
    pub doc_json: Value,
    pub heal_report: SelfHealReport,
    /// Transaction-scoped Yjs v1 update covering the applied remote update plus any self-healing.
    /// Empty when the incoming update was redundant/empty.
    pub applied_diff_v1: Vec<u8>,
    /// Transaction-scoped Yjs v1 update containing only server-generated self-healing mutations.
    /// Send back to the originating peer so it converges with server repairs.
    pub heal_diff_v1: Vec<u8>,
}

/// Result returned by [`apply_remote_update_fast`].
#[derive(Debug, Clone)]
pub struct FastUpdateResult {
    pub heal_report: SelfHealReport,
    /// Transaction-scoped Yjs v1 update covering the applied remote update plus any self-healing.
    /// Empty when the incoming update was redundant/empty.
    pub applied_diff_v1: Vec<u8>,
    /// Transaction-scoped Yjs v1 update containing only server-generated self-healing mutations.
    pub heal_diff_v1: Vec<u8>,
}

fn check_update_size(bytes: &[u8], limits: &UpdateLimits) -> Result<(), YrsError> {
    if bytes.len() > limits.max_update_bytes {
        return Err(YrsError::LimitExceeded(format!(
            "Yjs update size {} bytes exceeds limit {} bytes",
            bytes.len(),
            limits.max_update_bytes
        )));
    }
    Ok(())
}

fn is_redundant_update(decoded: &Update, current_sv: &StateVector) -> bool {
    if decoded.is_empty() {
        return true;
    }
    if !decoded.delete_set().is_empty() {
        return false;
    }
    for (client, ranges) in decoded.insertions(true).iter() {
        let known = current_sv.get(client);
        if ranges.iter().any(|r| r.end > known) {
            return false;
        }
    }
    true
}

fn has_client_clock_gap(decoded: &Update, current_sv: &StateVector) -> bool {
    decoded
        .state_vector_lower()
        .iter()
        .any(|(client, &min_clock)| min_clock > current_sv.get(client))
}

pub(crate) fn check_pending_limits(
    txn: &impl ReadTxn,
    limits: &UpdateLimits,
) -> Result<(), YrsError> {
    let store = txn.store();
    let pending_update = store.pending_update();
    let pending_ds = store.pending_ds().filter(|ds| !ds.is_empty());

    if pending_update.is_none() && pending_ds.is_none() {
        return Ok(());
    }
    if !limits.allow_pending_updates {
        return Err(YrsError::PendingUpdateRejected(
            "Out-of-order update missing predecessor blocks".to_string(),
        ));
    }

    let pending_bytes = pending_update.map_or(0, |p| p.update.encode_v1().len())
        + pending_ds.map_or(0, |ds| ds.encode_v1().len());
    if pending_bytes > limits.max_pending_bytes {
        return Err(YrsError::LimitExceeded(format!(
            "Pending update buffer size {pending_bytes} bytes exceeds limit {} bytes",
            limits.max_pending_bytes
        )));
    }
    Ok(())
}

fn non_empty_txn_update_v1(txn: &yrs::TransactionMut<'_>) -> Vec<u8> {
    let bytes = txn.encode_update_v1();
    if bytes == Update::EMPTY_V1 {
        Vec::new()
    } else {
        bytes
    }
}

fn merge_non_empty_updates(a: &[u8], b: &[u8]) -> Result<Vec<u8>, YrsError> {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ok(Vec::new()),
        (false, true) => Ok(a.to_vec()),
        (true, false) => Ok(b.to_vec()),
        (false, false) => merge_updates_v1([a, b])
            .map_err(|e| YrsError::WireDecode(format!("merge updates: {e}"))),
    }
}

/// Applies a remote Yjs v1 update to an isolated candidate copy, enforces pending-buffer,
/// root-allowlist, and traversal limits, optionally runs deterministic CRDT self-healing,
/// validates KDoc V1 schema/semantics once per document state, and enforces Fail-Closed
/// `kdoc_core::validate_block_permission_changes_prevalidated`.
///
/// The authoritative `doc` is mutated ONLY after every check passes, and the returned
/// diffs are transaction-scoped (never including the entire historical DeleteSet).
pub fn apply_remote_update_authorized(
    doc: &Doc,
    update_v1: &[u8],
    opts: &RemoteUpdateOptions<'_>,
) -> Result<AuthorizedUpdateResult, YrsError> {
    check_update_size(update_v1, &opts.limits)?;
    let decoded = Update::decode_v1(update_v1)
        .map_err(|e| YrsError::WireDecode(format!("update v1: {e}")))?;

    let base_sv = doc.transact().state_vector();
    if is_redundant_update(&decoded, &base_sv) {
        let doc_json = match opts.cached_base_doc {
            Some(cached) => cached.clone(),
            None => read_kdoc_from_fragment_with_limits(doc, opts.fragment_name, opts.limits.codec)?,
        };
        return Ok(AuthorizedUpdateResult {
            doc_json,
            heal_report: SelfHealReport::default(),
            applied_diff_v1: Vec::new(),
            heal_diff_v1: Vec::new(),
        });
    }

    let owned_base_doc = if opts.permission_config.is_some() && opts.cached_base_doc.is_none() {
        Some(read_kdoc_from_fragment_with_limits(
            doc,
            opts.fragment_name,
            opts.limits.codec,
        )?)
    } else {
        None
    };
    let base_doc_ref = opts.cached_base_doc.or(owned_base_doc.as_ref());

    // Isolate incoming update on a candidate replica with identical client ID so
    // any self-healing coordinates match the authoritative document deterministically.
    let candidate = new_kdoc_doc(Some(doc.client_id().get()));
    let snapshot = encode_state_as_update_v1(doc);
    apply_update_v1(&candidate, &snapshot)?;
    candidate
        .transact_mut()
        .apply_update(decoded)
        .map_err(|e| YrsError::WireDecode(format!("apply update: {e}")))?;

    {
        let cand_txn = candidate.transact();
        check_pending_limits(&cand_txn, &opts.limits)?;
        validate_allowed_roots(&cand_txn, opts.fragment_name)?;
    }

    let heal_report = if opts.self_heal {
        self_heal_fragment_checked(&candidate, opts.fragment_name, opts.limits.codec, Some(&base_sv))?
    } else {
        SelfHealReport::default()
    };

    let next_doc =
        read_kdoc_from_fragment_with_limits(&candidate, opts.fragment_name, opts.limits.codec)?;

    if let (Some(cfg), Some(base)) = (opts.permission_config, base_doc_ref) {
        let perm_res = validate_block_permission_changes_prevalidated(
            base,
            &next_doc,
            cfg,
            &opts.permission_opts,
        );
        if !perm_res.ok {
            return Err(YrsError::PermissionDenied(perm_res.violations));
        }
    }

    let commit_decoded = Update::decode_v1(update_v1)
        .map_err(|e| YrsError::WireDecode(format!("update v1: {e}")))?;
    let remote_diff_v1 = {
        let mut txn = doc.transact_mut();
        txn.apply_update(commit_decoded)
            .map_err(|e| YrsError::WireDecode(format!("apply update: {e}")))?;
        non_empty_txn_update_v1(&txn)
    };

    let (applied_heal, heal_diff_v1) = if opts.self_heal {
        let client_id = doc.client_id().get();
        let mut txn = doc.transact_mut();
        let report = self_heal_fragment_in_txn(
            &mut txn,
            opts.fragment_name,
            client_id,
            opts.limits.codec,
            Some(&base_sv),
        )?;
        let hdiff = non_empty_txn_update_v1(&txn);
        (report, hdiff)
    } else {
        (heal_report, Vec::new())
    };

    let applied_diff_v1 = merge_non_empty_updates(&remote_diff_v1, &heal_diff_v1)?;

    Ok(AuthorizedUpdateResult {
        doc_json: next_doc,
        heal_report: applied_heal,
        applied_diff_v1,
        heal_diff_v1,
    })
}

/// Merges multiple incoming Yjs v1 frames into a single update and validates them as
/// one atomic batch via [`apply_remote_update_authorized`].
pub fn apply_remote_updates_batch_authorized(
    doc: &Doc,
    updates_v1: &[&[u8]],
    opts: &RemoteUpdateOptions<'_>,
) -> Result<AuthorizedUpdateResult, YrsError> {
    let mut total_bytes = 0usize;
    let mut non_empty: Vec<&[u8]> = Vec::with_capacity(updates_v1.len());
    for &frame in updates_v1 {
        check_update_size(frame, &opts.limits)?;
        total_bytes = total_bytes.saturating_add(frame.len());
        if total_bytes > opts.limits.max_update_bytes {
            return Err(YrsError::LimitExceeded(format!(
                "Batched Yjs updates size {total_bytes} bytes exceeds limit {} bytes",
                opts.limits.max_update_bytes
            )));
        }
        if !frame.is_empty() {
            non_empty.push(frame);
        }
    }

    if non_empty.is_empty() {
        return apply_remote_update_authorized(doc, Update::EMPTY_V1, opts);
    }
    if non_empty.len() == 1 {
        return apply_remote_update_authorized(doc, non_empty[0], opts);
    }

    let merged = merge_updates_v1(non_empty)
        .map_err(|e| YrsError::WireDecode(format!("merge batch updates: {e}")))?;
    apply_remote_update_authorized(doc, &merged, opts)
}

/// Applies a remote Yjs v1 update directly to `doc` without cloning the full document
/// or running full JSON schema validation. Intended for rooms with document-level
/// authorization only (no per-block `BlockPermissionConfig`).
///
/// Rejects oversized payloads and client clock gaps before mutating `doc`, then verifies
/// root allowlist and pending-buffer limits, optionally runs self-healing, and returns
/// transaction-scoped incremental diffs.
pub fn apply_remote_update_fast(
    doc: &Doc,
    fragment_name: &str,
    update_v1: &[u8],
    self_heal: bool,
    limits: &UpdateLimits,
) -> Result<FastUpdateResult, YrsError> {
    check_update_size(update_v1, limits)?;
    let decoded = Update::decode_v1(update_v1)
        .map_err(|e| YrsError::WireDecode(format!("update v1: {e}")))?;

    let base_sv = doc.transact().state_vector();
    if is_redundant_update(&decoded, &base_sv) {
        return Ok(FastUpdateResult {
            heal_report: SelfHealReport::default(),
            applied_diff_v1: Vec::new(),
            heal_diff_v1: Vec::new(),
        });
    }

    if !limits.allow_pending_updates && has_client_clock_gap(&decoded, &base_sv) {
        return Err(YrsError::PendingUpdateRejected(
            "Out-of-order update has missing predecessor client clock".to_string(),
        ));
    }

    let remote_diff_v1 = {
        let mut txn = doc.transact_mut();
        txn.apply_update(decoded)
            .map_err(|e| YrsError::WireDecode(format!("apply update: {e}")))?;
        validate_allowed_roots(&txn, fragment_name)?;
        check_pending_limits(&txn, limits)?;
        non_empty_txn_update_v1(&txn)
    };

    let (heal_report, heal_diff_v1) = if self_heal {
        let client_id = doc.client_id().get();
        let mut txn = doc.transact_mut();
        let report = self_heal_fragment_in_txn(
            &mut txn,
            fragment_name,
            client_id,
            limits.codec,
            Some(&base_sv),
        )?;
        let hdiff = non_empty_txn_update_v1(&txn);
        (report, hdiff)
    } else {
        (SelfHealReport::default(), Vec::new())
    };

    let applied_diff_v1 = merge_non_empty_updates(&remote_diff_v1, &heal_diff_v1)?;

    Ok(FastUpdateResult {
        heal_report,
        applied_diff_v1,
        heal_diff_v1,
    })
}

pub(crate) struct BlockOpsApplyParams<'a> {
    pub fragment_name: &'a str,
    pub base_doc: Option<&'a Value>,
    pub limits: CodecLimits,
    pub permission_config: Option<&'a BlockPermissionConfig>,
    pub permission_opts: &'a ValidatePermissionOptions<'a>,
    pub use_markdown: bool,
}

pub(crate) fn apply_block_ops_with_base(
    doc: &Doc,
    ops: &[BlockPatchOp],
    params: &BlockOpsApplyParams<'_>,
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    let owned_current;
    let current = match params.base_doc {
        Some(cached) => cached,
        None => {
            owned_current =
                read_kdoc_from_fragment_with_limits(doc, params.fragment_name, params.limits)?;
            &owned_current
        }
    };

    let patch_res = if params.use_markdown {
        #[cfg(feature = "markdown")]
        {
            kdoc_core::apply_block_ops(
                current,
                ops,
                Some(|md: &str| kdoc_markdown::parse_blocks(md).map_err(|e| e.to_string())),
            )?
        }
        #[cfg(not(feature = "markdown"))]
        {
            apply_block_ops_without_markdown(current, ops)?
        }
    } else {
        apply_block_ops_without_markdown(current, ops)?
    };

    if let Some(cfg) = params.permission_config {
        let perm_res = validate_block_permission_changes_prevalidated(
            current,
            &patch_res.doc,
            cfg,
            params.permission_opts,
        );
        if !perm_res.ok {
            return Err(YrsError::PermissionDenied(perm_res.violations));
        }
    }

    let client_id = doc.client_id();
    let diff_v1 = {
        let mut txn = doc.transact_mut();
        let fragment = txn.get_or_insert_xml_fragment(params.fragment_name);
        patch_kdoc_fragment_in_txn(&mut txn, &fragment, &patch_res.doc, client_id)?;
        non_empty_txn_update_v1(&txn)
    };

    Ok((patch_res, diff_v1))
}

/// Applies atomic `kdoc_core` block patch operations incrementally onto a collaborative
/// `yrs::Doc`, returning the validated `PatchResult` and transaction-scoped Yjs v1 diff.
pub fn apply_block_ops_to_doc(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    let default_perm_opts = ValidatePermissionOptions::default();
    apply_block_ops_with_base(
        doc,
        ops,
        &BlockOpsApplyParams {
            fragment_name,
            base_doc: None,
            limits: CodecLimits::default(),
            permission_config: None,
            permission_opts: &default_perm_opts,
            use_markdown: false,
        },
    )
}

/// Applies atomic `kdoc_core` block patch operations incrementally onto `doc` while
/// enforcing optional Fail-Closed block permissions.
pub fn apply_block_ops_authorized(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
    permission_config: Option<&BlockPermissionConfig>,
    permission_opts: &ValidatePermissionOptions<'_>,
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    apply_block_ops_with_base(
        doc,
        ops,
        &BlockOpsApplyParams {
            fragment_name,
            base_doc: None,
            limits: CodecLimits::default(),
            permission_config,
            permission_opts,
            use_markdown: false,
        },
    )
}

/// Applies atomic `kdoc_core` block patch operations (including Markdown payloads)
/// incrementally onto a collaborative `yrs::Doc`, returning the validated `PatchResult`
/// and transaction-scoped Yjs v1 diff.
#[cfg(feature = "markdown")]
pub fn apply_block_ops_with_markdown_to_doc(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    let default_perm_opts = ValidatePermissionOptions::default();
    apply_block_ops_with_base(
        doc,
        ops,
        &BlockOpsApplyParams {
            fragment_name,
            base_doc: None,
            limits: CodecLimits::default(),
            permission_config: None,
            permission_opts: &default_perm_opts,
            use_markdown: true,
        },
    )
}

/// Applies atomic `kdoc_core` block patch operations (including Markdown payloads)
/// incrementally onto `doc` while enforcing optional Fail-Closed block permissions.
#[cfg(feature = "markdown")]
pub fn apply_block_ops_with_markdown_authorized(
    doc: &Doc,
    fragment_name: &str,
    ops: &[BlockPatchOp],
    permission_config: Option<&BlockPermissionConfig>,
    permission_opts: &ValidatePermissionOptions<'_>,
) -> Result<(PatchResult, Vec<u8>), YrsError> {
    apply_block_ops_with_base(
        doc,
        ops,
        &BlockOpsApplyParams {
            fragment_name,
            base_doc: None,
            limits: CodecLimits::default(),
            permission_config,
            permission_opts,
            use_markdown: true,
        },
    )
}

/// Compacts a collaborative `yrs::Doc` into a fresh `Doc` with a distinct JS-safe
/// client ID, stripping accumulated CRDT tombstones and history while preserving the
/// validated KDoc V1 snapshot.
pub fn compact_doc(
    doc: &Doc,
    fragment_name: &str,
    new_client_id: Option<u64>,
    limits: CodecLimits,
) -> Result<(Doc, Value), YrsError> {
    let old_id = doc.client_id().get();
    let snapshot = read_kdoc_from_fragment_with_limits(doc, fragment_name, limits)?;
    let fresh = match new_client_id {
        Some(id) => {
            if id == old_id {
                return Err(YrsError::Encoding(format!(
                    "Compaction client_id {id} must differ from previous client_id {old_id}"
                )));
            }
            if id > MAX_JS_SAFE_CLIENT_ID {
                return Err(YrsError::Encoding(format!(
                    "Compaction client_id {id} exceeds JS safe integer limit {MAX_JS_SAFE_CLIENT_ID}"
                )));
            }
            new_kdoc_doc(Some(id))
        }
        None => loop {
            let candidate = new_kdoc_doc(None);
            if candidate.client_id().get() != old_id {
                break candidate;
            }
        },
    };
    seed_kdoc_fragment(&fresh, fragment_name, &snapshot)?;
    Ok((fresh, snapshot))
}
