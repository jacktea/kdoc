import test from "node:test";
import assert from "node:assert/strict";
import * as Y from "yjs";
import { Window } from "happy-dom";
import { Schema, type Node as ProseMirrorNode } from "@tiptap/pm/model";
import { EditorState } from "@tiptap/pm/state";
import { EditorView } from "@tiptap/pm/view";
import { ySyncPlugin } from "y-prosemirror";
import { BLOCK_PERMISSION_BYPASS_META } from "@jacktea/kdoc-editor/core";
import {
  attachYjsEmptyContainerGuard,
  createCollabInvariantGuardPlugin,
} from "../src/invariantGuard.ts";
import type { KdocCollabPermissionAuditEvent } from "../src/types.ts";

function withDom(run: () => void) {
  const win = new Window();
  const prev = {
    window: globalThis.window,
    document: globalThis.document,
    Node: globalThis.Node,
    HTMLElement: globalThis.HTMLElement,
    DOMParser: globalThis.DOMParser,
    MutationObserver: globalThis.MutationObserver,
  };
  Object.defineProperties(globalThis, {
    window: { value: win, configurable: true },
    document: { value: win.document, configurable: true },
    Node: { value: win.Node, configurable: true },
    HTMLElement: { value: win.HTMLElement, configurable: true },
    DOMParser: { value: win.DOMParser, configurable: true },
    MutationObserver: { value: win.MutationObserver, configurable: true },
  });
  try {
    run();
  } finally {
    Object.defineProperties(globalThis, {
      window: { value: prev.window, configurable: true },
      document: { value: prev.document, configurable: true },
      Node: { value: prev.Node, configurable: true },
      HTMLElement: { value: prev.HTMLElement, configurable: true },
      DOMParser: { value: prev.DOMParser, configurable: true },
      MutationObserver: { value: prev.MutationObserver, configurable: true },
    });
    win.close();
  }
}

const schema = new Schema({
  nodes: {
    doc: { content: "block+" },
    paragraph: {
      group: "block",
      content: "inline*",
      attrs: { id: { default: null } },
      toDOM: () => ["p", 0],
    },
    callout: {
      group: "block",
      content: "block+",
      attrs: { id: { default: null }, type: { default: "info" } },
      toDOM: () => ["div", { class: "callout" }, 0],
    },
    blockquote: {
      group: "block",
      content: "block+",
      attrs: { id: { default: null } },
      toDOM: () => ["blockquote", 0],
    },
    details: {
      group: "block",
      content: "block+",
      attrs: { id: { default: null }, summary: { default: "" } },
      toDOM: () => ["details", 0],
    },
    table: {
      group: "block",
      content: "tableRow+",
      attrs: { id: { default: null } },
      toDOM: () => ["table", ["tbody", 0]],
    },
    tableRow: {
      content: "(tableCell | tableHeader)+",
      attrs: { id: { default: null } },
      toDOM: () => ["tr", 0],
    },
    tableCell: {
      content: "block+",
      attrs: { id: { default: null } },
      toDOM: () => ["td", 0],
    },
    tableHeader: {
      content: "block+",
      attrs: { id: { default: null } },
      toDOM: () => ["th", 0],
    },
    text: { group: "inline" },
  },
});

