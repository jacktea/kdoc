import { after, before, describe, test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Window } from "happy-dom";
import * as React from "react";
import { act } from "react";
import type { Root } from "react-dom/client";
import { getSchema, type Editor, type JSONContent } from "@tiptap/core";
import { EditorState } from "@tiptap/pm/state";
import { EditorView } from "@tiptap/pm/view";
import {
  createAnnotationThreadController,
  editorExtensions,
  editorStatePlugins,
  setFindReplaceState,
  type AnnotationAnchor,
} from "../../src/core/index.ts";
import type { KdocEditorHandle } from "../../src/react/KdocEditor.tsx";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const editorStylesCss = fs.readFileSync(
  path.resolve(__dirname, "../../src/core/styles.css"),
  "utf8",
);

let win: Window;
const savedGlobals = new Map<string, PropertyDescriptor | undefined>();

let createRoot: typeof import("react-dom/client").createRoot;
let KdocEditor: typeof import("../../src/react/KdocEditor.tsx").KdocEditor;
let FindReplacePanel: typeof import("../../src/react/chrome/FindReplacePanel.tsx").FindReplacePanel;
let AnnotationThreadSidebar: typeof import("../../src/react/chrome/AnnotationThreadSidebar.tsx").AnnotationThreadSidebar;
let BlockHandleMenu: typeof import("../../src/react/chrome/BlockHandleMenu.tsx").BlockHandleMenu;
let TablePopToolbar: typeof import("../../src/react/chrome/TablePopToolbar.tsx").TablePopToolbar;
let ColumnPopToolbar: typeof import("../../src/react/chrome/ColumnPopToolbar.tsx").ColumnPopToolbar;
let Dialog: typeof import("../../src/react/chrome/EditorPrimitives.tsx").Dialog;
let DialogContent: typeof import("../../src/react/chrome/EditorPrimitives.tsx").DialogContent;
let DialogTitle: typeof import("../../src/react/chrome/EditorPrimitives.tsx").DialogTitle;
let useFindReplace: typeof import("../../src/react/useFindReplace.ts").useFindReplace;
let useAnnotationThreads: typeof import("../../src/react/useAnnotationThreads.ts").useAnnotationThreads;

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
  const rect = {
    x: 40,
    y: 40,
    top: 40,
    left: 40,
    bottom: 64,
    right: 240,
    width: 200,
    height: 24,
    toJSON() {
      return this;
    },
  } as DOMRect;
  win.HTMLElement.prototype.getBoundingClientRect = () => rect;
  win.Range.prototype.getBoundingClientRect = () => rect;
  win.Range.prototype.getClientRects = () =>
    Object.assign([rect], {
      item: (i: number) => (i === 0 ? rect : null),
    }) as unknown as DOMRectList;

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
    "HTMLDivElement",
    "HTMLSpanElement",
    "HTMLDetailsElement",
    "SVGElement",
    "Element",
    "Node",
    "NodeFilter",
    "Text",
    "Range",
    "DocumentFragment",
    "Event",
    "InputEvent",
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
  Object.defineProperty(globalThis, "IS_REACT_ACT_ENVIRONMENT", {
    configurable: true,
    writable: true,
    value: true,
  });

  ({ createRoot } = await import("react-dom/client"));
  const reactBarrel = await import("../../dist/react/index.js");
  ({
    KdocEditor,
    FindReplacePanel,
    AnnotationThreadSidebar,
    TablePopToolbar,
    ColumnPopToolbar,
    useFindReplace,
    useAnnotationThreads,
  } = reactBarrel);
  ({ BlockHandleMenu } =
    await import("../../dist/react/chrome/BlockHandleMenu.js"));
  ({ Dialog, DialogContent, DialogTitle } =
    await import("../../dist/react/chrome/EditorPrimitives.js"));
});

const flushTimers = () =>
  new Promise<void>((resolve) => setTimeout(resolve, 30));

after(async () => {
  await flushTimers();
  for (const [key, desc] of savedGlobals.entries()) {
    if (desc) Object.defineProperty(globalThis, key, desc);
    else delete (globalThis as Record<string, unknown>)[key];
  }
  win.close();
});

