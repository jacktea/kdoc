import test from "node:test";
import assert from "node:assert/strict";
import * as Y from "yjs";
import { Window } from "happy-dom";
import { splitBlock } from "@tiptap/pm/commands";
import { TextSelection } from "@tiptap/pm/state";
import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import {
  BLOCK_PERMISSION_BYPASS_META,
  mountKdocEditorCore,
  type KdocCoreEditorInstance,
} from "@jacktea/kdoc-editor/core";
import {
  createInMemoryCollabHub,
  createInMemoryCollabTransport,
  createKdocCollab,
  type KdocCollabBinding,
  type KdocCollabPermissionAuditEvent,
  type KdocCollabTransport,
} from "../src/index.ts";

function setupDom() {
  const win = new Window();
  const keys = [
    "window",
    "document",
    "Node",
    "HTMLElement",
    "Element",
    "DocumentFragment",
    "DOMParser",
    "MutationObserver",
    "getComputedStyle",
    "Range",
    "Selection",
    "Event",
    "CustomEvent",
    "KeyboardEvent",
    "MouseEvent",
    "ClipboardEvent",
    "DataTransfer",
    "navigator",
    "requestAnimationFrame",
    "cancelAnimationFrame",
  ] as const;
  const saved = new Map<string, PropertyDescriptor | undefined>();
  for (const key of keys) {
    saved.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    const val = (win as unknown as Record<string, unknown>)[key];
    if (val !== undefined) {
      Object.defineProperty(globalThis, key, {
        value:
          key === "getComputedStyle" ? win.getComputedStyle.bind(win) : val,
        configurable: true,
        writable: true,
      });
    }
  }
  return () => {
    for (const key of keys) {
      const desc = saved.get(key);
      if (desc) Object.defineProperty(globalThis, key, desc);
      else delete (globalThis as Record<string, unknown>)[key];
    }
    win.close();
  };
}

function collectIds(doc: KDocDocument): string[] {
  const ids: string[] = [];
  const walk = (node: KDocNode) => {
    if (typeof node.id === "string") ids.push(node.id);
    node.content?.forEach(walk);
  };
  doc.content.forEach(walk);
  return ids;
}

function assertConvergedAndValid(
  editors: KdocCoreEditorInstance[],
  label: string,
) {
  const docs = editors.map((e) => e.getKdoc());
  for (let i = 0; i < docs.length; i += 1) {
    const res = validateKdocDocument(docs[i]);
    assert.equal(
      res.ok,
      true,
      `${label} client[${i}] failed KDoc V1 validation: ${res.ok ? "" : JSON.stringify(res.issues)}\ndoc=${JSON.stringify(docs[i])}`,
    );
    const ids = collectIds(docs[i]);
    assert.equal(
      new Set(ids).size,
      ids.length,
      `${label} client[${i}] has duplicate blockIds: ${ids.join(", ")}`,
    );
  }
  const canonical = JSON.stringify(docs[0]);
  for (let i = 1; i < docs.length; i += 1) {
    assert.equal(
      JSON.stringify(docs[i]),
      canonical,
      `${label} client[${i}] diverged from client[0]`,
    );
  }
  return docs[0];
}

interface TestClient {
  ydoc: Y.Doc;
  transport: KdocCollabTransport;
  collab: KdocCollabBinding;
  instance: KdocCoreEditorInstance;
  audits: KdocCollabPermissionAuditEvent[];
  oscillations: string[];
  destroy: () => void;
}

