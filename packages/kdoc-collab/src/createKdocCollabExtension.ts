import type {
  KdocExternalExtensionConfig,
  KdocHistoryController,
} from "@jacktea/kdoc-editor/core";
import { Awareness } from "y-protocols/awareness";
import {
  defaultDeleteFilter,
  defaultProtectedNodes,
  ySyncPlugin,
  ySyncPluginKey,
  yUndoPlugin,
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
      { slot: "after-guards", plugin: ySyncPlugin(fragment) },
      { slot: "after-guards", plugin: yUndoPlugin({ undoManager }) },
      {
        slot: "before-id-repair",
        plugin: createCollabInvariantGuardPlugin({
          doc,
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
