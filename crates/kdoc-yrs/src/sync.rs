//! `y-sync` wire-protocol session wrapper over `yrs::Doc`, combining
//! authoritative permission enforcement, atomic block patching (AI Agent / MCP),
//! and live `kdoc-core` index/RAG chunk extraction in a single process.

use kdoc_core::{
    BlockPatchOp, BlockPermissionConfig, ChunkOptions, DocumentChunk, ExtractOptions,
    ExtractedIndex, PatchResult, ValidatePermissionOptions, chunk_document,
    extract_index_with_options,
};
use serde_json::Value;
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::sync::{Message, SyncMessage};
use yrs::{Doc, ReadTxn, Transact};

use crate::YrsError;
use crate::codec::{
    encode_state_as_update_v1, new_kdoc_doc, read_kdoc_from_fragment, seed_kdoc_fragment,
};
use crate::schema::DEFAULT_FRAGMENT_NAME;
#[cfg(not(feature = "markdown"))]
use crate::server::apply_block_ops_to_doc;
use crate::server::{
    AuthorizedUpdateResult, RemoteUpdateOptions, apply_remote_update_authorized,
};

/// Result of handling one incoming binary `y-sync` message from a peer.
#[derive(Debug, Clone)]
pub struct SyncStepOutcome {
    /// Reply message to send back to the originating peer (e.g. `SyncStep2`).
    pub reply_message: Option<Vec<u8>>,
    /// Framed `y-sync` `Update` message to broadcast to all other peers.
    pub broadcast_message: Option<Vec<u8>>,
    /// Details of an accepted and validated CRDT mutation.
    pub authorized: Option<AuthorizedUpdateResult>,
    /// Encoded `Awareness` update forwarded unchanged when received.
    pub awareness_update: Option<Vec<u8>>,
}

/// Result of applying atomic block ops (e.g. AI Agent / MCP) onto a live session.
#[derive(Debug, Clone)]
pub struct BlockOpsBroadcast {
    pub patch_result: PatchResult,
    pub diff_v1: Vec<u8>,
    /// Framed `y-sync` `Message::Sync(SyncMessage::Update(diff_v1))` ready to broadcast.
    pub sync_update_message: Vec<u8>,
}

/// Single-document authoritative collaborative session wrapping `yrs::Doc`.
pub struct CollabSession {
    doc: Doc,
    fragment_name: String,
    self_heal: bool,
}

impl CollabSession {
    /// Creates an empty session backed by a fresh `yrs::Doc`.
    pub fn new(client_id: Option<u64>, fragment_name: impl Into<String>) -> Self {
        Self {
            doc: new_kdoc_doc(client_id),
            fragment_name: fragment_name.into(),
            self_heal: true,
        }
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
        Ok(Self {
            doc,
            fragment_name: name,
            self_heal: true,
        })
    }

    /// Creates a session using the default `"kdoc"` fragment name.
    pub fn from_kdoc_default(doc_json: &Value, client_id: Option<u64>) -> Result<Self, YrsError> {
        Self::from_kdoc(doc_json, client_id, DEFAULT_FRAGMENT_NAME)
    }

    /// Controls whether deterministic CRDT self-healing runs on incoming updates.
    pub fn set_self_heal(&mut self, enabled: bool) {
        self.self_heal = enabled;
    }

    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    pub fn fragment_name(&self) -> &str {
        &self.fragment_name
    }

    /// Encodes a `y-sync` `SyncStep1` message announcing the server's state vector.
    pub fn encode_sync_step1(&self) -> Vec<u8> {
        let sv = self.doc.transact().state_vector();
        Message::Sync(SyncMessage::SyncStep1(sv)).encode_v1()
    }

    /// Encodes the complete authoritative Yjs v1 document state.
    pub fn encode_state_v1(&self) -> Vec<u8> {
        encode_state_as_update_v1(&self.doc)
    }

