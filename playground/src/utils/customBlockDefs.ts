import {
  nodeSpecs,
  type KDocDocument,
  type KDocNode,
} from "@jacktea/kdoc-tiptap";
import type { KdocCustomBlockDefinition } from "@jacktea/kdoc-editor/core";

export type DecisionStatus = "proposed" | "accepted" | "rejected";
export type RequirementPriority = "P0" | "P1" | "P2";

export const DECISION_STATUS_KIND: Record<
  DecisionStatus,
  "info" | "tip" | "warning"
> = {
  proposed: "info",
  accepted: "tip",
  rejected: "warning",
};

const KIND_TO_DECISION_STATUS: Record<string, DecisionStatus> = {
  info: "proposed",
  tip: "accepted",
  warning: "rejected",
  danger: "rejected",
};

const REQUIREMENT_TEXT_RE = /^\[([A-Z]+-\d+)\](?:\[(P[0-2])\])?\s*(.*)$/;
const DECISION_META_RE =
  /^\[决策记录\s*·\s*(proposed|accepted|rejected)\s*·\s*负责人：(.*)\]$/;

function extractPlainText(node: KDocNode): string {
  if (!Array.isArray(node.content)) return "";
  return node.content
    .map((child) => (typeof child.text === "string" ? child.text : ""))
    .join("");
}

export type CoreCustomBlockBase = Omit<
  KdocCustomBlockDefinition,
  | "renderHeader"
  | "updateHeader"
  | "destroyHeader"
  | "renderFooter"
  | "updateFooter"
  | "destroyFooter"
  | "renderLeaf"
  | "updateLeaf"
  | "destroyLeaf"
>;

export const SAMPLE_REQUIREMENT_CORE_DEF: CoreCustomBlockBase = {
  name: "sampleRequirement",
  kind: "leaf",
  placement: "root-only",
  attrs: {
    code: { default: "REQ-001" },
    priority: { default: "P1" },
    title: { default: "自定义需求块示例" },
  },
  handle: {
    label: "需求块",
    tone: "emerald",
  },
  insertable: {
    label: "示例需求块",
    keywords: "requirement req sample 需求",
    createDefault: (newId) => ({
      type: "sampleRequirement",
      attrs: {
        id: `req-${newId()}`,
        code: "REQ-102",
        priority: "P1",
        title: "新增自定义需求块",
      },
    }),
  },
  toKdoc: (node, helpers) => {
    const attrs = (node.attrs ?? {}) as Record<string, unknown>;
    const id =
      typeof attrs.id === "string" && attrs.id
        ? attrs.id
        : `req-${helpers.newBlockId()}`;
    const code = typeof attrs.code === "string" ? attrs.code : "REQ-000";
    const priority =
      attrs.priority === "P0" ||
      attrs.priority === "P1" ||
      attrs.priority === "P2"
        ? attrs.priority
        : "P1";
    const title = typeof attrs.title === "string" ? attrs.title : "";
    return {
      type: "paragraph",
      id,
      content: [
        { type: "text", text: `[${code}][${priority}] ${title}`.trim() },
      ],
    } satisfies KDocNode;
  },
  fromKdoc: (node) => {
    if (node.type !== "paragraph" || !node.id?.startsWith("req-")) return null;
    const text = extractPlainText(node).trim();
    const match = REQUIREMENT_TEXT_RE.exec(text);
    if (!match) return null;
    const [, code, priority = "P1", title] = match;
    return {
      type: "sampleRequirement",
      attrs: {
        id: node.id,
        code,
        priority,
        title: title.trim(),
      },
    };
  },
};

