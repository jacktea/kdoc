//! `y-sync` wire-protocol session wrapper over `yrs::Doc`, combining
//! serialized concurrency, authoritative permission enforcement, fast-path updates,
//! awareness lifecycle, incremental block patching (AI Agent / MCP), snapshot
//! recovery/compaction, and live `kdoc-core` index/RAG chunk extraction.

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use kdoc_core::{
    BlockPatchOp, BlockPermissionConfig, ChunkOptions, DocumentChunk, ExtractOptions,
    ExtractedIndex, ValidatePermissionOptions, chunk_document, extract_index_with_options,
};
use serde_json::Value;
use yrs::sync::{Awareness, Clock, Message, SyncMessage, Timestamp};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{ClientID, Doc, ReadTxn, Transact, Update};

use crate::YrsError;
use crate::codec::{
    MAX_JS_SAFE_CLIENT_ID, apply_update_v1, encode_state_as_update_v1, new_kdoc_doc,
    read_kdoc_from_fragment_with_limits, seed_kdoc_fragment, validate_allowed_roots,
};
use crate::repair::{SelfHealReport, self_heal_fragment_checked, self_heal_fragment_in_txn};
use crate::schema::DEFAULT_FRAGMENT_NAME;
use crate::server::{
    AuthorizedUpdateResult, BlockOpsApplyParams, FastUpdateResult, RemoteUpdateOptions,
    UpdateLimits, ValidationMode, apply_block_ops_with_base, apply_remote_update_authorized,
    apply_remote_update_fast, apply_remote_updates_batch_authorized, compact_doc,
};

#[derive(Debug, Default)]
struct MonotonicClock(AtomicU64);

impl Clock for MonotonicClock {
    fn now(&self) -> Timestamp {
        self.0.fetch_add(1, Ordering::Relaxed) + 1
    }
}

/// Result of handling one incoming binary `y-sync` message from a peer.
#[derive(Debug, Clone)]
pub struct SyncStepOutcome {
    /// Reply message to send back to the originating peer (e.g. `SyncStep2`,
    /// server self-heal `Update`, or `AwarenessQuery` snapshot).
    pub reply_message: Option<Vec<u8>>,
    /// Framed `y-sync` `Update` or `Awareness` message to broadcast to all other peers.
    pub broadcast_message: Option<Vec<u8>>,
    /// Details of an accepted and strictly validated CRDT mutation.
    pub authorized: Option<AuthorizedUpdateResult>,
    /// Framed `y-sync` `Message::Awareness(...)` update when an awareness frame was processed.
    pub awareness_update: Option<Vec<u8>>,
    /// Details of an accepted fast-path CRDT mutation.
    pub fast_update: Option<FastUpdateResult>,
}

/// Result of applying atomic block ops (e.g. AI Agent / MCP) onto a live session.
#[derive(Debug, Clone)]
pub struct BlockOpsBroadcast {
    pub patch_result: kdoc_core::PatchResult,
    pub diff_v1: Vec<u8>,
    /// Framed `y-sync` `Message::Sync(SyncMessage::Update(diff_v1))` ready to broadcast.
    pub sync_update_message: Vec<u8>,
}

/// Summary returned by [`CollabSession::compact`].
#[derive(Debug, Clone)]
pub struct CompactReport {
    pub epoch: u64,
    pub before_bytes: usize,
    pub after_bytes: usize,
    pub snapshot_v1: Vec<u8>,
}

struct SessionInner {
    doc: Doc,
    cached_kdoc: Option<Value>,
    self_heal: bool,
    validation_mode: ValidationMode,
    limits: UpdateLimits,
    epoch: u64,
}

/// Thread-safe, single-document authoritative collaborative session wrapping `yrs::Doc`.
pub struct CollabSession {
    inner: Mutex<SessionInner>,
    fragment_name: String,
    awareness: Awareness,
}

impl CollabSession {
    fn from_inner(doc: Doc, fragment_name: String, cached_kdoc: Option<Value>, self_heal: bool, limits: UpdateLimits) -> Self {
        let awareness = Awareness::with_clock(doc.clone(), MonotonicClock::default());
        Self {
            inner: Mutex::new(SessionInner {
                doc,
                cached_kdoc,
                self_heal,
                validation_mode: ValidationMode::Strict,
                limits,
                epoch: 0,
            }),
            fragment_name,
            awareness,
        }
    }

