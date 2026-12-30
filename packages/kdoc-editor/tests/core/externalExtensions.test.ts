import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { Window } from "happy-dom";
import { Editor, Extension, Mark, Node } from "@tiptap/core";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import {
  blockPermissionPluginKey,
  composeExternalExtensions,
  createEditorExtensions,
  editorStatePlugins,
  type KdocExternalExtensionConfig,
  type KdocHistoryController,
  type SectionLifecycleEvent,
} from "../../src/core/index.ts";

let win: Window;
let keymapUsesMeta = false;
const savedGlobals = new Map<string, PropertyDescriptor | undefined>();

before(() => {
  keymapUsesMeta = /Mac|iP(hone|[oa]d)/.test(
    globalThis.navigator?.platform ?? "",
  );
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
  const keys = [
    "window",
    "document",
    "navigator",
    "HTMLElement",
    "Element",
    "Node",
    "Text",
    "DocumentFragment",
    "Event",
    "MouseEvent",
    "KeyboardEvent",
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
});

after(async () => {
  for (const [key, desc] of savedGlobals.entries()) {
    if (desc) Object.defineProperty(globalThis, key, desc);
    else delete (globalThis as Record<string, unknown>)[key];
  }
  await win?.close();
});

const pluginKeyOf = (plugin: Plugin): string =>
  String((plugin as unknown as { key?: string }).key ?? "");

test("editorStatePlugins orders all 4 external plugin slots around guards, history, and id repair", () => {
  const beforeGuards = new Plugin({
    key: new PluginKey("extBeforeGuards"),
  });
  const afterGuardsExplicit = new Plugin({
    key: new PluginKey("extAfterGuardsExplicit"),
  });
  const afterGuardsDefault = new Plugin({
    key: new PluginKey("extAfterGuardsDefault"),
  });
  const beforeIdRepair = new Plugin({
    key: new PluginKey("extBeforeIdRepair"),
  });
  const afterAll = new Plugin({
    key: new PluginKey("extAfterAll"),
  });

  const plugins = editorStatePlugins(
    {},
    {},
    {
      externalExtensions: {
        plugins: [
          { slot: "after-all", plugin: afterAll },
          { slot: "before-id-repair", plugin: beforeIdRepair },
          afterGuardsDefault,
          { slot: "after-guards", plugin: afterGuardsExplicit },
          { slot: "before-guards", plugin: beforeGuards },
        ],
      },
    },
  );

  const keys = plugins.map(pluginKeyOf);
  const idx = (prefix: string) =>
    keys.findIndex((k) => k === prefix || k.startsWith(prefix));

  const iBeforeGuards = idx("extBeforeGuards$");
  const iBlockPerm = idx("kdocBlockPermission$");
  const iHistory = idx("history$");
  const iAfterGuardsDefault = idx("extAfterGuardsDefault$");
  const iAfterGuardsExplicit = idx("extAfterGuardsExplicit$");
  const iTableEditing = idx("selectingCells$");
  const iBeforeIdRepair = idx("extBeforeIdRepair$");
  const iAfterAll = idx("extAfterAll$");

  assert.ok(iBeforeGuards >= 0, "before-guards plugin mounted");
  assert.ok(iBlockPerm >= 0, "blockPermission plugin mounted");
  assert.ok(iHistory >= 0, "builtin history plugin mounted");
  assert.ok(iTableEditing >= 0, "tableEditing plugin mounted");
  assert.ok(iAfterGuardsDefault >= 0, "bare plugin mounted in after-guards");
  assert.ok(iAfterGuardsExplicit >= 0, "explicit after-guards mounted");
  assert.ok(iBeforeIdRepair >= 0, "before-id-repair plugin mounted");
  assert.ok(iAfterAll >= 0, "after-all plugin mounted");

  assert.ok(
    iBeforeGuards < iBlockPerm,
    "before-guards precedes blockPermission",
  );
  assert.ok(iBlockPerm < iHistory, "blockPermission precedes history");
  assert.ok(iHistory < iAfterGuardsDefault, "history precedes after-guards");
  assert.ok(
    iAfterGuardsDefault < iAfterGuardsExplicit,
    "after-guards preserves registration order",
  );
  assert.ok(
    iAfterGuardsExplicit < iTableEditing,
    "after-guards precedes table plugins",
  );
  assert.ok(
    iTableEditing < iBeforeIdRepair,
    "table plugins precede before-id-repair",
  );
  assert.ok(iBeforeIdRepair < iAfterAll, "before-id-repair precedes after-all");
  assert.equal(iAfterAll, keys.length - 1, "after-all is the last plugin");
});

test("historyStrategy controls builtin history mounting and external shortcut delegation", () => {
  const modKey = keymapUsesMeta ? { metaKey: true } : { ctrlKey: true };

  // Default / builtin
  const builtinPlugins = editorStatePlugins(
    {},
    {},
    { externalExtensions: { historyStrategy: "builtin" } },
  );
  assert.ok(
    builtinPlugins.some((p) => pluginKeyOf(p).startsWith("history$")),
    "builtin strategy mounts ProseMirror history",
  );

  // Disabled
  const disabledPlugins = editorStatePlugins(
    {},
    {},
    { externalExtensions: { historyStrategy: "disabled" } },
  );
  assert.ok(
    !disabledPlugins.some((p) => pluginKeyOf(p).startsWith("history$")),
    "disabled strategy omits ProseMirror history",
  );

  const disabledEditor = new Editor({
    element: document.createElement("div"),
    extensions: createEditorExtensions({
      externalExtensions: { historyStrategy: "disabled" },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_1" },
          content: [{ type: "text", text: "init" }],
        },
      ],
    },
  });
  try {
    disabledEditor.commands.insertContent("!");
    assert.ok(
      !disabledEditor.state.plugins.some((p) =>
        pluginKeyOf(p).startsWith("history$"),
      ),
    );
    const modZHandled = disabledEditor.view.someProp("handleKeyDown", (fn) =>
      fn(
        disabledEditor.view,
        new KeyboardEvent("keydown", { key: "z", ...modKey }),
      ),
    );
    assert.ok(!modZHandled, "disabled history does not handle Mod-z");
    assert.match(disabledEditor.getText(), /!/);
  } finally {
    disabledEditor.destroy();
  }

  // External controller with shortcuts bound (default true)
  const calls: string[] = [];
  const controller: KdocHistoryController = {
    undo() {
      calls.push("undo");
      return true;
    },
    redo() {
      calls.push("redo");
      return true;
    },
  };
  const externalEditor = new Editor({
    element: document.createElement("div"),
    extensions: createEditorExtensions({
      externalExtensions: {
        historyStrategy: { mode: "external", controller },
      },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_ext" },
          content: [{ type: "text", text: "hello" }],
        },
      ],
    },
  });
  try {
    assert.ok(
      !externalEditor.state.plugins.some((p) =>
        pluginKeyOf(p).startsWith("history$"),
      ),
      "external strategy omits builtin history",
    );
    externalEditor.view.someProp("handleKeyDown", (fn) =>
      fn(
        externalEditor.view,
        new KeyboardEvent("keydown", { key: "z", ...modKey }),
      ),
    );
    externalEditor.view.someProp("handleKeyDown", (fn) =>
      fn(
        externalEditor.view,
        new KeyboardEvent("keydown", {
          key: "z",
          ...modKey,
          shiftKey: true,
        }),
      ),
    );
    externalEditor.view.someProp("handleKeyDown", (fn) =>
      fn(
        externalEditor.view,
        new KeyboardEvent("keydown", { key: "y", ...modKey }),
      ),
    );
    assert.deepEqual(calls, ["undo", "redo", "redo"]);
  } finally {
    externalEditor.destroy();
  }

  // External controller with bindShortcuts: false
  const unboundCalls: string[] = [];
  const unboundEditor = new Editor({
    element: document.createElement("div"),
    extensions: createEditorExtensions({
      externalExtensions: {
        historyStrategy: {
          mode: "external",
          controller: {
            undo() {
              unboundCalls.push("undo");
              return true;
            },
            redo() {
              unboundCalls.push("redo");
              return true;
            },
          },
          bindShortcuts: false,
        },
      },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_unbound" },
          content: [{ type: "text", text: "hello" }],
        },
      ],
    },
  });
  try {
    const handled = unboundEditor.view.someProp("handleKeyDown", (fn) =>
      fn(
        unboundEditor.view,
        new KeyboardEvent("keydown", { key: "z", ...modKey }),
      ),
    );
    assert.ok(!handled, "bindShortcuts: false leaves Mod-z unhandled");
    assert.deepEqual(unboundCalls, []);
  } finally {
    unboundEditor.destroy();
  }
});

