import { test } from "node:test";
import assert from "node:assert/strict";
import { Window } from "happy-dom";
import { Editor } from "@tiptap/core";
import { undoDepth } from "@tiptap/pm/history";
import { MAX_INCLUDE_DEPTH, type KDocNode } from "@jacktea/kdoc-renderer";
import {
  DocumentIncludeNodeView,
  computeHeadingNumbersFromPmDoc,
  createEditorExtensions,
  extractDocumentToc,
  getDocumentIncludeResolvedMap,
  prepareKdocPreview,
  setBlockPermissions,
  type KdocPreviewHost,
  type KdocPreviewHostRef,
} from "../../src/core/index.ts";

function installDom() {
  const win = new Window({ url: "http://localhost/" });
  const keys = [
    "window",
    "document",
    "HTMLElement",
    "Element",
    "Node",
    "Text",
    "DocumentFragment",
    "Event",
    "MouseEvent",
    "DOMParser",
    "MutationObserver",
    "getComputedStyle",
    "requestAnimationFrame",
    "cancelAnimationFrame",
    "navigator",
  ] as const;
  const saved = new Map<string, PropertyDescriptor | undefined>();
  for (const key of keys) {
    saved.set(key, Object.getOwnPropertyDescriptor(globalThis, key));
    const val =
      key === "window" ? win : (win as unknown as Record<string, unknown>)[key];
    Object.defineProperty(globalThis, key, {
      configurable: true,
      writable: true,
      value:
        key === "requestAnimationFrame"
          ? (cb: FrameRequestCallback) => setTimeout(() => cb(Date.now()), 0)
          : key === "cancelAnimationFrame"
            ? (id: ReturnType<typeof setTimeout>) => clearTimeout(id)
            : val,
    });
  }
  return () => {
    for (const [key, desc] of saved.entries()) {
      if (desc) Object.defineProperty(globalThis, key, desc);
      else delete (globalThis as Record<string, unknown>)[key];
    }
    void win.close();
  };
}

function makeBaseHost(
  resolveInclude: NonNullable<
    KdocPreviewHost["documentIncludes"]
  >["resolveInclude"],
  onOpenIncludedDocument?: NonNullable<
    KdocPreviewHost["documentIncludes"]
  >["onOpenIncludedDocument"],
): KdocPreviewHost {
  return {
    locale: "zh-CN",
    assetService: {
      async getAsset() {
        throw new Error("unexpected asset");
      },
      async getAssetVersion() {
        throw new Error("unexpected asset version");
      },
      async getAssetVersionContent() {
        throw new Error("unexpected asset content");
      },
    },
    documentTitles: {
      async getDocumentTitle() {
        return null;
      },
    },
    snippets: {
      async getSnippetRevision() {
        return null;
      },
    },
    documentIncludes: {
      resolveInclude,
      onOpenIncludedDocument,
    },
  };
}

const flush = () => new Promise<void>((r) => setTimeout(r, 25));