function createClients(
  count: number,
  initialDoc: KDocDocument,
  options?: {
    blockPermissions?: Parameters<
      typeof createKdocCollab
    >[0]["blockPermissions"];
  },
) {
  const hub = createInMemoryCollabHub();
  const colors = ["#1a5e48", "#2563eb", "#b45309"];
  const names = ["Alice", "Bob", "Carol"];
  const clients: TestClient[] = [];

  try {
    for (let i = 0; i < count; i += 1) {
      const ydoc = new Y.Doc();
      const audits: KdocCollabPermissionAuditEvent[] = [];
      const oscillations: string[] = [];
      const collab = createKdocCollab({
        doc: ydoc,
        user: {
          id: `u-${i}`,
          name: names[i] ?? `User${i}`,
          color: colors[i] ?? "#1a5e48",
        },
        blockPermissions: options?.blockPermissions,
        onRemotePermissionViolation: (ev) => audits.push(ev),
      });
      const transport = createInMemoryCollabTransport(hub, {
        doc: ydoc,
        awareness: collab.awareness,
      });
      const container = document.createElement("div");
      document.body.appendChild(container);
      const instance = mountKdocEditorCore(container, {
        value: initialDoc,
        valueFormat: "kdoc",
        externalExtensions: collab.externalExtensions,
        blockPermissions: options?.blockPermissions,
      });
      const client: TestClient = {
        ydoc,
        transport,
        collab,
        instance,
        audits,
        oscillations,
        destroy() {
          instance.destroy();
          collab.destroy();
          transport.destroy();
          ydoc.destroy();
        },
      };
      clients.push(client);
      // Client 0 seeds the empty shared fragment; others receive it or skip if non-empty.
      if (i === 0) {
        collab.seedIfEmpty(initialDoc, instance.editor.schema);
      } else {
        assert.equal(
          collab.seedIfEmpty(initialDoc, instance.editor.schema),
          false,
          "joining client must not overwrite existing remote fragment",
        );
      }
    }
  } catch (err) {
    clients.forEach((cl) => cl.destroy());
    throw err;
  }

  return { hub, clients };
}

function findPosByBlockId(client: TestClient, targetId: string): number {
  let found = -1;
  client.instance.editor.state.doc.descendants((node, pos) => {
    if (found >= 0) return false;
    if (node.isBlock && node.attrs?.id === targetId) {
      found = pos;
      return false;
    }
    return true;
  });
  return found;
}

test("1. concurrent offline Enter splits converge to byte-identical valid KDoc with zero duplicate IDs", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p-shared",
          content: [{ type: "text", text: "Hello World!" }],
        },
      ],
    };
    const { clients } = createClients(3, initial);
    const [a, b, c] = clients;

    // Disconnect all three peers
    clients.forEach((cl) => cl.transport.disconnect());

    // All three split the exact same paragraph at different offsets while offline
    for (const [cl, offset] of [
      [a, 3],
      [b, 6],
      [c, 9],
    ] as const) {
      const view = cl.instance.editor.view;
      view.dispatch(
        view.state.tr.setSelection(
          TextSelection.create(view.state.doc, offset),
        ),
      );
      const ok = splitBlock(view.state, view.dispatch);
      assert.equal(ok, true);
    }

    // Reconnect and converge
    clients.forEach((cl) => cl.transport.connect());
    const converged = assertConvergedAndValid(
      clients.map((cl) => cl.instance),
      "concurrent-split",
    );
    assert.ok(converged.content.length >= 4);

    clients.forEach((cl) => cl.destroy());
  } finally {
    teardown();
  }
});

test("2. concurrent paste of blocks carrying identical blockId converges deterministically with valid KDoc V1", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p-base",
          content: [{ type: "text", text: "Base" }],
        },
      ],
    };
    const { clients } = createClients(2, initial);
    const [a, b] = clients;
    a.transport.disconnect();
    b.transport.disconnect();

    // Both clients paste a paragraph with the exact same blockId "p-copied"
    for (const [cl, text] of [
      [a, "From Alice"],
      [b, "From Bob"],
    ] as const) {
      const view = cl.instance.editor.view;
      const pasted = view.state.schema.nodes.paragraph.create(
        { id: "p-copied" },
        [view.state.schema.text(text)],
      );
      view.dispatch(view.state.tr.insert(view.state.doc.content.size, pasted));
    }

    a.transport.connect();
    b.transport.connect();

    const converged = assertConvergedAndValid(
      clients.map((cl) => cl.instance),
      "concurrent-paste-dup-id",
    );
    assert.equal(converged.content.length, 3);
    const ids = collectIds(converged);
    assert.equal(ids.filter((id) => id === "p-copied").length, 1);

    clients.forEach((cl) => cl.destroy());
  } finally {
    teardown();
  }
});