    /// Reads and validates the current canonical KDoc V1 snapshot.
    pub fn snapshot_kdoc(&self) -> Result<Value, YrsError> {
        read_kdoc_from_fragment(&self.doc, &self.fragment_name)
    }

    /// Handles one incoming binary `y-sync` (`y-protocols/sync` v1) message.
    ///
    /// - `SyncStep1`: replies with `SyncStep2` containing missing state.
    /// - `SyncStep2` / `Update`: validates and enforces fail-closed block permissions
    ///   via [`apply_remote_update_authorized`] before mutating the authoritative doc.
    /// - `Awareness`: passes encoded awareness bytes through in `awareness_update`.
    pub fn handle_sync_message(
        &self,
        msg_bytes: &[u8],
        permission_config: Option<&BlockPermissionConfig>,
        permission_opts: &ValidatePermissionOptions<'_>,
    ) -> Result<SyncStepOutcome, YrsError> {
        let msg = Message::decode_v1(msg_bytes)
            .map_err(|e| YrsError::WireDecode(format!("y-sync decode failed: {e}")))?;

        match msg {
            Message::Sync(SyncMessage::SyncStep1(remote_sv)) => {
                let diff = self.doc.transact().encode_state_as_update_v1(&remote_sv);
                let reply = Message::Sync(SyncMessage::SyncStep2(diff)).encode_v1();
                Ok(SyncStepOutcome {
                    reply_message: Some(reply),
                    broadcast_message: None,
                    authorized: None,
                    awareness_update: None,
                })
            }
            Message::Sync(SyncMessage::SyncStep2(update))
            | Message::Sync(SyncMessage::Update(update)) => {
                let opts = RemoteUpdateOptions {
                    fragment_name: &self.fragment_name,
                    self_heal: self.self_heal,
                    permission_config,
                    permission_opts: ValidatePermissionOptions {
                        session_created_root_ids: permission_opts.session_created_root_ids.clone(),
                        resolver: permission_opts.resolver,
                        structure_validator: permission_opts.structure_validator,
                    },
                };
                let authorized = apply_remote_update_authorized(&self.doc, &update, &opts)?;
                let broadcast =
                    Message::Sync(SyncMessage::Update(authorized.applied_diff_v1.clone()))
                        .encode_v1();
                Ok(SyncStepOutcome {
                    reply_message: None,
                    broadcast_message: Some(broadcast),
                    authorized: Some(authorized),
                    awareness_update: None,
                })
            }
            Message::Awareness(update) => Ok(SyncStepOutcome {
                reply_message: None,
                broadcast_message: None,
                authorized: None,
                awareness_update: Some(update.encode_v1()),
            }),
            Message::AwarenessQuery | Message::Auth(_) | Message::Custom(_, _) => {
                Ok(SyncStepOutcome {
                    reply_message: None,
                    broadcast_message: None,
                    authorized: None,
                    awareness_update: None,
                })
            }
        }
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

    /// Applies atomic block patch operations directly onto the authoritative doc
    /// and returns a framed `y-sync` `Update` message ready to stream to clients.
    ///
    /// When the `markdown` feature is enabled, ops containing `markdown` are parsed
    /// via `kdoc_markdown::parse_blocks`.
    pub fn apply_block_ops(&self, ops: &[BlockPatchOp]) -> Result<BlockOpsBroadcast, YrsError> {
        #[cfg(feature = "markdown")]
        let (patch_result, diff_v1) =
            crate::server::apply_block_ops_with_markdown_to_doc(&self.doc, &self.fragment_name, ops)?;
        #[cfg(not(feature = "markdown"))]
        let (patch_result, diff_v1) = apply_block_ops_to_doc(&self.doc, &self.fragment_name, ops)?;

        let sync_update_message = Message::Sync(SyncMessage::Update(diff_v1.clone())).encode_v1();
        Ok(BlockOpsBroadcast {
            patch_result,
            diff_v1,
            sync_update_message,
        })
    }
}