test("prepareKdocPreview expands live/pinned documentInclude and masks cycle, max depth and forbidden targets", async () => {
  const host = makeBaseHost(async ({ documentId, revision }) => {
    if (documentId === "doc-ok") {
      return {
        title: "需求模块 A",
        resolvedRevision: revision ?? 7,
        isLive: revision === undefined,
        content: [
          {
            type: "heading",
            id: "h-a",
            attrs: { level: 2, numbering: true },
            content: [{ type: "text", text: "子需求" }],
          },
          {
            type: "documentInclude",
            id: "inc-child",
            attrs: { documentId: "doc-leaf", revision: 3 },
          },
        ],
      };
    }
    if (documentId === "doc-leaf") {
      return {
        title: "叶子规格",
        resolvedRevision: 3,
        isLive: false,
        content: [
          {
            type: "paragraph",
            id: "p-leaf",
            content: [{ type: "text", text: "叶子正文" }],
          },
        ],
      };
    }
    if (documentId === "doc-cycle-a") {
      return {
        title: "环 A",
        isLive: true,
        content: [
          {
            type: "documentInclude",
            id: "inc-b",
            attrs: { documentId: "doc-cycle-b" },
          },
        ],
      };
    }
    if (documentId === "doc-cycle-b") {
      return {
        title: "环 B",
        isLive: true,
        content: [
          {
            type: "documentInclude",
            id: "inc-a",
            attrs: { documentId: "doc-cycle-a" },
          },
        ],
      };
    }
    if (documentId === "doc-secret") {
      return {
        title: "机密文档标题-不得泄露",
        isLive: true,
        unavailableReason: "forbidden",
        content: [
          {
            type: "paragraph",
            id: "p-secret",
            content: [{ type: "text", text: "机密正文-不得泄露" }],
          },
        ],
      };
    }
    if (documentId.startsWith("chain-")) {
      const idx = Number(documentId.slice("chain-".length));
      return {
        title: `层 ${idx}`,
        isLive: true,
        content:
          idx < MAX_INCLUDE_DEPTH + 4
            ? [
                {
                  type: "documentInclude",
                  id: `inc-${idx + 1}`,
                  attrs: { documentId: `chain-${idx + 1}` },
                },
              ]
            : [
                {
                  type: "paragraph",
                  id: "p-too-deep",
                  content: [{ type: "text", text: "超深正文-不得渲染" }],
                },
              ],
      };
    }
    return null;
  });

  const nodes: KDocNode[] = [
    {
      type: "documentInclude",
      id: "inc-ok",
      attrs: { documentId: "doc-ok" },
    },
    {
      type: "documentInclude",
      id: "inc-cycle",
      attrs: { documentId: "doc-cycle-a" },
    },
    {
      type: "documentInclude",
      id: "inc-secret",
      attrs: { documentId: "doc-secret" },
    },
    {
      type: "documentInclude",
      id: "inc-chain",
      attrs: { documentId: "chain-1" },
    },
  ];

  const prepared = await prepareKdocPreview(nodes, host);
  try {
    assert.match(prepared.html, /需求模块 A/);
    assert.match(prepared.html, /叶子正文/);
    assert.match(prepared.html, /kdoc-missing/);
    assert.doesNotMatch(prepared.html, /机密文档标题-不得泄露/);
    assert.doesNotMatch(prepared.html, /机密正文-不得泄露/);
    assert.doesNotMatch(prepared.html, /超深正文-不得渲染/);
  } finally {
    prepared.release();
  }
});

