import test from "node:test";
import assert from "node:assert/strict";
import { Window } from "happy-dom";
import { Editor } from "@tiptap/core";
import { TextSelection } from "@tiptap/pm/state";

const domWin = new Window({ url: "http://localhost/" });
for (const key of [
  "window",
  "document",
  "HTMLElement",
  "Node",
  "Text",
  "Element",
  "Event",
  "KeyboardEvent",
  "MouseEvent",
  "MutationObserver",
  "DOMParser",
  "getComputedStyle",
  "requestAnimationFrame",
  "cancelAnimationFrame",
] as const) {
  Object.defineProperty(globalThis, key, {
    configurable: true,
    writable: true,
    value: (domWin as unknown as Record<string, unknown>)[key],
  });
}

function makeMountEl(): HTMLElement {
  const el = document.createElement("div");
  document.body.innerHTML = "";
  document.body.appendChild(el);
  return el;
}
import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import {
  allowedConvertTargetsAt,
  blockTypeIcon,
  blockTypeTone,
  computeDualTrackHandlePositions,
  convertKdocNodesWithCustomBlocks,
  convertTiptapCustomBlocksToKdocJson,
  createEditorExtensions,
  filterInsertItemsForPos,
  filterSlashItems,
  foldableRangeAt,
  insertKinds,
  isContainerHandleBlockType,
  isExpandedInnerContainer,
  isNonEmptyContainerParent,
  isPointInOuterHandleCorridor,
  isPointInTableHandleCorridor,
  isRootOnlyCustomBlock,
  isSectionLikeNode,
  measureBlock,
  planBlockDragMove,
  resolveSiblingDropCandidate,
  resolveSourceTopBlockRange,
  resolveTopBlockDropTarget,
  tiptapJsonToKdocDocument,
  validateCustomBlockDefinitions,
  type CustomBlockLifecycleEvent,
  type KdocCustomBlockDefinition,
} from "../../src/core/index.ts";

function makeCustomDefs(): KdocCustomBlockDefinition[] {
  return [
    {
      name: "bizItem",
      kind: "container",
      placement: "root-only",
      attrs: { roleKind: { default: "requirement" } },
      forbiddenChildTypes: ["heading"],
      expandedInnerHandles: true,
      preventSplitAndMerge: true,
      handle: {
        icon: "file-text",
        tone: "sky",
        label: "业务条目",
        draggable: false,
      },
      toKdoc: (node, helpers) => {
        const children = (node.content ?? []).flatMap((child) => {
          const out = helpers.convertChildToKdoc(child);
          if (!out) return [];
          return Array.isArray(out) ? out : [out];
        });
        return {
          type: "section",
          id:
            typeof node.attrs?.id === "string"
              ? node.attrs.id
              : helpers.newBlockId(),
          content:
            children.length > 0
              ? children
              : [{ type: "paragraph", id: helpers.newBlockId(), content: [] }],
        };
      },
      fromKdoc: (node, helpers) => {
        if (node.type !== "section") return null;
        if (node.content?.[0]?.type === "documentInclude") return null;
        const children = (node.content ?? []).flatMap((child) => {
          const out = helpers.convertChildToTiptap(child);
          if (!out) return [];
          return Array.isArray(out) ? out : [out];
        });
        return {
          type: "bizItem",
          attrs: { id: node.id, roleKind: "requirement" },
          content: children,
        };
      },
    },
    {
      name: "bizInclude",
      kind: "container",
      placement: "root-only",
      expandedInnerHandles: false,
      preventSplitAndMerge: true,
      handle: {
        icon: "snippet",
        tone: "indigo",
        label: "业务引用",
        draggable: false,
        hideInnerHandles: true,
      },
      fromKdoc: (node, helpers) => {
        if (node.type !== "section") return null;
        if (node.content?.[0]?.type !== "documentInclude") return null;
        const children = (node.content ?? []).flatMap((child) => {
          const out = helpers.convertChildToTiptap(child);
          if (!out) return [];
          return Array.isArray(out) ? out : [out];
        });
        return {
          type: "bizInclude",
          attrs: { id: node.id },
          content: children,
        };
      },
    },
    {
      name: "bizBadge",
      kind: "leaf",
      placement: "body",
      attrs: { label: { default: "徽章" } },
      handle: { icon: "sigma", tone: "amber", draggable: false },
    },
  ];
}