function setNativeInputValue(
  el: HTMLInputElement | HTMLTextAreaElement,
  value: string,
) {
  const proto =
    el.tagName === "TEXTAREA"
      ? win.HTMLTextAreaElement.prototype
      : win.HTMLInputElement.prototype;
  const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
  setter?.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
}

function makeMount() {
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root: Root = createRoot(container);
  return {
    container,
    root,
    async unmount() {
      await act(async () => {
        root.unmount();
      });
      await flushTimers();
      container.remove();
    },
  };
}

function makeEditorViewForToolbar(docJson: Record<string, unknown>) {
  const schema = getSchema(editorExtensions);
  const state = EditorState.create({
    doc: schema.nodeFromJSON(docJson),
    schema,
    plugins: editorStatePlugins(),
  });
  const host = document.createElement("div");
  document.body.appendChild(host);
  const view = new EditorView(host, { state });
  const editor = {
    isDestroyed: false,
    isEditable: true,
    view,
    get state() {
      return view.state;
    },
    isActive: () => false,
    getAttributes: () => ({}),
    chain: () => {
      const api = {
        focus: () => api,
        toggleMark: () => api,
        setMark: () => api,
        unsetMark: () => api,
        run: () => true,
      };
      return api;
    },
  } as unknown as Editor;
  return {
    editor,
    view,
    destroy() {
      view.destroy();
      host.remove();
    },
  };
}

