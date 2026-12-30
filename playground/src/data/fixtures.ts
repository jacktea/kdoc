import type { AdapterIssue, KDocDocument } from "@jacktea/kdoc-tiptap";
import type { ValidationLayer } from "../utils/jsonPointer.ts";

export const READONLY_BLOCK_ID = "callout-readonly";
export const INTRO_TEXT =
  "独立仓库验证壳：可切换块式 / 传统工具栏、明暗主题、自定义业务块、AI 多块审阅、查找替换、批注侧栏与 3-Way 语义对比。";
export const INTRO_ANCHOR_TEXT = "AI 多块审阅";
export const INTRO_ANCHOR_START = INTRO_TEXT.indexOf(INTRO_ANCHOR_TEXT);
export const INTRO_ANCHOR_END = INTRO_ANCHOR_START + INTRO_ANCHOR_TEXT.length;
export const AI_BASE_INTRO_TEXT =
  "（基线旧文案）独立仓库验证壳：早期说明段落。";
export const AI_BASE_REVIEW_TARGET_TEXT =
  "基线原文：AI 生成前与用户并发编辑前的共享起点段落。";

export const INITIAL_DOC: KDocDocument = {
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

export const TECH_SPEC_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "section",
      id: "sec-overview",
      content: [
        {
          type: "heading",
          id: "spec-h1",
          attrs: { level: 1, numbering: true },
          content: [{ type: "text", text: "KDoc V1 跨语言校验规范" }],
        },
        {
          type: "paragraph",
          id: "spec-p1",
          content: [
            { type: "text", text: "本文档演示顶层 " },
            { type: "text", text: "section", marks: [{ type: "code" }] },
            { type: "text", text: "、行内 " },
            {
              type: "text",
              text: "Document Link",
              marks: [
                {
                  type: "documentLink",
                  attrs: {
                    occurrenceId: "occ-spec-1",
                    documentId: "doc-schema-v1",
                    blockId: "sec-validation",
                  },
                },
              ],
            },
            { type: "text", text: "、以及只读引用块。" },
          ],
        },
        {
          type: "documentRef",
          id: "spec-doc-ref",
          attrs: { documentId: "doc-adr-0001", blockId: "p-license" },
        },
        {
          type: "snippetRef",
          id: "spec-snippet-ref",
          attrs: { snippetId: "snip-agpl-notice", revision: 2 },
        },
      ],
    },
    {
      type: "heading",
      id: "spec-h2",
      attrs: { level: 2, numbering: true },
      content: [{ type: "text", text: "三层校验流程" }],
    },
    {
      type: "steps",
      id: "spec-steps",
      content: [
        {
          type: "step",
          id: "spec-step-1",
          content: [
            {
              type: "paragraph",
              id: "spec-step-1-p",
              content: [
                {
                  type: "text",
                  text: "Structural Validation：",
                  marks: [{ type: "bold" }],
                },
                {
                  type: "text",
                  text: "校验封闭节点集合、属性约束与父子语法形态，拒绝未知节点和多余属性。",
                },
              ],
            },
          ],
        },
        {
          type: "step",
          id: "spec-step-2",
          content: [
            {
              type: "paragraph",
              id: "spec-step-2-p",
              content: [
                {
                  type: "text",
                  text: "Integrity Validation：",
                  marks: [{ type: "bold" }],
                },
                {
                  type: "text",
                  text: "补充检查全树 Block ID 唯一性与 Document Link 连续性，兼容历史内容。",
                },
              ],
            },
          ],
        },
        {
          type: "step",
          id: "spec-step-3",
          content: [
            {
              type: "paragraph",
              id: "spec-step-3-p",
              content: [
                {
                  type: "text",
                  text: "Authoring Validation：",
                  marks: [{ type: "bold" }],
                },
                {
                  type: "text",
                  text: "追加结构容器嵌套限制（最大深度 3）与 Document Reference 目标 blockId 必填检查。",
                },
              ],
            },
          ],
        },
      ],
    },
    {
      type: "callout",
      id: "spec-callout",
      attrs: { kind: "tip" },
      content: [
        {
          type: "paragraph",
          id: "spec-callout-p",
          content: [
            {
              type: "text",
              text: "提示：点击顶部「JSON 诊断」可查看此文档的 extractIndex 大纲与链接引用汇总，并支持一键故障注入。",
            },
          ],
        },
      ],
    },
  ],
};

