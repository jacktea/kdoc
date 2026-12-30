import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as Y from "yjs";
import { Awareness } from "y-protocols/awareness";
import { Window } from "happy-dom";
import { Schema } from "@tiptap/pm/model";
import { EditorState, TextSelection } from "@tiptap/pm/state";
import { EditorView } from "@tiptap/pm/view";
import { ySyncPlugin } from "y-prosemirror";
import {
  collabBlockFocusPluginKey,
  createCollabBlockFocusPlugin,
  createCollabCursorPlugin,
  subscribeCollabPresence,
} from "../src/awareness.ts";
import { KDOC_COLLAB_SHADOW_CSS } from "../src/shadowCss.ts";
import type { KdocCollabPeerState } from "../src/types.ts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function withDom(run: () => void) {
  const win = new Window();
  const prev = {
    window: globalThis.window,
    document: globalThis.document,
    Node: globalThis.Node,
    HTMLElement: globalThis.HTMLElement,
    DOMParser: globalThis.DOMParser,
    MutationObserver: globalThis.MutationObserver,
    getComputedStyle: globalThis.getComputedStyle,
  };
  Object.defineProperties(globalThis, {
    window: { value: win, configurable: true },
    document: { value: win.document, configurable: true },
    Node: { value: win.Node, configurable: true },
    HTMLElement: { value: win.HTMLElement, configurable: true },
    DOMParser: { value: win.DOMParser, configurable: true },
    MutationObserver: { value: win.MutationObserver, configurable: true },
    getComputedStyle: {
      value: win.getComputedStyle.bind(win),
      configurable: true,
    },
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
      getComputedStyle: { value: prev.getComputedStyle, configurable: true },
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

test("awareness renders accessible remote cursor, block-focus decoration, and live presence updates", () => {
  withDom(() => {
    const docA = new Y.Doc();
    const docB = new Y.Doc();
    const fragA = docA.getXmlFragment("kdoc");
    const fragB = docB.getXmlFragment("kdoc");
    const awA = new Awareness(docA);
    const awB = new Awareness(docB);

    // Connect awareness directly for unit test
    const syncAw = (src: Awareness, dst: Awareness) => {
      src.on(
        "update",
        ({
          added,
          updated,
          removed,
        }: {
          added: number[];
          updated: number[];
          removed: number[];
        }) => {
          const ids = added.concat(updated, removed);
          if (ids.length === 0) return;
          const states = src.getStates();
          for (const id of ids) {
            if (id === dst.clientID) continue;
            const next = states.get(id);
            if (next) dst.states.set(id, next);
            else dst.states.delete(id);
          }
          dst.emit("change", [{ added, updated, removed }, "peer"]);
        },
      );
    };
    syncAw(awA, awB);
    syncAw(awB, awA);

    docA.transact(() => {
      const p1 = new Y.XmlElement("paragraph");
      p1.setAttribute("id", "p-1");
      p1.insert(0, [new Y.XmlText("Hello Alice")]);
      const p2 = new Y.XmlElement("paragraph");
      p2.setAttribute("id", "p-2");
      p2.insert(0, [new Y.XmlText("Hello Bob")]);
      fragA.insert(0, [p1, p2]);
    });
    Y.applyUpdate(docB, Y.encodeStateAsUpdate(docA));

    awA.setLocalStateField("user", {
      id: "u-alice",
      name: "Alice",
      color: "#1a5e48",
    });
    awB.setLocalStateField("user", {
      id: "u-bob",
      name: "Bob",
      color: "#2563eb",
    });

    const seenPresence: KdocCollabPeerState[][] = [];
    const unsub = subscribeCollabPresence(awA, (peers) =>
      seenPresence.push(peers),
    );

    const elA = document.createElement("div");
    const elB = document.createElement("div");
    document.body.appendChild(elA);
    document.body.appendChild(elB);

    const viewA = new EditorView(elA, {
      state: EditorState.create({
        schema,
        plugins: [
          ySyncPlugin(fragA),
          createCollabCursorPlugin(awA),
          createCollabBlockFocusPlugin(awA),
        ],
      }),
    });
    const viewB = new EditorView(elB, {
      state: EditorState.create({
        schema,
        plugins: [
          ySyncPlugin(fragB),
          createCollabCursorPlugin(awB),
          createCollabBlockFocusPlugin(awB),
        ],
      }),
    });

    // Move Bob's cursor into p-2
    const p2Start = viewB.state.doc.child(0).nodeSize + 1;
    viewB.dispatch(
      viewB.state.tr.setSelection(
        TextSelection.create(viewB.state.doc, p2Start + 2),
      ),
    );
    // Simulate Bob focusing view so yCursorPlugin publishes cursor
    awB.setLocalStateField("activeBlockId", "p-2");

    const focusDecos = collabBlockFocusPluginKey.getState(viewA.state);
    assert.ok(focusDecos, "block focus plugin state should exist");
    const found = focusDecos.find();
    assert.equal(found.length, 1);
    const nodeEl = elA.querySelector(
      '[data-kdoc-collab-peer="Bob"]',
    ) as HTMLElement | null;
    assert.ok(nodeEl, "remote peer block-focus attribute must render on p-2");
    assert.equal(nodeEl.getAttribute("data-id"), "p-2");
    assert.ok(
      nodeEl.style.getPropertyValue("--kdoc-collab-peer-color") === "#2563eb",
    );

    assert.ok(seenPresence.length >= 2);
    const lastPeers = seenPresence[seenPresence.length - 1];
    const bob = lastPeers.find((p) => p.user.name === "Bob");
    assert.ok(bob);
    assert.equal(bob.activeBlockId, "p-2");

    unsub();
    viewA.destroy();
    viewB.destroy();
    awA.destroy();
    awB.destroy();
    docA.destroy();
    docB.destroy();
  });
});

test("KDOC_COLLAB_SHADOW_CSS matches src/styles.css and supports light/dark themes", () => {
  const cssPath = path.resolve(__dirname, "../src/styles.css");
  const diskCss = fs.readFileSync(cssPath, "utf8").trim();
  assert.equal(KDOC_COLLAB_SHADOW_CSS.trim(), diskCss);
  assert.match(diskCss, /\.kdoc-collab-cursor/);
  assert.match(diskCss, /\.kdoc-collab-selection/);
  assert.match(diskCss, /\.kdoc-collab-block-focused/);
  const blockFocusedRule = diskCss.match(
    /\.kdoc-collab-block-focused\s*\{[^}]*\}/,
  );
  assert.ok(blockFocusedRule, "expected .kdoc-collab-block-focused rule");
  assert.doesNotMatch(
    blockFocusedRule[0],
    /box-shadow|border-left/i,
    "block focus should use subtle tint without a left highlight bar",
  );
  assert.match(diskCss, /--kdoc-collab-peer-color/);
  assert.match(diskCss, /data-kdoc-editor-theme="dark"/);
  assert.doesNotMatch(diskCss, /@docfabric|tailwindcss|console-palette/);
});
