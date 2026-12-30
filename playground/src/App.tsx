import { useEffect, useMemo, useRef, useState } from "react";
import {
  KdocEditor,
  type AiSuggestionReviewSession,
  type KdocEditorHandle,
  type KdocEditorVariant,
  type KdocReactCustomBlockDefinition,
} from "@jacktea/kdoc-editor";
import {
  AnnotationThreadSidebar,
  useAnnotationThreads,
  type UseAnnotationThreadsOptions,
} from "@jacktea/kdoc-editor/react";
import {
  buildKdocThreeWayDiff,
  KdocDiffView,
  mergeKdocThreeWay,
  type KdocThreeWayMergeDecisions,
} from "@jacktea/kdoc-diff";
import {
  attachExcerptPopovers,
  attachKdocMermaid,
  attachKdocTabs,
  renderKdocHtml,
} from "@jacktea/kdoc-renderer";
import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";

type PlaygroundTab = "editor" | "diff" | "html";
type DiffDemoMode = "two-way" | "three-way";
type AiReviewDemoMode = "two-way" | "three-way";

const INTRO_TEXT =
  "独立仓库验证壳：可切换块式 / 传统工具栏、明暗主题、自定义业务块、AI 多块审阅、查找替换、批注侧栏与 3-Way 语义对比。";