test("DocumentIncludeNodeView renders live/pinned chrome, recursive expansion, cycle/depth/forbidden neutral placeholders and syncs permissions", async () => {
  const cleanup = installDom();
  const opened: Array<{
    documentId: string;
    blockId?: string;
    revision?: number;
  }> = [];
  const hostRef: KdocPreviewHostRef = {
    current: makeBaseHost(
      async ({ documentId, revision }) => {
        if (documentId === "mod-a") {
          return {
            title: "模块 A",
            resolvedRevision: revision ?? 9,
            isLive: revision === undefined,
            content: [
              {
                type: "heading",
                id: "mod-a-h1",
                attrs: { level: 1, numbering: true },
                content: [{ type: "text", text: "嵌入式章节" }],
              },
              {
                type: "documentInclude",
                id: "mod-a-nested",
                attrs: { documentId: "mod-b", revision: 4 },
              },
            ],
          };
        }
        if (documentId === "mod-b") {
          return {
            title: "模块 B",
            resolvedRevision: 4,
            isLive: false,
            content: [
              {
                type: "paragraph",
                id: "mod-b-p",
                content: [{ type: "text", text: "基线内容 B" }],
              },
            ],
          };
        }
        if (documentId === "cyc-1") {
          return {
            title: "循环节点 1",
            isLive: true,
            content: [
              {
                type: "documentInclude",
                id: "cyc-to-2",
                attrs: { documentId: "cyc-2" },
              },
            ],
          };
        }
        if (documentId === "cyc-2") {
          return {
            title: "循环节点 2",
            isLive: true,
            content: [
              {
                type: "documentInclude",
                id: "cyc-to-1",
                attrs: { documentId: "cyc-1" },
              },
            ],
          };
        }
        if (documentId === "forbidden-doc") {
          return {
            title: "保密标题-禁止显示",
            isLive: true,
            unavailableReason: "forbidden",
            content: [
              {
                type: "paragraph",
                id: "f-p",
                content: [{ type: "text", text: "保密内容-禁止显示" }],
              },
            ],
          };
        }
        if (documentId.startsWith("d-")) {
          const depth = Number(documentId.slice(2));
          return {
            title: `深度 ${depth}`,
            isLive: true,
            content:
              depth <= MAX_INCLUDE_DEPTH + 2
                ? [
                    {
                      type: "documentInclude",
                      id: `d-inc-${depth + 1}`,
                      attrs: { documentId: `d-${depth + 1}` },
                    },
                  ]
                : [
                    {
                      type: "paragraph",
                      id: "d-leaf",
                      content: [{ type: "text", text: "超过16层正文" }],
                    },
                  ],
          };
        }
        return null;
      },
      (req) => opened.push(req),
    ),
  };

  let editor: Editor | null = null;
  try {
    editor = new Editor({
      element: document.createElement("div"),
      extensions: createEditorExtensions({
        previewHost: hostRef,
        blockPermissions: {
          blocks: {
            "inc-1": { edit: true, delete: false, move: false },
          },
        },
      }),
      content: {
        type: "doc",
        content: [
          {
            type: "heading",
            attrs: { id: "h-root", level: 1, numbering: true },
            content: [{ type: "text", text: "主标题" }],
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-1", documentId: "mod-a", headingOffset: 1 },
          },
          {
            type: "heading",
            attrs: { id: "h-after", level: 2, numbering: true },
            content: [{ type: "text", text: "主文档后续标题" }],
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-cyc", documentId: "cyc-1" },
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-forb", documentId: "forbidden-doc" },
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-deep", documentId: "d-1" },
          },
        ],
      },
    });

    await flush();
    await flush();

    // 不写入撤销栈
    assert.equal(undoDepth(editor.state), 0);

    const rootDom = editor.view.dom;
    const inc1El = rootDom.querySelector('[data-block-id="inc-1"]');
    assert.ok(inc1El);
    assert.equal(inc1El.getAttribute("contenteditable"), "false");
    assert.equal(inc1El.getAttribute("data-perm-delete"), "false");
    assert.equal(inc1El.getAttribute("data-perm-move"), "false");
    assert.match(inc1El.textContent ?? "", /模块 A/);
    assert.match(inc1El.textContent ?? "", /Live|实时/);
    assert.match(inc1El.textContent ?? "", /v4|修订 4|4/);
    assert.match(inc1El.textContent ?? "", /基线内容 B/);

    // 打开源文档回调
    const openBtn =
      inc1El.querySelector<HTMLButtonElement>(".kdoc-include-open");
    assert.ok(openBtn);
    openBtn.click();
    assert.deepEqual(opened, [{ documentId: "mod-a" }]);

    // 循环命中中性占位
    const incCycEl = rootDom.querySelector('[data-block-id="inc-cyc"]');
    assert.ok(incCycEl?.querySelector(".kdoc-missing"));

    // 无权命中中性占位且绝不泄露标题与正文
    const incForbEl = rootDom.querySelector('[data-block-id="inc-forb"]');
    assert.ok(incForbEl);
    assert.ok(
      incForbEl.classList.contains("kdoc-missing") ||
        incForbEl.querySelector(".kdoc-missing"),
    );
    assert.doesNotMatch(incForbEl.textContent ?? "", /保密标题-禁止显示/);
    assert.doesNotMatch(incForbEl.textContent ?? "", /保密内容-禁止显示/);

    // 超过 16 层中性占位
    const incDeepEl = rootDom.querySelector('[data-block-id="inc-deep"]');
    assert.ok(incDeepEl?.querySelector(".kdoc-missing"));
    assert.doesNotMatch(incDeepEl?.textContent ?? "", /超过16层正文/);

    // 异步解析完后 headingNumbering Decoration 自动刷新且连续编号
    const hAfterBtn = rootDom.querySelector(
      '[data-block-id="h-after"] .kdoc-heading-number-btn',
    );
    assert.equal(hAfterBtn?.textContent, "1.2");

    // 权限热更新同步反映到 DocumentIncludeNodeView
    setBlockPermissions(editor.view, {
      blocks: {
        "inc-1": { edit: false, delete: true, move: false },
      },
    });
    assert.equal(inc1El.getAttribute("data-perm-delete"), "true");
    assert.equal(inc1El.getAttribute("data-perm-move"), "false");

    // TOC 与编号支持 includeEmbeddedHeadings true / false
    const resolvedMap = getDocumentIncludeResolvedMap(editor.state);
    const tocIncluded = extractDocumentToc(editor.state.doc, {
      includeEmbeddedHeadings: true,
      resolvedIncludes: resolvedMap,
    });
    assert.deepEqual(
      tocIncluded.map((item) => ({
        level: item.level,
        text: item.text,
        number: item.number,
      })),
      [
        { level: 1, text: "主标题", number: "1" },
        { level: 2, text: "嵌入式章节", number: "1.1" },
        { level: 2, text: "主文档后续标题", number: "1.2" },
      ],
    );

    const tocExcluded = extractDocumentToc(editor.state.doc, {
      includeEmbeddedHeadings: false,
      resolvedIncludes: resolvedMap,
    });
    assert.deepEqual(
      tocExcluded.map((item) => ({
        level: item.level,
        text: item.text,
        number: item.number,
      })),
      [
        { level: 1, text: "主标题", number: "1" },
        { level: 2, text: "主文档后续标题", number: "1.1" },
      ],
    );

    const numbersIncluded = computeHeadingNumbersFromPmDoc(editor.state.doc, {
      includeEmbeddedHeadings: true,
      resolvedIncludes: resolvedMap,
    });
    const afterEntry = Array.from(numbersIncluded.values()).find(
      (e) => e.blockId === "h-after",
    );
    assert.equal(afterEntry?.label, "1.2");

    // 直接构造 NodeView 检查独立导出契约
    assert.equal(typeof DocumentIncludeNodeView, "function");
  } finally {
    editor?.destroy();
    cleanup();
  }
});

