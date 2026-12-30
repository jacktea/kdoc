import { Badge, Button } from "./EditorPrimitives.tsx";
import type { AiSuggestionReviewSession } from "../../core/aiSuggestionReview.ts";
import { EditorIcon } from "./EditorIcon.tsx";

export interface AiSuggestionReviewBarProps {
  session: AiSuggestionReviewSession;
  onStep: (delta: number) => void;
  onAcceptAll: () => void;
  onRejectAll: () => void;
  onClear: () => void;
}

/**
 * 编辑器顶部浮动 AI 多块行内审阅控制条（M2.3 / #14）。
 * 展示待审阅 / 冲突 / 只读拦截统计，提供步进跳转与整篇采纳/拒绝/退出入口。
 */
export function AiSuggestionReviewBar({
  session,
  onStep,
  onAcceptAll,
  onRejectAll,
  onClear,
}: AiSuggestionReviewBarProps) {
  const pendingItems = session.items.filter(
    (item) => item.status === "pending",
  );
  const activePendingIdx = pendingItems.findIndex(
    (item) => item.id === session.activeItemId,
  );
  const eligiblePendingCount = pendingItems.filter(
    (item) => !item.permissionBlocked,
  ).length;
  const cursorLabel =
    pendingItems.length > 0
      ? `${activePendingIdx >= 0 ? activePendingIdx + 1 : 1}/${pendingItems.length}`
      : "0/0";

  return (
    <div
      role="region"
      aria-label="AI 多块行内审阅"
      data-testid="kdoc-ai-suggestion-bar"
      className="kdoc-ai-suggestion-bar"
    >
      <div className="kdoc-ai-suggestion-bar-info">
        <span className="kdoc-ai-sparkle-pill" aria-hidden="true">
          <EditorIcon name="sparkles" size={12} />
        </span>
        <span className="kdoc-ai-suggestion-bar-title">
          {session.sourceLabel || "AI 修订审阅"}
        </span>
        <Badge variant="outline" compact>
          {session.mode === "three-way" ? "三方审阅" : "双版本审阅"}
        </Badge>
        <span
          className="kdoc-ai-suggestion-bar-counter"
          data-testid="kdoc-ai-suggestion-counter"
        >
          待审 {cursorLabel}
        </span>
        {session.stats.conflicts > 0 && (
          <Badge variant="destructive" compact>
            冲突 {session.stats.conflicts}
          </Badge>
        )}
        {session.stats.blocked > 0 && (
          <Badge variant="secondary" compact>
            锁定 {session.stats.blocked}
          </Badge>
        )}
      </div>

      <div className="kdoc-ai-suggestion-bar-actions">
        <Button
          type="button"
          variant="ghost"
          size="2xs"
          aria-label="上一处建议"
          data-testid="kdoc-ai-suggestion-prev"
          disabled={pendingItems.length === 0}
          onClick={() => onStep(-1)}
        >
          <EditorIcon name="arrow-up" size={12} />
          上一处
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="2xs"
          aria-label="下一处建议"
          data-testid="kdoc-ai-suggestion-next"
          disabled={pendingItems.length === 0}
          onClick={() => onStep(1)}
        >
          下一处
          <EditorIcon name="arrow-down" size={12} />
        </Button>
        <Button
          type="button"
          size="2xs"
          data-testid="kdoc-ai-suggestion-accept-all"
          disabled={eligiblePendingCount === 0}
          onClick={onAcceptAll}
        >
          <EditorIcon name="check" size={12} />
          全部采纳
        </Button>
        <Button
          type="button"
          variant="outline"
          size="2xs"
          data-testid="kdoc-ai-suggestion-reject-all"
          disabled={pendingItems.length === 0}
          onClick={onRejectAll}
        >
          全部拒绝
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="退出审阅"
          data-testid="kdoc-ai-suggestion-close"
          onClick={onClear}
        >
          <EditorIcon name="x" size={13} />
        </Button>
      </div>
    </div>
  );
}
