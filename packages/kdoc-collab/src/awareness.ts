import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import { Plugin, type EditorState } from "@tiptap/pm/state";
import { Decoration, DecorationSet, type EditorView } from "@tiptap/pm/view";
import type { Awareness } from "y-protocols/awareness";
import {
  relativePositionToAbsolutePosition,
  yCursorPlugin,
} from "y-prosemirror";
import * as Y from "yjs";
import { getYSyncState } from "./docCodec.ts";
import { getSharedPluginKey } from "./pluginKeyRegistry.ts";
import type { KdocCollabPeerState, KdocCollabUser } from "./types.ts";

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;
const DEFAULT_PEER_COLOR = "#1a5e48";
const FOCUS_REFRESH_META = "kdocCollabBlockFocusRefresh";

export const collabBlockFocusPluginKey = getSharedPluginKey<DecorationSet>(
  "kdocCollabBlockFocus",
);

function normalizePeerColor(raw: unknown): string {
  return typeof raw === "string" && HEX_COLOR_RE.test(raw)
    ? raw
    : DEFAULT_PEER_COLOR;
}

function normalizePeerUser(raw: unknown, clientId: number): KdocCollabUser {
  const rec =
    raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  return {
    id: typeof rec.id === "string" && rec.id ? rec.id : `client-${clientId}`,
    name:
      typeof rec.name === "string" && rec.name ? rec.name : `Peer ${clientId}`,
    color: normalizePeerColor(rec.color),
  };
}

function resolveActiveBlockIdFromState(state: EditorState): string | null {
  const { $from } = state.selection;
  for (let depth = $from.depth; depth >= 1; depth -= 1) {
    const node = $from.node(depth);
    if (node.isBlock && typeof node.attrs?.id === "string" && node.attrs.id) {
      return node.attrs.id;
    }
  }
  return null;
}

function findBlockById(
  doc: ProseMirrorNode,
  targetId: string,
): { pos: number; node: ProseMirrorNode } | null {
  let found: { pos: number; node: ProseMirrorNode } | null = null;
  doc.descendants((node, pos) => {
    if (found) return false;
    if (node.isBlock && node.attrs?.id === targetId) {
      found = { pos, node };
      return false;
    }
    return true;
  });
  return found;
}

function resolvePeerBlock(
  state: EditorState,
  aw: Record<string, unknown>,
): { pos: number; node: ProseMirrorNode } | null {
  if (typeof aw.activeBlockId === "string" && aw.activeBlockId) {
    const byId = findBlockById(state.doc, aw.activeBlockId);
    if (byId) return byId;
  }
  const cursor = aw.cursor as { head?: unknown } | undefined;
  const syncState = getYSyncState(state);
  if (
    cursor?.head &&
    syncState?.doc &&
    syncState?.type &&
    syncState?.binding?.mapping
  ) {
    try {
      const rel = Y.createRelativePositionFromJSON(cursor.head);
      const abs = relativePositionToAbsolutePosition(
        syncState.doc,
        syncState.type,
        rel,
        syncState.binding.mapping,
      );
      if (typeof abs === "number") {
        const clamped = Math.max(0, Math.min(abs, state.doc.content.size));
        const $pos = state.doc.resolve(clamped);
        for (let d = $pos.depth; d >= 1; d -= 1) {
          const node = $pos.node(d);
          if (node.isBlock) {
            return { pos: $pos.before(d), node };
          }
        }
      }
    } catch {
      // Ignore stale cursor positions from un-synced states.
    }
  }
  return null;
}

function buildBlockFocusDecorations(
  state: EditorState,
  awareness: Awareness,
): DecorationSet {
  const decos: Decoration[] = [];
  const localClientId = awareness.clientID;

  awareness.getStates().forEach((rawState, clientId) => {
    if (clientId === localClientId) return;
    if (!rawState || typeof rawState !== "object") return;
    const aw = rawState as Record<string, unknown>;
    const target = resolvePeerBlock(state, aw);
    if (!target) return;
    const user = normalizePeerUser(aw.user, clientId);
    decos.push(
      Decoration.node(target.pos, target.pos + target.node.nodeSize, {
        class: "kdoc-collab-block-focused",
        "data-kdoc-collab-peer": user.name,
        "data-kdoc-collab-peer-id": user.id,
        style: `--kdoc-collab-peer-color: ${user.color};`,
      }),
    );
  });

  return decos.length > 0
    ? DecorationSet.create(state.doc, decos)
    : DecorationSet.empty;
}

/**
 * Accessible remote caret and selection overlay built on `yCursorPlugin`.
 */