const INTRO_ANCHOR_TEXT = "AI 多块审阅";
const INTRO_ANCHOR_START = INTRO_TEXT.indexOf(INTRO_ANCHOR_TEXT);
const INTRO_ANCHOR_END = INTRO_ANCHOR_START + INTRO_ANCHOR_TEXT.length;
const READONLY_BLOCK_ID = "callout-readonly";
const AI_BASE_INTRO_TEXT = "（基线旧文案）独立仓库验证壳：早期说明段落。";
const AI_BASE_REVIEW_TARGET_TEXT =
  "基线原文：AI 生成前与用户并发编辑前的共享起点段落。";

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
      content: [{ type: "text", text: INTRO_TEXT }],
    },
    {
      type: "callout",
      id: READONLY_BLOCK_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-callout",
          content: [
            {
              type: "text",
              text: "所有导出严格遵循 KDoc V1 封闭 Schema。此 Callout 默认演示只读块锁（可在上方开关切换）。",
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-review-target",
      content: [
        {
          type: "text",
          text: "这是 AI 多块审阅的目标段落：点击上方「AI 多块审阅」可查看修改、只读拦截、删除与新增建议。",
        },
      ],
    },
    {
      type: "details",
      id: "details-hidden",
      attrs: { summary: "折叠区块（查找替换自动展开演示）" },
      content: [
        {
          type: "paragraph",
          id: "p-details-hit",
          content: [
            {
              type: "text",
              text: "隐藏在折叠块中的示例文本：KDoc 折叠命中。",
            },
          ],
        },
      ],
    },
    {
      type: "tabs",
      id: "tabs-demo",
      content: [
        {
          type: "tab",
          id: "tab-overview",
          attrs: { label: "概览页签" },
          content: [
            {
              type: "paragraph",
              id: "p-tab-overview",
              content: [
                {
                  type: "text",
                  text: "当前激活页签，可用 ⌘F/⌘H 搜索关键词「KDoc」体验自动展开与切页定位。",
                },
              ],
            },
          ],
        },
        {
          type: "tab",
          id: "tab-hidden",
          attrs: { label: "隐藏页签" },
          content: [
            {
              type: "paragraph",
              id: "p-tab-hit",
              content: [
                {
                  type: "text",
                  text: "非激活页签中的示例文本：KDoc 页签命中。",
                },
              ],
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-tail",
      content: [
        {
          type: "text",
          text: "尾部段落：在 AI 多块审阅演示中将被提议删除，并在其后新增补充说明块。",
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

const THREE_WAY_BASE: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h1-spec",
      attrs: { level: 1 },
      content: [{ type: "text", text: "M2 三方语义合并演示文档" }],
    },
    {
      type: "paragraph",
      id: "p-auto-left",
      content: [{ type: "text", text: "基线：仅当前版本将修改此段。" }],
    },
    {
      type: "paragraph",
      id: "p-converged",
      content: [{ type: "text", text: "基线：双方将做出完全相同的修改。" }],
    },
    {
      type: "paragraph",
      id: "p-conflict",
      content: [{ type: "text", text: "基线：双方将分别改成不同结论。" }],
    },
    {
      type: "callout",
      id: READONLY_BLOCK_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-ro-note",
          content: [
            {
              type: "text",
              text: "受保护的只读源块（基线内容）：传入版本尝试修改应被硬拦截。",
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-moved",
      content: [
        { type: "text", text: "可移动段落：在传入版本中被挪至更靠前位置。" },
      ],
    },
  ],
};

const THREE_WAY_CURRENT: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h1-spec",
      attrs: { level: 1 },
      content: [{ type: "text", text: "M2 三方语义合并演示文档" }],
    },
    {
      type: "paragraph",
      id: "p-auto-left",
      content: [
        {
          type: "text",
          text: "当前版本：已补充无冲突说明（预期自动保留当前改动）。",
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-converged",
      content: [
        {
          type: "text",
          text: "收敛修改：双方一致将目标版本定为 v0.3。",
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-conflict",
      content: [
        {
          type: "text",
          text: "当前版本结论：默认保留手动冲突解决策略，不自动覆盖。",
        },
      ],
    },
    {
      type: "callout",
      id: READONLY_BLOCK_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-ro-note",
          content: [
            {
              type: "text",
              text: "受保护的只读源块（基线内容）：传入版本尝试修改应被硬拦截。",
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-moved",
      content: [
        { type: "text", text: "可移动段落：在传入版本中被挪至更靠前位置。" },
      ],
    },
  ],
};

const THREE_WAY_INCOMING: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "h1-spec",
      attrs: { level: 1 },
      content: [{ type: "text", text: "M2 三方语义合并演示文档" }],
    },
    {
      type: "paragraph",
      id: "p-moved",
      content: [
        { type: "text", text: "可移动段落：在传入版本中被挪至更靠前位置。" },
      ],
    },
    {
      type: "paragraph",
      id: "p-auto-left",
      content: [{ type: "text", text: "基线：仅当前版本将修改此段。" }],
    },
    {
      type: "paragraph",
      id: "p-converged",
      content: [
        {
          type: "text",
          text: "收敛修改：双方一致将目标版本定为 v0.3。",
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-conflict",
      content: [
        {
          type: "text",
          text: "传入版本结论：默认优先采用外来审阅意见并标记待确认。",
        },
      ],
    },
    {
      type: "callout",
      id: READONLY_BLOCK_ID,
      attrs: { kind: "info" },
      content: [
        {
          type: "paragraph",
          id: "p-ro-note",
          content: [
            {
              type: "text",
              text: "传入版本尝试篡改只读块内容（开启只读锁时必须被拦截）。",
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "p-added-incoming",
      content: [
        {
          type: "text",
          text: "传入版本新增段落：用于验证单边新增块自动合并。",
        },
      ],
    },
  ],
};

const INITIAL_ANNOTATION_THREADS: NonNullable<
  UseAnnotationThreadsOptions["initialThreads"]
> = [
  {
    threadId: "pg-thread-intro",
    status: "open",
    anchor: {
      kind: "text_range",
      startBlockId: "p-intro",
      endBlockId: "p-intro",
      exactText: INTRO_ANCHOR_TEXT,
      prefix: INTRO_TEXT.slice(0, INTRO_ANCHOR_START),
      suffix: INTRO_TEXT.slice(INTRO_ANCHOR_END),
      startOffset: INTRO_ANCHOR_START,
      endOffset: INTRO_ANCHOR_END,
    },
    comments: [
      {
        id: "pg-comment-1",
        body: "示例批注：可尝试回复、解决/重开，或删除正文中「AI 多块审阅」文字以验证失锚追踪。",
        authorName: "Playground",
        createdAt: "2026-12-30T14:00:00.000Z",
      },
    ],
    createdAt: "2026-12-30T14:00:00.000Z",
    updatedAt: "2026-12-30T14:00:00.000Z",
    resolvedAt: null,
    detached: false,
    detachedReason: null,
    documentOrder: 0,
  },
];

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

function cloneKdoc<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function buildAiCandidateDoc(current: KDocDocument): KDocDocument {
  const next = cloneKdoc(current);
  let replacedTarget = false;
  let removedTail = false;
  const updatedContent: KDocNode[] = [];

  for (const node of next.content) {
    if (node.id === "p-tail") {
      removedTail = true;
      continue;
    }
    if (node.id === "p-intro") {
      updatedContent.push({
        type: "paragraph",
        id: "p-intro",
        content: [{ type: "text", text: AI_BASE_INTRO_TEXT }],
      });
      continue;
    }
    if (node.id === "p-review-target") {
      replacedTarget = true;
      updatedContent.push({
        type: "paragraph",
        id: "p-review-target",
        content: [
          {
            type: "text",
            text: "AI 润色建议：已将目标段落改写为更简洁的表述。采纳后 blockId 保持 p-review-target，支持单步 ⌘Z 撤销。",
          },
        ],
      });
      continue;
    }
    if (node.id === READONLY_BLOCK_ID && node.type === "callout") {
      updatedContent.push({
        ...node,
        content: [
          {
            type: "paragraph",
            id: "p-callout",
            content: [
              {
                type: "text",
                text: "AI 尝试修改只读 Callout 内容（开启只读锁时应被拦截并计入锁定数）。",
              },
            ],
          },
        ],
      });
      continue;
    }
    updatedContent.push(node);
  }

  if (!replacedTarget && updatedContent.length > 1) {
    updatedContent.splice(1, 0, {
      type: "paragraph",
      id: "p-ai-modified-fallback",
      content: [
        {
          type: "text",
          text: "AI 建议补充：未检测到原始目标段落，已改为在正文前部插入审阅建议。",
        },
      ],
    });
  }

  const hasAiAdded = updatedContent.some((item) => item.id === "p-ai-added");
  if (!hasAiAdded) {
    updatedContent.push({
      type: "paragraph",
      id: "p-ai-added",
      content: [
        {
          type: "text",
          text: removedTail
            ? "AI 新增说明块：已提议移除尾部段落并补充本条验收总结。"
            : "AI 新增说明块：用于演示多块审阅中的新增项采纳/拒绝。",
        },
      ],
    });
  }

  return { ...next, content: updatedContent };
}

function buildAiBaseDoc(current: KDocDocument): KDocDocument {
  const base = cloneKdoc(current);
  base.content = base.content.map((node) => {
    if (node.id === "p-intro") {
      return {
        type: "paragraph",
        id: "p-intro",
        content: [{ type: "text", text: AI_BASE_INTRO_TEXT }],
      };
    }
    if (node.id === "p-review-target") {
      return {
        type: "paragraph",
        id: "p-review-target",
        content: [{ type: "text", text: AI_BASE_REVIEW_TARGET_TEXT }],
      };
    }
    return node;
  });
  return base;
}

export function App() {
  const editorRef = useRef<KdocEditorHandle>(null);
  const htmlPreviewRef = useRef<HTMLElement>(null);
  const [tab, setTab] = useState<PlaygroundTab>("editor");
  const [variant, setVariant] = useState<KdocEditorVariant>("block");
  const [theme, setTheme] = useState<"light" | "dark">("light");
  const [doc, setDoc] = useState<KDocDocument>(INITIAL_DOC);
  const [editorResetKey, setEditorResetKey] = useState(0);

  // Editor M2 demo switches
  const [readonlyLockEnabled, setReadonlyLockEnabled] = useState(true);
  const [aiReviewMode, setAiReviewMode] = useState<AiReviewDemoMode>("two-way");
  const [aiReviewSession, setAiReviewSession] =
    useState<AiSuggestionReviewSession | null>(null);
  const [annotationsOpen, setAnnotationsOpen] = useState(false);
  const [editorStatus, setEditorStatus] = useState<string | null>(null);

  // Diff M2.2 3-Way demo switches
  const [diffMode, setDiffMode] = useState<DiffDemoMode>("three-way");
  const [showConflictsOnly, setShowConflictsOnly] = useState(false);
  const [diffReadonlyLock, setDiffReadonlyLock] = useState(true);
  const [threeWayDecisions, setThreeWayDecisions] =
    useState<KdocThreeWayMergeDecisions>({});
  const [diffStatus, setDiffStatus] = useState<{
    ok: boolean;
    message: string;
  } | null>(null);
  const [mergedPreviewDoc, setMergedPreviewDoc] = useState<KDocDocument | null>(
    null,
  );

  const annotationThreads = useAnnotationThreads({
    initialThreads: INITIAL_ANNOTATION_THREADS,
  });

  const editorBlockPermissions = useMemo<BlockPermissionConfig | undefined>(
    () =>
      readonlyLockEnabled
        ? {
            blocks: {
              [READONLY_BLOCK_ID]: {
                edit: false,
                delete: false,
                move: false,
              },
            },
          }
        : undefined,
    [readonlyLockEnabled],
  );

  const diffReadonlyBlockIds = useMemo<readonly string[] | undefined>(
    () => (diffReadonlyLock ? [READONLY_BLOCK_ID] : undefined),
    [diffReadonlyLock],
  );

  const renderedHtml = useMemo(() => renderKdocHtml(doc.content), [doc]);

  useEffect(() => {
    if (tab !== "html") return;
    const container = htmlPreviewRef.current;
    if (!container) return;
    const detachTabs = attachKdocTabs(container);
    const detachExcerpts = attachExcerptPopovers(container);
    const detachMermaid = attachKdocMermaid(container);
    return () => {
      detachTabs();
      detachExcerpts();
      detachMermaid();
    };
  }, [tab, renderedHtml]);

  const startAiReviewSession = (mode: AiReviewDemoMode) => {
    const handle = editorRef.current;
    if (!handle) {
      setEditorStatus("编辑器尚未就绪，请稍后再试。");
      return;
    }
    const current = handle.getKdoc();
    const candidate = buildAiCandidateDoc(current);
    const session = handle.setAiSuggestions(candidate, {
      sourceLabel:
        mode === "three-way"
          ? "Playground AI 三方审阅"
          : "Playground AI 多块审阅",
      blockPermissions: editorBlockPermissions,
      ...(mode === "three-way" ? { baseDoc: buildAiBaseDoc(current) } : {}),
    });
    if (session) {
      setEditorStatus(
        mode === "three-way"
          ? `三方冲突模式：已按共同基线过滤仅本地修改，生成 ${session.stats.total} 处建议（冲突 ${session.stats.conflicts}，锁定 ${session.stats.blocked}）。`
          : `双版本模式：无共同基线，将本地新改导语一并视为 AI 差异，共 ${session.stats.total} 处建议（冲突 ${session.stats.conflicts}，锁定 ${session.stats.blocked}）。`,
      );
    } else {
      setEditorStatus("当前文档与候选建议无差异，未开启审阅会话。");
    }
  };

  const handleToggleAiReview = () => {
    const handle = editorRef.current;
    if (!handle) {
      setEditorStatus("编辑器尚未就绪，请稍后再试。");
      return;
    }
    if (aiReviewSession) {
      handle.clearAiSuggestions();
      setEditorStatus("已退出 AI 多块审阅（未采纳内容不污染文档与撤销栈）。");
      return;
    }
    startAiReviewSession(aiReviewMode);
  };

  const handleSwitchAiReviewMode = () => {
    const nextMode: AiReviewDemoMode =
      aiReviewMode === "two-way" ? "three-way" : "two-way";
    setAiReviewMode(nextMode);
    if (aiReviewSession) {
      startAiReviewSession(nextMode);
    }
  };

  const handleMergeAndValidateThreeWay = () => {
    try {
      const diffResult = buildKdocThreeWayDiff(
        THREE_WAY_BASE,
        THREE_WAY_CURRENT,
        THREE_WAY_INCOMING,
        { readonlyBlockIds: diffReadonlyBlockIds },
      );
      const merged = mergeKdocThreeWay(
        THREE_WAY_BASE,
        THREE_WAY_CURRENT,
        THREE_WAY_INCOMING,
        diffResult,
        threeWayDecisions,
        { unresolvedConflictPolicy: "throw" },
      );
      const validation = validateKdocDocument(merged);
      if (!validation.ok) {
        setMergedPreviewDoc(null);
        setDiffStatus({
          ok: false,
          message: `KDoc V1 校验失败：${validation.issues.length} 个问题（首条：${validation.issues[0]?.message ?? "unknown"}）。`,
        });
        return;
      }
      setMergedPreviewDoc(validation.value);
      setDiffStatus({
        ok: true,
        message: `合并成功且通过 KDoc V1 校验！共 ${validation.value.content.length} 个顶层块（自动合并 ${diffResult.stats.autoMerged}，冲突 ${diffResult.stats.conflict}，只读拦截 ${diffResult.stats.readonlyViolations}）。`,
      });
    } catch (error) {
      setMergedPreviewDoc(null);
      setDiffStatus({
        ok: false,
        message:
          error instanceof Error
            ? `合并未完成：${error.message}`
            : "合并未完成，请先解决所有冲突块。",
      });
    }
  };

  const handleLoadMergedIntoEditor = () => {
    if (!mergedPreviewDoc) return;
    setDoc(mergedPreviewDoc);
    setEditorResetKey((prev) => prev + 1);
    setTab("editor");
    setEditorStatus("已将 3-Way 合并产物载入编辑器。");
  };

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
      <main
        className={`pg-main${tab === "editor" && annotationsOpen ? " has-annotations" : ""}`}
      >
        {tab === "editor" && (
          <>
            <div
              className="pg-demo-bar"
              role="toolbar"
              aria-label="M2 编辑器演示开关"
            >
              <button
                type="button"
                className={aiReviewSession ? "is-active" : ""}
                onClick={handleToggleAiReview}
              >
                {aiReviewSession ? "退出 AI 多块审阅" : "AI 多块审阅"}
              </button>
              <button type="button" onClick={handleSwitchAiReviewMode}>
                审阅模式：{aiReviewMode === "two-way" ? "双版本" : "三方冲突"}
              </button>
              <span className="pg-sep" />
              <button
                type="button"
                className={annotationsOpen ? "is-active" : ""}
                onClick={() => setAnnotationsOpen((prev) => !prev)}
              >
                批注侧栏：{annotationsOpen ? "开" : "关"}（
                {annotationThreads.counts.open}）
              </button>
              <button
                type="button"
                className={readonlyLockEnabled ? "is-active" : ""}
                onClick={() => setReadonlyLockEnabled((prev) => !prev)}
              >
                只读块锁：{readonlyLockEnabled ? "开" : "关"}
              </button>
              <button
                type="button"
                onClick={() => editorRef.current?.openFindReplace("replace")}
              >
                查找替换 (⌘H)
              </button>
            </div>
            {(editorStatus || aiReviewSession) && (
              <div className="pg-demo-status" role="status">
                {aiReviewSession
                  ? aiReviewSession.mode === "three-way"
                    ? `三方冲突模式：待审 ${aiReviewSession.stats.pending} / 冲突 ${aiReviewSession.stats.conflicts} / 锁定 ${aiReviewSession.stats.blocked}（已按基线过滤本地新改导语，真冲突卡片标红并展示共同基线）`
                    : `双版本模式：待审 ${aiReviewSession.stats.pending} / 冲突 ${aiReviewSession.stats.conflicts} / 锁定 ${aiReviewSession.stats.blocked}（无基线，将本地新改导语也误报为 AI 改写）`
                  : editorStatus}
              </div>
            )}
            <div
              className={`pg-editor-stage${annotationsOpen ? " has-annotations" : ""}`}
            >
              <KdocEditor
                ref={editorRef}
                resetKey={editorResetKey}
                defaultValue={doc}
                variant={variant}
                theme={theme}
                customBlocks={SAMPLE_CUSTOM_BLOCKS}
                blockPermissions={editorBlockPermissions}
                onPermissionDenied={(ev) =>
                  setEditorStatus(
                    `只读权限拦截：块 ${ev.blockId ?? "unknown"} 禁止 ${ev.action}。`,
                  )
                }
                onAiSuggestionReviewChange={setAiReviewSession}
                annotations={annotationThreads.threads}
                draftAnnotationAnchor={annotationThreads.draftAnchor}
                activeAnnotationThreadId={annotationThreads.activeThreadId}
                onRequestCreateAnnotation={(req) => {
                  setAnnotationsOpen(true);
                  annotationThreads.setDraftAnchor(req.anchor);
                  setEditorStatus("已捕获批注锚点，请在右侧批注侧栏发布。");
                }}
                onSelectAnnotationThreads={(hits) => {
                  if (hits[0]) {
                    setAnnotationsOpen(true);
                    annotationThreads.setActiveThread(hits[0].threadId);
                  }
                }}
                onAnnotationAnchorsResolved={
                  annotationThreads.syncResolvedAnchors
                }
                onAnnotationsTextDeleted={(ids) => {
                  annotationThreads.markThreadsDetached(ids, "text_deleted");
                  setEditorStatus(
                    `检测到 ${ids.length} 条批注锚点文本被删除，已标记为失锚。`,
                  );
                }}
                onDraftAnnotationTextDeleted={() => {
                  annotationThreads.setDraftAnchor(null);
                  setEditorStatus("起草中的批注锚点文本已删除，草稿已取消。");
                }}
                renderAnnotationSidebar={
                  annotationsOpen
                    ? (ctx) => (
                        <AnnotationThreadSidebar
                          snapshot={annotationThreads.snapshot}
                          onFilterChange={annotationThreads.setFilter}
                          onSelectThread={(threadId) => {
                            annotationThreads.setActiveThread(threadId);
                            ctx.scrollToAnnotation(threadId);
                          }}
                          onCreateThread={(body) => {
                            const draft = annotationThreads.draftAnchor;
                            if (!draft) return;
                            const created = annotationThreads.createThread({
                              anchor: draft,
                              body,
                              authorName: "Playground",
                            });
                            annotationThreads.setActiveThread(created.threadId);
                            setEditorStatus(`已发布批注 ${created.threadId}。`);
                          }}
                          onCancelDraft={() =>
                            annotationThreads.setDraftAnchor(null)
                          }
                          onReply={(threadId, body) =>
                            annotationThreads.replyToThread(threadId, {
                              body,
                              authorName: "Playground",
                            })
                          }
                          onResolve={annotationThreads.resolveThread}
                          onReopen={annotationThreads.reopenThread}
                          onDeleteThread={annotationThreads.deleteThread}
                          onDeleteComment={annotationThreads.deleteComment}
                        />
                      )
                    : undefined
                }
                onKdocChange={setDoc}
              />
            </div>
          </>
        )}
        {tab === "diff" && (
          <>
            <div
              className="pg-demo-bar"
              role="toolbar"
              aria-label="语义对比演示开关"
            >
              <button
                type="button"
                className={diffMode === "three-way" ? "is-active" : ""}
                onClick={() => {
                  setDiffMode("three-way");
                  setDiffStatus(null);
                }}
              >
                三方合并 (3-Way)
              </button>
              <button
                type="button"
                className={diffMode === "two-way" ? "is-active" : ""}
                onClick={() => {
                  setDiffMode("two-way");
                  setDiffStatus(null);
                }}
              >
                两方对比 (2-Way)
              </button>
              {diffMode === "three-way" && (
                <>
                  <span className="pg-sep" />
                  <button
                    type="button"
                    className={showConflictsOnly ? "is-active" : ""}
                    onClick={() => setShowConflictsOnly((prev) => !prev)}
                  >
                    仅看冲突：{showConflictsOnly ? "开" : "关"}
                  </button>
                  <button
                    type="button"
                    className={diffReadonlyLock ? "is-active" : ""}
                    onClick={() => {
                      setDiffReadonlyLock((prev) => !prev);
                      setMergedPreviewDoc(null);
                      setDiffStatus(null);
                    }}
                  >
                    只读锁保护：{diffReadonlyLock ? "开" : "关"}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      setThreeWayDecisions({});
                      setMergedPreviewDoc(null);
                      setDiffStatus({
                        ok: true,
                        message: "已重置三方冲突决策。",
                      });
                    }}
                  >
                    重置决策
                  </button>
                  <button
                    type="button"
                    className="is-active"
                    onClick={handleMergeAndValidateThreeWay}
                  >
                    合并并校验 KDoc
                  </button>
                  {mergedPreviewDoc && (
                    <button type="button" onClick={handleLoadMergedIntoEditor}>
                      载入编辑器
                    </button>
                  )}
                </>
              )}
            </div>
            {diffMode === "three-way" && diffStatus && (
              <div
                className={`pg-demo-status${diffStatus.ok ? " is-ok" : " is-error"}`}
                role="status"
              >
                {diffStatus.message}
              </div>
            )}
            {diffMode === "three-way" ? (
              <KdocDiffView
                base={{
                  label: "基线 (Base)",
                  format: "kdoc",
                  content: THREE_WAY_BASE,
                }}
                left={{
                  label: "当前 (Current)",
                  format: "kdoc",
                  content: THREE_WAY_CURRENT,
                }}
                right={{
                  label: "传入 (Incoming)",
                  format: "kdoc",
                  content: THREE_WAY_INCOMING,
                }}
                readonlyBlockIds={diffReadonlyBlockIds}
                threeWayDecisions={threeWayDecisions}
                onThreeWayDecisionChange={(nextDecisions) => {
                  setThreeWayDecisions(nextDecisions);
                  setMergedPreviewDoc(null);
                }}
                showConflictsOnly={showConflictsOnly}
                theme={theme}
              />
            ) : (
              <KdocDiffView
                left={{
                  label: "基线版本",
                  format: "kdoc",
                  content: BASELINE_DOC,
                }}
                right={{ label: "当前草稿", format: "kdoc", content: doc }}
                theme={theme}
              />
            )}
          </>
        )}
        {tab === "html" && (
          <div className="pg-html-split">
            <section
              ref={htmlPreviewRef}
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
