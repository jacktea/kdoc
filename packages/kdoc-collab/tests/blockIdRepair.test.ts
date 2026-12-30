import test from "node:test";
import assert from "node:assert/strict";
import * as Y from "yjs";
import { Schema, type Node as ProseMirrorNode } from "@tiptap/pm/model";
import { EditorState, Plugin } from "@tiptap/pm/state";
import { EditorView } from "@tiptap/pm/view";
import { Window } from "happy-dom";
import { ySyncPlugin } from "y-prosemirror";
import { BLOCK_PERMISSION_BYPASS_META } from "@jacktea/kdoc-editor/core";
import {
  createCollabBlockIdRepairPlugin,
  KDOC_COLLAB_ID_REPAIR_META,
} from "../src/blockIdRepair.ts";
import { KDOC_BLOCK_ID_RE } from "../src/docCodec.ts";

function withDom(run: () => void) {
  const win = new Window();
  const prevWindow = globalThis.window;
  const prevDoc = globalThis.document;
  const prevNode = globalThis.Node;
  const prevHTMLElement = globalThis.HTMLElement;
  const prevDOMParser = globalThis.DOMParser;
  const prevMutationObserver = globalThis.MutationObserver;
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
      window: { value: prevWindow, configurable: true },
      document: { value: prevDoc, configurable: true },
      Node: { value: prevNode, configurable: true },
      HTMLElement: { value: prevHTMLElement, configurable: true },
      DOMParser: { value: prevDOMParser, configurable: true },
      MutationObserver: { value: prevMutationObserver, configurable: true },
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
      toDOM: (node) => ["p", { "data-id": node.attrs.id ?? "" }, 0],
    },
    text: { group: "inline" },
  },
});

function collectIds(doc: ProseMirrorNode): string[] {
  const ids: string[] = [];
  doc.descendants((node) => {
    if (node.isBlock) ids.push(String(node.attrs.id ?? ""));
  });
  return ids;
}

test("blockIdRepair deterministically converges duplicate and invalid IDs using Yjs item coordinates in 1 pass without polluting history", () => {
  withDom(() => {
    const docA = new Y.Doc();
    const docB = new Y.Doc();
    const fragA = docA.getXmlFragment("kdoc");
    const fragB = docB.getXmlFragment("kdoc");

    // Seed identical duplicate + missing + invalid IDs into docA and sync to docB
    docA.transact(() => {
      const p1 = new Y.XmlElement("paragraph");
      p1.setAttribute("id", "dup-1");
      p1.insert(0, [new Y.XmlText("first")]);
      const p2 = new Y.XmlElement("paragraph");
      p2.setAttribute("id", "dup-1");
      p2.insert(0, [new Y.XmlText("second")]);
      const p3 = new Y.XmlElement("paragraph");
      p3.setAttribute("id", "!!!bad!!!");
      p3.insert(0, [new Y.XmlText("third")]);
      const p4 = new Y.XmlElement("paragraph");
      p4.insert(0, [new Y.XmlText("fourth")]);
      fragA.insert(0, [p1, p2, p3, p4]);
    });
    Y.applyUpdate(docB, Y.encodeStateAsUpdate(docA));

    const repairMetaSeen: Array<{
      bypass: unknown;
      addToHistory: unknown;
      repair: unknown;
    }> = [];
    const repairedA: string[][] = [];
    const repairedB: string[][] = [];

    const mount = (
      ydoc: Y.Doc,
      frag: Y.XmlFragment,
      repairedLog: string[][],
    ) => {
      const el = document.createElement("div");
      document.body.appendChild(el);
      const state = EditorState.create({
        schema,
        doc: schema.node("doc", null, [
          schema.node("paragraph", { id: "init" }),
        ]),
        plugins: [
          ySyncPlugin(frag),
          createCollabBlockIdRepairPlugin({
            doc: ydoc,
            onBlockIdRepaired: (ids) => repairedLog.push([...ids]),
          }),
          new Plugin({
            state: {
              init: () => null,
              apply: (tr) => {
                if (tr.getMeta(KDOC_COLLAB_ID_REPAIR_META)) {
                  repairMetaSeen.push({
                    bypass: tr.getMeta(BLOCK_PERMISSION_BYPASS_META),
                    addToHistory: tr.getMeta("addToHistory"),
                    repair: tr.getMeta(KDOC_COLLAB_ID_REPAIR_META),
                  });
                }
                return null;
              },
            },
          }),
        ],
      });
      return new EditorView(el, { state });
    };

    const viewA = mount(docA, fragA, repairedA);
    const viewB = mount(docB, fragB, repairedB);

    const idsA = collectIds(viewA.state.doc);
    const idsB = collectIds(viewB.state.doc);

    assert.equal(idsA.length, 4);
    assert.equal(idsA[0], "dup-1");
    assert.equal(new Set(idsA).size, 4);
    for (const id of idsA) {
      assert.match(id, KDOC_BLOCK_ID_RE);
    }
    assert.match(idsA[1], /^b_y_/);
    assert.match(idsA[2], /^b_y_/);
    assert.match(idsA[3], /^b_y_/);
    assert.deepEqual(idsA, idsB);
    assert.equal(repairedA.length, 1);
    assert.equal(repairedB.length, 1);
    assert.ok(repairMetaSeen.length >= 1);
    for (const meta of repairMetaSeen) {
      assert.equal(meta.bypass, "system");
      assert.equal(meta.addToHistory, false);
      assert.equal(meta.repair, true);
    }

    viewA.destroy();
    viewB.destroy();
    docA.destroy();
    docB.destroy();
  });
});

