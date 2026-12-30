# @jacktea/kdoc-collab

Optional real-time collaborative editing adapter for `@jacktea/kdoc-editor`, built on [Yjs](https://yjs.dev/) and `y-prosemirror`. Non-collaborative applications do not need to install this package and incur zero Yjs bundle overhead.

## Key Capabilities

- **Deterministic concurrent `blockId` self-healing**: resolves duplicate, missing, or invalid Block IDs across replicas using immutable Yjs CRDT item coordinates `(client, clock)` (FNV-1a fallback when unbound), in at most one pass with zero undo history pollution.
- **Collaborative invariant guard**: blocks illegal local nesting (`depth > 3`, nested `table`/`tabs`/`columns`, `columns` inside `table`), pre-heals empty `NON_EMPTY_CONTAINER_PARENTS` before `y-prosemirror` drops containers, and deterministically flattens illegal remote nesting to keep converged documents valid against KDoc V1.
- **Permission boundary integration**: remote CRDT sync transactions bypass local Fail-Closed blocking as `"remote"` so replicas never fork, while emitting structured `onRemotePermissionViolation` audit events for protected blocks.
- **Multi-user Awareness**: accessible remote carets, selections, active-block focus decorations (`--kdoc-collab-peer-color`, `data-kdoc-collab-peer`), light/dark CSS (`@jacktea/kdoc-collab/styles.css`), and Shadow DOM CSS string (`KDOC_COLLAB_SHADOW_CSS`).
- **Built-in local & cross-tab transports**: `createInMemoryCollabHub()` / `createInMemoryCollabTransport()` for tests and demos, plus `createBroadcastChannelTransport()` for zero-server cross-tab sync.

## Usage

```ts
import "@jacktea/kdoc-collab/styles.css";
import {
  createBroadcastChannelTransport,
  createKdocCollab,
} from "@jacktea/kdoc-collab";
import { mountKdocEditorCore } from "@jacktea/kdoc-editor/core";

const collab = createKdocCollab({
  user: { id: "u-1", name: "Alice", color: "#1a5e48" },
});
const transport = createBroadcastChannelTransport("my-doc", {
  doc: collab.doc,
  awareness: collab.awareness,
});

const editor = mountKdocEditorCore("#editor", {
  value: initialDoc,
  valueFormat: "kdoc",
  externalExtensions: collab.externalExtensions,
});
collab.seedIfEmpty(initialDoc, editor.editor.schema);

// On unmount:
// editor.destroy();
// transport.destroy();
// collab.destroy();
```

See [`docs/collaboration.md`](../../docs/collaboration.md) for architecture details and server-authoritative permission guidance.