test("3. concurrent deletion of last children in callout, tableCell, and blockquote restores empty paragraphs safely", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "callout",
          id: "call-1",
          attrs: { kind: "info" },
          content: [
            {
              type: "paragraph",
              id: "call-p1",
              content: [{ type: "text", text: "A" }],
            },
            {
              type: "paragraph",
              id: "call-p2",
              content: [{ type: "text", text: "B" }],
            },
          ],
        },
        {
          type: "blockquote",
          id: "bq-1",
          content: [
            {
              type: "paragraph",
              id: "bq-p1",
              content: [{ type: "text", text: "Q1" }],
            },
            {
              type: "paragraph",
              id: "bq-p2",
              content: [{ type: "text", text: "Q2" }],
            },
          ],
        },
        {
          type: "table",
          id: "tbl-1",
          content: [
            {
              type: "tableRow",
              id: "row-1",
              content: [
                {
                  type: "tableCell",
                  id: "cell-1",
                  content: [
                    {
                      type: "paragraph",
                      id: "cell-p1",
                      content: [{ type: "text", text: "C1" }],
                    },
                    {
                      type: "paragraph",
                      id: "cell-p2",
                      content: [{ type: "text", text: "C2" }],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    };
    const { clients } = createClients(2, initial);
    try {
      const [a, b] = clients;

      a.transport.disconnect();
      b.transport.disconnect();

      const deleteBlock = (cl: TestClient, blockId: string) => {
        const pos = findPosByBlockId(cl, blockId);
        assert.ok(pos >= 0, `block ${blockId} not found`);
        const node = cl.instance.editor.state.doc.nodeAt(pos)!;
        cl.instance.editor.view.dispatch(
          cl.instance.editor.state.tr.delete(pos, pos + node.nodeSize),
        );
      };

      // Alice deletes first child of each container; Bob concurrently deletes second child!
      deleteBlock(a, "call-p1");
      deleteBlock(a, "bq-p1");
      deleteBlock(a, "cell-p1");

      deleteBlock(b, "call-p2");
      deleteBlock(b, "bq-p2");
      deleteBlock(b, "cell-p2");

      a.transport.connect();
      b.transport.connect();

      const converged = assertConvergedAndValid(
        clients.map((cl) => cl.instance),
        "concurrent-empty-containers",
      );
      assert.equal(converged.content.length, 3);
      assert.equal(converged.content[0].type, "callout");
      assert.equal(converged.content[1].type, "blockquote");
      assert.equal(converged.content[2].type, "table");
    } finally {
      clients.forEach((cl) => cl.destroy());
    }
  } finally {
    teardown();
  }
});

test("4. concurrent nesting violations (depth > 3 and table-in-table) heal deterministically into valid KDoc V1", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "callout",
          id: "n-1",
          attrs: { kind: "info" },
          content: [
            {
              type: "blockquote",
              id: "n-2",
              content: [
                {
                  type: "details",
                  id: "n-3",
                  attrs: { summary: "Level 3" },
                  content: [
                    {
                      type: "paragraph",
                      id: "n-leaf",
                      content: [{ type: "text", text: "Deep" }],
                    },
                  ],
                },
              ],
            },
          ],
        },
        {
          type: "table",
          id: "t-outer",
          content: [
            {
              type: "tableRow",
              id: "r-outer",
              content: [
                {
                  type: "tableCell",
                  id: "c-outer",
                  content: [
                    {
                      type: "paragraph",
                      id: "t-leaf",
                      content: [{ type: "text", text: "Cell" }],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    };

    const { clients } = createClients(2, initial);
    const [a, b] = clients;

    // Simulate a bypassing remote peer injecting depth 4 callout + nested table
    const rogue = new Y.Doc();
    Y.applyUpdate(rogue, Y.encodeStateAsUpdate(a.ydoc));
    rogue.transact(() => {
      const frag = rogue.getXmlFragment("kdoc");
      const n1 = frag.get(0) as Y.XmlElement;
      const n2 = n1.get(0) as Y.XmlElement;
      const n3 = n2.get(0) as Y.XmlElement;
      const depth4 = new Y.XmlElement("callout");
      depth4.setAttribute("id", "n-4-bad");
      depth4.setAttribute("kind", "warning");
      const dp = new Y.XmlElement("paragraph");
      dp.setAttribute("id", "n-4-p");
      dp.insert(0, [new Y.XmlText("depth4-saved")]);
      depth4.insert(0, [dp]);
      n3.insert(n3.length, [depth4]);

      const tOuter = frag.get(1) as Y.XmlElement;
      const rOuter = tOuter.get(0) as Y.XmlElement;
      const cOuter = rOuter.get(0) as Y.XmlElement;
      const tBad = new Y.XmlElement("table");
      tBad.setAttribute("id", "t-bad");
      const rBad = new Y.XmlElement("tableRow");
      rBad.setAttribute("id", "r-bad");
      const cBad = new Y.XmlElement("tableCell");
      cBad.setAttribute("id", "c-bad");
      const pBad = new Y.XmlElement("paragraph");
      pBad.setAttribute("id", "p-bad");
      pBad.insert(0, [new Y.XmlText("table-saved")]);
      cBad.insert(0, [pBad]);
      rBad.insert(0, [cBad]);
      tBad.insert(0, [rBad]);
      cOuter.insert(cOuter.length, [tBad]);
    });
    const update = Y.encodeStateAsUpdate(rogue);
    Y.applyUpdate(a.ydoc, update, "rogue-remote");
    Y.applyUpdate(b.ydoc, update, "rogue-remote");

    const converged = assertConvergedAndValid(
      clients.map((cl) => cl.instance),
      "concurrent-nesting-heal",
    );
    const json = JSON.stringify(converged);
    assert.ok(json.includes("depth4-saved"));
    assert.ok(json.includes("table-saved"));

    rogue.destroy();
    clients.forEach((cl) => cl.destroy());
  } finally {
    teardown();
  }
});

test("5. randomized offline edits converge identically and Yjs undo/redo stays isolated per client", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p-a",
          content: [{ type: "text", text: "Alpha" }],
        },
        {
          type: "paragraph",
          id: "p-b",
          content: [{ type: "text", text: "Beta" }],
        },
      ],
    };
    const { clients } = createClients(2, initial);
    const [a, b] = clients;

    // Isolated per-client undo/redo while online
    const posA = findPosByBlockId(a, "p-a") + 1;
    a.instance.editor.view.dispatch(
      a.instance.editor.view.state.tr.insertText(" [A1]", posA + 5),
    );
    a.collab.undoManager.stopCapturing();

    const posB = findPosByBlockId(b, "p-b") + 1;
    b.instance.editor.view.dispatch(
      b.instance.editor.view.state.tr.insertText(" [B1]", posB + 4),
    );
    b.collab.undoManager.stopCapturing();

    assertConvergedAndValid([a.instance, b.instance], "before-undo");

    // Client A undoes — must revert only [A1], keeping [B1] intact!
    assert.equal(a.instance.canUndo(), true);
    a.instance.undo();
    const afterUndo = assertConvergedAndValid(
      [a.instance, b.instance],
      "after-a-undo",
    );
    const afterUndoText = JSON.stringify(afterUndo);
    assert.equal(afterUndoText.includes("[A1]"), false);
    assert.equal(afterUndoText.includes("[B1]"), true);

    a.instance.redo();
    const afterRedo = assertConvergedAndValid(
      [a.instance, b.instance],
      "after-a-redo",
    );
    assert.equal(JSON.stringify(afterRedo).includes("[A1]"), true);

    // Randomized offline edit/reconnect sequence
    let seed = 42;
    const rand = () => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed / 0xffffffff;
    };
    for (let round = 0; round < 6; round += 1) {
      a.transport.disconnect();
      b.transport.disconnect();
      for (const [cl, tag] of [
        [a, `r${round}A`],
        [b, `r${round}B`],
      ] as const) {
        const view = cl.instance.editor.view;
        const size = view.state.doc.content.size;
        if (rand() < 0.5) {
          const p = view.state.schema.nodes.paragraph.create(
            { id: `p-${tag}` },
            [view.state.schema.text(`Line ${tag}`)],
          );
          view.dispatch(view.state.tr.insert(size, p));
        } else {
          const pos = Math.max(1, Math.min(size - 1, 2));
          view.dispatch(view.state.tr.insertText(`_${tag}`, pos));
        }
      }
      a.transport.connect();
      b.transport.connect();
      assertConvergedAndValid([a.instance, b.instance], `rand-round-${round}`);
    }

    clients.forEach((cl) => cl.destroy());
  } finally {
    teardown();
  }
});

