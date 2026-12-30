# Real-Time Collaborative Editing (`@jacktea/kdoc-collab`)

`@jacktea/kdoc-collab` is an optional CRDT collaboration adapter for `@jacktea/kdoc-editor`, built on [Yjs](https://yjs.dev/) and `y-prosemirror`. Non-collaborative applications install only the core SDK packages and incur **zero bytes** of Yjs overhead.

## Architecture

```mermaid
flowchart TD
  HOST["Host / Server (Authoritative Auth & Persistence)"]
  TR["KdocCollabTransport (InMemory / BroadcastChannel / Custom WebSocket)"]
  YDOC["Y.Doc + Y.XmlFragment ('kdoc') + Awareness"]
  PRE["attachYjsEmptyContainerGuard (beforeObserverCalls)"]
  EXT["externalExtensions seam (M3.3)"]
  SYNC["after-guards: ySyncPlugin + yUndoPlugin"]
  INV["before-id-repair: invariantGuardPlugin (local block + remote flatten + audit)"]
  IDR["before-id-repair: blockIdRepairPlugin (deterministic CRDT IDs)"]
  AW["after-all: yCursorPlugin + collabBlockFocusPlugin"]
  ED["KdocEditor / mountKdocEditorCore"]

  HOST <--> TR <--> YDOC
  YDOC --> PRE
  YDOC <--> SYNC
  YDOC <--> AW
  EXT --> SYNC
  EXT --> INV
  EXT --> IDR
  EXT --> AW
  SYNC --> INV --> IDR --> ED
```

## Quick Start

```bash
pnpm add @jacktea/kdoc-collab yjs y-protocols
```

```tsx
import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-editor/styles.css";
import "@jacktea/kdoc-collab/styles.css";
import { KdocEditor } from "@jacktea/kdoc-editor";
import {
  createBroadcastChannelTransport,
  createKdocCollab,
} from "@jacktea/kdoc-collab";

const collab = createKdocCollab({
  user: { id: "u-alice", name: "Alice", color: "#1a5e48" },
  blockPermissions: { blocks: { "sec-locked": "readonly" } },
  onRemotePermissionViolation: (event) => {
    console.warn("Remote protected block mutation:", event);
  },
});

const transport = createBroadcastChannelTransport("doc-room-42", {
  doc: collab.doc,
  awareness: collab.awareness,
});

// Mount with React, Vanilla, Web Component, or zero-React core mount:
// <KdocEditor externalExtensions={collab.externalExtensions} />
// collab.seedIfEmpty(initialDoc, editor.schema); // only writes when fragment.length === 0
```

For Shadow DOM (`<kdoc-editor>`), inject `KDOC_COLLAB_SHADOW_CSS` inside your shadow root stylesheet alongside the editor shadow CSS.

## Transport Adapters

- **`createInMemoryCollabHub()` & `createInMemoryCollabTransport(hub, options)`**: multi-client in-memory sync supporting `disconnect()`, offline edits, `connect()` / reconnect state-vector merge, simulated `deliveryDelayMs`, and `shuffleOrder` out-of-order delivery for tests and demos.
- **`createBroadcastChannelTransport(channelName, options)`**: zero-server cross-tab sync backed by the browser `BroadcastChannel` API (degrades gracefully to `"disconnected"` when unavailable).
- **Custom WebSocket / Server transport**: implement the `KdocCollabTransport` interface (`status`, `connect()`, `disconnect()`, `destroy()`, `onStatusChange()`), exchanging Yjs updates (`Y.encodeStateVector` / `Y.encodeStateAsUpdate` / `Y.applyUpdate`) and Awareness updates (`encodeAwarenessUpdate` / `applyAwarenessUpdate`).

## Deterministic `blockId` Self-Healing

`kdoc` disables the editor's random builtin ID repair (`disableBuiltinBlockIdRepair: true`) and mounts `createCollabBlockIdRepairPlugin` at the `"before-id-repair"` slot:

1. Traverses every `node.isBlock` in preorder and retains the first valid unique ID matching `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`.
2. Reassigns any duplicate, missing, or invalid ID deterministically:
   - **Bound CRDT item (preferred)**: reads the immutable Yjs creation coordinate `(client, clock)` from `ySyncPluginKey.getState(state)?.binding` mapped to `Y.XmlElement._item.id`, generating `b_y_${client.toString(36)}_${clock.toString(36)}` (with `_1`, `_2`, ... suffix on collision).
   - **Unbound local node (fallback)**: computes a deterministic FNV-1a base36 hash from `(clientID, structuralPath, nodeType, ordinal)`.
3. Marks repair transactions with `BLOCK_PERMISSION_BYPASS_META = "system"` and `addToHistory = false`, converging all replicas to identical unique `blockId`s in at most **1 pass** with zero undo pollution. An internal oscillation guard halts if a repair-only batch ever triggers a second consecutive pass.

## Invariant Guard & Server-Authoritative Permissions

### Structural & Empty-Container Invariants

- **Pre-render empty container guard (`attachYjsEmptyContainerGuard`)**: hooks Yjs `beforeObserverCalls` before `ySyncPlugin` binds its observer. When concurrent deletes empty any `NON_EMPTY_CONTAINER_PARENTS` container (e.g. `callout`, `tableCell`, `blockquote`), it inserts a deterministic empty paragraph before `y-prosemirror`'s `createNodeFromYElement` throws and deletes the container.
- **Local edit guard (`filterTransaction`)**: rejects local (non-remote, non-system, non-host) edits that introduce illegal nesting (`depth > 3`, nested `table`/`tabs`/`columns`, `columns` inside `table`) or empty non-empty containers.
- **Post-convergence self-healing (`appendTransaction`)**: deterministically flattens/lifts illegal nesting produced by concurrent edits or rogue replays (preserving inner content blocks and `details.summary`/`tab.label` titles) so converged state always passes `validateKdocDocument`.

### Permission Boundary

- `y-prosemirror` sets `tr.getMeta(ySyncPluginKey)?.isChangeOrigin === true` for Yjs-originated sync transactions. `createKdocCollab` classifies those as `"remote"` via `classifyTransactionBypass` so remote updates never fork client state.
- Local edits against readonly blocks remain **Fail-Closed** blocked by `blockPermissionPlugin`.
- When `blockPermissions` and `onRemotePermissionViolation` are supplied, any remote update mutating, deleting, reparenting, or inserting into a protected block emits a structured `KdocCollabPermissionAuditEvent`.
- **Server-authoritative enforcement**: Client-side CRDT guards cannot replace server authentication. Production backends must enforce authorization and validate persisted snapshots with `validateKdocDocument` / `validateBlockPermissionChanges` (Go or TS) before accepting updates or approving revisions.