export const CONTAINERS_MATH_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "cm-h1",
      attrs: { level: 1 },
      content: [{ type: "text", text: "布局容器与科学公式示例" }],
    },
    {
      type: "paragraph",
      id: "cm-intro",
      content: [
        { type: "text", text: "行内公式示例：" },
        { type: "inlineMath", attrs: { latex: "E = mc^2" } },
        { type: "text", text: "，由内置 KaTeX 离线 `.woff2` 字体渲染。" },
      ],
    },
    {
      type: "mathBlock",
      id: "cm-math-block",
      attrs: {
        latex:
          "\\mathrm{loss}(\\theta) = -\\frac{1}{N}\\sum_{i=1}^{N} y_i \\log \\hat{y}_i",
        align: "center",
      },
    },
    {
      type: "columns",
      id: "cm-columns",
      attrs: { gap: 16 },
      content: [
        {
          type: "column",
          id: "cm-col-1",
          attrs: { width: 50 },
          content: [
            {
              type: "callout",
              id: "cm-col-callout",
              attrs: { kind: "info" },
              content: [
                {
                  type: "paragraph",
                  id: "cm-col-p1",
                  content: [
                    {
                      type: "text",
                      text: "左侧分栏：可在分栏中嵌套 Callout、列表或表格，但禁止嵌套分栏（nested_columns）。",
                    },
                  ],
                },
              ],
            },
          ],
        },
        {
          type: "column",
          id: "cm-col-2",
          attrs: { width: 50 },
          content: [
            {
              type: "details",
              id: "cm-col-details",
              attrs: { summary: "右侧折叠面板" },
              content: [
                {
                  type: "paragraph",
                  id: "cm-col-p2",
                  content: [
                    {
                      type: "text",
                      text: "当前结构容器嵌套深度为 2（columns -> details），仍低于写时上限 3。",
                    },
                  ],
                },
              ],
            },
          ],
        },
      ],
    },
    {
      type: "mermaidBlock",
      id: "cm-mermaid",
      attrs: {
        code: "flowchart LR\n  A[KDoc V1 JSON] --> B[Structural Validation]\n  B --> C[Integrity Validation]\n  C --> D[Authoring Validation]",
        align: "center",
      },
    },
  ],
};

