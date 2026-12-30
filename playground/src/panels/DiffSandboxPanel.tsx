import { useMemo, useState } from "react";
import {
  buildKdocThreeWayDiff,
  KdocDiffView,
  mergeKdocThreeWay,
  type KdocThreeWayMergeDecisions,
} from "@jacktea/kdoc-diff";
import { validateKdocDocument, type KDocDocument } from "@jacktea/kdoc-tiptap";
import {
  BASELINE_DOC,
  MARKDOWN_DIFF_SCENARIO,
  THREE_WAY_SCENARIOS,
} from "../data/fixtures.ts";

type DiffModeOption = "three-way" | "two-way-draft" | "two-way-markdown";

export interface DiffSandboxPanelProps {
  doc: KDocDocument;
  theme: "light" | "dark";
  onLoadMergedIntoEditor: (next: KDocDocument) => void;
}

export function DiffSandboxPanel({
  doc,
  theme,
  onLoadMergedIntoEditor,
}: DiffSandboxPanelProps) {
  const [diffMode, setDiffMode] = useState<DiffModeOption>("three-way");
  const [scenarioId, setScenarioId] = useState<string>(
    THREE_WAY_SCENARIOS[0].id,
  );
  const [viewMode, setViewMode] = useState<string>("unified");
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

  const activeScenario = useMemo(
    () =>
      THREE_WAY_SCENARIOS.find((item) => item.id === scenarioId) ??
      THREE_WAY_SCENARIOS[0],
    [scenarioId],
  );

  const diffReadonlyBlockIds = useMemo<readonly string[] | undefined>(() => {
    if (!diffReadonlyLock) return undefined;
    return activeScenario.defaultReadonlyBlockIds.length > 0
      ? activeScenario.defaultReadonlyBlockIds
      : undefined;
  }, [activeScenario, diffReadonlyLock]);

  const threeWayPreview = useMemo(
    () =>
      buildKdocThreeWayDiff(
        activeScenario.base,
        activeScenario.current,
        activeScenario.incoming,
        { readonlyBlockIds: diffReadonlyBlockIds },
      ),
    [activeScenario, diffReadonlyBlockIds],
  );

  const handleSelectScenario = (nextId: string) => {
    setScenarioId(nextId);
    setThreeWayDecisions({});
    setMergedPreviewDoc(null);
    setDiffStatus(null);
  };

  const handleMergeAndValidateThreeWay = () => {
    try {
      const merged = mergeKdocThreeWay(
        activeScenario.base,
        activeScenario.current,
        activeScenario.incoming,
        threeWayPreview,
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
        message: `合并成功且通过 KDoc V1 校验！共 ${validation.value.content.length} 个顶层块（自动合并 ${threeWayPreview.stats.autoMerged}，冲突 ${threeWayPreview.stats.conflict}，只读拦截 ${threeWayPreview.stats.readonlyViolations}）。`,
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

  return (
    <div className="pg-panel">
      <div
        className="pg-demo-bar"
        role="toolbar"
        aria-label="语义对比与合并沙盒工具栏"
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
          className={diffMode === "two-way-draft" ? "is-active" : ""}
          onClick={() => {
            setDiffMode("two-way-draft");
            setDiffStatus(null);
          }}
        >
          草稿 vs 基线 (2-Way)
        </button>
        <button
          type="button"
          className={diffMode === "two-way-markdown" ? "is-active" : ""}
          onClick={() => {
            setDiffMode("two-way-markdown");
            setViewMode("source");
            setDiffStatus(null);
          }}
        >
          Markdown 源码对比
        </button>

        {diffMode === "three-way" && (
          <>
            <span className="pg-sep" />
            <label className="pg-inline-field">
              <span>场景</span>
              <select
                value={scenarioId}
                onChange={(event) => handleSelectScenario(event.target.value)}
                aria-label="3-Way 合并场景"
              >
                {THREE_WAY_SCENARIOS.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.label}
                  </option>
                ))}
              </select>
            </label>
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
              disabled={activeScenario.defaultReadonlyBlockIds.length === 0}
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
              <button
                type="button"
                onClick={() => onLoadMergedIntoEditor(mergedPreviewDoc)}
              >
                载入编辑器
              </button>
            )}
          </>
        )}
      </div>

      {diffMode === "three-way" && (
        <div className="pg-demo-status" role="note">
          <strong>{activeScenario.label}：</strong>
          {activeScenario.description}（自动合并{" "}
          {threeWayPreview.stats.autoMerged} · 收敛{" "}
          {threeWayPreview.stats.converged} · 冲突{" "}
          {threeWayPreview.stats.conflict} · 只读拦截{" "}
          {threeWayPreview.stats.readonlyViolations}）
        </div>
      )}
      {diffMode === "two-way-markdown" && (
        <div className="pg-demo-status" role="note">
          <strong>{MARKDOWN_DIFF_SCENARIO.label}：</strong>
          {MARKDOWN_DIFF_SCENARIO.description}
        </div>
      )}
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
            content: activeScenario.base,
          }}
          left={{
            label: "当前 (Current)",
            format: "kdoc",
            content: activeScenario.current,
          }}
          right={{
            label: "传入 (Incoming)",
            format: "kdoc",
            content: activeScenario.incoming,
          }}
          readonlyBlockIds={diffReadonlyBlockIds}
          threeWayDecisions={threeWayDecisions}
          onThreeWayDecisionChange={(nextDecisions) => {
            setThreeWayDecisions(nextDecisions);
            setMergedPreviewDoc(null);
          }}
          showConflictsOnly={showConflictsOnly}
          viewMode={viewMode}
          onViewModeChange={setViewMode}
          theme={theme}
        />
      ) : diffMode === "two-way-markdown" ? (
        <KdocDiffView
          left={{
            label: MARKDOWN_DIFF_SCENARIO.leftLabel,
            format: "markdown",
            content: MARKDOWN_DIFF_SCENARIO.leftMarkdown,
          }}
          right={{
            label: MARKDOWN_DIFF_SCENARIO.rightLabel,
            format: "markdown",
            content: MARKDOWN_DIFF_SCENARIO.rightMarkdown,
          }}
          viewMode={viewMode}
          onViewModeChange={setViewMode}
          theme={theme}
        />
      ) : (
        <KdocDiffView
          left={{
            label: "基线版本",
            format: "kdoc",
            content: BASELINE_DOC,
          }}
          right={{
            label: "当前草稿",
            format: "kdoc",
            content: doc,
          }}
          viewMode={viewMode}
          onViewModeChange={setViewMode}
          theme={theme}
        />
      )}
    </div>
  );
}
