import type { Node as ProseMirrorNode, Schema } from "@tiptap/pm/model";
import type { EditorState, Transaction } from "@tiptap/pm/state";
import { kdocToTiptap, type KDocDocument } from "@jacktea/kdoc-tiptap";
import { prosemirrorToYXmlFragment, ySyncPluginKey } from "y-prosemirror";
import type * as Y from "yjs";

export type YSyncMapping = Map<
  Y.AbstractType<unknown>,
  ProseMirrorNode | ProseMirrorNode[]
>;

export interface YSyncStateSnapshot {
  doc?: Y.Doc;
  type?: Y.XmlFragment;
  binding?: {
    mapping?: YSyncMapping;
    isDestroyed?: boolean;
  };
}

/**
 * Read the typed `ySyncPluginKey` state snapshot for the given editor state.
 */
export function getYSyncState(
  state: EditorState,
): YSyncStateSnapshot | undefined {
  return ySyncPluginKey.getState(state) as YSyncStateSnapshot | undefined;
}

/**
 * Read the live Yjs-to-ProseMirror binding mapping from `ySyncPluginKey` state.
 */
export function getYSyncBindingMapping(
  state: EditorState,
): YSyncMapping | undefined {
  return getYSyncState(state)?.binding?.mapping;
}

export const KDOC_COLLAB_SEED_ORIGIN = Symbol("kdoc-collab-seed");
export const KDOC_COLLAB_SYSTEM_ORIGIN = Symbol("kdoc-collab-system");

/**
 * Valid KDoc Block ID syntax (shared with @jacktea/kdoc-tiptap and @jacktea/kdoc-editor).
 */
export const KDOC_BLOCK_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$/;

/**
 * Seed an empty Y.XmlFragment from a KDoc V1 document.
 * Strictly idempotent: if the fragment already contains any nodes (e.g. a
 * reconnecting client receiving remote state), nothing is overwritten.
 */
export function seedKdocYFragment(
  doc: Y.Doc,
  fragment: Y.XmlFragment,
  kdocDoc: KDocDocument,
  schema: Schema,
): boolean {
  if (fragment.length > 0) {
    return false;
  }
  const converted = kdocToTiptap(kdocDoc);
  if (!converted.ok) {
    const first = converted.issues[0];
    throw new Error(
      `Cannot seed collaborative fragment with invalid KDoc document: ${first?.path ?? ""} [${first?.code ?? "invalid"}] ${first?.message ?? "validation failed"}`,
    );
  }
  const pmDoc = schema.nodeFromJSON(converted.value);
  doc.transact((tr) => {
    tr.meta.set("addToHistory", false);
    prosemirrorToYXmlFragment(pmDoc, fragment);
  }, KDOC_COLLAB_SEED_ORIGIN);
  return true;
}

/**
 * Inspect `ySyncPluginKey` metadata to identify Yjs-originated sync
 * transactions (remote updates, initial render, or Yjs undo/redo replays).
 */
export function isYjsRemoteTransaction(tr: Transaction): boolean {
  const meta = tr.getMeta(ySyncPluginKey) as
    { isChangeOrigin?: boolean } | undefined;
  return meta?.isChangeOrigin === true;
}

/**
 * Distinguish Yjs undo/redo replay transactions from ordinary remote updates.
 */
export function isYjsUndoRedoTransaction(tr: Transaction): boolean {
  const meta = tr.getMeta(ySyncPluginKey) as
    { isChangeOrigin?: boolean; isUndoRedoOperation?: boolean } | undefined;
  return meta?.isChangeOrigin === true && meta?.isUndoRedoOperation === true;
}

/**
 * Deterministic 32-bit FNV-1a hash encoded in base36 for unbound fallback Block IDs.
 */
export function fnv1aBase36(input: string): string {
  let hash = 0x811c9dc5;
  for (let i = 0; i < input.length; i += 1) {
    hash ^= input.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(36);
}
