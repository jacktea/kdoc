// Optional reference sidebar UI for headless annotation threads (M2.4 / #15).
import { useState, type FormEvent } from "react";
import type { AnnotationAnchor } from "../../core/annotationAnchor.ts";
import type {
  AnnotationThreadFilter,
  AnnotationThreadSnapshot,
} from "../../core/annotationThreadController.ts";
import { Badge, Button, Textarea } from "./EditorPrimitives.tsx";

export interface AnnotationThreadSidebarProps {
  snapshot: AnnotationThreadSnapshot;
  title?: string;
  onFilterChange: (filter: AnnotationThreadFilter) => void;
  onSelectThread: (threadId: string) => void;
  onCreateThread: (body: string) => void;
  onCancelDraft?: () => void;
  onReply: (threadId: string, body: string) => void;
  onResolve: (threadId: string) => void;
  onReopen: (threadId: string) => void;
  onDeleteThread?: (threadId: string) => void;
  onDeleteComment?: (threadId: string, commentId: string) => void;
}

const FILTERS: ReadonlyArray<{
  key: AnnotationThreadFilter;
  label: string;
}> = [
  { key: "all", label: "全部" },
  { key: "open", label: "未解决" },
  { key: "resolved", label: "已解决" },
  { key: "detached", label: "失锚" },
];

function anchorExcerpt(anchor: AnnotationAnchor): string {
  return anchor.kind === "text_range" ? anchor.exactText : anchor.excerpt;
}

export function AnnotationThreadSidebar({
  snapshot,
  title = "批注",
  onFilterChange,
  onSelectThread,
  onCreateThread,
  onCancelDraft,
  onReply,
  onResolve,
  onReopen,
  onDeleteThread,
  onDeleteComment,
}: AnnotationThreadSidebarProps) {
  const [draftBody, setDraftBody] = useState("");
  const [replyDrafts, setReplyDrafts] = useState<Record<string, string>>({});

  const handleDraftSubmit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = draftBody.trim();
    if (!trimmed) return;
    onCreateThread(trimmed);
    setDraftBody("");
  };

  const handleReplySubmit = (event: FormEvent, threadId: string) => {
    event.preventDefault();
    const trimmed = (replyDrafts[threadId] ?? "").trim();
    if (!trimmed) return;
    onReply(threadId, trimmed);
    setReplyDrafts((prev) => ({ ...prev, [threadId]: "" }));
  };

  return (
    <aside
      className="kdoc-annotation-sidebar"
      aria-label="批注线程"
      data-testid="annotation-thread-sidebar"
    >
      <div className="kdoc-annotation-sidebar-header">
        <h3 className="kdoc-annotation-sidebar-title">{title}</h3>
        <Badge variant="secondary" compact>
          {snapshot.counts.open} 待处理
        </Badge>
      </div>

      <div
        className="kdoc-annotation-filters"
        role="group"
        aria-label="筛选批注"
      >
        {FILTERS.map((item) => {
          const active = snapshot.filter === item.key;
          return (
            <Button
              key={item.key}
              type="button"
              size="2xs"
              variant={active ? "secondary" : "ghost"}
              aria-pressed={active}
              onClick={() => onFilterChange(item.key)}
            >
              {item.label} {snapshot.counts[item.key]}
            </Button>
          );
        })}
      </div>

      {snapshot.draftAnchor && (
        <form
          className="kdoc-annotation-draft-card kdoc-annotation-form"
          aria-label="新建批注表单"
          onSubmit={handleDraftSubmit}
        >
          <p className="kdoc-annotation-excerpt">
            {anchorExcerpt(snapshot.draftAnchor)}
          </p>
          <Textarea
            aria-label="新建批注内容"
            placeholder="输入批注内容..."
            rows={2}
            value={draftBody}
            onChange={(e) => setDraftBody(e.target.value)}
          />
          <div className="kdoc-annotation-actions">
            <Button
              type="submit"
              size="xs"
              variant="primary"
              disabled={!draftBody.trim()}
            >
              发布批注
            </Button>
            {onCancelDraft && (
              <Button
                type="button"
                size="xs"
                variant="ghost"
                onClick={() => {
                  setDraftBody("");
                  onCancelDraft();
                }}
              >
                取消
              </Button>
            )}
          </div>
        </form>
      )}

      {snapshot.filteredThreads.length === 0 ? (
        <p className="kdoc-annotation-empty">暂无符合条件的批注</p>
      ) : (
        snapshot.filteredThreads.map((thread) => {
          const isActive = thread.threadId === snapshot.activeThreadId;
          const isResolved = thread.status === "resolved";
          const replyText = replyDrafts[thread.threadId] ?? "";
          return (
            <article
              key={thread.threadId}
              className={`kdoc-annotation-thread-card${isActive ? " is-active" : ""}${isResolved ? " is-resolved" : ""}`}
              aria-current={isActive ? "true" : undefined}
              data-thread-id={thread.threadId}
            >
              <div className="kdoc-annotation-thread-meta">
                <span>{isResolved ? "已解决" : "未解决"}</span>
                {thread.detached && (
                  <Badge variant="destructive" compact>
                    已失锚
                  </Badge>
                )}
              </div>

              <button
                type="button"
                className="kdoc-annotation-excerpt"
                aria-label="定位批注锚点"
                onClick={() => onSelectThread(thread.threadId)}
              >
                {anchorExcerpt(thread.anchor)}
              </button>

              {thread.comments.map((comment) => (
                <div key={comment.id} className="kdoc-annotation-comment">
                  <div className="kdoc-annotation-comment-head">
                    <span>{comment.authorName ?? "协作者"}</span>
                    {onDeleteComment && (
                      <Button
                        type="button"
                        size="2xs"
                        variant="ghost"
                        aria-label="删除评论"
                        onClick={() =>
                          onDeleteComment(thread.threadId, comment.id)
                        }
                      >
                        删除
                      </Button>
                    )}
                  </div>
                  <p className="kdoc-annotation-comment-body">{comment.body}</p>
                </div>
              ))}

              <form
                className="kdoc-annotation-form"
                onSubmit={(e) => handleReplySubmit(e, thread.threadId)}
              >
                <Textarea
                  aria-label="回复批注"
                  placeholder="回复..."
                  rows={1}
                  value={replyText}
                  onChange={(e) =>
                    setReplyDrafts((prev) => ({
                      ...prev,
                      [thread.threadId]: e.target.value,
                    }))
                  }
                />
                <div className="kdoc-annotation-actions">
                  <Button
                    type="submit"
                    size="2xs"
                    variant="outline"
                    disabled={!replyText.trim()}
                  >
                    回复
                  </Button>
                  <Button
                    type="button"
                    size="2xs"
                    variant="ghost"
                    onClick={() =>
                      isResolved
                        ? onReopen(thread.threadId)
                        : onResolve(thread.threadId)
                    }
                  >
                    {isResolved ? "重新打开" : "解决"}
                  </Button>
                  {onDeleteThread && (
                    <Button
                      type="button"
                      size="2xs"
                      variant="ghost"
                      aria-label="删除批注线程"
                      onClick={() => onDeleteThread(thread.threadId)}
                    >
                      删除线程
                    </Button>
                  )}
                </div>
              </form>
            </article>
          );
        })
      )}
    </aside>
  );
}
