import { useMemo, useRef, useState } from "react";
import {
  KdocEditor,
  type AiSuggestionReviewSession,
  type KdocEditorHandle,
  type KdocEditorVariant,
} from "@jacktea/kdoc-editor";
import {
  AnnotationThreadSidebar,
  useAnnotationThreads,
  type UseAnnotationThreadsOptions,
} from "@jacktea/kdoc-editor/react";
import {
  validateKdocDocument,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import type { BlockPermissionConfig } from "@jacktea/kdoc-tiptap/permissions";
import {
  AI_BASE_INTRO_TEXT,
  AI_BASE_REVIEW_TARGET_TEXT,
  DOC_PRESETS,
  INTRO_ANCHOR_END,
  INTRO_ANCHOR_START,
  INTRO_ANCHOR_TEXT,
  INTRO_TEXT,
  READONLY_BLOCK_ID,
} from "../data/fixtures.ts";
import { EDITOR_CUSTOM_BLOCKS } from "../utils/customBlocks.tsx";
import type { PlaygroundTab } from "../utils/hashRoute.ts";

type AiReviewDemoMode = "two-way" | "three-way";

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

export interface EditorPanelProps {
  doc: KDocDocument;
  onDocChange: (next: KDocDocument) => void;
  editorResetKey: number;
  onLoadPreset: (next: KDocDocument, label: string) => void;
  theme: "light" | "dark";
  statusMessage: string | null;
  onStatusMessageChange: (message: string | null) => void;
  onNavigate: (tab: PlaygroundTab) => void;
}

export function EditorPanel({
  doc,
  onDocChange,
  editorResetKey,
  onLoadPreset,
  theme,
  statusMessage,
  onStatusMessageChange,
  onNavigate,
}: EditorPanelProps) {
  const editorRef = useRef<KdocEditorHandle>(null);
  const [variant, setVariant] = useState<KdocEditorVariant>("block");
  const [selectedPresetId, setSelectedPresetId] = useState<string>("showcase");
  const [readonlyLockEnabled, setReadonlyLockEnabled] = useState(true);
  const [aiReviewMode, setAiReviewMode] = useState<AiReviewDemoMode>("two-way");
  const [aiReviewSession, setAiReviewSession] =
    useState<AiSuggestionReviewSession | null>(null);
  const [annotationsOpen, setAnnotationsOpen] = useState(false);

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

  const validation = useMemo(() => validateKdocDocument(doc), [doc]);

  const startAiReviewSession = (mode: AiReviewDemoMode) => {
    const handle = editorRef.current;
    if (!handle) {
      onStatusMessageChange("编辑器尚未就绪，请稍后再试。");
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
      onStatusMessageChange(
        mode === "three-way"
          ? `三方冲突模式：已按共同基线过滤仅本地修改，生成 ${session.stats.total} 处建议（冲突 ${session.stats.conflicts}，锁定 ${session.stats.blocked}）。`
          : `双版本模式：无共同基线，将本地新改导语一并视为 AI 差异，共 ${session.stats.total} 处建议（冲突 ${session.stats.conflicts}，锁定 ${session.stats.blocked}）。`,
      );
    } else {
      onStatusMessageChange("当前文档与候选建议无差异，未开启审阅会话。");
    }
  };

  const handleToggleAiReview = () => {
    const handle = editorRef.current;
    if (!handle) {
      onStatusMessageChange("编辑器尚未就绪，请稍后再试。");
      return;
    }
    if (aiReviewSession) {
      handle.clearAiSuggestions();
      onStatusMessageChange(
        "已退出 AI 多块审阅（未采纳内容不污染文档与撤销栈）。",
      );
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

  const handlePresetChange = (presetId: string) => {
    const preset = DOC_PRESETS.find((item) => item.id === presetId);
    if (!preset) return;
    setSelectedPresetId(presetId);
    setAiReviewSession(null);
    onLoadPreset(cloneKdoc(preset.doc), preset.label);
  };

  return (
    <div className="pg-panel">
      <div className="pg-demo-bar" role="toolbar" aria-label="编辑器演示工具栏">
        <label className="pg-inline-field">
          <span>文档预设</span>
          <select
            value={selectedPresetId}
            onChange={(event) => handlePresetChange(event.target.value)}
            aria-label="文档预设"
          >
            {DOC_PRESETS.map((preset) => (
              <option key={preset.id} value={preset.id}>
                {preset.label}
              </option>
            ))}
          </select>
        </label>
        <button
          type="button"
          onClick={() =>
            setVariant((prev) => (prev === "block" ? "classic" : "block"))
          }
        >
          模式：{variant === "block" ? "块式" : "传统"}
        </button>
        <span className="pg-sep" />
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
        <button
          type="button"
          className={`pg-status-badge ${validation.ok ? "is-ok" : "is-error"}`}
          onClick={() => onNavigate("json")}
          title="点击前往 JSON 诊断面板查看详情"
        >
          {validation.ok
            ? `KDoc V1 合法 · ${doc.content.length} 顶层块`
            : `校验异常 · ${validation.issues.length} 项`}
        </button>
      </div>

      {(statusMessage || aiReviewSession) && (
        <div className="pg-demo-status" role="status">
          {aiReviewSession
            ? aiReviewSession.mode === "three-way"
              ? `三方冲突模式：待审 ${aiReviewSession.stats.pending} / 冲突 ${aiReviewSession.stats.conflicts} / 锁定 ${aiReviewSession.stats.blocked}（已按基线过滤本地新改导语，真冲突卡片标红并展示共同基线）`
              : `双版本模式：待审 ${aiReviewSession.stats.pending} / 冲突 ${aiReviewSession.stats.conflicts} / 锁定 ${aiReviewSession.stats.blocked}（无基线，将本地新改导语也误报为 AI 改写）`
            : statusMessage}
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
          customBlocks={EDITOR_CUSTOM_BLOCKS}
          blockPermissions={editorBlockPermissions}
          onPermissionDenied={(ev) =>
            onStatusMessageChange(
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
            onStatusMessageChange("已捕获批注锚点，请在右侧批注侧栏发布。");
          }}
          onSelectAnnotationThreads={(hits) => {
            if (hits[0]) {
              setAnnotationsOpen(true);
              annotationThreads.setActiveThread(hits[0].threadId);
            }
          }}
          onAnnotationAnchorsResolved={annotationThreads.syncResolvedAnchors}
          onAnnotationsTextDeleted={(ids) => {
            annotationThreads.markThreadsDetached(ids, "text_deleted");
            onStatusMessageChange(
              `检测到 ${ids.length} 条批注锚点文本被删除，已标记为失锚。`,
            );
          }}
          onDraftAnnotationTextDeleted={() => {
            annotationThreads.setDraftAnchor(null);
            onStatusMessageChange("起草中的批注锚点文本已删除，草稿已取消。");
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
                      onStatusMessageChange(`已发布批注 ${created.threadId}。`);
                    }}
                    onCancelDraft={() => annotationThreads.setDraftAnchor(null)}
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
          onKdocChange={onDocChange}
        />
      </div>
    </div>
  );
}
