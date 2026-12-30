import { test } from "node:test";
import assert from "node:assert/strict";
import { Window } from "happy-dom";
import { Editor, type JSONContent } from "@tiptap/core";
import { Plugin } from "@tiptap/pm/state";
import { undo, undoDepth } from "@tiptap/pm/history";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";
import { tiptapToKdoc } from "@jacktea/kdoc-tiptap";
import {
  acceptAiSuggestionItem,
  acceptAllAiSuggestions,
  aiSuggestionReviewDecorations,
  aiSuggestionReviewKey,
  aiSuggestionReviewPlugin,
  buildAiSuggestionReviewSession,
  clearAiSuggestionReview,
  createEditorExtensions,
  getAiSuggestionReviewState,
  registerAiSuggestionActionHandlers,
  rejectAiSuggestionItem,
  rejectAllAiSuggestions,
  setAiSuggestionReview,
  stepAiSuggestion,
  toKdocInput,
  type AiSuggestionReviewSession,
} from "../../src/core/index.ts";

function installDom() {
  const win = new Window({ url: "http://localhost/" });
  const prevWindow = globalThis.window;
  const prevDocument = globalThis.document;
  const prevHTMLElement = globalThis.HTMLElement;
  const prevElement = globalThis.Element;
  const prevNode = globalThis.Node;
  const prevDOMParser = globalThis.DOMParser;
  const prevMutationObserver = globalThis.MutationObserver;
  const prevGetComputedStyle = globalThis.getComputedStyle;
  const prevRequestAnimationFrame = globalThis.requestAnimationFrame;

  Object.assign(globalThis, {
    window: win,
    document: win.document,
    HTMLElement: win.HTMLElement,
    Element: win.Element,
    Node: win.Node,
    DOMParser: win.DOMParser,
    MutationObserver: win.MutationObserver,
    getComputedStyle: win.getComputedStyle.bind(win),
    requestAnimationFrame: (cb: FrameRequestCallback) =>
      setTimeout(() => cb(Date.now()), 0),
  });

  return () => {
    Object.assign(globalThis, {
      window: prevWindow,
      document: prevDocument,
      HTMLElement: prevHTMLElement,
      Element: prevElement,
      Node: prevNode,
      DOMParser: prevDOMParser,
      MutationObserver: prevMutationObserver,
      getComputedStyle: prevGetComputedStyle,
      requestAnimationFrame: prevRequestAnimationFrame,
    });
    win.close();
  };
}

function createHeadlessEditor(
  doc: JSONContent,
  options?: {
    blockPermissions?: BlockPermissionConfig;
    onAiSuggestionReviewChange?: (
      session: AiSuggestionReviewSession | null,
    ) => void;
    extraPlugin?: boolean;
  },
) {
  const el = document.createElement("div");
  document.body.appendChild(el);
  const editor = new Editor({
    element: el,
    extensions: createEditorExtensions(
      options?.blockPermissions
        ? { blockPermissions: options.blockPermissions }
        : undefined,
    ),
    content: doc,
  });
  if (options?.onAiSuggestionReviewChange && options.extraPlugin !== false) {
    const nextState = editor.state.reconfigure({
      plugins: [
        ...editor.state.plugins.filter(
          (p) => p.spec.key !== aiSuggestionReviewKey,
        ),
        aiSuggestionReviewPlugin({
          onChange: options.onAiSuggestionReviewChange,
        }),
      ],
    });
    editor.view.updateState(nextState);
  }
  return {
    editor,
    cleanup() {
      editor.destroy();
      el.remove();
    },
  };
}

function editorKdocJson(editor: Editor): string {
  const res = tiptapToKdoc(toKdocInput(editor.state.doc.toJSON()));
  assert.ok(res.ok, "editor doc must serialize to valid KDoc");
  return JSON.stringify(res.value);
}