test("classifyTransactionBypass allows remote CRDT edits on readonly blocks while blocking local edits", () => {
  const denied: string[] = [];
  const sectionEvents: SectionLifecycleEvent[] = [];
  const editor = new Editor({
    element: document.createElement("div"),
    extensions: createEditorExtensions({
      blockPermissions: {
        defaultPermission: {
          edit: false,
          delete: false,
          move: false,
          insertBefore: false,
          insertAfter: false,
          insertChild: false,
        },
      },
      onPermissionDenied: (e) => denied.push(e.action),
      onSectionUpdated: (e) => sectionEvents.push(e),
      externalExtensions: {
        classifyTransactionBypass: (tr) =>
          tr.getMeta("ySync$") ? "remote" : undefined,
      },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "section",
          attrs: { id: "sec_ro" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_ro" },
              content: [{ type: "text", text: "locked" }],
            },
          ],
        },
      ],
    },
  });

  try {
    // Verify plugin state sees readonly blocks.
    assert.equal(
      blockPermissionPluginKey.getState(editor.state)?.hasReadonlyBlocks,
      true,
    );

    // Local edit must stay Fail-Closed blocked.
    const localTr = editor.state.tr.insertText(" local", 3);
    editor.view.dispatch(localTr);
    assert.equal(editor.state.doc.textContent, "locked");
    assert.ok(denied.length > 0, "local readonly edit should emit denied");

    // Remote transaction classified as "remote" must pass through.
    const remoteTr = editor.state.tr
      .insertText(" remote", 8)
      .setMeta("ySync$", { origin: "peer-1" });
    editor.view.dispatch(remoteTr);
    assert.equal(editor.state.doc.textContent, "locked remote");
    assert.equal(sectionEvents.at(-1)?.origin, "remote");
  } finally {
    editor.destroy();
  }
});

