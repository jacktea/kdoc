import { after, before, describe, test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { Window } from "happy-dom";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import type { KdocHistoryController } from "../../src/core/index.ts";

let win: Window;
let mountKdocEditorCore: typeof import("../../dist/core/index.js").mountKdocEditorCore;
const savedGlobals = new Map<string, PropertyDescriptor | undefined>();

before(async () => {
  win = new Window({ url: "http://localhost:5173/", width: 1280, height: 900 });
  if (typeof win.ResizeObserver === "undefined") {
    class MockResizeObserver {
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    (win as unknown as { ResizeObserver: unknown }).ResizeObserver =
      MockResizeObserver;
  }
  if (!win.HTMLElement.prototype.scrollIntoView) {
    win.HTMLElement.prototype.scrollIntoView = () => {};
  }
  const keys = [
    "window",
    "document",
    "navigator",
    "HTMLElement",
    "HTMLButtonElement",
    "HTMLInputElement",
    "HTMLTextAreaElement",
    "HTMLSelectElement",
    "HTMLFormElement",
    "HTMLTableElement",
    "Element",
    "Node",
    "Text",
    "DocumentFragment",
    "Event",
    "MouseEvent",
    "PointerEvent",
    "KeyboardEvent",
    "CustomEvent",
    "DOMParser",
    "MutationObserver",
    "ResizeObserver",
    "getComputedStyle",
    "requestAnimationFrame",
    "cancelAnimationFrame",
  ];
  for (const key of keys) {
    savedGlobals.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    Object.defineProperty(globalThis, key, {
      configurable: true,
      writable: true,
      value: (win as unknown as Record<string, unknown>)[key],
    });
  }
  ({ mountKdocEditorCore } = await import("../../dist/core/index.js"));
});

after(async () => {
  for (const [key, desc] of savedGlobals.entries()) {
    if (desc) Object.defineProperty(globalThis, key, desc);
    else delete (globalThis as Record<string, unknown>)[key];
  }
  await win?.close();
});

const distCoreDir = fileURLToPath(new URL("../../dist/core/", import.meta.url));

function listJsFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...listJsFiles(full));
    else if (/\.js$/.test(entry.name)) out.push(full);
  }
  return out;
}