test("validateCustomBlockDefinitions rejects invalid, duplicate, and built-in conflicts", () => {
  assert.doesNotThrow(() => validateCustomBlockDefinitions(makeCustomDefs()));
  assert.throws(
    () =>
      validateCustomBlockDefinitions([
        { name: "section", kind: "container", placement: "root-only" },
      ]),
    /conflicts/,
  );
  assert.throws(
    () =>
      validateCustomBlockDefinitions([
        { name: "123bad", kind: "leaf", placement: "body" },
      ]),
    /Invalid custom block name/,
  );
  assert.throws(
    () =>
      validateCustomBlockDefinitions([
        { name: "dupBlock", kind: "leaf", placement: "body" },
        { name: "dupBlock", kind: "container", placement: "body" },
      ]),
    /Duplicate custom block name/,
  );
});

test("schema metadata, nestingPolicy, menus, slash, and structureConstraint enforce customBlock rules", () => {
  const defs = makeCustomDefs();
  const topEvents: CustomBlockLifecycleEvent[] = [];
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({
      customBlocks: defs,
      restriction: {
        allowedChildTypesByParent: {
          doc: ["heading", "bizItem", "bizInclude"],
        },
      },
      onTopBlockInserted: (ev) => topEvents.push(ev),
      onTopBlockUpdated: (ev) => topEvents.push(ev),
      onTopBlockDeleted: (ev) => topEvents.push(ev),
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "heading",
          attrs: { id: "h_1", level: 1, numbering: true },
          content: [{ type: "text", text: "第一章" }],
        },
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_1" },
              content: [{ type: "text", text: "需求正文" }],
            },
          ],
        },
      ],
    },
  });

  try {
    const schema = editor.state.schema;
    assert.equal(isRootOnlyCustomBlock("bizItem", schema), true);
    assert.equal(isRootOnlyCustomBlock("bizBadge", schema), false);
    assert.equal(isExpandedInnerContainer("bizItem", schema), true);
    assert.equal(isExpandedInnerContainer("bizInclude", schema), false);
    assert.equal(isNonEmptyContainerParent("bizItem", schema), true);
    assert.equal(isContainerHandleBlockType("bizItem", schema), true);

    const bizItemNode = editor.state.doc.child(1);
    assert.equal(isSectionLikeNode(bizItemNode), true);
    assert.equal(blockTypeIcon(bizItemNode), "file-text");
    assert.equal(blockTypeTone(bizItemNode), "sky");

    // Inside bizItem: heading must be filtered out of insert menu, convert grid, and slash menu
    const innerParagraphPos = editor.state.doc.child(0).nodeSize + 1;
    const filteredInsert = filterInsertItemsForPos(
      insertKinds,
      editor.state,
      innerParagraphPos,
      {
        allowedChildTypesByParent: {
          doc: ["heading", "bizItem", "bizInclude"],
        },
      },
    ).map(([kind]) => kind);
    assert.equal(
      filteredInsert.some((k) => k.startsWith("heading")),
      false,
    );
    assert.equal(filteredInsert.includes("paragraph"), true);

    const allowedConvert = allowedConvertTargetsAt(
      editor.state,
      innerParagraphPos,
      {
        allowedChildTypesByParent: {
          doc: ["heading", "bizItem", "bizInclude"],
        },
      },
    );
    assert.equal(allowedConvert.has("heading-1"), false);
    assert.equal(allowedConvert.has("heading-2"), false);
    assert.equal(allowedConvert.has("bulletList"), true);

    const slashFiltered = filterSlashItems(
      [
        { kind: "heading-1", label: "标题 1" },
        { kind: "paragraph", label: "正文" },
      ],
      "",
      {
        state: editor.state,
        anchorPos: innerParagraphPos,
        restriction: {
          allowedChildTypesByParent: {
            doc: ["heading", "bizItem", "bizInclude"],
          },
        },
      },
    );
    assert.deepEqual(
      slashFiltered.map((i) => i.kind),
      ["paragraph"],
    );

    // Folding top-level heading penetrates bizItem custom container
    const fold = foldableRangeAt(editor.state.doc, 0);
    assert.ok(fold);
    assert.equal(fold.hiddenRanges.length, 1);
    assert.equal(fold.hiddenRanges[0].from, editor.state.doc.child(0).nodeSize);
    assert.equal(fold.hiddenRanges[0].to, editor.state.doc.content.size);

    // Top-level heading edit emits onTopBlockUpdated
    editor.view.dispatch(editor.state.tr.insertText(" 概述", 4, 4));
    assert.equal(
      topEvents.some(
        (ev) =>
          ev.type === "updated" &&
          ev.blockId === "h_1" &&
          ev.nodeType === "heading",
      ),
      true,
    );
  } finally {
    editor.destroy();
  }
});