export const DECISION_BOX_CORE_DEF: CoreCustomBlockBase = {
  name: "decisionBox",
  kind: "container",
  placement: "root-only",
  attrs: {
    status: { default: "proposed" },
    owner: { default: "架构组" },
  },
  forbiddenChildTypes: ["heading"],
  expandedInnerHandles: true,
  preventSplitAndMerge: true,
  handle: {
    label: "决策容器",
    tone: "sky",
  },
  insertable: {
    label: "决策容器块",
    keywords: "decision box container adr 决策",
    createDefault: (newId) => {
      const id = `decision-${newId()}`;
      return {
        type: "decisionBox",
        attrs: {
          id,
          status: "proposed",
          owner: "架构组",
        },
        content: [
          {
            type: "paragraph",
            attrs: { id: `${id}-body` },
            content: [
              {
                type: "text",
                text: "在此输入可嵌套编辑的架构决策依据…",
              },
            ],
          },
        ],
      };
    },
  },
  toKdoc: (node, helpers) => {
    const attrs = (node.attrs ?? {}) as Record<string, unknown>;
    const id =
      typeof attrs.id === "string" && attrs.id
        ? attrs.id
        : `decision-${helpers.newBlockId()}`;
    const status: DecisionStatus =
      attrs.status === "accepted" ||
      attrs.status === "rejected" ||
      attrs.status === "proposed"
        ? attrs.status
        : "proposed";
    const owner = typeof attrs.owner === "string" ? attrs.owner.trim() : "";
    const metaId = `${id}-meta`;
    const children = (node.content ?? [])
      .flatMap((child) => {
        const out = helpers.convertChildToKdoc(child);
        if (!out) return [];
        return Array.isArray(out) ? out : [out];
      })
      .filter((child) => child.id !== metaId);
    const metaNode: KDocNode = {
      type: "paragraph",
      id: metaId,
      content: [
        {
          type: "text",
          text: `[决策记录 · ${status} · 负责人：${owner || "未指定"}]`,
        },
      ],
    };
    const bodyNodes: KDocNode[] =
      children.length > 0
        ? children
        : [{ type: "paragraph", id: `${id}-empty`, content: [] }];
    return {
      type: "callout",
      id,
      attrs: { kind: DECISION_STATUS_KIND[status] },
      content: [metaNode, ...bodyNodes],
    } satisfies KDocNode;
  },
  fromKdoc: (node, helpers) => {
    if (node.type !== "callout" || !node.id?.startsWith("decision-")) {
      return null;
    }
    const metaId = `${node.id}-meta`;
    const rawKind =
      typeof node.attrs?.kind === "string" ? node.attrs.kind : "info";
    let status: DecisionStatus = KIND_TO_DECISION_STATUS[rawKind] ?? "proposed";
    let owner = "架构组";
    const bodyChildren: KDocNode[] = [];
    for (const child of node.content ?? []) {
      if (child.id === metaId && child.type === "paragraph") {
        const text = extractPlainText(child).trim();
        const match = DECISION_META_RE.exec(text);
        if (match) {
          status = match[1] as DecisionStatus;
          owner = match[2].trim() || "未指定";
        }
        continue;
      }
      bodyChildren.push(child);
    }
    const tiptapChildren = bodyChildren.flatMap((child) => {
      const converted = helpers.convertChildToTiptap(child);
      if (!converted) return [];
      return Array.isArray(converted) ? converted : [converted];
    });
    return {
      type: "decisionBox",
      attrs: {
        id: node.id,
        status,
        owner,
      },
      content:
        tiptapChildren.length > 0
          ? tiptapChildren
          : [{ type: "paragraph", attrs: { id: `${node.id}-body` } }],
    };
  },
};

export const CUSTOM_BLOCK_CORE_DEFS: readonly KdocCustomBlockDefinition[] = [
  SAMPLE_REQUIREMENT_CORE_DEF,
  DECISION_BOX_CORE_DEF,
];

const KNOWN_NODE_TYPES: ReadonlySet<string> = new Set(Object.keys(nodeSpecs));

export function findPrivateBlockTypes(
  doc: KDocDocument | Record<string, unknown>,
): string[] {
  const found = new Set<string>();
  const visit = (node: unknown) => {
    if (!node || typeof node !== "object" || Array.isArray(node)) return;
    const rec = node as Record<string, unknown>;
    const type = rec.type;
    if (typeof type === "string" && type !== "document") {
      if (!KNOWN_NODE_TYPES.has(type)) {
        found.add(type);
      }
    }
    if (Array.isArray(rec.content)) {
      for (const child of rec.content) visit(child);
    }
  };
  visit(doc);
  return Array.from(found);
}
