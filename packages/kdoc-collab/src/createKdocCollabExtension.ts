import type {
  KdocExternalExtensionConfig,
  KdocHistoryController,
} from "@jacktea/kdoc-editor/core";
import type { EditorState } from "@tiptap/pm/state";
import type { EditorView } from "@tiptap/pm/view";
import { Awareness } from "y-protocols/awareness";
import {
  defaultDeleteFilter,
  defaultProtectedNodes,
  ySyncPlugin,
  ySyncPluginKey,
  yUndoPlugin,
  yUndoPluginKey,
} from "y-prosemirror";
import * as Y from "yjs";
import {
  createCollabBlockFocusPlugin,
  createCollabCursorPlugin,
  subscribeCollabPresence,
} from "./awareness.ts";
import { createCollabBlockIdRepairPlugin } from "./blockIdRepair.ts";
import { isYjsRemoteTransaction, seedKdocYFragment } from "./docCodec.ts";
import {
  attachYjsEmptyContainerGuard,
  createCollabInvariantGuardPlugin,
} from "./invariantGuard.ts";
import type {
  KdocCollabBinding,
  KdocCollabOptions,
  KdocCollabUser,
} from "./types.ts";

/**
 * Create a self-contained collaborative editing binding powered by Yjs and
 * `y-prosemirror`, wired strictly through `@jacktea/kdoc-editor`'s controlled
 * `externalExtensions` seam.
 */
