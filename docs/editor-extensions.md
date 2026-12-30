# Controlled External Extensions & Plugin Injection Contract

`@jacktea/kdoc-editor` preserves a **closed KDoc V1 Schema** while providing a stable, controlled extension seam (`externalExtensions`) for behavior-only Tiptap extensions, ProseMirror plugins, external undo/redo controllers, and transaction bypass classification (designed primarily for M3.4 CRDT / Yjs collaborative editing).

Types and helpers are exported from both `@jacktea/kdoc-editor/core` and `@jacktea/kdoc-editor`:

- `KdocHistoryController`
- `KdocHistoryStrategy`
- `KdocPluginSlot`
- `KdocExternalPluginEntry`
- `KdocExternalExtensionConfig`
- `composeExternalExtensions(...configs)`

## Closed-Schema Guard

External `extensions` passed through `externalExtensions.extensions` must be **behavior-only** Tiptap `Extension` instances (`type === "extension"`). Passing a custom `Node` or `Mark` throws an explicit error:

> `KDoc closed schema rejects external node/mark extension "...". Register business blocks via customBlocks instead.`

Business-specific blocks must be registered through `customBlocks`, which map losslessly onto standard KDoc V1 nodes on persistence.

## Configuration Shape

```ts
export interface KdocHistoryController {
  undo(): boolean | void;
  redo(): boolean | void;
  canUndo?(): boolean;
  canRedo?(): boolean;
  clearHistory?(): boolean;
}

export type KdocHistoryStrategy =
  | "builtin"
  | "disabled"
  | {
      mode: "external";
      controller: KdocHistoryController;
      /** Bind Mod-z / Mod-Shift-z / Mod-y to controller. Defaults to true. */
      bindShortcuts?: boolean;
    };

export type KdocPluginSlot =
  "before-guards" | "after-guards" | "before-id-repair" | "after-all";

export interface KdocExternalPluginEntry {
  slot?: KdocPluginSlot;
  plugin: Plugin;
}

export interface KdocExternalExtensionConfig {
  extensions?: readonly AnyExtension[];
  plugins?: readonly (Plugin | KdocExternalPluginEntry)[];
  historyStrategy?: KdocHistoryStrategy;
  disableBuiltinBlockIdRepair?: boolean;
  classifyTransactionBypass?: (
    tr: Transaction,
  ) => BlockPermissionBypassSource | null | undefined;
}
```

## Plugin Slot Ordering

`editorStatePlugins` mounts plugins in a strict deterministic order:

```mermaid
flowchart TD
  S1["slot: before-guards (external)"]
  BP["blockPermissionPlugin (wired with classifyTransactionBypass)"]
  SYNC["section / customBlock / dropIndicator / documentInclude sync"]
  HIST["builtin history() (ONLY when historyStrategy is omitted or 'builtin')"]
  S2["slot: after-guards (external; default for bare Plugin entries)"]
  FEAT["documentLink repair/copy, table plugins, highlights, findReplace, AI review, numbering, fold, trailingLine"]
  S3["slot: before-id-repair (external: deterministic CRDT blockId repair)"]
  IDR["builtin blockId repair + DOM handlers (skip appendTransaction when disableBuiltinBlockIdRepair=true)"]
  S4["slot: after-all (external: awareness cursors / focus decorations)"]

  S1 --> BP --> SYNC --> HIST --> S2 --> FEAT --> S3 --> IDR --> S4
```

### Slot Guidance

| Slot               | Purpose                                                                                                                                 |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| `before-guards`    | Low-level read-only metadata observers or telemetry that must inspect transactions before `blockPermissionPlugin`.                      |
| `after-guards`     | Default slot for bare `Plugin` entries. Ideal for `ySyncPlugin` and `yUndoPlugin` after permission guards and optional builtin history. |
| `before-id-repair` | Deterministic ID reconciliation plugins (e.g., CRDT duplicate `blockId` repair) that run before builtin random ID assignment.           |
| `after-all`        | View-layer overlays such as collaborative Awareness cursors and remote selection decorations.                                           |

## History Strategy & Imperative Handles

- `"builtin"` (default): mounts ProseMirror `history()`; `Mod-z`, `Mod-Shift-z`, `Mod-y`, and Handle `undo`/`redo`/`canUndo`/`canRedo`/`clearHistory` target builtin history.
- `"disabled"`: omits ProseMirror `history()`; shortcuts return `false`, and Handle `undo`/`redo` are no-ops while `canUndo`/`canRedo`/`clearHistory` return `false`.
- `{ mode: "external", controller, bindShortcuts }`: omits ProseMirror `history()`; Handle methods delegate directly to `controller`. When `bindShortcuts !== false` (default `true`), `Mod-z` calls `controller.undo()` and `Mod-Shift-z` / `Mod-y` call `controller.redo()`. Set `bindShortcuts: false` if your external plugin registers its own keymap (e.g. `yUndoPlugin` keymap).

## Permission Bypass Classification

`blockPermissionPlugin` remains **Fail-Closed** for local edits on readonly blocks. Providing `classifyTransactionBypass(tr)` lets collaborative adapters classify remote CRDT transactions as `"remote"` so remote updates merge cleanly into readonly blocks while local user edits stay blocked (and emit `onPermissionDenied`).

## Composing Multiple Configs

Use `composeExternalExtensions(cfgA, cfgB, ...)` to combine independent configs cleanly:

- `extensions` and `plugins`: concatenated in order.
- `historyStrategy`: last defined value wins.
- `disableBuiltinBlockIdRepair`: logical OR (`true` if any config sets `true`).
- `classifyTransactionBypass`: chained in order; returns the first non-nullish result (`"host" | "remote" | "system"`).

## Collab (Yjs) Integration Example

```ts
import { Extension } from "@tiptap/core";
import {
  composeExternalExtensions,
  type KdocExternalExtensionConfig,
} from "@jacktea/kdoc-editor";

function createCollabExtensionConfig(ySync: {
  syncPlugin: Plugin;
  undoPlugin: Plugin;
  cursorPlugin: Plugin;
  idRepairPlugin: Plugin;
  undoManager: {
    undo(): void;
    redo(): void;
    undoStack: unknown[];
    redoStack: unknown[];
    clear(): void;
  };
}): KdocExternalExtensionConfig {
  return {
    extensions: [Extension.create({ name: "collabShortcuts" })],
    plugins: [
      { slot: "after-guards", plugin: ySync.syncPlugin },
      { slot: "after-guards", plugin: ySync.undoPlugin },
      { slot: "before-id-repair", plugin: ySync.idRepairPlugin },
      { slot: "after-all", plugin: ySync.cursorPlugin },
    ],
    historyStrategy: {
      mode: "external",
      bindShortcuts: true,
      controller: {
        undo: () => ySync.undoManager.undo(),
        redo: () => ySync.undoManager.redo(),
        canUndo: () => ySync.undoManager.undoStack.length > 0,
        canRedo: () => ySync.undoManager.redoStack.length > 0,
        clearHistory: () => {
          ySync.undoManager.clear();
          return true;
        },
      },
    },
    disableBuiltinBlockIdRepair: true,
    classifyTransactionBypass: (tr) =>
      tr.getMeta("y-sync$")?.isChangeOrigin === true ? "remote" : undefined,
  };
}

// Pass into React, Vanilla, Web Component, or zero-React core mount:
// <KdocEditor externalExtensions={composeExternalExtensions(collabCfg, hostCfg)} />
// mountKdocEditor("#editor", { externalExtensions: collabCfg });
// el.externalExtensions = collabCfg;
// mountKdocEditorCore("#editor", { externalExtensions: collabCfg });
```