export const TABLES_CODE_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "tc-h1",
      attrs: { level: 1 },
      content: [{ type: "text", text: "表格、任务清单与代码块" }],
    },
    {
      type: "table",
      id: "tc-table",
      attrs: {
        borderStyle: "solid",
        borderWidth: 1,
        borderColor: "#cbd5e1",
      },
      content: [
        {
          type: "tableRow",
          id: "tc-row-h",
          content: [
            {
              type: "tableHeader",
              id: "tc-th-1",
              attrs: { backgroundColor: "#eef2f6" },
              content: [
                {
                  type: "paragraph",
                  id: "tc-th-1-p",
                  content: [{ type: "text", text: "SDK 包名" }],
                },
              ],
            },
            {
              type: "tableHeader",
              id: "tc-th-2",
              attrs: { backgroundColor: "#eef2f6" },
              content: [
                {
                  type: "paragraph",
                  id: "tc-th-2-p",
                  content: [{ type: "text", text: "核心职责" }],
                },
              ],
            },
            {
              type: "tableHeader",
              id: "tc-th-3",
              attrs: { backgroundColor: "#eef2f6" },
              content: [
                {
                  type: "paragraph",
                  id: "tc-th-3-p",
                  content: [{ type: "text", text: "零 DOM Core" }],
                },
              ],
            },
          ],
        },
        {
          type: "tableRow",
          id: "tc-row-1",
          content: [
            {
              type: "tableCell",
              id: "tc-td-11",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-11-p",
                  content: [
                    {
                      type: "text",
                      text: "@jacktea/kdoc-tiptap",
                      marks: [{ type: "code" }],
                    },
                  ],
                },
              ],
            },
            {
              type: "tableCell",
              id: "tc-td-12",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-12-p",
                  content: [
                    { type: "text", text: "Schema 校验、索引提取、RAG 分块" },
                  ],
                },
              ],
            },
            {
              type: "tableCell",
              id: "tc-td-13",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-13-p",
                  content: [{ type: "text", text: "是" }],
                },
              ],
            },
          ],
        },
        {
          type: "tableRow",
          id: "tc-row-2",
          content: [
            {
              type: "tableCell",
              id: "tc-td-21",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-21-p",
                  content: [
                    {
                      type: "text",
                      text: "@jacktea/kdoc-diff",
                      marks: [{ type: "code" }],
                    },
                  ],
                },
              ],
            },
            {
              type: "tableCell",
              id: "tc-td-22",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-22-p",
                  content: [
                    { type: "text", text: "2-Way / 3-Way 语义对比与合并" },
                  ],
                },
              ],
            },
            {
              type: "tableCell",
              id: "tc-td-23",
              content: [
                {
                  type: "paragraph",
                  id: "tc-td-23-p",
                  content: [{ type: "text", text: "是（/core）" }],
                },
              ],
            },
          ],
        },
      ],
    },
    {
      type: "heading",
      id: "tc-h2",
      attrs: { level: 2 },
      content: [{ type: "text", text: "发布检查清单" }],
    },
    {
      type: "taskList",
      id: "tc-tasks",
      content: [
        {
          type: "taskItem",
          id: "tc-task-1",
          attrs: { checked: true },
          content: [
            {
              type: "paragraph",
              id: "tc-task-1-p",
              content: [{ type: "text", text: "运行 TS/Go 跨语言契约矩阵" }],
            },
          ],
        },
        {
          type: "taskItem",
          id: "tc-task-2",
          attrs: { checked: false },
          content: [
            {
              type: "paragraph",
              id: "tc-task-2-p",
              content: [
                { type: "text", text: "验证 Playground GitHub Pages 静态构建" },
              ],
            },
          ],
        },
      ],
    },
    {
      type: "codeBlock",
      id: "tc-code",
      attrs: { language: "typescript", title: "validate.ts" },
      content: [
        {
          type: "text",
          text: [
            'import { validateKdocDocument } from "@jacktea/kdoc-tiptap";',
            'import { chunkDocument } from "@jacktea/kdoc-tiptap/chunk";',
            "",
            "const result = validateKdocDocument(doc);",
            "if (!result.ok) {",
            "  console.error(result.issues);",
            "} else {",
            "  const chunks = chunkDocument(result.value, { maxTokens: 256 });",
            "  console.log(chunks.length);",
            "}",
          ].join("\n"),
        },
      ],
    },
  ],
};

export interface DocPreset {
  id: string;
  label: string;
  description: string;
  doc: KDocDocument;
}

export const DOC_PRESETS: readonly DocPreset[] = [
  {
    id: "showcase",
    label: "综合演示（AI 审阅 & 批注）",
    description: "包含只读 Callout、折叠块、页签组及 AI 多块审阅目标段。",
    doc: INITIAL_DOC,
  },
  {
    id: "tech-spec",
    label: "技术规范（Section & 引用）",
    description: "展示顶层 section、编号标题、steps、documentLink 与引用块。",
    doc: TECH_SPEC_DOC,
  },
  {
    id: "containers-math",
    label: "容器与公式（KaTeX & 分栏）",
    description: "展示行内/块级公式、双栏布局、嵌套折叠与 Mermaid 图表。",
    doc: CONTAINERS_MATH_DOC,
  },
  {
    id: "tables-code",
    label: "表格与代码（RAG 分块友好）",
    description: "包含带边框表格、任务清单与 TypeScript 代码块。",
    doc: TABLES_CODE_DOC,
  },
];