test("Slice 1: 2-way multi-block suggestions generate modified/added/removed/moved items without mutating doc or undo stack", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor({
    type: "doc",
    content: [
      {
        type: "heading",
        attrs: { id: "blk-h1", level: 2 },
        content: [{ type: "text", text: "Overview" }],
      },
      {
        type: "paragraph",
        attrs: { id: "blk-p1" },
        content: [{ type: "text", text: "Original paragraph one." }],
      },
      {
        type: "paragraph",
        attrs: { id: "blk-p2" },
        content: [{ type: "text", text: "Paragraph to remove." }],
      },
      {
        type: "paragraph",
        attrs: { id: "blk-p3" },
        content: [{ type: "text", text: "Movable paragraph." }],
      },
    ],
  });

  try {
    const initialKdoc = editorKdocJson(editor);
    const initialUndoDepth = undoDepth(editor.state);

    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "blk-h1",
          attrs: { level: 2 },
          content: [{ type: "text", text: "Overview" }],
        },
        {
          type: "paragraph",
          id: "blk-p3",
          content: [{ type: "text", text: "Movable paragraph." }],
        },
        {
          type: "paragraph",
          id: "blk-p1",
          content: [{ type: "text", text: "Updated paragraph one by AI." }],
        },
        {
          type: "paragraph",
          id: "ai-new-1",
          content: [{ type: "text", text: "Brand new AI paragraph." }],
        },
      ],
    };

    const previewSession = buildAiSuggestionReviewSession(
      editor.state,
      candidateKdoc,
      { sourceLabel: "AI 润色建议" },
    );
    assert.ok(previewSession);
    assert.equal(previewSession.mode, "two-way");
    assert.equal(previewSession.sourceLabel, "AI 润色建议");
    assert.equal(previewSession.hasConflicts, false);

    const byKind = (kind: string) =>
      previewSession.items.filter((item) => item.kind === kind);
    assert.equal(byKind("modified").length, 1);
    assert.equal(byKind("modified")[0].targetBlockId, "blk-p1");
    assert.equal(byKind("removed").length, 1);
    assert.equal(byKind("removed")[0].targetBlockId, "blk-p2");
    assert.equal(byKind("added").length, 1);
    assert.equal(byKind("moved").length, 1);
    assert.equal(byKind("moved")[0].targetBlockId, "blk-p3");
    assert.ok(previewSession.activeItemId);

    const applied = setAiSuggestionReview(editor, candidateKdoc, {
      sourceLabel: "AI 润色建议",
    });
    assert.ok(applied);
    assert.equal(getAiSuggestionReviewState(editor)?.id, applied.id);
    // Zero pollution invariant: KDoc JSON byte-for-byte identical, undoDepth unchanged.
    assert.equal(editorKdocJson(editor), initialKdoc);
    assert.equal(undoDepth(editor.state), initialUndoDepth);
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 2: 3-way suggestions with baseDoc detect conflicts, skip local-only changes, and classify incoming moves", () => {
  const restore = installDom();
  const baseDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "Base 1" }],
      },
      {
        type: "paragraph",
        id: "p2",
        content: [{ type: "text", text: "Base 2" }],
      },
      {
        type: "paragraph",
        id: "p3",
        content: [{ type: "text", text: "Base 3" }],
      },
      {
        type: "paragraph",
        id: "p4",
        content: [{ type: "text", text: "Base 4" }],
      },
      {
        type: "paragraph",
        id: "p5",
        content: [{ type: "text", text: "Order A" }],
      },
      {
        type: "paragraph",
        id: "p6",
        content: [{ type: "text", text: "Order B" }],
      },
    ],
  };

  const { editor, cleanup } = createHeadlessEditor({
    type: "doc",
    content: [
      {
        type: "paragraph",
        attrs: { id: "p1" },
        content: [{ type: "text", text: "Local edit 1" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p2" },
        content: [{ type: "text", text: "Local edit 2" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p3" },
        content: [{ type: "text", text: "Base 3" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p4" },
        content: [{ type: "text", text: "Base 4" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p5" },
        content: [{ type: "text", text: "Order A" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p6" },
        content: [{ type: "text", text: "Order B" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p_local_add" },
        content: [{ type: "text", text: "Local only addition" }],
      },
    ],
  });

  try {
    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p1",
          content: [{ type: "text", text: "Base 1" }],
        },
        {
          type: "paragraph",
          id: "p2",
          content: [{ type: "text", text: "AI edit 2" }],
        },
        {
          type: "paragraph",
          id: "p3",
          content: [{ type: "text", text: "AI edit 3" }],
        },
        {
          type: "paragraph",
          id: "p6",
          content: [{ type: "text", text: "Order B" }],
        },
        {
          type: "paragraph",
          id: "p5",
          content: [{ type: "text", text: "Order A" }],
        },
        {
          type: "paragraph",
          id: "p_ai_add",
          content: [{ type: "text", text: "AI addition" }],
        },
      ],
    };

    const session = buildAiSuggestionReviewSession(
      editor.state,
      candidateKdoc,
      {
        baseDoc,
      },
    );
    assert.ok(session);
    assert.equal(session.mode, "three-way");
    assert.equal(session.hasConflicts, true);
    assert.equal(session.conflictCount, 1);

    const byTarget = (id: string) =>
      session.items.find((item) => item.targetBlockId === id);

    // Local-only edit and local-only addition must NOT appear as AI suggestions
    assert.equal(byTarget("p1"), undefined);
    assert.equal(byTarget("p_local_add"), undefined);

    // Divergent edit on p2 is flagged as conflict with baseBlock preserved
    const p2Item = byTarget("p2");
    assert.ok(p2Item);
    assert.equal(p2Item.kind, "modified");
    assert.equal(p2Item.hasConflict, true);
    assert.ok(p2Item.baseBlock);

    // Non-conflicting AI changes
    assert.equal(byTarget("p3")?.kind, "modified");
    assert.equal(byTarget("p3")?.hasConflict, false);
    assert.equal(byTarget("p4")?.kind, "removed");
    assert.equal(byTarget("p4")?.hasConflict, false);

    // AI addition
    const addedItem = session.items.find((item) => item.kind === "added");
    assert.ok(addedItem);
    assert.equal(addedItem.hasConflict, false);

    // Pure incoming move between p5 and p6
    const movedItems = session.items.filter((item) => item.kind === "moved");
    assert.equal(movedItems.length, 1);
    assert.ok(
      movedItems[0].targetBlockId === "p5" ||
        movedItems[0].targetBlockId === "p6",
    );
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 3: single-block accept/reject preserves compatible blockId, allocates unique added ID, supports move with delete:false, and single-step Ctrl+Z undo", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor(
    {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "blk-a" },
          content: [{ type: "text", text: "Keep A" }],
        },
        {
          type: "paragraph",
          attrs: { id: "blk-b" },
          content: [
            {
              type: "text",
              text: "Original paragraph B content stays readable.",
            },
          ],
        },
        {
          type: "paragraph",
          attrs: { id: "blk-c" },
          content: [{ type: "text", text: "Remove C" }],
        },
        {
          type: "paragraph",
          attrs: { id: "blk-d" },
          content: [{ type: "text", text: "Move D" }],
        },
      ],
    },
    {
      blockPermissions: {
        blocks: {
          "blk-d": { edit: true, delete: false, move: true },
        },
      },
    },
  );

  try {
    const initialKdoc = editorKdocJson(editor);
    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "blk-d",
          content: [{ type: "text", text: "Move D" }],
        },
        {
          type: "paragraph",
          id: "blk-a",
          content: [{ type: "text", text: "Keep A" }],
        },
        {
          type: "paragraph",
          id: "ai-override-b",
          content: [
            {
              type: "text",
              text: "Original paragraph B content updated by AI.",
            },
          ],
        },
        {
          type: "paragraph",
          id: "ai-new-d2",
          content: [
            { type: "text", text: "Completely brand new appended sentence." },
          ],
        },
      ],
    };
    const session = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session);

    // 1. Reject removed blk-c: doc & undoDepth untouched
    const removeItem = session.items.find(
      (i) => i.kind === "removed" && i.targetBlockId === "blk-c",
    );
    assert.ok(removeItem);
    const depthBeforeReject = undoDepth(editor.state);
    assert.equal(rejectAiSuggestionItem(editor, removeItem.id), true);
    assert.equal(editorKdocJson(editor), initialKdoc);
    assert.equal(undoDepth(editor.state), depthBeforeReject);
    assert.equal(
      getAiSuggestionReviewState(editor)?.items.find(
        (i) => i.id === removeItem.id,
      )?.status,
      "rejected",
    );

    // 2. Accept modified blk-b: preserves blk-b id, single Ctrl+Z reverts cleanly
    const modItem = session.items.find(
      (i) => i.kind === "modified" && i.targetBlockId === "blk-b",
    );
    assert.ok(modItem);
    const beforeModKdoc = editorKdocJson(editor);
    const modRes = acceptAiSuggestionItem(editor, modItem.id);
    assert.equal(modRes.ok, true);
    assert.equal(modRes.appliedCount, 1);
    assert.equal(editor.state.doc.child(1).attrs.id, "blk-b");
    assert.equal(
      editor.state.doc.child(1).textContent,
      "Original paragraph B content updated by AI.",
    );

    undo(editor.state, editor.view.dispatch);
    assert.equal(editorKdocJson(editor), beforeModKdoc);

    // Re-set fresh session to accept modified, added (colliding id inserted beforehand), and moved
    const session2 = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session2);
    const mod2 = session2.items.find(
      (i) => i.kind === "modified" && i.targetBlockId === "blk-b",
    );
    const add2 = session2.items.find((i) => i.kind === "added");
    const move2 = session2.items.find((i) => i.kind === "moved");
    assert.ok(mod2 && add2 && move2);

    assert.equal(acceptAiSuggestionItem(editor, mod2.id).ok, true);
    // Simulate a live block with id "ai-new-d2" appearing before accepting add2
    const collidingPara = editor.schema.nodeFromJSON({
      type: "paragraph",
      attrs: { id: "ai-new-d2" },
      content: [{ type: "text", text: "Local collision block" }],
    });
    editor.view.dispatch(
      editor.state.tr.insert(editor.state.doc.content.size, collidingPara),
    );
    assert.equal(acceptAiSuggestionItem(editor, add2.id).ok, true);
    const allIds: string[] = [];
    editor.state.doc.forEach((n) => {
      if (typeof n.attrs?.id === "string") allIds.push(n.attrs.id);
    });
    assert.equal(
      allIds.length,
      new Set(allIds).size,
      "all blockIds must be unique",
    );
    assert.equal(editor.state.doc.childCount, 6);

    const moveRes = acceptAiSuggestionItem(editor, move2.id);
    assert.equal(moveRes.ok, true);
    assert.equal(editor.state.doc.child(0).attrs.id, move2.targetBlockId);
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 4: acceptAllAiSuggestions executes atomically in reverse offset order with single Ctrl+Z undo; rejectAll and clear never pollute doc/history", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor({
    type: "doc",
    content: [
      {
        type: "heading",
        attrs: { id: "h1", level: 2 },
        content: [{ type: "text", text: "Section Title" }],
      },
      {
        type: "paragraph",
        attrs: { id: "p1" },
        content: [
          { type: "text", text: "First paragraph original text here." },
        ],
      },
      {
        type: "paragraph",
        attrs: { id: "p2" },
        content: [{ type: "text", text: "Second paragraph to delete." }],
      },
      {
        type: "paragraph",
        attrs: { id: "p3" },
        content: [
          { type: "text", text: "Third paragraph original text here." },
        ],
      },
    ],
  });

  try {
    const initialKdoc = editorKdocJson(editor);
    const initialUndoDepth = undoDepth(editor.state);

    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "h1",
          attrs: { level: 2 },
          content: [{ type: "text", text: "Section Title" }],
        },
        {
          type: "paragraph",
          id: "ai-p1-alt",
          content: [
            { type: "text", text: "First paragraph original text updated." },
          ],
        },
        {
          type: "paragraph",
          id: "p-added-mid",
          content: [{ type: "text", text: "Inserted between p1 and p3." }],
        },
        {
          type: "paragraph",
          id: "p3",
          content: [{ type: "text", text: "Third paragraph rewritten by AI." }],
        },
        {
          type: "paragraph",
          id: "p-added-end",
          content: [{ type: "text", text: "Appended at end." }],
        },
      ],
    };

    // rejectAll & clear keep doc & undo stack untouched
    const s1 = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(s1);
    assert.equal(rejectAllAiSuggestions(editor), s1.stats.pending);
    assert.equal(getAiSuggestionReviewState(editor)?.stats.pending, 0);
    assert.equal(
      getAiSuggestionReviewState(editor)?.stats.rejected,
      s1.stats.total,
    );
    assert.equal(editorKdocJson(editor), initialKdoc);
    assert.equal(undoDepth(editor.state), initialUndoDepth);

    clearAiSuggestionReview(editor);
    assert.equal(getAiSuggestionReviewState(editor), null);
    assert.equal(editorKdocJson(editor), initialKdoc);
    assert.equal(undoDepth(editor.state), initialUndoDepth);

    // acceptAll executes as ONE atomic step with single Ctrl+Z restore
    const s2 = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(s2);
    const acceptRes = acceptAllAiSuggestions(editor);
    assert.equal(acceptRes.ok, true);
    assert.equal(acceptRes.appliedCount, s2.stats.pending);
    assert.deepEqual(acceptRes.skippedBlockedIds, []);
    assert.equal(editor.state.doc.childCount, 5);
    assert.equal(editor.state.doc.child(0).attrs.id, "h1");
    assert.equal(editor.state.doc.child(1).attrs.id, "p1");
    assert.equal(
      editor.state.doc.child(1).textContent,
      "First paragraph original text updated.",
    );
    assert.equal(
      editor.state.doc.child(2).textContent,
      "Inserted between p1 and p3.",
    );
    assert.equal(editor.state.doc.child(3).attrs.id, "p3");
    assert.equal(
      editor.state.doc.child(3).textContent,
      "Third paragraph rewritten by AI.",
    );
    assert.equal(editor.state.doc.child(4).textContent, "Appended at end.");

    // Single undo restores the entire batch byte-for-byte
    undo(editor.state, editor.view.dispatch);
    assert.equal(editorKdocJson(editor), initialKdoc);
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 5: blockPermissions block edit/delete/move/insert suggestions, report skippedBlockedIds, and keep items pending when tx is rejected", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor(
    {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "ro-edit" },
          content: [
            { type: "text", text: "Locked edit paragraph stays here." },
          ],
        },
        {
          type: "paragraph",
          attrs: { id: "ro-del" },
          content: [
            { type: "text", text: "Locked delete paragraph stays here." },
          ],
        },
        {
          type: "paragraph",
          attrs: { id: "rw-ok" },
          content: [
            { type: "text", text: "Editable paragraph original text." },
          ],
        },
        {
          type: "paragraph",
          attrs: { id: "ro-no-insert" },
          content: [{ type: "text", text: "No insert allowed after me." }],
        },
      ],
    },
    {
      blockPermissions: {
        blocks: {
          "ro-edit": { edit: false, delete: true, move: true },
          "ro-del": { edit: true, delete: false, move: true },
          "ro-no-insert": {
            edit: true,
            delete: true,
            move: true,
            insertAfter: false,
          },
        },
      },
    },
  );

  try {
    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "ro-edit",
          content: [{ type: "text", text: "AI tries editing readonly block." }],
        },
        {
          type: "paragraph",
          id: "rw-ok",
          content: [
            { type: "text", text: "Editable paragraph updated by AI." },
          ],
        },
        {
          type: "paragraph",
          id: "ro-no-insert",
          content: [{ type: "text", text: "No insert allowed after me." }],
        },
        {
          type: "paragraph",
          id: "ai-blocked-add",
          content: [
            { type: "text", text: "AI tries inserting after locked block." },
          ],
        },
      ],
    };

    const session = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session);

    const editItem = session.items.find(
      (i) => i.kind === "modified" && i.targetBlockId === "ro-edit",
    );
    const delItem = session.items.find(
      (i) => i.kind === "removed" && i.targetBlockId === "ro-del",
    );
    const addItem = session.items.find((i) => i.kind === "added");
    const rwItem = session.items.find(
      (i) => i.kind === "modified" && i.targetBlockId === "rw-ok",
    );
    assert.ok(editItem && delItem && addItem && rwItem);

    assert.equal(editItem.permissionBlocked, true);
    assert.ok(editItem.permissionReason);
    assert.equal(delItem.permissionBlocked, true);
    assert.ok(delItem.permissionReason);
    assert.equal(addItem.permissionBlocked, true);
    assert.ok(addItem.permissionReason);
    assert.equal(rwItem.permissionBlocked, false);
    assert.equal(session.stats.blocked, 3);

    // Single accept on blocked item is refused and remains pending
    const singleBlocked = acceptAiSuggestionItem(editor, editItem.id);
    assert.equal(singleBlocked.ok, false);
    assert.equal(singleBlocked.appliedCount, 0);
    assert.deepEqual(singleBlocked.skippedBlockedIds, [editItem.id]);
    assert.ok(singleBlocked.reason);
    assert.equal(
      getAiSuggestionReviewState(editor)?.items.find(
        (i) => i.id === editItem.id,
      )?.status,
      "pending",
    );

    // acceptAll applies only rw-ok and reports all 3 blocked IDs
    const batchRes = acceptAllAiSuggestions(editor);
    assert.equal(batchRes.ok, true);
    assert.equal(batchRes.appliedCount, 1);
    assert.equal(batchRes.skippedBlockedIds.length, 3);
    assert.ok(batchRes.skippedBlockedIds.includes(editItem.id));
    assert.ok(batchRes.skippedBlockedIds.includes(delItem.id));
    assert.ok(batchRes.skippedBlockedIds.includes(addItem.id));

    assert.equal(
      editor.state.doc.child(0).textContent,
      "Locked edit paragraph stays here.",
    );
    assert.equal(
      editor.state.doc.child(1).textContent,
      "Locked delete paragraph stays here.",
    );
    assert.equal(
      editor.state.doc.child(2).textContent,
      "Editable paragraph updated by AI.",
    );
    assert.equal(editor.state.doc.childCount, 4);
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 6: stepAiSuggestion wraps across pending items and aiSuggestionReviewDecorations emit expected classes, widgets, and disabled blocked controls", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor(
    {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "p-mod" },
          content: [{ type: "text", text: "Original block text." }],
        },
        {
          type: "paragraph",
          attrs: { id: "p-rem" },
          content: [{ type: "text", text: "Remove this block." }],
        },
        {
          type: "paragraph",
          attrs: { id: "p-ro-move" },
          content: [{ type: "text", text: "Move locked block." }],
        },
      ],
    },
    {
      blockPermissions: {
        blocks: {
          "p-ro-move": { edit: true, delete: true, move: false },
        },
      },
    },
  );

  try {
    const initialKdoc = editorKdocJson(editor);
    const initialUndoDepth = undoDepth(editor.state);

    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "p-ro-move",
          content: [{ type: "text", text: "Move locked block." }],
        },
        {
          type: "paragraph",
          id: "p-mod",
          content: [{ type: "text", text: "Modified block text by AI." }],
        },
        {
          type: "paragraph",
          id: "p-added",
          content: [{ type: "text", text: "Inserted AI paragraph." }],
        },
      ],
    };

    const session = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session);
    assert.ok(session.items.length >= 3);

    // Stepping forward and backward wraps cleanly without polluting doc/undo
    const firstId = session.activeItemId;
    const stepped = stepAiSuggestion(editor, 1);
    assert.ok(stepped);
    assert.notEqual(stepped.id, firstId);
    const back = stepAiSuggestion(editor, -1);
    assert.equal(back?.id, firstId);
    const wrappedBack = stepAiSuggestion(editor, -1);
    assert.equal(wrappedBack?.id, session.items[session.items.length - 1].id);
    assert.equal(editorKdocJson(editor), initialKdoc);
    assert.equal(undoDepth(editor.state), initialUndoDepth);

    // Decorations exist for modified/removed/added/moved and blocked/active markers
    const decos = aiSuggestionReviewDecorations(editor.state).find();
    assert.ok(decos.length >= 4);

    const html = editor.view.dom.outerHTML;
    assert.match(html, /kdoc-ai-suggestion-modified/);
    assert.match(html, /kdoc-ai-suggestion-removed/);
    assert.match(html, /kdoc-ai-suggestion-added/);
    assert.match(html, /kdoc-ai-suggestion-active/);
    assert.match(html, /kdoc-ai-suggestion-blocked/);

    // Blocked widget disables its accept button
    const blockedItem = session.items.find((i) => i.permissionBlocked);
    if (blockedItem) {
      const blockedBtn = editor.view.dom.querySelector<HTMLButtonElement>(
        `[data-suggestion-id="${blockedItem.id}"][data-suggestion-action="accept"]`,
      );
      assert.ok(blockedBtn);
      assert.equal(blockedBtn.disabled, true);
    }

    // All suggestion widgets are non-editable
    const widgets = editor.view.dom.querySelectorAll(
      ".kdoc-ai-suggestion-widget",
    );
    assert.ok(widgets.length >= 3);
    for (const widget of widgets) {
      assert.equal(widget.getAttribute("contenteditable"), "false");
    }

    // Widget click delegates through registered action handlers
    const calls: Array<{ action: string; id: string }> = [];
    const unregister = registerAiSuggestionActionHandlers(editor, {
      onAccept: (id) => calls.push({ action: "accept", id }),
      onReject: (id) => calls.push({ action: "reject", id }),
    });
    const modItem = session.items.find((i) => i.kind === "modified");
    assert.ok(modItem);
    const acceptBtn = editor.view.dom.querySelector<HTMLButtonElement>(
      `[data-suggestion-id="${modItem.id}"][data-suggestion-action="accept"]`,
    );
    const rejectBtn = editor.view.dom.querySelector<HTMLButtonElement>(
      `[data-suggestion-id="${modItem.id}"][data-suggestion-action="reject"]`,
    );
    acceptBtn?.click();
    rejectBtn?.click();
    assert.deepEqual(calls, [
      { action: "accept", id: modItem.id },
      { action: "reject", id: modItem.id },
    ]);
    unregister();
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 5b: when underlying filterTransaction rejects an accept transaction, item stays pending", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor({
    type: "doc",
    content: [
      {
        type: "paragraph",
        attrs: { id: "guard-p1" },
        content: [{ type: "text", text: "Guarded paragraph text." }],
      },
    ],
  });

  try {
    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "guard-p1",
          content: [
            { type: "text", text: "AI tries replacing guarded block." },
          ],
        },
      ],
    };
    const session = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session);
    const item = session.items[0];
    assert.ok(item);

    // Mount a blocking filterTransaction plugin simulating nested readonly rejection
    const nextState = editor.state.reconfigure({
      plugins: [
        ...editor.state.plugins,
        new Plugin({
          filterTransaction: (tr) => !tr.docChanged,
        }),
      ],
    });
    editor.view.updateState(nextState);

    const single = acceptAiSuggestionItem(editor, item.id);
    assert.equal(single.ok, false);
    assert.equal(single.appliedCount, 0);
    assert.deepEqual(single.skippedBlockedIds, [item.id]);
    assert.equal(
      getAiSuggestionReviewState(editor)?.items[0]?.status,
      "pending",
    );

    const batch = acceptAllAiSuggestions(editor);
    assert.equal(batch.ok, false);
    assert.equal(batch.appliedCount, 0);
    assert.ok(batch.skippedBlockedIds.includes(item.id));
    assert.equal(
      getAiSuggestionReviewState(editor)?.items[0]?.status,
      "pending",
    );
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 5c: acceptAllAiSuggestions reports runtime-skipped IDs and handles mixed modified + moved(delete:false) batches", () => {
  const restore = installDom();
  const { editor, cleanup } = createHeadlessEditor(
    {
      type: "doc",
      content: [
        {
          type: "paragraph",
          attrs: { id: "mix-a" },
          content: [{ type: "text", text: "Keep A" }],
        },
        {
          type: "paragraph",
          attrs: { id: "mix-b" },
          content: [{ type: "text", text: "Editable paragraph B original." }],
        },
        {
          type: "paragraph",
          attrs: { id: "mix-gone" },
          content: [{ type: "text", text: "Paragraph removed before apply." }],
        },
        {
          type: "paragraph",
          attrs: { id: "mix-move" },
          content: [{ type: "text", text: "Move only paragraph" }],
        },
        {
          type: "paragraph",
          attrs: { id: "mix-ro" },
          content: [{ type: "text", text: "Readonly paragraph stays." }],
        },
      ],
    },
    {
      blockPermissions: {
        blocks: {
          "mix-move": { edit: true, delete: false, move: true },
          "mix-ro": { edit: false, delete: false, move: false },
        },
      },
    },
  );

  try {
    const candidateKdoc = {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "paragraph",
          id: "mix-move",
          content: [{ type: "text", text: "Move only paragraph" }],
        },
        {
          type: "paragraph",
          id: "mix-a",
          content: [{ type: "text", text: "Keep A" }],
        },
        {
          type: "paragraph",
          id: "mix-b",
          content: [{ type: "text", text: "Editable paragraph B updated." }],
        },
        {
          type: "paragraph",
          id: "mix-gone",
          content: [{ type: "text", text: "Edited vanished paragraph." }],
        },
        {
          type: "paragraph",
          id: "mix-ro",
          content: [{ type: "text", text: "AI tries editing readonly." }],
        },
      ],
    };

    const session = setAiSuggestionReview(editor, candidateKdoc);
    assert.ok(session);
    const roItem = session.items.find((i) => i.targetBlockId === "mix-ro");
    const goneItem = session.items.find((i) => i.targetBlockId === "mix-gone");
    const modItem = session.items.find((i) => i.targetBlockId === "mix-b");
    const moveItem = session.items.find((i) => i.kind === "moved");
    assert.ok(roItem && goneItem && modItem && moveItem);
    assert.equal(roItem.permissionBlocked, true);
    assert.equal(moveItem.permissionBlocked, false);

    // Delete mix-gone outside the review session so it becomes a runtime-skipped item.
    let gonePos = -1;
    let goneEnd = -1;
    editor.state.doc.forEach((node, pos) => {
      if (node.attrs?.id === "mix-gone") {
        gonePos = pos;
        goneEnd = pos + node.nodeSize;
      }
    });
    assert.ok(gonePos >= 0);
    editor.view.dispatch(editor.state.tr.delete(gonePos, goneEnd));

    const res = acceptAllAiSuggestions(editor);
    assert.equal(res.ok, true);
    assert.equal(res.appliedCount, 2);
    assert.ok(
      res.skippedBlockedIds.includes(roItem.id),
      "permission-blocked ID must be reported",
    );
    assert.ok(
      res.skippedBlockedIds.includes(goneItem.id),
      "runtime-skipped ID must be reported",
    );
    assert.equal(
      res.skippedBlockedIds.length,
      new Set(res.skippedBlockedIds).size,
      "skippedBlockedIds must be deduplicated",
    );

    // Both the modified block and the move:true && delete:false block applied.
    assert.equal(editor.state.doc.child(0).attrs.id, "mix-move");
    const bNode = editor.state.doc.content.content.find(
      (n) => n.attrs?.id === "mix-b",
    );
    assert.equal(bNode?.textContent, "Editable paragraph B updated.");
    const afterSession = getAiSuggestionReviewState(editor);
    assert.equal(
      afterSession?.items.find((i) => i.id === modItem.id)?.status,
      "accepted",
    );
    assert.equal(
      afterSession?.items.find((i) => i.id === moveItem.id)?.status,
      "accepted",
    );
    assert.equal(
      afterSession?.items.find((i) => i.id === goneItem.id)?.status,
      "pending",
    );
  } finally {
    cleanup();
    restore();
  }
});