test("customBlocks Enter on restricted top-level heading jumps without splitting bare paragraph, and Backspace preserves heading", () => {
  const defs = makeCustomDefs();
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({
      customBlocks: defs,
      restriction: {
        allowedChildTypesByParent: {
          doc: ["heading", "bizItem", "bizInclude"],
        },
      },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "heading",
          attrs: { id: "h_1", level: 1, numbering: true },
          content: [{ type: "text", text: "第一章" }],
        },
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_1" },
              content: [{ type: "text", text: "需求正文" }],
            },
          ],
        },
      ],
    },
  });

  try {
    // Move caret to start of top-level heading and press Backspace -> must stay heading with numbering
    editor.view.dispatch(
      editor.state.tr.setSelection(TextSelection.create(editor.state.doc, 1)),
    );
    editor.view.someProp("handleKeyDown", (f) =>
      f(
        editor.view,
        new KeyboardEvent("keydown", {
          key: "Backspace",
          bubbles: true,
          cancelable: true,
        }),
      ),
    );
    assert.equal(editor.state.doc.child(0).type.name, "heading");
    assert.equal(editor.state.doc.child(0).attrs.numbering, true);

    // Move caret to end of top-level heading and press Enter -> must jump into bizItem, NOT split a paragraph
    const headingEnd = editor.state.doc.child(0).nodeSize - 1;
    editor.view.dispatch(
      editor.state.tr.setSelection(
        TextSelection.create(editor.state.doc, headingEnd),
      ),
    );
    editor.view.someProp("handleKeyDown", (f) =>
      f(
        editor.view,
        new KeyboardEvent("keydown", {
          key: "Enter",
          bubbles: true,
          cancelable: true,
        }),
      ),
    );
    assert.equal(editor.state.doc.childCount, 2);
    assert.equal(editor.state.doc.child(0).type.name, "heading");
    assert.equal(editor.state.doc.child(1).type.name, "bizItem");
    assert.ok(editor.state.selection.from > editor.state.doc.child(0).nodeSize);
  } finally {
    editor.destroy();
  }
});

test("markdown # heading input rule respects structureConstraint and forbiddenChildTypes", () => {
  const defs = makeCustomDefs();
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({
      customBlocks: defs,
      structureConstraint: {
        canConvertBlock(ctx) {
          if (ctx.targetType === "heading") {
            return { allowed: false, code: "no_heading", reason: "forbidden" };
          }
          return true;
        },
      },
    }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "requirement" },
          content: [{ type: "paragraph", attrs: { id: "p_1" } }],
        },
      ],
    },
  });

  try {
    // Check that typing "# " inside bizItem triggers input rules check and leaves paragraph unchanged
    const startPos = 2; // doc -> bizItem(1) -> paragraph(1) -> text
    editor.view.dispatch(
      editor.state.tr.setSelection(
        TextSelection.create(editor.state.doc, startPos),
      ),
    );
    editor.view.dispatch(editor.state.tr.insertText("#", startPos, startPos));
    editor.view.someProp("handleTextInput", (f) =>
      f(editor.view, startPos + 1, startPos + 1, " "),
    );
    assert.equal(editor.state.doc.child(0).child(0).type.name, "paragraph");
  } finally {
    editor.destroy();
  }
});