test("blockIdRepair does not emit false-positive oscillation warning when a repair-meta transaction leaves all IDs valid", () => {
  withDom(() => {
    const ydoc = new Y.Doc();
    const frag = ydoc.getXmlFragment("kdoc");
    ydoc.transact(() => {
      const p1 = new Y.XmlElement("paragraph");
      p1.setAttribute("id", "dup-single");
      p1.insert(0, [new Y.XmlText("first")]);
      const p2 = new Y.XmlElement("paragraph");
      p2.setAttribute("id", "dup-single");
      p2.insert(0, [new Y.XmlText("second")]);
      frag.insert(0, [p1, p2]);
    });

    const oscillations: string[] = [];
    const repaired: string[][] = [];
    const warnings: unknown[][] = [];
    const origWarn = console.warn;
    console.warn = (...args: unknown[]) => {
      warnings.push(args);
    };

    const el = document.createElement("div");
    document.body.appendChild(el);
    let view: EditorView | undefined;
    try {
      const state = EditorState.create({
        schema,
        doc: schema.node("doc", null, [
          schema.node("paragraph", { id: "init" }),
        ]),
        plugins: [
          ySyncPlugin(frag),
          createCollabBlockIdRepairPlugin({
            doc: ydoc,
            onBlockIdRepaired: (ids) => repaired.push([...ids]),
            onRepairOscillation: (msg) => oscillations.push(msg),
          }),
        ],
      });
      view = new EditorView(el, { state });

      // Simulate ProseMirror re-running appendTransaction with only a repair-tagged
      // transaction after the single-pass repair has already converged.
      view.dispatch(
        view.state.tr
          .insertText("!", 1)
          .setMeta(KDOC_COLLAB_ID_REPAIR_META, true),
      );

      const ids = collectIds(view.state.doc);
      assert.equal(ids.length, 2);
      assert.equal(new Set(ids).size, 2);
      for (const id of ids) {
        assert.match(id, KDOC_BLOCK_ID_RE);
      }
      assert.equal(repaired.length, 1);
      assert.deepEqual(oscillations, []);
      assert.deepEqual(warnings, []);

      // True oscillation: another repair-only pass while invalid/duplicate IDs remain
      view.dispatch(
        view.state.tr.insert(
          view.state.doc.content.size,
          schema.node("paragraph", { id: "dup-single" }, [
            schema.text("again"),
          ]),
        ),
      );
      assert.equal(repaired.length, 2);
      view.dispatch(
        view.state.tr
          .insert(
            view.state.doc.content.size,
            schema.node("paragraph", { id: "dup-single" }, [
              schema.text("loop"),
            ]),
          )
          .setMeta(KDOC_COLLAB_ID_REPAIR_META, true),
      );
      assert.equal(oscillations.length, 1);
      assert.equal(warnings.length, 1);
    } finally {
      console.warn = origWarn;
      view?.destroy();
      ydoc.destroy();
    }
  });
});