export const BASELINE_DOC: KDocDocument = {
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

export const THREE_WAY_BASE: KDocDocument = {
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

export const THREE_WAY_CURRENT: KDocDocument = {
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

export const THREE_WAY_INCOMING: KDocDocument = {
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

export interface ThreeWayKdocScenario {
  id: string;
  label: string;
  description: string;
  format: "kdoc";
  base: KDocDocument;
  current: KDocDocument;
  incoming: KDocDocument;
  defaultReadonlyBlockIds: readonly string[];
}

export interface MarkdownTwoWayScenario {
  id: string;
  label: string;
  description: string;
  format: "markdown";
  leftLabel: string;
  rightLabel: string;
  leftMarkdown: string;
  rightMarkdown: string;
}

export type DiffScenario = ThreeWayKdocScenario | MarkdownTwoWayScenario;

export const THREE_WAY_SCENARIOS: readonly ThreeWayKdocScenario[] = [
  {
    id: "comprehensive",
    label: "综合冲突 + 只读块保护",
    description: "包含自动合并、收敛修改、文本真冲突、只读拦截与块移动。",
    format: "kdoc",
    base: THREE_WAY_BASE,
    current: THREE_WAY_CURRENT,
    incoming: THREE_WAY_INCOMING,
    defaultReadonlyBlockIds: [READONLY_BLOCK_ID],
  },
  {
    id: "delete-modify",
    label: "删除 / 修改冲突",
    description:
      "当前版本删除了旧参数说明，而传入版本对该段做了补充，需要人工裁决。",
    format: "kdoc",
    base: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "dm-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "API 变更审阅" }],
        },
        {
          type: "paragraph",
          id: "dm-p-legacy",
          content: [
            { type: "text", text: "旧参数 `legacyMode` 仍用于兼容 v0.1。" },
          ],
        },
        {
          type: "paragraph",
          id: "dm-p-keep",
          content: [{ type: "text", text: "公共校验错误码保持稳定。" }],
        },
      ],
    },
    current: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "dm-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "API 变更审阅" }],
        },
        {
          type: "paragraph",
          id: "dm-p-keep",
          content: [
            { type: "text", text: "公共校验错误码保持稳定（已写入契约）。" },
          ],
        },
      ],
    },
    incoming: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "dm-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "API 变更审阅" }],
        },
        {
          type: "paragraph",
          id: "dm-p-legacy",
          content: [
            {
              type: "text",
              text: "旧参数 `legacyMode` 计划保留至 v1.0 后再移除，并补充弃用日志。",
            },
          ],
        },
        {
          type: "paragraph",
          id: "dm-p-keep",
          content: [{ type: "text", text: "公共校验错误码保持稳定。" }],
        },
      ],
    },
    defaultReadonlyBlockIds: [],
  },
  {
    id: "draft-vs-baseline",
    label: "代码与参数并发修改",
    description: "模拟两个分支同时修改 CLI 配置示例与发布说明。",
    format: "kdoc",
    base: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "db-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "MCP 服务配置指南" }],
        },
        {
          type: "codeBlock",
          id: "db-code",
          attrs: { language: "bash" },
          content: [
            {
              type: "text",
              text: "kdoc mcp --root ./docs --max-bytes 10485760",
            },
          ],
        },
        {
          type: "paragraph",
          id: "db-note",
          content: [{ type: "text", text: "默认允许读写沙盒目录。" }],
        },
      ],
    },
    current: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "db-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "MCP 服务配置指南" }],
        },
        {
          type: "codeBlock",
          id: "db-code",
          attrs: { language: "bash" },
          content: [
            {
              type: "text",
              text: "kdoc mcp --root ./docs --read-only --max-bytes 10485760",
            },
          ],
        },
        {
          type: "paragraph",
          id: "db-note",
          content: [{ type: "text", text: "默认建议在 CI 环境开启只读模式。" }],
        },
      ],
    },
    incoming: {
      schema: "kdoc",
      version: 1,
      type: "document",
      content: [
        {
          type: "heading",
          id: "db-h1",
          attrs: { level: 1 },
          content: [{ type: "text", text: "MCP 服务配置指南" }],
        },
        {
          type: "codeBlock",
          id: "db-code",
          attrs: { language: "bash" },
          content: [
            {
              type: "text",
              text: "kdoc mcp --root ./docs --policy ./permissions.json",
            },
          ],
        },
        {
          type: "paragraph",
          id: "db-note",
          content: [{ type: "text", text: "默认允许读写沙盒目录。" }],
        },
      ],
    },
    defaultReadonlyBlockIds: [],
  },
];

