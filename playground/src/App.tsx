import { useMemo, useState } from "react";
import {
  KdocEditor,
  type KdocEditorVariant,
  type KdocReactCustomBlockDefinition,
} from "@jacktea/kdoc-editor";
import { KdocDiffView } from "@jacktea/kdoc-diff";
import { renderKdocHtml } from "@jacktea/kdoc-renderer";
import type { KDocDocument, KDocNode } from "@jacktea/kdoc-tiptap";

type PlaygroundTab = "editor" | "diff" | "html";

const INITIAL_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h1-intro",
      attrs: { level: 1 },
      content: [{ type: "text", text: "KDoc SDK Playground" }],
    },
    {
      type: "paragraph",
      id: "p-intro",
      content: [
        {
          type: "text",
          text: "独立仓库验证壳：可切换块式 / 传统工具栏、明暗主题、自定义业务块、语义 Diff 与 HTML 预览。",
        },
      ],
    },
    {
      type: "callout",
      id: "callout-note",
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-callout",
          content: [
            {
              type: "text",
              text: "所有导出严格遵循 KDoc V1 封闭 Schema。",
            },
          ],
        },
      ],
    },
  ],
};

const BASELINE_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h1-intro",
      attrs: { level: 1 },
      content: [{ type: "text", text: "KDoc SDK Playground" }],
    },
    {
      type: "paragraph",
      id: "p-intro",
      content: [{ type: "text", text: "初始基线段落。" }],
    },
  ],
};

const SAMPLE_CUSTOM_BLOCKS: readonly KdocReactCustomBlockDefinition[] = [
  {
    name: "sampleRequirement",
    kind: "leaf",
    placement: "root-only",
    attrs: {
      code: { default: "REQ-001" },
      title: { default: "自定义需求块示例" },
    },
    handle: {
      label: "需求块",
      tone: "emerald",
    },
    insertable: {
      label: "示例需求块",
      keywords: "requirement req sample",
      createDefault: (newId) => ({
        type: "sampleRequirement",
        attrs: {
          id: newId(),
          code: "REQ-002",
          title: "新增自定义需求块",
        },
      }),
    },
    toKdoc: (node) => {
      const attrs = (node.attrs ?? {}) as Record<string, unknown>;
      const id = typeof attrs.id === "string" ? attrs.id : "req-fallback";
      const code = typeof attrs.code === "string" ? attrs.code : "REQ";
      const title = typeof attrs.title === "string" ? attrs.title : "";
      return {
        type: "paragraph",
        id,
        content: [{ type: "text", text: `[${code}] ${title}`.trim() }],
      } satisfies KDocNode;
    },
    renderLeaf: ({ attrs }) => (
      <div className="pg-custom-block">
        <span className="pg-custom-badge">{String(attrs.code ?? "REQ")}</span>
        <span>{String(attrs.title ?? "")}</span>
      </div>
    ),
  },
];

export function App() {
  const [tab, setTab] = useState<PlaygroundTab>("editor");
  const [variant, setVariant] = useState<KdocEditorVariant>("block");
  const [theme, setTheme] = useState<"light" | "dark">("light");
  const [doc, setDoc] = useState<KDocDocument>(INITIAL_DOC);

  const renderedHtml = useMemo(() => renderKdocHtml(doc.content), [doc]);

  return (
    <div className="pg-shell" data-theme={theme}>
      <header className="pg-header">
        <div className="pg-brand">KDoc SDK Playground</div>
        <nav className="pg-controls" aria-label="Playground controls">
          <button
            type="button"
            className={tab === "editor" ? "is-active" : ""}
            onClick={() => setTab("editor")}
          >
            编辑器
          </button>
          <button
            type="button"
            className={tab === "diff" ? "is-active" : ""}
            onClick={() => setTab("diff")}
          >
            语义对比
          </button>
          <button
            type="button"
            className={tab === "html" ? "is-active" : ""}
            onClick={() => setTab("html")}
          >
            HTML 预览
          </button>
          <span className="pg-sep" />
          <button
            type="button"
            onClick={() =>
              setVariant((prev) => (prev === "block" ? "classic" : "block"))
            }
          >
            模式：{variant === "block" ? "块式" : "传统"}
          </button>
          <button
            type="button"
            onClick={() =>
              setTheme((prev) => (prev === "light" ? "dark" : "light"))
            }
          >
            主题：{theme === "light" ? "亮色" : "暗色"}
          </button>
        </nav>
      </header>
      <main className="pg-main">
        {tab === "editor" && (
          <KdocEditor
            defaultValue={doc}
            variant={variant}
            theme={theme}
            customBlocks={SAMPLE_CUSTOM_BLOCKS}
            onChange={(next) => setDoc(next.kdoc)}
          />
        )}
        {tab === "diff" && (
          <KdocDiffView
            left={{ label: "基线版本", format: "kdoc", content: BASELINE_DOC }}
            right={{ label: "当前草稿", format: "kdoc", content: doc }}
            theme={theme}
          />
        )}
        {tab === "html" && (
          <div className="pg-html-split">
            <section
              className="kdoc-body pg-html-preview"
              dangerouslySetInnerHTML={{ __html: renderedHtml }}
            />
            <pre className="pg-html-source">{renderedHtml}</pre>
          </div>
        )}
      </main>
    </div>
  );
}