export function createKdocCollab(
  options: KdocCollabOptions,
): KdocCollabBinding {
  const doc = options.doc ?? new Y.Doc();
  const ownsDoc = options.doc === undefined;
  const fragment = doc.getXmlFragment(options.fragmentName ?? "kdoc");
  const awareness = options.awareness ?? new Awareness(doc);
  const ownsAwareness = options.awareness === undefined;
  let currentUser: KdocCollabUser = { ...options.user };
  let destroyed = false;

  awareness.setLocalStateField("user", currentUser);

  // Attach empty-container pre-guard BEFORE ySyncPlugin attaches its observer
  // so y-prosemirror never drops emptied containers (`callout`, `tableCell`, etc.).
  const detachEmptyGuard = attachYjsEmptyContainerGuard(doc, fragment, {
    onInvariantHealed: options.onInvariantHealed,
  });

  const undoManager = new Y.UndoManager(fragment, {
    trackedOrigins: new Set([ySyncPluginKey]),
    deleteFilter: (item) => defaultDeleteFilter(item, defaultProtectedNodes),
    captureTransaction: (tr) => tr.meta.get("addToHistory") !== false,
  });

  // React StrictMode (and remounts sharing one collab binding) can construct a
  // second EditorView before destroying the first. Guard ySyncPlugin so the
  // stale view's destroy() cannot tear down the active view's binding.
  let activeSyncView: EditorView | null = null;
  const syncPlugin = ySyncPlugin(fragment);
  const origSyncView = syncPlugin.spec.view;
  if (origSyncView) {
    syncPlugin.spec.view = (editorView: EditorView) => {
      const syncState = ySyncPluginKey.getState(editorView.state) as
        { binding?: { isDestroyed?: boolean } } | undefined;
      if (syncState?.binding) {
        syncState.binding.isDestroyed = false;
      }
      activeSyncView = editorView;
      const handle = origSyncView(editorView);
      const origUpdate = handle.update;
      const origDestroy = handle.destroy;
      return {
        update: (view: EditorView, prevState: EditorState) => {
          const liveState = ySyncPluginKey.getState(view.state) as
            | {
                binding?: {
                  isDestroyed?: boolean;
                  prosemirrorView?: EditorView | null;
                  initView?: (v: EditorView) => void;
                };
              }
            | undefined;
          if (
            liveState?.binding &&
            liveState.binding.prosemirrorView !== view &&
            !view.isDestroyed
          ) {
            liveState.binding.isDestroyed = false;
            liveState.binding.initView?.(view);
            activeSyncView = view;
          }
          origUpdate?.(view, prevState);
        },
        destroy: () => {
          if (activeSyncView === editorView) {
            activeSyncView = null;
            origDestroy?.();
          }
        },
      };
    };
  }

  // Keep the shared UndoManager alive across view remounts; only detach this
  // view's listeners on unmount and destroy the UndoManager in collab.destroy().
  const undoPlugin = yUndoPlugin({ undoManager });
  undoPlugin.spec.view = (editorView: EditorView) => {
    const onStackItemAdded = ({
      stackItem,
    }: {
      stackItem: { meta: Map<unknown, unknown> };
    }) => {
      if (editorView.isDestroyed) return;
      const liveSync = ySyncPluginKey.getState(editorView.state) as
        { binding?: unknown } | undefined;
      const liveUndo = yUndoPluginKey.getState(editorView.state) as
        { prevSel?: unknown } | undefined;
      if (liveSync?.binding) {
        stackItem.meta.set(liveSync.binding, liveUndo?.prevSel);
      }
    };
    const onStackItemPopped = ({
      stackItem,
    }: {
      stackItem: { meta: Map<unknown, unknown> };
    }) => {
      if (editorView.isDestroyed) return;
      const liveSync = ySyncPluginKey.getState(editorView.state) as
        { binding?: { beforeTransactionSelection?: unknown } } | undefined;
      if (liveSync?.binding) {
        liveSync.binding.beforeTransactionSelection =
          stackItem.meta.get(liveSync.binding) ||
          liveSync.binding.beforeTransactionSelection;
      }
    };
    undoManager.on("stack-item-added", onStackItemAdded);
    undoManager.on("stack-item-popped", onStackItemPopped);
    return {
      destroy: () => {
        undoManager.off("stack-item-added", onStackItemAdded);
        undoManager.off("stack-item-popped", onStackItemPopped);
      },
    };
  };

  const yUndoController: KdocHistoryController = {
    undo: () => undoManager.undo() != null,
    redo: () => undoManager.redo() != null,
    canUndo: () => undoManager.canUndo(),
    canRedo: () => undoManager.canRedo(),
    clearHistory: () => {
      undoManager.clear();
      return true;
    },
  };

  const externalExtensions: KdocExternalExtensionConfig = {
    plugins: [
      { slot: "after-guards", plugin: syncPlugin },
      { slot: "after-guards", plugin: undoPlugin },
      {
        slot: "before-id-repair",
        plugin: createCollabInvariantGuardPlugin({
          blockPermissions: options.blockPermissions,
          onRemotePermissionViolation: options.onRemotePermissionViolation,
          onInvariantHealed: options.onInvariantHealed,
        }),
      },
      {
        slot: "before-id-repair",
        plugin: createCollabBlockIdRepairPlugin({
          doc,
          onBlockIdRepaired: options.onBlockIdRepaired,
        }),
      },
      { slot: "after-all", plugin: createCollabCursorPlugin(awareness) },
      { slot: "after-all", plugin: createCollabBlockFocusPlugin(awareness) },
    ],
    historyStrategy: {
      mode: "external",
      controller: yUndoController,
      bindShortcuts: options.bindHistoryShortcuts ?? true,
    },
    disableBuiltinBlockIdRepair: true,
    classifyTransactionBypass: (tr) =>
      isYjsRemoteTransaction(tr) ? "remote" : undefined,
  };

  return {
    externalExtensions,
    doc,
    fragment,
    awareness,
    undoManager,
    seedIfEmpty(kdocDoc, schema) {
      return seedKdocYFragment(doc, fragment, kdocDoc, schema);
    },
    setLocalUser(user) {
      currentUser = { ...user };
      awareness.setLocalStateField("user", currentUser);
    },
    setLocalActiveBlock(blockId) {
      awareness.setLocalStateField("activeBlockId", blockId);
    },
    subscribePresence(listener) {
      return subscribeCollabPresence(awareness, listener);
    },
    destroy() {
      if (destroyed) return;
      destroyed = true;
      detachEmptyGuard();
      options.transport?.destroy();
      try {
        undoManager.destroy();
      } catch {
        // yUndoPlugin may have already destroyed the shared UndoManager.
      }
      awareness.setLocalState(null);
      if (ownsAwareness) {
        awareness.destroy();
      }
      if (ownsDoc) {
        doc.destroy();
      }
    },
  };
}