export function createCollabCursorPlugin(awareness: Awareness): Plugin {
  const inner = yCursorPlugin(awareness, {
    cursorBuilder: (rawUser) => {
      const user = normalizePeerUser(rawUser, 0);
      const cursor = document.createElement("span");
      cursor.className = "kdoc-collab-cursor";
      cursor.setAttribute("aria-hidden", "true");
      cursor.style.setProperty("--kdoc-collab-peer-color", user.color);
      cursor.style.borderColor = user.color;

      const label = document.createElement("span");
      label.className = "kdoc-collab-cursor-label";
      label.style.backgroundColor = user.color;
      label.textContent = user.name;

      cursor.appendChild(document.createTextNode("\u2060"));
      cursor.appendChild(label);
      cursor.appendChild(document.createTextNode("\u2060"));
      return cursor;
    },
    selectionBuilder: (rawUser) => {
      const user = normalizePeerUser(rawUser, 0);
      return {
        class: "kdoc-collab-selection",
        style: `--kdoc-collab-peer-color: ${user.color}; background-color: ${user.color}38;`,
      };
    },
  });
  // Guard y-prosemirror@1.3.7's deferred `updateMetas` timeout from dispatching
  // into a destroyed EditorView (it checks `!syncState.binding.isDestroyed`).
  const origView = inner.spec.view;
  if (origView) {
    inner.spec.view = (editorView: EditorView) => {
      const handle = origView(editorView);
      const origDestroy = handle.destroy;
      handle.destroy = () => {
        const syncState = getYSyncState(editorView.state) as
          | {
              binding?: {
                isDestroyed?: boolean;
                prosemirrorView?: EditorView | null;
              };
            }
          | undefined;
        if (
          syncState?.binding &&
          (!syncState.binding.prosemirrorView ||
            syncState.binding.prosemirrorView === editorView)
        ) {
          syncState.binding.isDestroyed = true;
        }
        origDestroy?.();
      };
      return handle;
    };
  }
  return inner;
}

/**
 * Tracks each remote peer's active block via Awareness and applies a node
 * decoration exposing `--kdoc-collab-peer-color` and `data-kdoc-collab-peer`.
 */
export function createCollabBlockFocusPlugin(awareness: Awareness): Plugin {
  return new Plugin<DecorationSet>({
    key: collabBlockFocusPluginKey,
    state: {
      init(_config, state) {
        return buildBlockFocusDecorations(state, awareness);
      },
      apply(tr, value, _oldState, newState) {
        if (tr.docChanged || tr.getMeta(FOCUS_REFRESH_META)) {
          return buildBlockFocusDecorations(newState, awareness);
        }
        return value;
      },
    },
    props: {
      decorations(state) {
        return collabBlockFocusPluginKey.getState(state) ?? DecorationSet.empty;
      },
    },
    view(editorView) {
      let lastLocalBlockId: string | null = null;
      const syncLocalBlockId = () => {
        const blockId = resolveActiveBlockIdFromState(editorView.state);
        if (blockId !== lastLocalBlockId) {
          lastLocalBlockId = blockId;
          awareness.setLocalStateField("activeBlockId", blockId);
        }
      };
      const onAwarenessChange = () => {
        if (
          editorView.isDestroyed ||
          !(editorView as unknown as { docView?: unknown }).docView
        ) {
          return;
        }
        const tr = editorView.state.tr
          .setMeta(FOCUS_REFRESH_META, true)
          .setMeta("addToHistory", false);
        editorView.dispatch(tr);
      };
      awareness.on("change", onAwarenessChange);
      return {
        update(view, prevState) {
          if (
            !prevState.selection.eq(view.state.selection) ||
            prevState.doc !== view.state.doc
          ) {
            syncLocalBlockId();
          }
        },
        destroy() {
          awareness.off("change", onAwarenessChange);
        },
      };
    },
  });
}

/**
 * Subscribe to the live list of collaborators from Yjs Awareness.
 */
export function subscribeCollabPresence(
  awareness: Awareness,
  listener: (peers: KdocCollabPeerState[]) => void,
): () => void {
  const emit = () => {
    const peers: KdocCollabPeerState[] = [];
    awareness.getStates().forEach((rawState, clientId) => {
      if (!rawState || typeof rawState !== "object") return;
      const aw = rawState as Record<string, unknown>;
      const user = normalizePeerUser(aw.user, clientId);
      const activeBlockId =
        typeof aw.activeBlockId === "string" && aw.activeBlockId
          ? aw.activeBlockId
          : null;
      peers.push({ clientId, user, activeBlockId });
    });
    peers.sort((a, b) => a.clientId - b.clientId);
    listener(peers);
  };
  emit();
  awareness.on("change", emit);
  return () => {
    awareness.off("change", emit);
  };
}