test("6. blockPermissions blocks local readonly edits Fail-Closed while remote edits converge and trigger audit events", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p-locked",
          content: [{ type: "text", text: "Locked" }],
        },
        {
          type: "paragraph",
          id: "p-open",
          content: [{ type: "text", text: "Open" }],
        },
      ],
    };
    const { clients } = createClients(2, initial, {
      blockPermissions: { blocks: { "p-locked": "readonly" } },
    });
    const [a, b] = clients;

    // Local edit to p-locked on Alice MUST be blocked (Fail-Closed)
    const lockedPos = findPosByBlockId(a, "p-locked") + 1;
    a.instance.editor.view.dispatch(
      a.instance.editor.view.state.tr.insertText("X", lockedPos),
    );
    assert.equal(a.instance.getKdoc().content[0].content?.[0].text, "Locked");

    // Remote system-bypassed edit arriving from Bob MUST converge on Alice AND emit audit event
    const bobLockedPos = findPosByBlockId(b, "p-locked") + 1;
    b.instance.editor.view.dispatch(
      b.instance.editor.view.state.tr
        .insertText("!", bobLockedPos + 6)
        .setMeta(BLOCK_PERMISSION_BYPASS_META, "host"),
    );

    const converged = assertConvergedAndValid(
      [a.instance, b.instance],
      "remote-perm-audit",
    );
    assert.equal(converged.content[0].content?.[0].text, "Locked!");
    assert.ok(
      a.audits.length >= 1,
      "Alice must receive onRemotePermissionViolation audit event",
    );
    assert.equal(a.audits[0].blockId, "p-locked");
    assert.equal(a.audits[0].action, "edit");
    assert.equal(a.audits[0].origin, "remote");

    clients.forEach((cl) => cl.destroy());
  } finally {
    teardown();
  }
});

