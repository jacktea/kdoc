import type { Schema } from "@tiptap/pm/model";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";
import type { KdocExternalExtensionConfig } from "@jacktea/kdoc-editor/core";
import type { Awareness } from "y-protocols/awareness";
import type * as Y from "yjs";

export interface KdocCollabUser {
  id: string;
  name: string;
  color: string;
}

export type KdocCollabConnectionStatus =
  "connected" | "connecting" | "disconnected";

export interface KdocCollabTransport {
  readonly status: KdocCollabConnectionStatus;
  connect(): void;
  disconnect(): void;
  destroy(): void;
  onStatusChange(
    listener: (status: KdocCollabConnectionStatus) => void,
  ): () => void;
}

export interface KdocCollabPeerState {
  clientId: number;
  user: KdocCollabUser;
  activeBlockId: string | null;
}

export type KdocCollabPermissionAuditAction =
  "edit" | "delete" | "move" | "insert_child";

export interface KdocCollabPermissionAuditEvent {
  action: KdocCollabPermissionAuditAction;
  blockId: string;
  blockType: string;
  origin: "remote";
  reason: string;
  timestamp: number;
}

export interface KdocCollabOptions {
  /** Shared Y.Doc instance; a new Y.Doc is created if omitted. */
  doc?: Y.Doc;
  /** Root Y.XmlFragment field name inside Y.Doc (defaults to "kdoc"). */
  fragmentName?: string;
  /** Existing Awareness instance bound to doc; created if omitted. */
  awareness?: Awareness;
  /** Local collaborator identity broadcasted via Awareness. */
  user: KdocCollabUser;
  /** Optional transport adapter factory bound to the created doc & awareness. */
  transport?: KdocCollabTransport;
  /** Local Block Permission policy for remote-update audit events. */
  blockPermissions?: BlockPermissionConfig;
  /** Invoked when a remote CRDT transaction mutates a locally protected block. */
  onRemotePermissionViolation?: (event: KdocCollabPermissionAuditEvent) => void;
  /** Optional callback triggered whenever deterministic blockId repair runs. */
  onBlockIdRepaired?: (repairedIds: readonly string[]) => void;
  /** Optional callback triggered whenever collaborative invariant healing runs. */
  onInvariantHealed?: (events: readonly string[]) => void;
  /** Disable registering UndoManager keyboard shortcuts (defaults to false, letting kdoc-editor bind Mod-z/Mod-Shift-z/Mod-y). */
  bindHistoryShortcuts?: boolean;
}

export interface KdocCollabBinding {
  readonly externalExtensions: KdocExternalExtensionConfig;
  readonly doc: Y.Doc;
  readonly fragment: Y.XmlFragment;
  readonly awareness: Awareness;
  readonly undoManager: Y.UndoManager;
  seedIfEmpty(kdocDoc: KDocDocument, schema: Schema): boolean;
  setLocalUser(user: KdocCollabUser): void;
  setLocalActiveBlock(blockId: string | null): void;
  subscribePresence(
    listener: (peers: KdocCollabPeerState[]) => void,
  ): () => void;
  destroy(): void;
}