export const MARKDOWN_DIFF_SCENARIO: MarkdownTwoWayScenario = {
  id: "markdown-source",
  label: "Markdown 源码对比",
  description:
    '直接传入 format: "markdown"，由 @jacktea/kdoc-markdown 规范化解析并对比。',
  format: "markdown",
  leftLabel: "v0.2 Release Note (MD)",
  rightLabel: "v0.3 Draft (MD)",
  leftMarkdown: [
    "# KDoc Release Notes",
    "",
    "当前支持 2-Way 语义对比与基础编辑模式。",
    "",
    "- 校验器：TS / Go 双端一致性",
    "- 样式：自包含 KaTeX `.woff2`",
    "",
    "```bash",
    "kdoc validate doc.json",
    "```",
  ].join("\n"),
  rightMarkdown: [
    "# KDoc Release Notes",
    "",
    "新增 3-Way 语义合并、MCP stdio Server 与交互式文档站 Playground。",
    "",
    "- 校验器：TS / Go 双端一致性（三层诊断）",
    "- 样式：自包含 KaTeX `.woff2`（支持 GitHub Pages）",
    "- RAG：结构感知分块器 `chunkDocument`",
    "",
    "```bash",
    "kdoc validate doc.json --layer authoring",
    "kdoc chunk doc.json --max-tokens 256 --json",
    "```",
  ].join("\n"),
};

export interface InvalidJsonFixture {
  id: string;
  label: string;
  description: string;
  expectedCode: AdapterIssue["code"];
  expectedLayer: ValidationLayer;
  json: string;
}