test("invariantGuard blocks local nesting violations and heals remote empty containers and nested tables", () => {
  withDom(() => {
    const ydoc = new Y.Doc();
    const frag = ydoc.getXmlFragment("kdoc");
    const detach = attachYjsEmptyContainerGuard(ydoc, frag);
    const healedEvents: string[][] = [];

    // Start with a callout containing one paragraph
    ydoc.transact(() => {
      const callout = new Y.XmlElement("callout");
      callout.setAttribute("id", "c1");
      const p = new Y.XmlElement("paragraph");
      p.setAttribute("id", "p1");
      p.insert(0, [new Y.XmlText("inside")]);
      callout.insert(0, [p]);
      frag.insert(0, [callout]);
    });

    const el = document.createElement("div");
    document.body.appendChild(el);
    const state = EditorState.create({
      schema,
      plugins: [
        ySyncPlugin(frag),
        createCollabInvariantGuardPlugin({
          doc: ydoc,
          onInvariantHealed: (ev) => healedEvents.push([...ev]),
        }),
      ],
    });
    const view = new EditorView(el, { state });

    // Local edit trying to insert a table inside a table must be blocked
    const innerTable = schema.node("table", { id: "t2" }, [
      schema.node("tableRow", { id: "tr2" }, [
        schema.node("tableCell", { id: "td2" }, [
          schema.node("paragraph", { id: "p-in-t2" }),
        ]),
      ]),
    ]);
    const outerTable = schema.node("table", { id: "t1" }, [
      schema.node("tableRow", { id: "tr1" }, [
        schema.node("tableCell", { id: "td1" }, [
          schema.node("paragraph", { id: "p-in-t1" }),
        ]),
      ]),
    ]);
    // Insert valid outer table with system bypass first
    view.dispatch(
      view.state.tr
        .insert(view.state.doc.content.size, outerTable)
        .setMeta(BLOCK_PERMISSION_BYPASS_META, "system"),
    );
    const cellPos = (() => {
      let found = -1;
      view.state.doc.descendants((node, pos) => {
        if (node.type.name === "tableCell" && node.attrs.id === "td1") {
          found = pos + 1;
        }
      });
      return found;
    })();
    assert.ok(cellPos > 0);
    const beforeBlocked = view.state.doc;
    view.dispatch(view.state.tr.insert(cellPos, innerTable));
    assert.equal(
      view.state.doc,
      beforeBlocked,
      "local table-in-table must be blocked",
    );

    // Remote delete of callout's last child must preserve callout with an empty paragraph
    const calloutY = frag.get(0) as Y.XmlElement;
    ydoc.transact(() => {
      calloutY.delete(0, calloutY.length);
    }, "remote-peer");
    assert.equal(calloutY.length, 1);
    assert.equal((calloutY.get(0) as Y.XmlElement).nodeName, "paragraph");
    assert.equal(view.state.doc.firstChild?.type.name, "callout");
    assert.equal(view.state.doc.firstChild?.childCount, 1);

    // Remote nested table must be flattened preserving inner text
    const remoteDoc = new Y.Doc();
    Y.applyUpdate(remoteDoc, Y.encodeStateAsUpdate(ydoc));
    const remoteFrag = remoteDoc.getXmlFragment("kdoc");
    remoteDoc.transact(() => {
      const tableY = remoteFrag.get(1) as Y.XmlElement;
      const rowY = tableY.get(0) as Y.XmlElement;
      const cellY = rowY.get(0) as Y.XmlElement;
      const nestedT = new Y.XmlElement("table");
      nestedT.setAttribute("id", "t-nested");
      const nestedR = new Y.XmlElement("tableRow");
      nestedR.setAttribute("id", "tr-nested");
      const nestedC = new Y.XmlElement("tableCell");
      nestedC.setAttribute("id", "tc-nested");
      const nestedP = new Y.XmlElement("paragraph");
      nestedP.setAttribute("id", "p-nested");
      nestedP.insert(0, [new Y.XmlText("preserved")]);
      nestedC.insert(0, [nestedP]);
      nestedR.insert(0, [nestedC]);
      nestedT.insert(0, [nestedR]);
      cellY.insert(cellY.length, [nestedT]);
    });
    Y.applyUpdate(ydoc, Y.encodeStateAsUpdate(remoteDoc), "remote-peer");

    const hasNestedTable = (doc: ProseMirrorNode) => {
      let nested = false;
      const walk = (n: ProseMirrorNode, inTable: boolean) => {
        if (n.type.name === "table" && inTable) nested = true;
        n.forEach((child) => walk(child, inTable || n.type.name === "table"));
      };
      walk(doc, false);
      return nested;
    };
    assert.equal(hasNestedTable(view.state.doc), false);
    assert.ok(view.state.doc.textContent.includes("preserved"));
    assert.ok(healedEvents.length >= 1);

    detach();
    view.destroy();
    remoteDoc.destroy();
    ydoc.destroy();
  });
});

test("invariantGuard emits onRemotePermissionViolation when remote update modifies a readonly block", () => {
  withDom(() => {
    const ydoc = new Y.Doc();
    const frag = ydoc.getXmlFragment("kdoc");
    ydoc.transact(() => {
      const p = new Y.XmlElement("paragraph");
      p.setAttribute("id", "p-ro");
      p.insert(0, [new Y.XmlText("locked")]);
      frag.insert(0, [p]);
    });
    const audits: KdocCollabPermissionAuditEvent[] = [];
    const el = document.createElement("div");
    document.body.appendChild(el);
    const state = EditorState.create({
      schema,
      plugins: [
        ySyncPlugin(frag),
        createCollabInvariantGuardPlugin({
          doc: ydoc,
          blockPermissions: { blocks: { "p-ro": "readonly" } },
          onRemotePermissionViolation: (ev) => audits.push(ev),
        }),
      ],
    });
    const view = new EditorView(el, { state });

    const remoteDoc = new Y.Doc();
    Y.applyUpdate(remoteDoc, Y.encodeStateAsUpdate(ydoc));
    remoteDoc.transact(() => {
      const p = remoteDoc.getXmlFragment("kdoc").get(0) as Y.XmlElement;
      const t = p.get(0) as Y.XmlText;
      t.insert(t.length, " mutated");
    });
    Y.applyUpdate(ydoc, Y.encodeStateAsUpdate(remoteDoc), "remote-peer");

    assert.equal(view.state.doc.textContent, "locked mutated");
    assert.equal(audits.length, 1);
    assert.equal(audits[0].action, "edit");
    assert.equal(audits[0].blockId, "p-ro");
    assert.equal(audits[0].origin, "remote");

    view.destroy();
    remoteDoc.destroy();
    ydoc.destroy();
  });
});