test("7. survives React StrictMode double-mount sharing one collab binding without losing sync or undo", () => {
  const teardown = setupDom();
  try {
    const initial: KDocDocument = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "sm-p1",
          content: [{ type: "text", text: "Hello" }],
        },
      ],
    };

    const hub = createInMemoryCollabHub();
    const docA = new Y.Doc();
    const docB = new Y.Doc();
    const alice = createKdocCollab({
      doc: docA,
      user: { id: "u-alice", name: "Alice", color: "#1a5e48" },
    });
    const bob = createKdocCollab({
      doc: docB,
      user: { id: "u-bob", name: "Bob", color: "#2563eb" },
    });

    const hostA1 = document.createElement("div");
    const hostA2 = document.createElement("div");
    const hostB = document.createElement("div");
    document.body.append(hostA1, hostA2, hostB);

    const aliceEditor1 = mountKdocEditorCore(hostA1, {
      value: initial,
      valueFormat: "kdoc",
      externalExtensions: alice.externalExtensions,
    });
    alice.seedIfEmpty(initial, aliceEditor1.editor.schema);

    const tA = createInMemoryCollabTransport(hub, {
      doc: alice.doc,
      awareness: alice.awareness,
    });
    const tB = createInMemoryCollabTransport(hub, {
      doc: bob.doc,
      awareness: bob.awareness,
    });
    const bobEditor = mountKdocEditorCore(hostB, {
      value: initial,
      valueFormat: "kdoc",
      externalExtensions: bob.externalExtensions,
    });

    // Simulate React StrictMode: mount second editor sharing the exact same
    // plugin instances BEFORE destroying the first editor.
    const aliceEditor2 = mountKdocEditorCore(hostA2, {
      value: initial,
      valueFormat: "kdoc",
      externalExtensions: alice.externalExtensions,
    });
    aliceEditor1.destroy();

    // Typing into aliceEditor2 must sync cleanly to bobEditor (no null view error)
    const viewA2 = aliceEditor2.editor.view;
    viewA2.dispatch(
      viewA2.state.tr.insertText(
        " StrictMode",
        viewA2.state.doc.content.size - 1,
      ),
    );
    const afterTyping = assertConvergedAndValid(
      [aliceEditor2, bobEditor],
      "strictmode-after-typing",
    );
    assert.equal(afterTyping.content[0].content?.[0].text, "Hello StrictMode");

    // Shared UndoManager must still work after stale view destruction
    assert.equal(aliceEditor2.canUndo(), true);
    aliceEditor2.undo();
    const afterUndo = assertConvergedAndValid(
      [aliceEditor2, bobEditor],
      "strictmode-after-undo",
    );
    assert.equal(afterUndo.content[0].content?.[0].text, "Hello");

    aliceEditor2.redo();
    const afterRedo = assertConvergedAndValid(
      [aliceEditor2, bobEditor],
      "strictmode-after-redo",
    );
    assert.equal(afterRedo.content[0].content?.[0].text, "Hello StrictMode");

    aliceEditor2.destroy();
    bobEditor.destroy();
    tA.destroy();
    tB.destroy();
    alice.destroy();
    bob.destroy();
    docA.destroy();
    docB.destroy();
    hostA1.remove();
    hostA2.remove();
    hostB.remove();
  } finally {
    teardown();
  }
});