    fn lock_inner(&self) -> std::sync::MutexGuard<'_, SessionInner> {
        self.inner.lock().expect("collab session lock poisoned")
    }

    /// Creates an empty session backed by a fresh `yrs::Doc`.
    pub fn new(client_id: Option<u64>, fragment_name: impl Into<String>) -> Self {
        let doc = new_kdoc_doc(client_id);
        Self::from_inner(doc, fragment_name.into(), None, true, UpdateLimits::default())
    }

    /// Creates a session seeded from a valid KDoc V1 document JSON value.
    pub fn from_kdoc(
        doc_json: &Value,
        client_id: Option<u64>,
        fragment_name: impl Into<String>,
    ) -> Result<Self, YrsError> {
        let name = fragment_name.into();
        let doc = new_kdoc_doc(client_id);
        seed_kdoc_fragment(&doc, &name, doc_json)?;
        Ok(Self::from_inner(
            doc,
            name,
            Some(doc_json.clone()),
            true,
            UpdateLimits::default(),
        ))
    }

    /// Creates a session using the default `"kdoc"` fragment name.
    pub fn from_kdoc_default(doc_json: &Value, client_id: Option<u64>) -> Result<Self, YrsError> {
        Self::from_kdoc(doc_json, client_id, DEFAULT_FRAGMENT_NAME)
    }

    /// Restores a session from a persisted Yjs v1 state snapshot, enforcing size,
    /// root-allowlist, optional self-healing, and full KDoc V1 validation.
    pub fn from_state_v1(
        state_v1: &[u8],
        client_id: Option<u64>,
        fragment_name: impl Into<String>,
        limits: UpdateLimits,
        self_heal: bool,
    ) -> Result<Self, YrsError> {
        if state_v1.len() > limits.max_update_bytes {
            return Err(YrsError::LimitExceeded(format!(
                "Yjs state snapshot size {} bytes exceeds limit {} bytes",
                state_v1.len(),
                limits.max_update_bytes
            )));
        }
        if let Some(id) = client_id
            && id > MAX_JS_SAFE_CLIENT_ID
        {
            return Err(YrsError::Encoding(format!(
                "Session client_id {id} exceeds JS safe integer limit {MAX_JS_SAFE_CLIENT_ID}"
            )));
        }
        let name = fragment_name.into();
        let doc = new_kdoc_doc(client_id);
        apply_update_v1(&doc, state_v1)?;
        validate_allowed_roots(&doc.transact(), &name)?;
        if self_heal {
            self_heal_fragment_checked(&doc, &name, limits.codec, None)?;
        }
        let cached = read_kdoc_from_fragment_with_limits(&doc, &name, limits.codec)?;
        Ok(Self::from_inner(doc, name, Some(cached), self_heal, limits))
    }

    /// Controls whether deterministic CRDT self-healing runs on incoming updates.
    pub fn set_self_heal(&self, enabled: bool) {
        self.lock_inner().self_heal = enabled;
    }

    /// Configures `Strict` (candidate replay) vs `FastPath` (zero-clone when no block permissions apply).
    pub fn set_validation_mode(&self, mode: ValidationMode) {
        self.lock_inner().validation_mode = mode;
    }

    /// Updates byte-size, traversal, and pending-buffer limits for this session.
    pub fn set_limits(&self, limits: UpdateLimits) {
        self.lock_inner().limits = limits;
    }

    /// Returns the current compaction epoch counter (incremented by [`Self::compact`]).
    pub fn epoch(&self) -> u64 {
        self.lock_inner().epoch
    }

    /// Returns an `Arc`-backed handle to the current underlying `yrs::Doc`.
    pub fn doc_handle(&self) -> Doc {
        self.lock_inner().doc.clone()
    }

    pub fn fragment_name(&self) -> String {
        self.fragment_name.clone()
    }

    /// Encodes a `y-sync` `SyncStep1` message announcing the server's state vector.
    pub fn encode_sync_step1(&self) -> Vec<u8> {
        let inner = self.lock_inner();
        let sv = inner.doc.transact().state_vector();
        Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1()
    }

    /// Encodes a full `y-sync` `SyncStep2` snapshot for resetting a desynced peer.
    pub fn encode_full_resync_step2(&self) -> Vec<u8> {
        let inner = self.lock_inner();
        let full = encode_state_as_update_v1(&inner.doc);
        Message::Sync(SyncMessage::SyncStep2(full)).encode_v1()
    }

    /// Encodes the complete authoritative Yjs v1 document state.
    pub fn encode_state_v1(&self) -> Vec<u8> {
        let inner = self.lock_inner();
        encode_state_as_update_v1(&inner.doc)
    }

    /// Reads and validates the current canonical KDoc V1 snapshot (reusing cache when clean).
    pub fn snapshot_kdoc(&self) -> Result<Value, YrsError> {
        let mut inner = self.lock_inner();
        if let Some(cached) = inner.cached_kdoc.as_ref() {
            return Ok(cached.clone());
        }
        let doc_json =
            read_kdoc_from_fragment_with_limits(&inner.doc, &self.fragment_name, inner.limits.codec)?;
        inner.cached_kdoc = Some(doc_json.clone());
        Ok(doc_json)
    }

    /// Runs explicit root-allowlist check, optional self-healing, and full KDoc V1 validation
    /// on the live authoritative doc (useful as a checkpoint after `FastPath` edits).
    pub fn validate_and_heal(&self) -> Result<AuthorizedUpdateResult, YrsError> {
        let mut inner = self.lock_inner();
        validate_allowed_roots(&inner.doc.transact(), &self.fragment_name)?;
        let (heal_report, heal_diff_v1) = if inner.self_heal {
            let client_id = inner.doc.client_id().get();
            let mut txn = inner.doc.transact_mut();
            let report = self_heal_fragment_in_txn(
                &mut txn,
                &self.fragment_name,
                client_id,
                inner.limits.codec,
                None,
            )?;
            let raw = txn.encode_update_v1();
            let diff = if raw == Update::EMPTY_V1 {
                Vec::new()
            } else {
                raw
            };
            (report, diff)
        } else {
            (SelfHealReport::default(), Vec::new())
        };
        let validated = read_kdoc_from_fragment_with_limits(
            &inner.doc,
            &self.fragment_name,
            inner.limits.codec,
        )?;
        inner.cached_kdoc = Some(validated.clone());
        Ok(AuthorizedUpdateResult {
            doc_json: validated,
            heal_report,
            applied_diff_v1: heal_diff_v1.clone(),
            heal_diff_v1,
        })
    }

    /// Compacts the live session document into a fresh `yrs::Doc` without tombstones,
    /// increments `epoch`, and returns the new snapshot bytes and size metrics.
    pub fn compact(&self, new_client_id: Option<u64>) -> Result<CompactReport, YrsError> {
        let mut inner = self.lock_inner();
        let before_bytes = encode_state_as_update_v1(&inner.doc).len();
        let (fresh, snapshot_json) =
            compact_doc(&inner.doc, &self.fragment_name, new_client_id, inner.limits.codec)?;
        let snapshot_v1 = encode_state_as_update_v1(&fresh);
        let after_bytes = snapshot_v1.len();
        inner.doc = fresh;
        inner.cached_kdoc = Some(snapshot_json);
        inner.epoch = inner.epoch.saturating_add(1);
        Ok(CompactReport {
            epoch: inner.epoch,
            before_bytes,
            after_bytes,
            snapshot_v1,
        })
    }

    /// Removes disconnected awareness client IDs and returns a framed `y-sync`
    /// `Message::Awareness` removal update if any active clients were cleared.
    pub fn remove_awareness_clients(&self, client_ids: &[u64]) -> Option<Vec<u8>> {
        let active: HashSet<ClientID> = self
            .awareness
            .update()
            .map(|u| u.clients.into_keys().collect())
            .unwrap_or_default();
        let mut removed = Vec::new();
        for &cid in client_ids {
            let client_id = ClientID::new(cid);
            if active.contains(&client_id) {
                self.awareness.remove_state(client_id);
                removed.push(client_id);
            }
        }
        if removed.is_empty() {
            return None;
        }
        let update = self.awareness.update_with_clients(removed).ok()?;
        Some(Message::Awareness(update).encode_v1())
    }

    /// Handles one incoming binary `y-sync` (`y-protocols/sync` v1) message.
    pub fn handle_sync_message(
        &self,
        msg_bytes: &[u8],
        permission_config: Option<&BlockPermissionConfig>,
        permission_opts: &ValidatePermissionOptions<'_>,
    ) -> Result<SyncStepOutcome, YrsError> {
        self.handle_sync_message_for_client(msg_bytes, None, permission_config, permission_opts)
    }

    /// Handles one incoming binary `y-sync` message, optionally enforcing that incoming
    /// `Awareness` updates only claim `expected_client_id`.
    pub fn handle_sync_message_for_client(
        &self,
        msg_bytes: &[u8],
        expected_client_id: Option<u64>,
        permission_config: Option<&BlockPermissionConfig>,
        permission_opts: &ValidatePermissionOptions<'_>,
    ) -> Result<SyncStepOutcome, YrsError> {
        let msg = Message::decode_v1(msg_bytes)
            .map_err(|e| YrsError::WireDecode(format!("y-sync decode failed: {e}")))?;

        match msg {
            Message::Sync(SyncMessage::SyncStep1(remote_sv)) => {
                let inner = self.lock_inner();
                let diff = inner.doc.transact().encode_state_as_update_v1(&remote_sv);
                let reply = Message::Sync(SyncMessage::SyncStep2(diff)).encode_v1();
                Ok(SyncStepOutcome {
                    reply_message: Some(reply),
                    broadcast_message: None,
                    authorized: None,
                    awareness_update: None,
                    fast_update: None,
                })
            }
            Message::Sync(SyncMessage::SyncStep2(update))
            | Message::Sync(SyncMessage::Update(update)) => {
                let mut inner = self.lock_inner();
                if inner.validation_mode == ValidationMode::FastPath && permission_config.is_none()
                {
                    let fast = apply_remote_update_fast(
                        &inner.doc,
                        &self.fragment_name,
                        &update,
                        inner.self_heal,
                        &inner.limits,
                    )?;
                    if !fast.applied_diff_v1.is_empty() {
                        inner.cached_kdoc = None;
                    }
                    let reply_message = if fast.heal_diff_v1.is_empty() {
                        None
                    } else {
                        Some(Message::Sync(SyncMessage::Update(fast.heal_diff_v1.clone())).encode_v1())
                    };
                    let broadcast_message = if fast.applied_diff_v1.is_empty() {
                        None
                    } else {
                        Some(
                            Message::Sync(SyncMessage::Update(fast.applied_diff_v1.clone()))
                                .encode_v1(),
                        )
                    };
                    Ok(SyncStepOutcome {
                        reply_message,
                        broadcast_message,
                        authorized: None,
                        awareness_update: None,
                        fast_update: Some(fast),
                    })
                } else {
                    let opts = RemoteUpdateOptions {
                        fragment_name: &self.fragment_name,
                        self_heal: inner.self_heal,
                        permission_config,
                        permission_opts: ValidatePermissionOptions {
                            session_created_root_ids: permission_opts
                                .session_created_root_ids
                                .clone(),
                            resolver: permission_opts.resolver,
                            structure_validator: permission_opts.structure_validator,
                        },
                        limits: inner.limits,
                        cached_base_doc: inner.cached_kdoc.as_ref(),
                    };
                    let authorized = apply_remote_update_authorized(&inner.doc, &update, &opts)?;
                    inner.cached_kdoc = Some(authorized.doc_json.clone());
                    let reply_message = if authorized.heal_diff_v1.is_empty() {
                        None
                    } else {
                        Some(
                            Message::Sync(SyncMessage::Update(authorized.heal_diff_v1.clone()))
                                .encode_v1(),
                        )
                    };
                    let broadcast_message = if authorized.applied_diff_v1.is_empty() {
                        None
                    } else {
                        Some(
                            Message::Sync(SyncMessage::Update(authorized.applied_diff_v1.clone()))
                                .encode_v1(),
                        )
                    };
                    Ok(SyncStepOutcome {
                        reply_message,
                        broadcast_message,
                        authorized: Some(authorized),
                        awareness_update: None,
                        fast_update: None,
                    })
                }
            }
            Message::Awareness(update) => {
                if let Some(expected) = expected_client_id {
                    let expected_id = ClientID::new(expected);
                    for cid in update.clients.keys() {
                        if *cid != expected_id {
                            return Err(YrsError::Encoding(format!(
                                "awareness client_id mismatch: expected {expected}, got {}",
                                cid.get()
                            )));
                        }
                    }
                }
                self.awareness
                    .apply_update(update.clone())
                    .map_err(|e| YrsError::WireDecode(format!("awareness apply failed: {e}")))?;
                let framed = Message::Awareness(update).encode_v1();
                Ok(SyncStepOutcome {
                    reply_message: None,
                    broadcast_message: Some(framed.clone()),
                    authorized: None,
                    awareness_update: Some(framed),
                    fast_update: None,
                })
            }
            Message::AwarenessQuery => {
                let reply_message = self.awareness.update().ok().and_then(|aw| {
                    if aw.clients.is_empty() {
                        None
                    } else {
                        Some(Message::Awareness(aw).encode_v1())
                    }
                });
                Ok(SyncStepOutcome {
                    reply_message,
                    broadcast_message: None,
                    authorized: None,
                    awareness_update: None,
                    fast_update: None,
                })
            }
            Message::Auth(_) | Message::Custom(_, _) => Ok(SyncStepOutcome {
                reply_message: None,
                broadcast_message: None,
                authorized: None,
                awareness_update: None,
                fast_update: None,
            }),
        }
    }

    /// Merges multiple incoming raw Yjs v1 update frames and applies them atomically
    /// under strict authorization and validation.
    pub fn apply_remote_updates_batch(
        &self,
        updates_v1: &[&[u8]],
        permission_config: Option<&BlockPermissionConfig>,
        permission_opts: &ValidatePermissionOptions<'_>,
    ) -> Result<SyncStepOutcome, YrsError> {
        let mut inner = self.lock_inner();
        let opts = RemoteUpdateOptions {
            fragment_name: &self.fragment_name,
            self_heal: inner.self_heal,
            permission_config,
            permission_opts: ValidatePermissionOptions {
                session_created_root_ids: permission_opts.session_created_root_ids.clone(),
                resolver: permission_opts.resolver,
                structure_validator: permission_opts.structure_validator,
            },
            limits: inner.limits,
            cached_base_doc: inner.cached_kdoc.as_ref(),
        };
        let authorized = apply_remote_updates_batch_authorized(&inner.doc, updates_v1, &opts)?;
        inner.cached_kdoc = Some(authorized.doc_json.clone());
        let reply_message = if authorized.heal_diff_v1.is_empty() {
            None
        } else {
            Some(
                Message::Sync(SyncMessage::Update(authorized.heal_diff_v1.clone())).encode_v1(),
            )
        };
        let broadcast_message = if authorized.applied_diff_v1.is_empty() {
            None
        } else {
            Some(
                Message::Sync(SyncMessage::Update(authorized.applied_diff_v1.clone())).encode_v1(),
            )
        };
        Ok(SyncStepOutcome {
            reply_message,
            broadcast_message,
            authorized: Some(authorized),
            awareness_update: None,
            fast_update: None,
        })
    }

    /// Extracts a live retrieval & outline index from the current collaborative doc.
    pub fn extract_index(&self, opts: &ExtractOptions) -> Result<ExtractedIndex, YrsError> {
        let kdoc = self.snapshot_kdoc()?;
        Ok(extract_index_with_options(&kdoc, opts))
    }

    /// Produces structure-aware RAG chunks from the current collaborative doc.
    pub fn chunk_document(&self, opts: &ChunkOptions<'_>) -> Result<Vec<DocumentChunk>, YrsError> {
        let kdoc = self.snapshot_kdoc()?;
        Ok(chunk_document(&kdoc, opts))
    }

    /// Applies atomic block patch operations incrementally onto the authoritative doc
    /// and returns a framed `y-sync` `Update` message ready to stream to clients.
    pub fn apply_block_ops(&self, ops: &[BlockPatchOp]) -> Result<BlockOpsBroadcast, YrsError> {
        self.apply_block_ops_authorized(ops, None, &ValidatePermissionOptions::default())
    }

    /// Applies atomic block patch operations incrementally onto the authoritative doc
    /// while enforcing optional Fail-Closed block permissions.
    ///
    /// When the `markdown` feature is enabled, ops containing `markdown` are parsed
    /// via `kdoc_markdown::parse_blocks`.
    pub fn apply_block_ops_authorized(
        &self,
        ops: &[BlockPatchOp],
        permission_config: Option<&BlockPermissionConfig>,
        permission_opts: &ValidatePermissionOptions<'_>,
    ) -> Result<BlockOpsBroadcast, YrsError> {
        let mut inner = self.lock_inner();
        let use_markdown = cfg!(feature = "markdown");
        let (patch_result, diff_v1) = apply_block_ops_with_base(
            &inner.doc,
            ops,
            &BlockOpsApplyParams {
                fragment_name: &self.fragment_name,
                base_doc: inner.cached_kdoc.as_ref(),
                limits: inner.limits.codec,
                permission_config,
                permission_opts,
                use_markdown,
            },
        )?;
        inner.cached_kdoc = Some(patch_result.doc.clone());
        let sync_update_message = Message::Sync(SyncMessage::Update(diff_v1.clone())).encode_v1();
        Ok(BlockOpsBroadcast {
            patch_result,
            diff_v1,
            sync_update_message,
        })
    }
}