describe("@jacktea/kdoc-editor/core (mountKdocEditorCore)", () => {
  test("dist/core has zero react, react-dom, or @tiptap/react imports", () => {
    const files = listJsFiles(distCoreDir);
    assert.ok(files.length > 0, "expected built dist/core/**/*.js files");
    const forbidden =
      /(?:from\s+|import\s*\(\s*)["'](?:react|react-dom|@tiptap\/react)(?:\/[^"']*)?["']/;
    const violations: string[] = [];
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      if (forbidden.test(text)) {
        violations.push(file);
      }
    }
    assert.deepEqual(
      violations,
      [],
      `Found React runtime imports in dist/core:\n${violations.join("\n")}`,
    );
  });

  test("full imperative lifecycle: get/set formats, edit, readOnly, undo/redo/clearHistory, blockPermissions, find/replace, aiSuggestions, destroy", async () => {
    const container = document.createElement("div");
    container.id = "core-mount-stage";
    document.body.appendChild(container);
    const changes: string[] = [];

    const instance = mountKdocEditorCore("#core-mount-stage", {
      value: "<h2>Core Title</h2><p>alpha beta alpha</p>",
      valueFormat: "html",
      onValueChange: (val) => changes.push(val.html),
    });

    try {
      // Initial readback in all 3 formats
      const initial = instance.getValue();
      assert.equal(initial.kdoc.schema, "kdoc");
      assert.match(initial.html, /Core Title/);
      assert.ok(instance.getJSON()?.content?.length);
      const asyncHtml = await instance.getHtmlAsync();
      assert.match(asyncHtml, /alpha beta alpha/);

      // Edit & undo/redo/clearHistory
      instance.editor.commands.focus("end");
      instance.editor.commands.insertContent(" gamma");
      assert.match(instance.getHtml(), /gamma/);
      assert.equal(instance.canUndo(), true);
      assert.ok(changes.length > 0);
      instance.undo();
      assert.doesNotMatch(instance.getHtml(), /gamma/);
      assert.equal(instance.canRedo(), true);
      instance.redo();
      assert.match(instance.getHtml(), /gamma/);
      assert.equal(instance.clearHistory(), true);
      assert.equal(instance.canUndo(), false);

      // setValue (kdoc) & setHtml & replaceDocument
      const okHtml = instance.setHtml("<p>hello world hello</p>");
      assert.equal(okHtml, true);
      assert.match(instance.getHtml(), /hello world hello/);

      const kdocDoc = instance.getKdoc();
      const firstId = kdocDoc.content[0]?.id as string;
      assert.ok(firstId);
      assert.equal(instance.scrollToBlock(firstId, { highlightMs: 0 }), true);

      // Find & replace (respecting readonly blockPermissions)
      const matches = instance.findMatches({ query: "hello" });
      assert.equal(matches.length, 2);
      const repOne = instance.replaceCurrentMatch("hi");
      assert.equal(repOne.replaced, true);
      assert.match(instance.getHtml(), /hi world hello/);
      const repAll = instance.replaceAllMatches("hi", "bye");
      assert.equal(repAll.replacedCount, 1);
      assert.match(instance.getHtml(), /bye world hello/);
      instance.clearFind();

      // Block permissions hot-update
      instance.setBlockPermissions({
        defaultPermission: {
          edit: false,
          delete: false,
          move: false,
          insertBefore: false,
          insertAfter: false,
          insertChild: false,
        },
      });
      const blockedRes = instance.replaceAllMatches("hello", "blocked");
      assert.equal(blockedRes.replacedCount, 0);
      assert.equal(blockedRes.skippedReadonlyCount, 1);
      assert.match(instance.getHtml(), /hello/);

      // Re-enable permissions for AI suggestions
      instance.setBlockPermissions({});
      const nextKdoc = structuredClone(instance.getKdoc()) as {
        schema: string;
        version: number;
        type: string;
        content: Array<{
          type: string;
          id: string;
          content?: Array<{ type: string; text?: string }>;
        }>;
      };
      nextKdoc.content[0]!.content = [
        { type: "text", text: "AI revised sentence" },
      ];
      const session = instance.setAiSuggestions(nextKdoc);
      assert.ok(session && session.items.length > 0);
      assert.equal(instance.getAiSuggestionReviewState()?.items.length, 1);
      assert.ok(instance.stepAiSuggestion(1));
      const applied = instance.acceptAllAiSuggestions();
      assert.equal(applied.ok, true);
      assert.match(instance.getHtml(), /AI revised sentence/);
      instance.clearAiSuggestions();
      assert.equal(instance.getAiSuggestionReviewState(), null);

      // readOnly toggle
      instance.setReadOnly(true);
      assert.equal(instance.editor.isEditable, false);
      instance.setReadOnly(false);
      assert.equal(instance.editor.isEditable, true);

      // replaceDocument
      const replacedOk = instance.replaceDocument(
        {
          schema: "kdoc",
          version: 1,
          type: "document",
          content: [
            {
              type: "paragraph",
              id: "p_replaced",
              content: [{ type: "text", text: "replaced doc" }],
            },
          ],
        },
        { addToHistory: false, emitUpdate: false },
      );
      assert.equal(replacedOk, true);
      assert.match(instance.getHtml(), /replaced doc/);
    } finally {
      instance.destroy();
      assert.equal(container.querySelector(".kdoc-editor-core-host"), null);
      container.remove();
    }
  });

  test("externalExtensions delegates history controller and mounts custom plugins", () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const ops: string[] = [];
    const customPluginKey = new PluginKey("coreExtMarker");
    const controller: KdocHistoryController = {
      undo() {
        ops.push("undo");
        return true;
      },
      redo() {
        ops.push("redo");
        return true;
      },
      canUndo() {
        ops.push("canUndo");
        return true;
      },
      canRedo() {
        ops.push("canRedo");
        return false;
      },
      clearHistory() {
        ops.push("clearHistory");
        return true;
      },
    };
    const instance = mountKdocEditorCore(host, {
      value: {
        type: "doc",
        content: [
          {
            type: "paragraph",
            attrs: { id: "p_1" },
            content: [{ type: "text", text: "ext" }],
          },
        ],
      },
      valueFormat: "tiptap",
      externalExtensions: {
        plugins: [new Plugin({ key: customPluginKey })],
        historyStrategy: { mode: "external", controller },
      },
    });
    try {
      assert.ok(
        instance.editor.state.plugins.some((p) =>
          String((p as unknown as { key?: string }).key ?? "").startsWith(
            "coreExtMarker$",
          ),
        ),
      );
      instance.undo();
      instance.redo();
      assert.equal(instance.canUndo(), true);
      assert.equal(instance.canRedo(), false);
      assert.equal(instance.clearHistory(), true);
      assert.deepEqual(ops, [
        "undo",
        "redo",
        "canUndo",
        "canRedo",
        "clearHistory",
      ]);
    } finally {
      instance.destroy();
      host.remove();
    }
  });
});