describe("FindReplacePanel & KdocEditor integration", () => {
  test("supports search/replace keyboard flow, ARIA toggles, readonly stats, and Mod-f/Mod-h respecting ignoredShortcuts", async () => {
    const m = makeMount();
    const ref = React.createRef<KdocEditorHandle>();
    const hostShortcuts: string[] = [];
    const doc: JSONContent = {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p_ro" },
          content: [{ type: "text", text: "alpha readonly alpha" }],
        },
        {
          type: "paragraph",
          attrs: { id: "p_rw" },
          content: [{ type: "text", text: "alpha writable Alpha" }],
        },
      ],
    };

    try {
      await act(async () => {
        m.root.render(
          React.createElement(KdocEditor, {
            ref,
            value: doc,
            editable: true,
            blockPermissions: { blocks: { p_ro: "readonly" } },
            ignoredShortcuts: ["Mod-f"],
            onHostShortcut: (shortcut) => hostShortcuts.push(shortcut),
          }),
        );
      });
      await flushTimers();

      // Mod-f is ignored -> forwarded to host, panel stays closed
      const tiptap = m.container.querySelector<HTMLElement>(".tiptap");
      assert.ok(tiptap);
      await act(async () => {
        tiptap.dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "f",
            metaKey: true,
            bubbles: true,
            cancelable: true,
          }),
        );
      });
      assert.deepEqual(hostShortcuts, ["Mod-f"]);
      assert.equal(m.container.querySelector('[role="search"]'), null);

      // Mod-h is NOT ignored -> opens panel in replace mode
      await act(async () => {
        tiptap.dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "h",
            metaKey: true,
            bubbles: true,
            cancelable: true,
          }),
        );
      });
      await flushTimers();

      const panel = m.container.querySelector<HTMLElement>('[role="search"]');
      assert.ok(panel, "FindReplacePanel should mount with role=search");
      const queryInput = panel.querySelector<HTMLInputElement>(
        'input[aria-label="查找内容"]',
      );
      const replaceInput = panel.querySelector<HTMLInputElement>(
        'input[aria-label="替换为"]',
      );
      assert.ok(queryInput && replaceInput);

      const caseBtn = panel.querySelector<HTMLButtonElement>(
        'button[aria-label="区分大小写"]',
      );
      const wordBtn = panel.querySelector<HTMLButtonElement>(
        'button[aria-label="全词匹配"]',
      );
      const regexBtn = panel.querySelector<HTMLButtonElement>(
        'button[aria-label="使用正则表达式"]',
      );
      assert.ok(caseBtn && wordBtn && regexBtn);
      assert.equal(caseBtn.getAttribute("aria-pressed"), "false");
      assert.equal(wordBtn.getAttribute("aria-pressed"), "false");
      assert.equal(regexBtn.getAttribute("aria-pressed"), "false");

      await act(async () => {
        setNativeInputValue(queryInput, "alpha");
        setNativeInputValue(replaceInput, "BETA");
      });
      await flushTimers();

      const liveStatus = panel.querySelector('[aria-live="polite"]');
      assert.ok(liveStatus);
      assert.match(liveStatus.textContent ?? "", /1\s*\/\s*4/);
      assert.match(liveStatus.textContent ?? "", /2\s*处只读/);

      // Toggle case sensitivity -> 3 matches
      await act(async () => {
        caseBtn.click();
      });
      assert.equal(caseBtn.getAttribute("aria-pressed"), "true");
      assert.match(liveStatus.textContent ?? "", /1\s*\/\s*3/);

      // Enter / Shift+Enter step matches
      await act(async () => {
        queryInput.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
        );
      });
      assert.match(liveStatus.textContent ?? "", /2\s*\/\s*3/);
      await act(async () => {
        queryInput.dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "Enter",
            shiftKey: true,
            bubbles: true,
          }),
        );
      });
      assert.match(liveStatus.textContent ?? "", /1\s*\/\s*3/);

      // Replace all skips 2 readonly matches and replaces 1 editable match
      const replaceAllBtn = Array.from(panel.querySelectorAll("button")).find(
        (b) => b.textContent?.includes("全部替换"),
      );
      assert.ok(replaceAllBtn);
      await act(async () => {
        replaceAllBtn.click();
      });
      assert.match(liveStatus.textContent ?? "", /已替换\s*1\s*处/);
      assert.match(liveStatus.textContent ?? "", /跳过\s*2\s*处只读/);

      // Escape closes panel
      await act(async () => {
        queryInput.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
        );
      });
      assert.equal(m.container.querySelector('[role="search"]'), null);

      // Imperative handle open/close works
      await act(async () => {
        ref.current?.openFindReplace("find");
      });
      assert.ok(m.container.querySelector('[role="search"]'));
      await act(async () => {
        ref.current?.closeFindReplace();
      });
      assert.equal(m.container.querySelector('[role="search"]'), null);

      // Direct sanity check of exported useFindReplace & FindReplacePanel symbols
      assert.equal(typeof useFindReplace, "function");
      assert.equal(typeof FindReplacePanel, "function");
      assert.equal(typeof setFindReplaceState, "function");
    } finally {
      await m.unmount();
    }
  });
});