export const INVALID_JSON_FIXTURES: readonly InvalidJsonFixture[] = [
  {
    id: "duplicate-id",
    label: "重复 blockId",
    description: "两个段落共用相同的 id，触发 Integrity 层 duplicate_id。",
    expectedCode: "duplicate_id",
    expectedLayer: "integrity",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "paragraph",
            id: "dup-block",
            content: [{ type: "text", text: "第一段" }],
          },
          {
            type: "paragraph",
            id: "dup-block",
            content: [{ type: "text", text: "第二段（重复 ID）" }],
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "unknown-node",
    label: "未知节点",
    description: "封闭 Schema 拒绝未登记的节点类型，触发 Structural 层报错。",
    expectedCode: "schema",
    expectedLayer: "structural",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "customWidget",
            id: "w-1",
            attrs: { title: "非法私有节点" },
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "unexpected-property",
    label: "多余属性",
    description: "additionalProperties: false，拒绝未定义的额外字段。",
    expectedCode: "schema",
    expectedLayer: "structural",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "paragraph",
            id: "p-extra",
            extraField: "不允许的多余字段",
            content: [{ type: "text", text: "正文内容" }],
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "max-nesting-depth",
    label: "嵌套深度 > 3",
    description:
      "4 层结构容器嵌套（details -> callout -> blockquote -> details），触发 Authoring 层限制。",
    expectedCode: "max_nesting_depth",
    expectedLayer: "authoring",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "details",
            id: "d-1",
            attrs: { summary: "第 1 层" },
            content: [
              {
                type: "callout",
                id: "c-2",
                attrs: { kind: "info" },
                content: [
                  {
                    type: "blockquote",
                    id: "b-3",
                    content: [
                      {
                        type: "details",
                        id: "d-4",
                        attrs: { summary: "第 4 层（超限）" },
                        content: [
                          {
                            type: "paragraph",
                            id: "p-deep",
                            content: [{ type: "text", text: "嵌套过深" }],
                          },
                        ],
                      },
                    ],
                  },
                ],
              },
            ],
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "nested-table",
    label: "嵌套表格",
    description: "表格单元格内再嵌套表格，触发 Authoring 层 nested_table。",
    expectedCode: "nested_table",
    expectedLayer: "authoring",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "table",
            id: "t-outer",
            content: [
              {
                type: "tableRow",
                id: "tr-outer",
                content: [
                  {
                    type: "tableCell",
                    id: "tc-outer",
                    content: [
                      {
                        type: "table",
                        id: "t-inner",
                        content: [
                          {
                            type: "tableRow",
                            id: "tr-inner",
                            content: [
                              {
                                type: "tableCell",
                                id: "tc-inner",
                                content: [
                                  {
                                    type: "paragraph",
                                    id: "p-inner",
                                    content: [
                                      { type: "text", text: "禁止嵌套表格" },
                                    ],
                                  },
                                ],
                              },
                            ],
                          },
                        ],
                      },
                    ],
                  },
                ],
              },
            ],
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "missing-doc-ref-block-id",
    label: "documentRef 缺 blockId",
    description: "Authoring 层要求 documentRef.attrs.blockId 必须非空。",
    expectedCode: "schema",
    expectedLayer: "authoring",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "documentRef",
            id: "ref-missing",
            attrs: { documentId: "doc-target" },
          },
        ],
      },
      null,
      2,
    ),
  },
  {
    id: "broken-document-link",
    label: "documentLink 不连续",
    description:
      "相同 occurrenceId 被拆成两段不连续文本，触发 Integrity 层语义错误。",
    expectedCode: "schema",
    expectedLayer: "integrity",
    json: JSON.stringify(
      {
        schema: "kdoc",
        version: 1,
        type: "document",
        content: [
          {
            type: "paragraph",
            id: "p-broken-link",
            content: [
              {
                type: "text",
                text: "链接前半",
                marks: [
                  {
                    type: "documentLink",
                    attrs: { occurrenceId: "occ-dup", documentId: "doc-a" },
                  },
                ],
              },
              { type: "text", text: "（中间断开）" },
              {
                type: "text",
                text: "链接后半",
                marks: [
                  {
                    type: "documentLink",
                    attrs: { occurrenceId: "occ-dup", documentId: "doc-a" },
                  },
                ],
              },
            ],
          },
        ],
      },
      null,
      2,
    ),
  },
];

export const PERMISSION_DEMO_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "perm-title",
      attrs: { level: 1 },
      content: [{ type: "text", text: "块权限策略调试文档" }],
    },
    {
      type: "paragraph",
      id: "perm-intro",
      content: [
        {
          type: "text",
          text: "在左侧开关 6 个权限位（edit / delete / move / insertBefore / insertAfter / insertChild），然后在编辑器中尝试输入、删除、拖拽或替换关键词「KDoc」。",
        },
      ],
    },
    {
      type: "callout",
      id: "perm-callout",
      attrs: { kind: "warning" },
      content: [
        {
          type: "paragraph",
          id: "perm-callout-child",
          content: [
            {
              type: "text",
              text: "容器权限继承演示：KDoc 受保护段落（关闭父 Callout 的 edit 或 insertChild 观察子块继承效果）。",
            },
          ],
        },
      ],
    },
    {
      type: "paragraph",
      id: "perm-editable",
      content: [
        {
          type: "text",
          text: "普通可编辑段落：KDoc 查找替换应只命中并改写允许编辑的块，自动跳过只读块。",
        },
      ],
    },
  ],
};