test("DocumentIncludeNodeView applies headingOffset, parent headingCounters continuity, live counter refresh, and resourceAdapter cleanup", async () => {
  const cleanup = installDom();
  let imageReleased = 0;
  let attachmentReleased = 0;

  const adapter = {
    imageSourceMode: "external-allowed" as const,
    async resolveImage(ref: { assetId?: string; src?: string }) {
      return {
        status: "ready" as const,
        src: `https://assets.example.test/${ref.assetId ?? "img"}.png`,
        altText: "嵌入式图片",
        mediaType: "image/png",
        release: () => {
          imageReleased += 1;
        },
      };
    },
    async resolveAttachment(ref: { assetId: string }) {
      return {
        name: `${ref.assetId}.pdf`,
        mediaType: "application/pdf",
        byteSize: 2048,
        href: `https://assets.example.test/${ref.assetId}.pdf`,
        release: () => {
          attachmentReleased += 1;
        },
      };
    },
  };

  const hostRef: KdocPreviewHostRef = {
    current: makeBaseHost(async ({ documentId }) => {
      if (documentId === "inc-parent") {
        return {
          title: "父引用模块",
          resolvedRevision: 2,
          isLive: false,
          content: [
            {
              type: "heading",
              id: "ip-h1",
              attrs: { level: 1, numbering: true },
              content: [{ type: "text", text: "偏移为二级标题" }],
            },
            {
              type: "image",
              id: "ip-img",
              attrs: { assetId: "ast-inc-1", altText: "架构图" },
            },
            {
              type: "attachment",
              id: "ip-att",
              attrs: { assetId: "att-inc-1" },
            },
            {
              type: "documentInclude",
              id: "ip-sub",
              attrs: { documentId: "inc-child", headingOffset: 1 },
            },
          ],
        };
      }
      if (documentId === "inc-child") {
        return {
          title: "子引用模块",
          resolvedRevision: 1,
          isLive: false,
          content: [
            {
              type: "heading",
              id: "ic-h1",
              attrs: { level: 1, numbering: true },
              content: [{ type: "text", text: "偏移为三级标题" }],
            },
          ],
        };
      }
      if (documentId === "inc-second") {
        return {
          title: "第二个引用模块",
          resolvedRevision: 1,
          isLive: true,
          content: [
            {
              type: "heading",
              id: "is-h1",
              attrs: { level: 1, numbering: true },
              content: [{ type: "text", text: "续编章节" }],
            },
          ],
        };
      }
      return null;
    }),
  };

  let editor: Editor | null = null;
  let editorExcluded: Editor | null = null;
  try {
    editor = new Editor({
      element: document.createElement("div"),
      extensions: createEditorExtensions({
        previewHost: hostRef,
        resourceAdapter: adapter,
        imageSourceMode: "external-allowed",
        includeEmbeddedHeadings: true,
      }),
      content: {
        type: "doc",
        content: [
          {
            type: "heading",
            attrs: { id: "root-h1", level: 1, numbering: true },
            content: [{ type: "text", text: "第一章" }],
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-a", documentId: "inc-parent", headingOffset: 1 },
          },
          {
            type: "documentInclude",
            attrs: { id: "inc-b", documentId: "inc-second", headingOffset: 1 },
          },
          {
            type: "heading",
            attrs: { id: "root-h2", level: 2, numbering: true },
            content: [{ type: "text", text: "主文档续节" }],
          },
        ],
      },
    });

    await flush();
    await flush();
    await flush();

    const incA = editor.view.dom.querySelector('[data-block-id="inc-a"]');
    const incB = editor.view.dom.querySelector('[data-block-id="inc-b"]');
    assert.ok(incA);
    assert.ok(incB);

    // 标题级别按 headingOffset 累加渲染（H1+1 -> H2，H1+1+1 -> H3）。
    const h2 = incA.querySelector("h2");
    const h3 = incA.querySelector("h3");
    assert.ok(h2, "expected offset heading rendered as <h2>");
    assert.ok(h3, "expected nested offset heading rendered as <h3>");
    assert.equal(h2.querySelector(".kdoc-heading-number")?.textContent, "1.1");
    assert.equal(
      h3.querySelector(".kdoc-heading-number")?.textContent,
      "1.1.1",
    );

    // 第二个顺序 documentInclude 连续编号 1.2，主文档后续为 1.3。
    assert.equal(
      incB.querySelector("h2 .kdoc-heading-number")?.textContent,
      "1.2",
    );
    assert.equal(
      editor.view.dom.querySelector(
        '[data-block-id="root-h2"] .kdoc-heading-number-btn',
      )?.textContent,
      "1.3",
    );

    // 资源适配器正常渲染展开区内的图片与附件。
    const imgEl = incA.querySelector("img.kdoc-image-img");
    assert.ok(imgEl);
    assert.equal(
      imgEl.getAttribute("src"),
      "https://assets.example.test/ast-inc-1.png",
    );
    const attEl = incA.querySelector("a.kdoc-attachment");
    assert.ok(attEl);
    assert.equal(
      attEl.getAttribute("href"),
      "https://assets.example.test/att-inc-1.pdf",
    );
    assert.equal(incA.querySelector(".kdoc-missing"), null);

    // 在主文档最前面插入新的 numbered H1 后，展开区自动联动刷新编号（2.1 / 2.1.1 / 2.2）。
    const headingNode = editor.state.schema.nodes.heading!.create(
      { id: "prepended-h1", level: 1, numbering: true },
      editor.state.schema.text("新增前置章"),
    );
    editor.view.dispatch(editor.state.tr.insert(0, headingNode));
    assert.equal(
      incA.querySelector("h2 .kdoc-heading-number")?.textContent,
      "2.1",
    );
    assert.equal(
      incA.querySelector("h3 .kdoc-heading-number")?.textContent,
      "2.1.1",
    );
    assert.equal(
      incB.querySelector("h2 .kdoc-heading-number")?.textContent,
      "2.2",
    );

    // 销毁编辑器时释放资源适配器返回的句柄。
    editor.destroy();
    editor = null;
    assert.equal(imageReleased, 1);
    assert.equal(attachmentReleased, 1);

    // includeEmbeddedHeadings: false 时展开区独立从 1 编号，同时 headingOffset 仍生效。
    editorExcluded = new Editor({
      element: document.createElement("div"),
      extensions: createEditorExtensions({
        previewHost: hostRef,
        resourceAdapter: adapter,
        imageSourceMode: "external-allowed",
        includeEmbeddedHeadings: false,
      }),
      content: {
        type: "doc",
        content: [
          {
            type: "heading",
            attrs: { id: "ex-root-h1", level: 1, numbering: true },
            content: [{ type: "text", text: "主章节" }],
          },
          {
            type: "documentInclude",
            attrs: {
              id: "ex-inc",
              documentId: "inc-second",
              headingOffset: 1,
            },
          },
        ],
      },
    });
    await flush();
    await flush();
    const exInc = editorExcluded.view.dom.querySelector(
      '[data-block-id="ex-inc"]',
    );
    assert.ok(exInc?.querySelector("h2"));
    assert.equal(
      exInc.querySelector("h2 .kdoc-heading-number")?.textContent,
      "1.1",
    );
    // 注：computeHeadingNumbers 仅针对 heading 自身 level=2 产生 1.1（前置一级默认为 1）
    assert.equal(
      editorExcluded.view.dom.querySelector(
        '[data-block-id="ex-root-h1"] .kdoc-heading-number-btn',
      )?.textContent,
      "1",
    );
  } finally {
    editor?.destroy();
    editorExcluded?.destroy();
    cleanup();
  }
});