test("Slice 5d: switching from two-way to three-way session refreshes conflict widget DOM and renders base text", () => {
  const restore = installDom();
  const baseDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "Shared base paragraph text." }],
      },
      {
        type: "paragraph",
        id: "p2",
        content: [{ type: "text", text: "Unchanged sibling." }],
      },
    ],
  };
  const currentTiptap: JSONContent = {
    type: "doc",
    content: [
      {
        type: "paragraph",
        attrs: { id: "p1" },
        content: [{ type: "text", text: "Current user edit on p1." }],
      },
      {
        type: "paragraph",
        attrs: { id: "p2" },
        content: [{ type: "text", text: "Unchanged sibling." }],
      },
    ],
  };
  const candidateDoc = {
    schema: "kdoc",
    version: 1,
    type: "document",
    content: [
      {
        type: "paragraph",
        id: "p1",
        content: [{ type: "text", text: "AI candidate edit on p1." }],
      },
      {
        type: "paragraph",
        id: "p2",
        content: [{ type: "text", text: "Unchanged sibling." }],
      },
    ],
  };

  const { editor, cleanup } = createHeadlessEditor(currentTiptap);
  try {
    const twoWay = setAiSuggestionReview(editor, candidateDoc);
    assert.ok(twoWay);
    assert.equal(twoWay.mode, "two-way");
    const twoWayWidget = editor.view.dom.querySelector(
      ".kdoc-ai-suggestion-widget",
    );
    assert.ok(twoWayWidget);
    assert.equal(twoWayWidget.getAttribute("data-suggestion-conflict"), null);
    assert.equal(
      editor.view.dom.querySelector('[data-testid="kdoc-ai-suggestion-base"]'),
      null,
    );

    const threeWay = setAiSuggestionReview(editor, candidateDoc, { baseDoc });
    assert.ok(threeWay);
    assert.equal(threeWay.mode, "three-way");
    assert.equal(threeWay.hasConflicts, true);

    const conflictWidget = editor.view.dom.querySelector(
      '.kdoc-ai-suggestion-widget[data-suggestion-conflict="true"]',
    );
    assert.ok(conflictWidget, "widget DOM must refresh to conflict state");
    const badge = conflictWidget.querySelector(".kdoc-ai-suggestion-badge");
    assert.equal(badge?.textContent, "三方冲突");

    const baseBox = conflictWidget.querySelector(
      '[data-testid="kdoc-ai-suggestion-base"]',
    );
    assert.ok(baseBox, "conflict widget must render common base box");
    assert.match(baseBox.textContent ?? "", /Shared base paragraph text\./);
  } finally {
    cleanup();
    restore();
  }
});