describe("AnnotationThreadSidebar", () => {
  test("supports filter, detached badge, create draft, reply, resolve/reopen, locate, and delete via keyboard and ARIA", async () => {
    const m = makeMount();
    const controller = createAnnotationThreadController();
    const draftAnchor: AnnotationAnchor = {
      kind: "text_range",
      startBlockId: "b_1",
      endBlockId: "b_1",
      exactText: "核心约束",
      prefix: "",
      suffix: "",
      startOffset: 0,
      endOffset: 4,
    };
    controller.setDraftAnchor(draftAnchor);
    const located: string[] = [];

    function Harness() {
      const state = useAnnotationThreads({ controller });
      return React.createElement(AnnotationThreadSidebar, {
        snapshot: state.snapshot,
        onFilterChange: state.setFilter,
        onCreateThread: (body) => {
          if (state.draftAnchor) {
            state.createThread({ anchor: state.draftAnchor, body });
          }
        },
        onCancelDraft: () => state.setDraftAnchor(null),
        onSelectThread: (threadId) => {
          state.setActiveThread(threadId);
          located.push(threadId);
        },
        onReply: (threadId, body) => state.replyToThread(threadId, { body }),
        onResolve: state.resolveThread,
        onReopen: state.reopenThread,
        onDeleteThread: state.deleteThread,
        onDeleteComment: state.deleteComment,
      });
    }

    try {
      await act(async () => {
        m.root.render(React.createElement(Harness));
      });
      const aside = m.container.querySelector('aside[aria-label="批注线程"]');
      assert.ok(aside);

      // Create thread from draft form
      const draftInput = aside.querySelector<HTMLTextAreaElement>(
        'textarea[aria-label="新建批注内容"]',
      );
      assert.ok(draftInput);
      await act(async () => {
        setNativeInputValue(draftInput, "请核对并发约束");
      });
      const submitBtn = Array.from(aside.querySelectorAll("button")).find(
        (b) => b.textContent?.trim() === "发布批注",
      );
      assert.ok(submitBtn);
      await act(async () => {
        submitBtn.click();
      });

      const createdId = controller.getSnapshot().threads[0]?.threadId;
      assert.ok(createdId);
      assert.match(aside.textContent ?? "", /请核对并发约束/);

      // Mark detached -> badge appears
      await act(async () => {
        controller.markThreadsDetached([createdId], "text_deleted");
      });
      assert.match(aside.textContent ?? "", /已失锚/);

      // Click excerpt to locate
      const locateBtn = aside.querySelector<HTMLButtonElement>(
        'button[aria-label="定位批注锚点"]',
      );
      assert.ok(locateBtn);
      await act(async () => {
        locateBtn.click();
      });
      assert.deepEqual(located, [createdId]);

      // Reply
      const replyInput = aside.querySelector<HTMLTextAreaElement>(
        'textarea[aria-label="回复批注"]',
      );
      assert.ok(replyInput);
      await act(async () => {
        setNativeInputValue(replyInput, "收到，马上改");
      });
      const replyBtn = Array.from(aside.querySelectorAll("button")).find(
        (b) => b.textContent?.trim() === "回复",
      );
      assert.ok(replyBtn);
      await act(async () => {
        replyBtn.click();
      });
      assert.match(aside.textContent ?? "", /收到，马上改/);

      // Resolve then reopen
      const resolveBtn = Array.from(aside.querySelectorAll("button")).find(
        (b) => b.textContent?.trim() === "解决",
      );
      assert.ok(resolveBtn);
      await act(async () => {
        resolveBtn.click();
      });
      assert.equal(controller.getSnapshot().threads[0]?.status, "resolved");

      const reopenBtn = Array.from(aside.querySelectorAll("button")).find(
        (b) => b.textContent?.trim() === "重新打开",
      );
      assert.ok(reopenBtn);
      await act(async () => {
        reopenBtn.click();
      });
      assert.equal(controller.getSnapshot().threads[0]?.status, "open");

      // Filter detached
      const detachedFilter = Array.from(aside.querySelectorAll("button")).find(
        (b) => b.textContent?.includes("失锚"),
      );
      assert.ok(detachedFilter);
      await act(async () => {
        detachedFilter.click();
      });
      assert.equal(detachedFilter.getAttribute("aria-pressed"), "true");
      assert.equal(controller.getSnapshot().filter, "detached");

      // Delete thread
      const delThreadBtn = aside.querySelector<HTMLButtonElement>(
        'button[aria-label="删除批注线程"]',
      );
      assert.ok(delThreadBtn);
      await act(async () => {
        delThreadBtn.click();
      });
      assert.equal(controller.getSnapshot().threads.length, 0);
    } finally {
      await m.unmount();
    }
  });
});