test("disableBuiltinBlockIdRepair skips random id reassignment while preserving DOM handlers", () => {
  const extensions = createEditorExtensions({
    externalExtensions: {
      disableBuiltinBlockIdRepair: true,
    },
  });
  const editor = new Editor({
    element: document.createElement("div"),
    extensions,
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_keep" },
          content: [{ type: "text", text: "keep" }],
        },
      ],
    },
  });
  try {
    // Insert a paragraph explicitly without an id (simulating CRDT merge before repair).
    const tr = editor.state.tr.insert(
      editor.state.doc.content.size,
      editor.schema.nodes.paragraph!.create({ id: null }, [
        editor.schema.text("no-id"),
      ]),
    );
    editor.view.dispatch(tr);
    const ids: Array<string | null> = [];
    editor.state.doc.forEach((node) => {
      ids.push(node.attrs.id ?? null);
    });
    assert.deepEqual(ids, ["p_keep", null]);

    // DOM event handler (e.g., handlePaste) must still be wired on the plugin.
    const hasPasteHandler = editor.state.plugins.some(
      (p) => typeof p.props.handlePaste === "function",
    );
    assert.equal(hasPasteHandler, true);
  } finally {
    editor.destroy();
  }
});

test("closed-schema guard rejects external Node and Mark extensions while allowing behavior Extension", () => {
  const illegalNode = Node.create({
    name: "illegalCustomNode",
    group: "block",
  });
  const illegalMark = Mark.create({ name: "illegalCustomMark" });
  const markerKey = new PluginKey("legalBehaviorExt");
  const legalExtension = Extension.create({
    name: "legalBehaviorExt",
    addProseMirrorPlugins: () => [new Plugin({ key: markerKey })],
  });

  assert.throws(
    () =>
      createEditorExtensions({
        externalExtensions: { extensions: [illegalNode] },
      }),
    /customBlocks/i,
  );
  assert.throws(
    () =>
      createEditorExtensions({
        externalExtensions: { extensions: [illegalMark] },
      }),
    /customBlocks/i,
  );

  const editor = new Editor({
    element: document.createElement("div"),
    extensions: createEditorExtensions({
      externalExtensions: { extensions: [legalExtension] },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_ok" },
          content: [{ type: "text", text: "ok" }],
        },
      ],
    },
  });
  try {
    assert.ok(
      editor.state.plugins.some((p) =>
        pluginKeyOf(p).startsWith("legalBehaviorExt$"),
      ),
    );
  } finally {
    editor.destroy();
  }
});

test("composeExternalExtensions merges extensions, plugins, flags, historyStrategy, and bypass classifiers", () => {
  const p1 = new Plugin({ key: new PluginKey("p1") });
  const p2 = new Plugin({ key: new PluginKey("p2") });
  const e1 = Extension.create({ name: "e1" });
  const e2 = Extension.create({ name: "e2" });
  const ctrl1: KdocHistoryController = { undo() {}, redo() {} };
  const ctrl2: KdocHistoryController = { undo() {}, redo() {} };

  const c1: KdocExternalExtensionConfig = {
    extensions: [e1],
    plugins: [p1],
    historyStrategy: { mode: "external", controller: ctrl1 },
    disableBuiltinBlockIdRepair: false,
    classifyTransactionBypass: (tr) =>
      tr.getMeta("sourceA") ? "remote" : null,
  };
  const c2: KdocExternalExtensionConfig = {
    extensions: [e2],
    plugins: [{ slot: "after-all", plugin: p2 }],
    historyStrategy: { mode: "external", controller: ctrl2 },
    disableBuiltinBlockIdRepair: true,
    classifyTransactionBypass: (tr) =>
      tr.getMeta("sourceB") ? "system" : undefined,
  };

  const composed = composeExternalExtensions(undefined, c1, undefined, c2);
  assert.deepEqual(composed.extensions, [e1, e2]);
  assert.equal(composed.plugins?.length, 2);
  assert.deepEqual(composed.plugins?.[0], p1);
  assert.deepEqual(composed.plugins?.[1], { slot: "after-all", plugin: p2 });
  assert.equal(composed.disableBuiltinBlockIdRepair, true);
  assert.deepEqual(composed.historyStrategy, {
    mode: "external",
    controller: ctrl2,
  });

  const fakeTr = (meta: Record<string, unknown>) =>
    ({
      getMeta: (key: string) => meta[key],
    }) as Parameters<NonNullable<typeof composed.classifyTransactionBypass>>[0];

  assert.equal(
    composed.classifyTransactionBypass?.(fakeTr({ sourceA: true })),
    "remote",
  );
  assert.equal(
    composed.classifyTransactionBypass?.(fakeTr({ sourceB: true })),
    "system",
  );
  assert.equal(composed.classifyTransactionBypass?.(fakeTr({})), undefined);
});