test("toKdoc and fromKdoc convert customBlocks into 100% valid closed KDoc V1 (PDF/Word export safe)", () => {
  const defs = makeCustomDefs();
  const tiptapDoc = {
    type: "doc",
    content: [
      {
        type: "heading",
        attrs: { id: "h_1", level: 1, numbering: true },
        content: [{ type: "text", text: "章节" }],
      },
      {
        type: "bizItem",
        attrs: { id: "bi_1", roleKind: "requirement" },
        content: [
          {
            type: "paragraph",
            attrs: { id: "p_1" },
            content: [{ type: "text", text: "正文" }],
          },
          {
            type: "bizBadge",
            attrs: { id: "bd_1", label: "重要" },
          },
        ],
      },
      {
        type: "bizInclude",
        attrs: { id: "inc_1" },
        content: [
          {
            type: "documentInclude",
            attrs: { id: "di_1", documentId: "spec-saf", headingOffset: 1 },
          },
        ],
      },
    ],
  };

  // Direct conversion helper
  const convertedTiptap = convertTiptapCustomBlocksToKdocJson(
    tiptapDoc,
    defs,
    () => "gen_1",
  );
  assert.equal(convertedTiptap.content?.[0].type, "heading");
  assert.equal(convertedTiptap.content?.[1].type, "section");
  // bizBadge has no toKdoc -> safely degrades to paragraph
  assert.equal(convertedTiptap.content?.[1].content?.[1].type, "paragraph");
  // bizInclude has no toKdoc -> top-level container safely degrades to section
  assert.equal(convertedTiptap.content?.[2].type, "section");

  // Full tiptapJsonToKdocDocument must pass strict closed KDoc V1 schema validation
  const kdoc = tiptapJsonToKdocDocument(tiptapDoc, { customBlocks: defs });
  const checked = validateKdocDocument(kdoc);
  assert.equal(
    checked.ok,
    true,
    `expected valid KDoc V1, got ${JSON.stringify(checked.ok ? [] : checked.issues)}`,
  );

  // Roundtrip back via fromKdoc
  const restored = convertKdocNodesWithCustomBlocks(
    (kdoc as KDocDocument).content as KDocNode[],
    defs,
    () => "gen_2",
  );
  assert.equal(restored[0].type, "heading");
  assert.equal(restored[1].type, "bizItem");
  assert.equal(restored[2].type, "bizInclude");
});

test("computeDualTrackHandlePositions shifts non-table outer container handle horizontally when gutter allows, else raises", () => {
  const defs = makeCustomDefs();
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({ customBlocks: defs }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "information" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_1" },
              content: [{ type: "text", text: "说明正文" }],
            },
          ],
        },
      ],
    },
  });
  try {
    const outerNode = editor.state.doc.child(0);
    const innerNode = outerNode.child(0);
    // Sufficient gutter (outerBox.left = 88, outerWidth = 26, innerWidth = 40):
    // inner left = 88 - 6 = 82 -> rect [42, 82]; shiftedLeft = 42 - 4 = 38; 38 - 26 = 12 >= 4.
    const shifted = computeDualTrackHandlePositions({
      outerBox: {
        pos: 0,
        id: "bi_1",
        top: 100,
        left: 88,
        width: 500,
        height: 40,
        line: 14,
      },
      outerNode,
      outerWidth: 26,
      innerBox: {
        pos: 1,
        id: "p_1",
        top: 100,
        left: 88,
        width: 480,
        height: 24,
        line: 14,
        depth: 2,
        containerType: "bizItem",
        inTableCell: false,
      },
      innerNode,
      innerWidth: 40,
      activeLayer: "inner",
    });
    assert.ok(shifted.outer && shifted.inner);
    assert.equal(shifted.outer.raised, false);
    assert.equal(shifted.outer.top, shifted.inner.top);
    assert.ok(
      shifted.outer.left <= shifted.inner.left - 40 - 4,
      `expected outer.left (${shifted.outer.left}) clear left of inner handle`,
    );

    // Narrow gutter (outerBox.left = 60, outerWidth = 40, innerWidth = 40):
    // cannot place side-by-side without clipping left edge -> falls back to raised.
    const raised = computeDualTrackHandlePositions({
      outerBox: {
        pos: 0,
        id: "bi_1",
        top: 100,
        left: 60,
        width: 500,
        height: 40,
        line: 14,
      },
      outerNode,
      outerWidth: 40,
      innerBox: {
        pos: 1,
        id: "p_1",
        top: 100,
        left: 60,
        width: 480,
        height: 24,
        line: 14,
        depth: 2,
        containerType: "bizItem",
        inTableCell: false,
      },
      innerNode,
      innerWidth: 40,
      activeLayer: "inner",
    });
    assert.ok(raised.outer && raised.inner);
    assert.equal(raised.outer.raised, true);
    assert.ok(raised.outer.top + 24 <= raised.inner.top);
  } finally {
    editor.destroy();
  }
});