export const CUSTOM_BLOCK_INITIAL_DOC: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "heading",
      id: "cb-h1",
      attrs: { level: 1 },
      content: [{ type: "text", text: "Custom Block SDK 实验室" }],
    },
    {
      type: "paragraph",
      id: "cb-intro",
      content: [
        {
          type: "text",
          text: "本实验室同时注册 leaf（sampleRequirement）与 container（decisionBox）两类自定义块，导出时无损映射为标准 KDoc V1 节点。",
        },
      ],
    },
    {
      type: "paragraph",
      id: "req-export-1",
      content: [
        {
          type: "text",
          text: "[REQ-101][P0] 导出 JSON 绝不泄漏私有自定义节点类型",
        },
      ],
    },
    {
      type: "callout",
      id: "decision-arch",
      attrs: { kind: "tip" },
      content: [
        {
          type: "paragraph",
          id: "decision-arch-meta",
          content: [
            {
              type: "text",
              text: "[决策记录 · accepted · 负责人：架构组]",
            },
          ],
        },
        {
          type: "paragraph",
          id: "decision-arch-body",
          content: [
            {
              type: "text",
              text: "采用纯静态 Hash 路由 + Vite 相对 base 构建，使在线 Playground 可直接托管于 GitHub Pages 与任意静态 CDN。",
            },
          ],
        },
      ],
    },
  ],
};

export const CONVERTER_SAMPLE_MARKDOWN = [
  "# KDoc 格式转换示例",
  "",
  "支持 **粗体**、`行内代码` 与安全超链接 [KDoc 规范](https://github.com/jacktea/kdoc)。",
  "",
  "## 核心能力",
  "",
  "- 双向转换：Markdown <-> KDoc V1",
  "- 确定性输出：Canonical Markdown",
  "- 结构感知分块：不截断表格与代码块",
  "",
  "| 模块 | 语言 | 职责 |",
  "| --- | --- | --- |",
  "| kdoc | Go | 校验、迁移、分块、Patch |",
  "| @jacktea/kdoc-tiptap | TS | 校验与 RAG 分块 |",
  "",
  "```ts",
  'import { chunkDocument } from "@jacktea/kdoc-tiptap/chunk";',
  "const chunks = chunkDocument(doc, { maxTokens: 128 });",
  "```",
  "",
  "## 长段落分块测试",
  "",
  "结构感知 RAG 分块器在切分 KDoc 文档时绝不跨越顶层 section 边界，也绝不截断表格、代码块、数学公式、Mermaid 图表与折叠容器。每个输出分块都会携带完整的 headingPath、topLevelBlockIds、blockIds 与 tokenCount，方便 LLM 精准回溯原文锚点。",
].join("\n");

export const CONVERTER_SAMPLE_HTML = [
  "<h1>HTML 安全导入演示</h1>",
  '<script>alert("xss-should-be-stripped")</script>',
  '<p style="font-family: Comic Sans">正文包含 <a href="javascript:alert(1)">危险协议链接</a> 以及 <a href="https://example.com">合法链接</a>。</p>',
  "<table>",
  "  <tr>",
  "    <td>外层表格单元格",
  "      <table><tr><td>内层嵌套表格（导入时自动展平并记录告警）</td></tr></table>",
  "    </td>",
  "  </tr>",
  "</table>",
  '<pre><code class="language-json">{"schema":"kdoc","version":1}</code></pre>',
].join("\n");
