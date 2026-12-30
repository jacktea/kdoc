import type { KdocReactCustomBlockDefinition } from "@jacktea/kdoc-editor";
import {
  DECISION_BOX_CORE_DEF,
  SAMPLE_REQUIREMENT_CORE_DEF,
  type DecisionStatus,
  type RequirementPriority,
} from "./customBlockDefs.ts";

const PRIORITIES: readonly RequirementPriority[] = ["P0", "P1", "P2"];
const STATUS_LABELS: Record<DecisionStatus, string> = {
  proposed: "提议中",
  accepted: "已采纳",
  rejected: "已拒绝",
};

export const SAMPLE_REQUIREMENT_BLOCK: KdocReactCustomBlockDefinition = {
  ...SAMPLE_REQUIREMENT_CORE_DEF,
  renderLeaf: ({ attrs, effectiveReadOnly, updateAttrs }) => {
    const code = String(attrs.code ?? "REQ-001");
    const title = String(attrs.title ?? "");
    const priority: RequirementPriority =
      attrs.priority === "P0" ||
      attrs.priority === "P1" ||
      attrs.priority === "P2"
        ? attrs.priority
        : "P1";

    const cyclePriority = () => {
      if (effectiveReadOnly) return;
      const next =
        PRIORITIES[(PRIORITIES.indexOf(priority) + 1) % PRIORITIES.length];
      updateAttrs({ priority: next });
    };

    return (
      <div className="pg-custom-block" data-custom-block="sampleRequirement">
        <span className="pg-custom-badge">{code}</span>
        <button
          type="button"
          className={`pg-custom-priority is-${priority.toLowerCase()}`}
          onClick={cyclePriority}
          disabled={effectiveReadOnly}
          title="点击切换优先级"
        >
          {priority}
        </button>
        <input
          type="text"
          className="pg-custom-title-input"
          value={title}
          readOnly={effectiveReadOnly}
          aria-label="需求标题"
          onChange={(event) => updateAttrs({ title: event.target.value })}
        />
        <span className="pg-custom-kind">leaf → paragraph</span>
      </div>
    );
  },
};

export const DECISION_BOX_BLOCK: KdocReactCustomBlockDefinition = {
  ...DECISION_BOX_CORE_DEF,
  getDomAttributes: ({ attrs }) => {
    const status: DecisionStatus =
      attrs.status === "accepted" ||
      attrs.status === "rejected" ||
      attrs.status === "proposed"
        ? attrs.status
        : "proposed";
    return {
      "data-custom-block": "decisionBox",
      "data-decision-status": status,
    };
  },
  renderHeader: ({ attrs, effectiveReadOnly, updateAttrs }) => {
    const status: DecisionStatus =
      attrs.status === "accepted" ||
      attrs.status === "rejected" ||
      attrs.status === "proposed"
        ? attrs.status
        : "proposed";
    const owner = String(attrs.owner ?? "架构组");

    return (
      <div
        className={`pg-decision-header is-${status}`}
        contentEditable={false}
      >
        <span className="pg-decision-tag">ADR 决策记录</span>
        <span className="pg-decision-label">decisionBox</span>
        <select
          className={`pg-decision-select is-${status}`}
          value={status}
          disabled={effectiveReadOnly}
          aria-label="决策状态"
          onChange={(event) =>
            updateAttrs({ status: event.target.value as DecisionStatus })
          }
        >
          {(Object.keys(STATUS_LABELS) as DecisionStatus[]).map((key) => (
            <option key={key} value={key}>
              {STATUS_LABELS[key]}
            </option>
          ))}
        </select>
        <label className="pg-decision-owner">
          <span>负责人</span>
          <input
            type="text"
            value={owner}
            readOnly={effectiveReadOnly}
            aria-label="负责人"
            onChange={(event) => updateAttrs({ owner: event.target.value })}
          />
        </label>
      </div>
    );
  },
  renderFooter: ({ attrs }) => {
    const status: DecisionStatus =
      attrs.status === "accepted" ||
      attrs.status === "rejected" ||
      attrs.status === "proposed"
        ? attrs.status
        : "proposed";
    const mappedKind =
      status === "accepted"
        ? "tip"
        : status === "rejected"
          ? "warning"
          : "info";
    return (
      <div className="pg-decision-footer" contentEditable={false}>
        <span>
          无损导出为标准 <code>callout (kind: &quot;{mappedKind}&quot;)</code> ·
          容器内标准段落 / 列表 / 代码完整保留
        </span>
      </div>
    );
  },
};

export const EDITOR_CUSTOM_BLOCKS: readonly KdocReactCustomBlockDefinition[] = [
  SAMPLE_REQUIREMENT_BLOCK,
];

export const LAB_CUSTOM_BLOCKS: readonly KdocReactCustomBlockDefinition[] = [
  SAMPLE_REQUIREMENT_BLOCK,
  DECISION_BOX_BLOCK,
];