test("isPointInOuterHandleCorridor locks horizontal gap and left gutter without stealing previous row text", () => {
  // Side-by-side outer handle next to inner handle
  const container = { left: 120, top: 100, right: 600, bottom: 160 };
  const sideHandle = { left: 30, top: 104, right: 56, bottom: 128 };
  assert.equal(
    isPointInOuterHandleCorridor({ x: 80, y: 114 }, sideHandle, container),
    true,
  );
  // Above container row must NOT stay locked when handle is not raised
  assert.equal(
    isPointInOuterHandleCorridor({ x: 80, y: 80 }, sideHandle, container),
    false,
  );
  // Directly on handle + padding
  assert.equal(
    isPointInOuterHandleCorridor({ x: 24, y: 116 }, sideHandle, container),
    true,
  );

  // Raised outer handle above container
  const raisedHandle = { left: 60, top: 68, right: 98, bottom: 92 };
  // Inside left gutter channel between container and raised handle
  assert.equal(
    isPointInOuterHandleCorridor({ x: 90, y: 88 }, raisedHandle, container),
    true,
  );
  // Over previous block's body text (to the right of container.left + 12 and above container.top)
  assert.equal(
    isPointInOuterHandleCorridor({ x: 220, y: 80 }, raisedHandle, container),
    false,
  );
});

test("measureBlock aligns custom block outer handle to visible header slot vertical center", () => {
  const defs = makeCustomDefs();
  const mount = makeMountEl();
  const editor = new Editor({
    element: mount,
    extensions: createEditorExtensions({ customBlocks: defs }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_1" },
              content: [{ type: "text", text: "正文第一段" }],
            },
          ],
        },
      ],
    },
  });
  try {
    const nodeDom = editor.view.nodeDOM(0) as HTMLElement;
    const header = document.createElement("div");
    header.className = "kdoc-custom-block-header";
    nodeDom.prepend(header);

    const rectFor = (
      top: number,
      left: number,
      width: number,
      height: number,
    ) =>
      ({
        top,
        left,
        right: left + width,
        bottom: top + height,
        width,
        height,
        x: left,
        y: top,
        toJSON: () => ({}),
      }) as DOMRect;

    mount.getBoundingClientRect = () => rectFor(100, 0, 800, 400);
    nodeDom.getBoundingClientRect = () => rectFor(120, 80, 600, 90);
    header.getBoundingClientRect = () => rectFor(126, 90, 580, 28);

    const box = measureBlock(editor, mount, 0);
    assert.ok(box);
    // header center is (126 + 14) - 120 = 20
    assert.equal(box.line, 20);
  } finally {
    editor.destroy();
  }
});

test("resolveTopBlockDropTarget computes before/after/noop accurately and planBlockDragMove refills empty custom container", () => {
  const candidates = [
    { index: 0, pos: 0, nodeSize: 10, blockId: "h1", top: 0, bottom: 40 },
    { index: 1, pos: 10, nodeSize: 20, blockId: "r1", top: 48, bottom: 108 },
    { index: 2, pos: 30, nodeSize: 20, blockId: "r2", top: 116, bottom: 176 },
  ];
  // Dragging index 2 above midpoint of index 0 -> before h1
  const up = resolveTopBlockDropTarget(candidates, 10, 2, 2);
  assert.deepEqual(up, {
    targetIndex: 0,
    targetPos: 0,
    targetNodeSize: 10,
    targetBlockId: "h1",
    placement: "before",
    dropPos: 0,
  });
  // Dragging index 0 below midpoint of index 2 -> after r2
  const down = resolveTopBlockDropTarget(candidates, 170, 0, 0);
  assert.deepEqual(down, {
    targetIndex: 2,
    targetPos: 30,
    targetNodeSize: 20,
    targetBlockId: "r2",
    placement: "after",
    dropPos: 50,
  });
  // Dropping index 1 immediately after index 0 or before index 2 -> no-op
  assert.equal(resolveTopBlockDropTarget(candidates, 30, 1, 1), null);
  assert.equal(resolveTopBlockDropTarget(candidates, 120, 1, 1), null);

  // Moving the only child paragraph out of a custom container block must refill an empty paragraph
  const defs = makeCustomDefs();
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({ customBlocks: defs }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_1", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_only" },
              content: [{ type: "text", text: "唯一子段落" }],
            },
          ],
        },
        {
          type: "bizItem",
          attrs: { id: "bi_2", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_dst" },
              content: [{ type: "text", text: "目标段落" }],
            },
          ],
        },
      ],
    },
  });
  try {
    const srcFrom = 1;
    const srcChild = editor.state.doc.child(0).child(0);
    const srcTo = srcFrom + srcChild.nodeSize;
    const srcRange = resolveSourceTopBlockRange(
      editor.state.doc,
      0,
      editor.state.doc.child(0).nodeSize,
    );
    assert.deepEqual(srcRange, {
      sourceStartIndex: 0,
      sourceEndIndex: 0,
      sourceBlockIds: ["bi_1"],
    });
    const slice = editor.state.doc.slice(srcFrom, srcTo);
    const dropPoint = editor.state.doc.child(0).nodeSize + 1;
    const tr = planBlockDragMove(
      editor.state,
      srcFrom,
      srcTo,
      slice,
      dropPoint,
      () => "p_refill",
    );
    assert.ok(tr);
    assert.equal(tr.doc.child(0).type.name, "bizItem");
    assert.equal(tr.doc.child(0).childCount, 1);
    assert.equal(tr.doc.child(0).child(0).type.name, "paragraph");
    assert.equal(tr.doc.child(0).child(0).attrs.id, "p_refill");
    assert.equal(tr.doc.child(1).childCount, 2);
  } finally {
    editor.destroy();
  }
});