describe("BlockHandleMenu, TablePopToolbar, ColumnPopToolbar, and DialogContent A11y", () => {
  test("BlockHandleMenu supports menu ARIA roles, Home/End/Arrow keyboard nav, and Escape focus restore", async () => {
    const m = makeMount();
    const trigger = document.createElement("button");
    trigger.textContent = "触发";
    document.body.appendChild(trigger);
    trigger.focus();

    let closed = 0;
    const menuRef = React.createRef<HTMLDivElement>();

    try {
      await act(async () => {
        m.root.render(
          React.createElement(BlockHandleMenu, {
            mode: "block",
            menuRef,
            anchor: { top: 10, left: 10, flipTop: 10 },
            insertItems: [["paragraph", "正文"]],
            convertible: false,
            allowedConvertTargets: new Set(),
            isCurrentConvertTarget: () => false,
            formattable: true,
            currentAlign: "left",
            currentIndent: 0,
            canMoveUp: true,
            canMoveDown: true,
            onClose: () => {
              closed += 1;
            },
            onInsert: () => {},
            onInsertTable: () => {},
            onConvert: () => {},
            onAlign: () => {},
            onIndent: () => {},
            onCut: () => {},
            onCopy: () => {},
            onDuplicate: () => {},
            onMoveUp: () => {},
            onMoveDown: () => {},
            onCopyLink: () => {},
            onDelete: () => {},
          }),
        );
      });

      const menu = m.container.querySelector<HTMLElement>('[role="menu"]');
      assert.ok(menu);
      const items = Array.from(
        menu.querySelectorAll<HTMLButtonElement>(
          'button[role="menuitem"]:not([disabled])',
        ),
      );
      assert.ok(items.length >= 3);

      // Home focuses first item, End focuses last item
      await act(async () => {
        menu.dispatchEvent(
          new KeyboardEvent("keydown", { key: "End", bubbles: true }),
        );
      });
      assert.equal(document.activeElement, items[items.length - 1]);

      await act(async () => {
        menu.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Home", bubbles: true }),
        );
      });
      assert.equal(document.activeElement, items[0]);

      // Escape closes menu and returns focus to opener trigger
      await act(async () => {
        menu.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
        );
      });
      assert.equal(closed, 1);
      assert.equal(document.activeElement, trigger);
    } finally {
      trigger.remove();
      await m.unmount();
    }
  });

  test("TablePopToolbar and ColumnPopToolbar expose toolbar roles, menu aria attributes, and Escape focus restore", async () => {
    const m = makeMount();
    const ctx = makeEditorViewForToolbar({
      type: "doc",
      content: [
        {
          type: "table",
          attrs: { id: "t1" },
          content: [
            {
              type: "tableRow",
              content: [
                {
                  type: "tableCell",
                  content: [
                    {
                      type: "paragraph",
                      attrs: { id: "p1" },
                      content: [{ type: "text", text: "cell" }],
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    });
    const colCtx = makeEditorViewForToolbar({
      type: "doc",
      content: [
        {
          type: "columns",
          attrs: { id: "cols1" },
          content: [
            {
              type: "column",
              attrs: { id: "col1" },
              content: [
                {
                  type: "paragraph",
                  attrs: { id: "cp1" },
                  content: [{ type: "text", text: "left" }],
                },
              ],
            },
            {
              type: "column",
              attrs: { id: "col2" },
              content: [
                {
                  type: "paragraph",
                  attrs: { id: "cp2" },
                  content: [{ type: "text", text: "right" }],
                },
              ],
            },
          ],
        },
      ],
    });

    try {
      await act(async () => {
        m.root.render(
          React.createElement(
            React.Fragment,
            null,
            React.createElement(TablePopToolbar, { editor: ctx.editor }),
            React.createElement(ColumnPopToolbar, { editor: colCtx.editor }),
          ),
        );
      });

      const tableToolbar = m.container.querySelector<HTMLElement>(
        '.table-pop-toolbar[role="toolbar"]',
      );
      assert.ok(tableToolbar);
      assert.ok(tableToolbar.getAttribute("aria-label"));

      const typeBtn = tableToolbar.querySelector<HTMLButtonElement>(
        'button[aria-label="文本类型"]',
      );
      assert.ok(typeBtn);
      assert.equal(typeBtn.getAttribute("aria-haspopup"), "menu");
      assert.equal(typeBtn.getAttribute("aria-expanded"), "false");

      await act(async () => {
        typeBtn.click();
      });
      assert.equal(typeBtn.getAttribute("aria-expanded"), "true");
      assert.ok(tableToolbar.querySelector('[role="menu"]'));

      await act(async () => {
        tableToolbar.dispatchEvent(
          new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
        );
      });
      assert.equal(typeBtn.getAttribute("aria-expanded"), "false");
      assert.equal(document.activeElement, typeBtn);

      const colToolbar = m.container.querySelector<HTMLElement>(
        '.kdoc-column-pop-toolbar[role="toolbar"]',
      );
      assert.ok(colToolbar);
      assert.ok(colToolbar.getAttribute("aria-label"));
    } finally {
      ctx.destroy();
      colCtx.destroy();
      await m.unmount();
    }
  });

  test("DialogContent enforces aria-modal, Tab/Shift+Tab focus trap, and Escape focus restore", async () => {
    const m = makeMount();
    const opener = document.createElement("button");
    opener.textContent = "打开弹窗";
    document.body.appendChild(opener);
    opener.focus();

    function ModalHarness() {
      const [open, setOpen] = React.useState(true);
      return React.createElement(
        Dialog,
        { open, onOpenChange: setOpen },
        React.createElement(
          DialogContent,
          null,
          React.createElement(DialogTitle, null, "标题"),
          React.createElement(
            "button",
            { type: "button", id: "dlg-first" },
            "一",
          ),
          React.createElement(
            "button",
            { type: "button", id: "dlg-second" },
            "二",
          ),
        ),
      );
    }

    try {
      await act(async () => {
        m.root.render(React.createElement(ModalHarness));
      });
      await flushTimers();

      const dialog = document.querySelector<HTMLElement>(
        '[role="dialog"][aria-modal="true"]',
      );
      assert.ok(dialog);
      const buttons = Array.from(
        dialog.querySelectorAll<HTMLButtonElement>("button:not([disabled])"),
      );
      assert.ok(buttons.length >= 2);
      const first = buttons[0];
      const last = buttons[buttons.length - 1];

      // Forward Tab on last cycles to first
      last.focus();
      await act(async () => {
        const ev = new KeyboardEvent("keydown", {
          key: "Tab",
          bubbles: true,
          cancelable: true,
        });
        document.dispatchEvent(ev);
      });
      assert.equal(document.activeElement, first);

      // Shift+Tab on first cycles to last
      await act(async () => {
        const ev = new KeyboardEvent("keydown", {
          key: "Tab",
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        });
        document.dispatchEvent(ev);
      });
      assert.equal(document.activeElement, last);

      // Escape closes dialog and restores focus to opener
      await act(async () => {
        document.dispatchEvent(
          new KeyboardEvent("keydown", {
            key: "Escape",
            bubbles: true,
            cancelable: true,
          }),
        );
      });
      await flushTimers();
      assert.equal(document.querySelector('[role="dialog"]'), null);
      assert.equal(document.activeElement, opener);
    } finally {
      opener.remove();
      await m.unmount();
    }
  });
});

describe("Editor @media print & mobile touch CSS rules", () => {
  test("hides all editing chrome in @media print and provides 36px touch targets on coarse/mobile viewports", () => {
    for (const selector of [
      ".block-handle",
      ".block-toolbar",
      ".editor-menu",
      ".slash-menu",
      ".editor-bubble",
      ".table-insert-guide-container",
      ".table-pop-toolbar",
      ".kdoc-column-pop-toolbar",
      ".kdoc-classic-toolbar",
      ".editor-toc",
      ".kdoc-find-replace-panel",
      ".kdoc-ai-panel",
      ".kdoc-annotation-sidebar",
      ".editor-upload-cards",
      ".kdoc-editor-portals",
      ".column-resize-handle",
      ".image-resize-handle",
    ]) {
      assert.ok(
        editorStylesCss.includes(selector),
        `expected editor styles.css to reference ${selector}`,
      );
    }
    assert.match(
      editorStylesCss,
      /@media print[\s\S]*?display:\s*none\s*!important/,
    );
    assert.match(
      editorStylesCss,
      /@media \(pointer:\s*coarse\),\s*\(max-width:\s*768px\)/,
    );
    assert.match(editorStylesCss, /min-width:\s*36px/);
    assert.match(editorStylesCss, /min-height:\s*36px/);
    assert.match(editorStylesCss, /touch-action:\s*manipulation/);
  });
});
