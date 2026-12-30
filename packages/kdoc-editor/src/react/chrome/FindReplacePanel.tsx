// Accessible Find & Replace floating panel (M2.4 / #15).
import type { KeyboardEvent as ReactKeyboardEvent, RefObject } from "react";
import type { FindReplacePluginState } from "../../core/findReplace.ts";
import type {
  FindReplaceFeedback,
  FindReplaceMode,
} from "../useFindReplace.ts";
import { Button, Input } from "./EditorPrimitives.tsx";
import { EditorIcon } from "./EditorIcon.tsx";

export interface FindReplacePanelProps {
  mode: FindReplaceMode;
  state: FindReplacePluginState;
  editable?: boolean;
  feedback?: FindReplaceFeedback | null;
  queryInputRef?: RefObject<HTMLInputElement | null>;
  replaceInputRef?: RefObject<HTMLInputElement | null>;
  onModeChange: (mode: FindReplaceMode) => void;
  onQueryChange: (query: string) => void;
  onReplacementChange: (replacement: string) => void;
  onToggleMatchCase: () => void;
  onToggleWholeWord: () => void;
  onToggleRegex: () => void;
  onFindPrev: () => void;
  onFindNext: () => void;
  onReplaceCurrent: () => void;
  onReplaceAll: () => void;
  onClose: () => void;
}

function formatStatusText(
  state: FindReplacePluginState,
  feedback?: FindReplaceFeedback | null,
): string {
  if (feedback?.kind === "replaced_all") {
    const base = `已替换 ${feedback.replacedCount ?? 0} 处`;
    if ((feedback.skippedReadonlyCount ?? 0) > 0) {
      return `${base}，跳过 ${feedback.skippedReadonlyCount} 处只读`;
    }
    return base;
  }
  if (feedback?.kind === "skipped_readonly") {
    return "当前匹配位于只读块，已跳过";
  }
  if (state.error) {
    return state.error.message;
  }
  if (!state.query) {
    return "";
  }
  if (state.matches.length === 0) {
    return "无匹配结果";
  }
  const count = `${state.activeIndex + 1} / ${state.matches.length}${state.truncated ? "+" : ""}`;
  return state.readonlyCount > 0
    ? `${count}（含 ${state.readonlyCount} 处只读）`
    : count;
}

export function FindReplacePanel({
  mode,
  state,
  editable = true,
  feedback,
  queryInputRef,
  replaceInputRef,
  onModeChange,
  onQueryChange,
  onReplacementChange,
  onToggleMatchCase,
  onToggleWholeWord,
  onToggleRegex,
  onFindPrev,
  onFindNext,
  onReplaceCurrent,
  onReplaceAll,
  onClose,
}: FindReplacePanelProps) {
  const showReplace = mode === "replace" && editable;
  const statusText = formatStatusText(state, feedback);
  const currentMatch =
    state.activeIndex >= 0 ? state.matches[state.activeIndex] : undefined;
  const canReplaceCurrent = Boolean(
    editable && currentMatch && currentMatch.editable,
  );
  const canReplaceAll = Boolean(
    editable && state.matches.some((m) => m.editable),
  );

  const handlePanelKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  };

  const handleQueryKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey) onFindPrev();
      else onFindNext();
    }
  };

  const handleReplaceKeyDown = (
    event: ReactKeyboardEvent<HTMLInputElement>,
  ) => {
    if (event.key === "Enter") {
      event.preventDefault();
      onReplaceCurrent();
    }
  };

  return (
    <div
      role="search"
      aria-label="查找和替换"
      className="kdoc-find-replace-panel"
      data-testid="find-replace-panel"
      data-mode={showReplace ? "replace" : "find"}
      onKeyDown={handlePanelKeyDown}
    >
      <div className="kdoc-find-replace-row">
        {editable && (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label={showReplace ? "收起替换" : "展开替换"}
            aria-expanded={showReplace}
            title={showReplace ? "收起替换" : "展开替换"}
            onClick={() => onModeChange(showReplace ? "find" : "replace")}
          >
            <EditorIcon
              name={showReplace ? "chevron-down" : "chevron-right"}
              size={14}
            />
          </Button>
        )}
        <Input
          ref={queryInputRef}
          type="search"
          aria-label="查找内容"
          placeholder="查找..."
          className="kdoc-find-replace-input"
          value={state.query}
          onChange={(e) => onQueryChange(e.target.value)}
          onKeyDown={handleQueryKeyDown}
        />
        <Button
          type="button"
          variant={state.matchCase ? "secondary" : "ghost"}
          size="xs"
          aria-label="区分大小写"
          aria-pressed={state.matchCase}
          title="区分大小写"
          className={`kdoc-find-replace-toggle${state.matchCase ? " is-active" : ""}`}
          onClick={onToggleMatchCase}
        >
          Aa
        </Button>
        <Button
          type="button"
          variant={state.wholeWord ? "secondary" : "ghost"}
          size="xs"
          aria-label="全词匹配"
          aria-pressed={state.wholeWord}
          title="全词匹配"
          className={`kdoc-find-replace-toggle${state.wholeWord ? " is-active" : ""}`}
          onClick={onToggleWholeWord}
        >
          \b
        </Button>
        <Button
          type="button"
          variant={state.useRegex ? "secondary" : "ghost"}
          size="xs"
          aria-label="使用正则表达式"
          aria-pressed={state.useRegex}
          title="使用正则表达式"
          className={`kdoc-find-replace-toggle${state.useRegex ? " is-active" : ""}`}
          onClick={onToggleRegex}
        >
          .*
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="上一个匹配"
          title="上一个匹配 (Shift+Enter)"
          disabled={state.matches.length === 0}
          onClick={onFindPrev}
        >
          <EditorIcon name="arrow-up" size={14} />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="下一个匹配"
          title="下一个匹配 (Enter)"
          disabled={state.matches.length === 0}
          onClick={onFindNext}
        >
          <EditorIcon name="arrow-down" size={14} />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label="关闭查找面板"
          title="关闭 (Escape)"
          onClick={onClose}
        >
          <EditorIcon name="x" size={14} />
        </Button>
      </div>

      {showReplace && (
        <div className="kdoc-find-replace-row">
          <Input
            ref={replaceInputRef}
            type="text"
            aria-label="替换为"
            placeholder="替换为..."
            className="kdoc-find-replace-input"
            value={state.replacement}
            onChange={(e) => onReplacementChange(e.target.value)}
            onKeyDown={handleReplaceKeyDown}
          />
          <Button
            type="button"
            variant="outline"
            size="xs"
            disabled={!currentMatch || (!canReplaceCurrent && !currentMatch)}
            title={
              currentMatch && !currentMatch.editable
                ? "当前匹配位于只读块，点击将跳过"
                : "替换当前匹配"
            }
            onClick={onReplaceCurrent}
          >
            替换
          </Button>
          <Button
            type="button"
            variant="outline"
            size="xs"
            disabled={!canReplaceAll && state.matches.length === 0}
            onClick={onReplaceAll}
          >
            全部替换
          </Button>
        </div>
      )}

      <div className="kdoc-find-replace-status" aria-live="polite">
        <span className={state.error ? "kdoc-find-replace-error" : undefined}>
          {statusText}
        </span>
        {state.truncated && (
          <span>已达单次 {state.matches.length} 条扫描上限</span>
        )}
      </div>
    </div>
  );
}