test("CustomBlockMenuPanel renders header label, icon and meta badge when descriptor.header is set", async () => {
  const { createRoot } = await import("react-dom/client");
  const { act, createElement } = await import("react");
  const { CustomBlockMenuPanel } =
    await import("../../dist/react/chrome/CustomBlockMenuPanel.js");
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => {
      root.render(
        createElement(CustomBlockMenuPanel, {
          descriptor: {
            header: {
              label: "系统需求",
              icon: "section",
              tone: "indigo",
              meta: "SYS-001",
            },
            testId: "custom-panel",
            items: [
              {
                type: "action",
                id: "move-up",
                label: "上移",
                onSelect: () => {},
              },
            ],
          },
          menuRef: { current: null },
          anchor: { top: 0, left: 0, flipTop: 0 },
          onClose: () => {},
        }),
      );
    });
    const header = container.querySelector(
      '[data-testid="editor-menu-header"]',
    );
    assert.ok(header);
    assert.equal(
      header.querySelector(".editor-menu-header-label")?.textContent,
      "系统需求",
    );
    assert.equal(
      header.querySelector(".editor-menu-header-meta")?.textContent,
      "SYS-001",
    );
    assert.ok(header.querySelector(".editor-menu-item-icon svg"));
    assert.ok(container.querySelector(".editor-menu-divider"));
  } finally {
    await act(async () => {
      root.unmount();
    });
    container.remove();
  }
});

test("NestedBlockHandles does not preventDefault on mousedown for draggable handles (keeps native drag alive)", async () => {
  const { createRoot } = await import("react-dom/client");
  const { act, createElement } = await import("react");
  const { NestedBlockHandles } =
    await import("../../dist/react/chrome/NestedBlockHandles.js");
  const defs = makeCustomDefs().map((def) => ({
    ...def,
    handle:
      def.handle && typeof def.handle === "object"
        ? { ...def.handle, draggable: true }
        : def.handle,
  }));
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({ customBlocks: defs }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_drag", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_drag" },
              content: [{ type: "text", text: "可拖拽内容" }],
            },
          ],
        },
      ],
    },
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => {
      root.render(
        createElement(NestedBlockHandles, {
          editor,
          outerBlock: {
            pos: 0,
            top: 0,
            left: 80,
            height: 60,
            line: 12,
          },
          outerVisible: true,
          innerBlock: null,
          innerVisible: false,
          activeMenuLayer: null,
          activeMenuMode: null,
          dragEnabled: true,
          onToggleMenu: () => {},
        }),
      );
    });
    const btn = container.querySelector<HTMLButtonElement>(
      ".block-handle--outer .block-handle-btn",
    );
    assert.ok(btn);
    assert.equal(btn.getAttribute("draggable"), "true");
    const ev = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    btn.dispatchEvent(ev);
    assert.equal(ev.defaultPrevented, false);
  } finally {
    await act(async () => {
      root.unmount();
    });
    container.remove();
    editor.destroy();
  }
});

test("resolveSiblingDropCandidate and planBlockDragMove restriction gate handle nested native blocks cleanly", () => {
  const siblings = [
    { pos: 1, nodeSize: 10, top: 100, bottom: 140 },
    { pos: 11, nodeSize: 12, top: 144, bottom: 184 },
    { pos: 23, nodeSize: 10, top: 188, bottom: 228 },
  ];
  assert.deepEqual(resolveSiblingDropCandidate(siblings, 110, 23, 33), {
    targetPos: 1,
    targetNodeSize: 10,
    placement: "before",
    dropPos: 1,
  });
  assert.deepEqual(resolveSiblingDropCandidate(siblings, 220, 1, 11), {
    targetPos: 23,
    targetNodeSize: 10,
    placement: "after",
    dropPos: 33,
  });
  // Dropping back onto source start/end returns null (no-op)
  assert.equal(resolveSiblingDropCandidate(siblings, 135, 11, 23), null);
  assert.equal(resolveSiblingDropCandidate(siblings, 195, 11, 23), null);

  // planBlockDragMove rejects dragging a paragraph out to doc root when restriction allows only heading/bizItem
  const defs = makeCustomDefs();
  const editor = new Editor({
    element: makeMountEl(),
    extensions: createEditorExtensions({ customBlocks: defs }),
    content: {
      type: "doc",
      content: [
        {
          type: "bizItem",
          attrs: { id: "bi_res", roleKind: "requirement" },
          content: [
            {
              type: "paragraph",
              attrs: { id: "p_inner" },
              content: [{ type: "text", text: "受限正文" }],
            },
          ],
        },
      ],
    },
  });
  try {
    const srcFrom = 1;
    const srcTo = srcFrom + editor.state.doc.child(0).child(0).nodeSize;
    const slice = editor.state.doc.slice(srcFrom, srcTo);
    const blocked = planBlockDragMove(
      editor.state,
      srcFrom,
      srcTo,
      slice,
      0,
      () => "p_new",
      undefined,
      { allowedChildTypesByParent: { doc: ["heading", "bizItem"] } },
    );
    assert.equal(blocked, null);
  } finally {
    editor.destroy();
  }
});

test("isPointInTableHandleCorridor covers handle, top-left bridge and col guide without stealing upper paragraph text", () => {
  const tableRect = { left: 140, top: 140, right: 620, bottom: 280 };
  const handleRect = { left: 90, top: 106, right: 130, bottom: 130 };

  // Directly on handle
  assert.equal(
    isPointInTableHandleCorridor({ x: 110, y: 118 }, handleRect, tableRect),
    true,
  );
  // Diagonal transition between top-left corner of table and handle
  assert.equal(
    isPointInTableHandleCorridor({ x: 136, y: 132 }, handleRect, tableRect),
    true,
  );
  // Top column guide / dots channel
  assert.equal(
    isPointInTableHandleCorridor({ x: 260, y: 120 }, handleRect, tableRect),
    true,
  );
  // Upper paragraph body text (well above top guide and to the right of handle bridge) must NOT be captured
  assert.equal(
    isPointInTableHandleCorridor({ x: 260, y: 92 }, handleRect, tableRect),
    false,
  );
  assert.equal(
    isPointInTableHandleCorridor({ x: 260, y: 110 }, handleRect, tableRect),
    false,
  );
});

test("EditorIcon renders valid svg for all 9 new domain-neutral business icons", async () => {
  const { createRoot } = await import("react-dom/client");
  const { act, createElement } = await import("react");
  const { EditorIcon } = await import("../../dist/react/chrome/EditorIcon.js");
  const names = [
    "heading",
    "clipboard-list",
    "plug",
    "layers",
    "info",
    "flask-conical",
    "alert-triangle",
    "bug",
    "file-diff",
  ] as const;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => {
      root.render(
        createElement(
          "div",
          null,
          names.map((name) =>
            createElement(EditorIcon, { key: name, name, size: 16 }),
          ),
        ),
      );
    });
    const svgs = container.querySelectorAll("svg");
    assert.equal(svgs.length, names.length);
    for (const svg of svgs) {
      assert.equal(svg.getAttribute("viewBox"), "0 0 24 24");
      assert.equal(svg.getAttribute("stroke-width"), "2");
      assert.ok(svg.children.length > 0);
    }
    // Pure H heading icon must not contain extra digit stroke paths
    const headingSvg = svgs[0]!;
    assert.equal(headingSvg.querySelectorAll("path").length, 3);
  } finally {
    await act(async () => {
      root.unmount();
    });
    container.remove();
  }
});
