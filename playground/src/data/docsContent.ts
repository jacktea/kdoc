import type { PlaygroundTab } from "../utils/hashRoute.ts";

export interface DocCodeBlock {
  title: string;
  language: string;
  code: string;
}

export interface DocTryLink {
  label: string;
  tab: PlaygroundTab;
}

export interface DocSection {
  id: string;
  title: string;
  shortTitle: string;
  summary: string;
  highlights: readonly string[];
  table?: {
    headers: readonly string[];
    rows: readonly (readonly string[])[];
  };
  codeBlocks: readonly DocCodeBlock[];
  tryLinks: readonly DocTryLink[];
}

export const DOC_SECTIONS: readonly DocSection[] = [
  {
    id: "overview",
    title: "架构与快速上手",
    shortTitle: "架构与上手",
    summary:
      "kdoc 是一套面向结构化技术文档的跨语言工具集：以封闭严格的 KDoc V1 文档契约为中心，提供纯 Go（CGO_ENABLED=0）校验/迁移/分块/转换内核与 6 个模块化 @jacktea/kdoc-* TypeScript/React SDK 包（其中 @jacktea/kdoc-collab 为可选协同包）。所有包遵循 lockstep 版本 v0.0.3 与 AGPL-3.0-only 许可。",
    highlights: [
      "编辑器无关：KDoc Document 与 Tiptap 内存态彻底解耦，标题、Space、审批状态等外围元数据留在 Host。",
      "双端一致性：Go 与 TypeScript 共享同一套 JSON Schema 2020-12 与契约测试矩阵（校验、迁移、分块、.dfpkg）。",
      "零外部样式依赖：6 个 TS 包自包含 CSS 与 KaTeX .woff2 字体资源（Web Component 模式通过 data URL 注入 Shadow DOM 宿主文档），宿主无需 Tailwind CSS。",
      "目标 LTS 最低支持策略：Node.js >= 20.19.0、Go 1.24。",
    ],
    table: {
      headers: ["目录", "职责"],
      rows: [
        [
          "schema/",
          "KDoc V1 与 .dfpkg 的权威 JSON Schema、fixtures 及迁移用例",
        ],
        [
          "kdoc/",
          "Go 核心库：三层校验、迁移、ExtractIndex、Block Patch、权限与分块",
        ],
        [
          "transfer/",
          "多格式编解码：Markdown、DOCX、Word 往返、Typst PDF、EPUB、ReqIF 1.2、.dfpkg",
        ],
        ["cmd/kdoc", "统一纯 Go 命令行工具，并内置 `kdoc mcp` stdio Server"],
        ["packages/", "6 个 @jacktea/kdoc-* TypeScript SDK 包"],
        ["playground/", "纯静态 React + Vite 交互式文档站与在线沙盒"],
      ],
    },
    codeBlocks: [
      {
        title: "安装与本地运行",
        language: "bash",
        code: [
          "pnpm add @jacktea/kdoc-editor @jacktea/kdoc-diff @jacktea/kdoc-renderer @jacktea/kdoc-tiptap",
          "go get github.com/jacktea/kdoc",
          "",
          "# 克隆仓库后本地启动 Playground",
          "pnpm install && pnpm dev:playground",
        ].join("\n"),
      },
      {
        title: "最小 React 接入",
        language: "tsx",
        code: [
          'import "@jacktea/kdoc-renderer/styles.css";',
          'import "@jacktea/kdoc-diff/styles.css";',
          'import "@jacktea/kdoc-editor/styles.css";',
          'import { KdocEditor } from "@jacktea/kdoc-editor";',
          'import type { KDocDocument } from "@jacktea/kdoc-tiptap";',
          "",
          "const doc: KDocDocument = {",
          '  schema: "kdoc",',
          "  version: 1,",
          '  type: "document",',
          '  content: [{ type: "paragraph", id: "p-1", content: [{ type: "text", text: "Hello, KDoc!" }] }],',
          "};",
          "",
          'export const App = () => <KdocEditor defaultValue={doc} variant="block" />;',
        ].join("\n"),
      },
    ],
    tryLinks: [
      { label: "打开编辑器沙盒", tab: "editor" },
      { label: "体验 JSON 诊断", tab: "json" },
    ],
  },
  {
    id: "schema",
    title: "KDoc V1 Schema 与三层校验",
    shortTitle: "Schema 与校验",
    summary:
      "KDoc V1 使用封闭 JSON Schema 2020-12（additionalProperties: false），覆盖 24 类正文 Block、顶层语义分段容器 section 与 9 类行内 Mark。未知节点、多余属性与非法嵌套会被显式拒绝并输出 RFC 6901 JSON Pointer 诊断。",
    highlights: [
      "Structural Validation：校验封闭节点集合、必填/禁止属性与父子语法形态。",
      "Integrity Validation：补充检查全树 Block ID 唯一性（duplicate_id）与 Document Link occurrenceId 连续性，刻意豁免历史兼容项。",
      "Authoring Validation：追加 Structural Container 嵌套深度上限（3 层）、nested_table/nested_tabs/nested_columns/columns_in_table 及 documentRef.attrs.blockId 必填规则。",
      "STRUCTURAL_CONTAINERS 集合：details、tabs、callout、steps、table、blockquote、columns；普通列表与顶层 section 不计入嵌套深度。",
    ],
    table: {
      headers: ["校验层", "TS 入口", "Go 入口", "CLI 参数"],
      rows: [
        [
          "Structural",
          "validateStructure",
          "ValidateStructure",
          "kdoc validate --layer structure",
        ],
        [
          "Integrity",
          "validateIntegrity",
          "ValidateIntegrity",
          "kdoc validate --layer integrity",
        ],
        [
          "Authoring",
          "validateKdocDocument",
          "kdoc.NewFormal().Validate",
          "kdoc validate --layer authoring",
        ],
      ],
    },
    codeBlocks: [
      {
        title: "TypeScript 校验与索引提取",
        language: "ts",
        code: [
          'import { extractIndex, validateKdocDocument } from "@jacktea/kdoc-tiptap";',
          "",
          "const res = validateKdocDocument(candidate);",
          "if (!res.ok) {",
          "  for (const issue of res.issues) {",
          "    console.error(`${issue.path} [${issue.code}] ${issue.message}`);",
          "  }",
          "} else {",
          "  const index = extractIndex(res.value);",
          "  console.log(index.headings, index.docLinks, index.assetIds);",
          "}",
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "在 JSON 诊断面板中体验", tab: "json" }],
  },
  {
    id: "dfpkg",
    title: ".dfpkg 原生包契约与多格式转换",
    shortTitle: ".dfpkg 与转换",
    summary:
      "Native Package（.dfpkg，application/vnd.docfabric.package+zip）用于跨环境无损存档与迁移，内部以 manifest.json 记录包范围、内容口径（working_copy / approved）、文件 SHA-256 与资源清单；人类可读格式通过 Export Bundle 与各编解码器转换。",
    highlights: [
      "归档结构包含 manifest.json、space.json（kind=space 时）、documents/<docId>/document.json、variants/<locale>.json、resources/*.json 与 blobs/<sha256>。",
      "支持 formatVersion 1 与 2（V2 扩展 file/board 文档类型与资源清单），kdocSchemaVersion 固定为 1。",
      "Markdown 与 HTML 导入导出在浏览器端零 Node 依赖运行；HTML 导入自动剔除 <script>/<iframe>/javascript: 并展平嵌套表格，输出结构化告警。",
      "Go transfer/* 额外提供 DOCX、Word 往返差异对齐、Typst PDF（含 mitex 离线公式）、EPUB 与 OMG ReqIF 1.2 编解码。",
    ],
    codeBlocks: [
      {
        title: "Markdown & HTML 浏览器端双向转换",
        language: "ts",
        code: [
          'import { markdownToKdoc } from "@jacktea/kdoc-markdown";',
          'import { htmlToKdoc, renderKdocToMarkdown } from "@jacktea/kdoc-renderer";',
          "",
          "const mdResult = markdownToKdoc(rawMarkdown);",
          "const canonicalMd = renderKdocToMarkdown(mdResult.document.content);",
          "const htmlResult = htmlToKdoc(rawHtml);",
          "console.log(htmlResult.warnings);",
        ].join("\n"),
      },
      {
        title: "CLI 操作 .dfpkg 原生包",
        language: "bash",
        code: [
          "kdoc pkg verify space.dfpkg --json",
          "kdoc pkg unpack space.dfpkg -o ./unpacked",
          "kdoc pkg pack ./unpacked -o ./repacked.dfpkg",
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "打开格式转换与分块对比器", tab: "convert" }],
  },
  {
    id: "sdk",
    title: "6 个 @jacktea/kdoc-* TypeScript SDK 包",
    shortTitle: "TS SDK 包",
    summary:
      "六个包按职责分层且严格隔离宿主边界（零 @docfabric / @radix-ui / tailwindcss 运行时依赖），均支持 Node 20/22/24，并提供 React、Vanilla DOM 命令式挂载与 Shadow DOM Web Component；其中 @jacktea/kdoc-collab 为可选实时协同包。",
    highlights: [
      "@jacktea/kdoc-markdown：共享 Markdown 语法基元、容器序列化与 browser-safe markdownToKdoc 解析器。",
      "@jacktea/kdoc-tiptap：KDoc ↔ Tiptap 双向适配器、Schema 校验、Block Permission 策略、Block Patch、Compose、ExtractIndex 与 RAG 分块。",
      "@jacktea/kdoc-renderer：零 React HTML/Markdown 渲染器、htmlToKdoc 清洗导入、Resource Adapter 与内联 KaTeX 字体样式。",
      "@jacktea/kdoc-diff：零 DOM core + React/Vanilla/WC 2-Way / 3-Way 语义对比与合并引擎。",
      "@jacktea/kdoc-editor：块式（block）与传统（classic）双模式编辑器、AI 多块审阅、批注侧栏、查找替换与 Custom Block SDK。",
      "@jacktea/kdoc-collab：可选的 Yjs CRDT 实时协同编辑适配层（确定性 blockId 自愈、协同不变量守卫与多人光标；非协同用户零 Yjs 体积负担，详见 docs/collaboration.md）。",
    ],
    codeBlocks: [
      {
        title: "Vanilla DOM & Web Component 嵌入",
        language: "ts",
        code: [
          'import "@jacktea/kdoc-editor/styles.css";',
          'import { mountKdocEditor } from "@jacktea/kdoc-editor/vanilla";',
          "",
          'const editor = mountKdocEditor("#editor", {',
          '  value: "<p>Hello</p>",',
          '  valueFormat: "html",',
          '  variant: "classic",',
          "  onValueChange: ({ kdoc }) => console.log(kdoc),",
          "});",
          "",
          "// 或直接引入 Web Component",
          'import "@jacktea/kdoc-editor/web-component";',
          "// <kdoc-editor></kdoc-editor>",
        ].join("\n"),
      },
      {
        title: "Custom Block SDK（无损映射至 KDoc V1）",
        language: "ts",
        code: [
          'import type { KdocReactCustomBlockDefinition } from "@jacktea/kdoc-editor";',
          "",
          "const requirementBlock: KdocReactCustomBlockDefinition = {",
          '  name: "sampleRequirement",',
          '  kind: "leaf",',
          '  placement: "root-only",',
          "  toKdoc: (node) => ({",
          '    type: "paragraph",',
          "    id: String(node.attrs?.id),",
          '    content: [{ type: "text", text: `[REQ] ${String(node.attrs?.title ?? "")}` }],',
          "  }),",
          "};",
        ].join("\n"),
      },
    ],
    tryLinks: [
      { label: "体验块权限调试器", tab: "permissions" },
      { label: "体验自定义业务块实验室", tab: "custom-blocks" },
      { label: "体验实时协同演练场（#collab）", tab: "collab" },
    ],
  },
  {
    id: "diff-merge",
    title: "语义对比与 3-Way Merge",
    shortTitle: "Diff & 3-Way",
    summary:
      "@jacktea/kdoc-diff 基于稳定 Block ID 与局部窗口相似度匹配提供 2-Way / 3-Way 语义对比，内置统一（unified）、并排（split）与 Canonical Markdown 源码（source）三种视图。",
    highlights: [
      "3-Way Merge 支持自动合并无冲突单边改动、识别双方收敛修改、标记真冲突并支持逐块裁决。",
      "支持 readonlyBlockIds / blockPermissions 硬拦截：传入版本尝试修改、删除或移动受保护块会被记录为只读违规。",
      "合并产物自动完成标识去重并通过 validateKdocDocument 严格校验，绝不跳过契约校验。",
    ],
    codeBlocks: [
      {
        title: "核心 3-Way 合并 API",
        language: "ts",
        code: [
          'import { buildKdocThreeWayDiff, mergeKdocThreeWay } from "@jacktea/kdoc-diff/core";',
          'import { validateKdocDocument } from "@jacktea/kdoc-tiptap";',
          "",
          "const diff = buildKdocThreeWayDiff(base, current, incoming, {",
          '  readonlyBlockIds: ["callout-readonly"],',
          "});",
          "const merged = mergeKdocThreeWay(base, current, incoming, diff, decisions, {",
          '  unresolvedConflictPolicy: "throw",',
          "});",
          "const checked = validateKdocDocument(merged);",
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "在 Diff 合并沙盒中体验", tab: "diff" }],
  },
  {
    id: "go-core",
    title: "Go 核心模块（github.com/jacktea/kdoc）",
    shortTitle: "Go 核心库",
    summary:
      "纯 Go（CGO_ENABLED=0）实现文档契约校验、版本分发迁移、单遍索引提取、Copy-on-Write 块级 Patch、六位块权限规则以及结构感知 RAG 分块，零 CGo 依赖。",
    highlights: [
      "kdoc.NewFormal().Validate(doc)：完整 Authoring 校验；ValidateIntegrity / ValidateStructure 按需分层。",
      "kdoc.NewMigrator(kdoc.FormalSchemaResource()).Migrate(doc)：显式版本分发与深拷贝。",
      "kdoc.ExtractIndex(doc)：单次遍历提取纯文本、顶层块、标题大纲、Document Link、Asset 与 Drawing 引用。",
      "kdoc.ApplyBlockOps(doc, ops, parser)：原子 Copy-on-Write 块级操作，保护 Container Item 不变量。",
      "kdoc.ResolveBlockPermissions / ValidateBlockPermissionChanges：与 TS 端共享六位权限语义。",
    ],
    codeBlocks: [
      {
        title: "校验与导出 Markdown",
        language: "go",
        code: [
          "package main",
          "",
          "import (",
          '  "fmt"',
          '  "github.com/jacktea/kdoc/kdoc"',
          '  "github.com/jacktea/kdoc/transfer/markdown"',
          ")",
          "",
          "func run(doc kdoc.Document) {",
          "  verdict, issues := kdoc.NewFormal().Validate(doc)",
          "  if verdict != kdoc.VerdictValid {",
          '    panic(fmt.Sprintf("invalid: %+v", issues))',
          "  }",
          "  idx := kdoc.ExtractIndex(doc)",
          "  chunks := kdoc.ChunkDocument(doc, kdoc.ChunkOptions{MaxTokens: 512})",
          "  md, _ := markdown.RenderKDoc(doc, markdown.Options{})",
          "  fmt.Println(len(idx.Headings), len(chunks), len(md))",
          "}",
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "查看 Schema 诊断示例", tab: "json" }],
  },
  {
    id: "cli",
    title: "kdoc 统一 CLI 工具",
    shortTitle: "kdoc CLI",
    summary:
      "cmd/kdoc 是面向终端用户与 CI 流水线的纯 Go 单二进制工具，支持 stdin/stdout 管道串联、--json 机器可读输出及稳定退出码（0 成功 / 1 运行时错误 / 2 参数错误 / 3 领域校验失败）。",
    highlights: [
      "validate / migrate / extract / chunk / patch：直接复用 Go 核心引擎，覆盖文档全生命周期。",
      "convert / export / diff：自动识别 Markdown、DOCX 与 ReqIF（.reqif/.reqifz），支持导出 PDF（需本机 typst）。",
      "pkg verify / unpack / pack：确定性 .dfpkg 目录解包与重打包，严格拦截路径穿越与符号链接。",
      "所有子命令支持 --json；错误信封在 --json 模式下统一写入 stdout。",
    ],
    codeBlocks: [
      {
        title: "安装与管道串联示例",
        language: "bash",
        code: [
          "go install github.com/jacktea/kdoc/cmd/kdoc@latest",
          "",
          "# Markdown -> KDoc V1 -> Authoring 校验",
          "kdoc convert guide.md | kdoc validate - --layer authoring",
          "",
          "# 提取标题大纲与 RAG 分块",
          "kdoc convert guide.md -o doc.json",
          "kdoc extract doc.json --only headings --json",
          "kdoc chunk doc.json --document-id doc-42 --max-tokens 256 --json",
          "",
          "# 原子 Block Patch",
          `echo '[{"op":"insert_after","target_block_id":"p-1","markdown":"补充说明"}]' | kdoc patch doc.json --ops - --in-place --json`,
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "在线体验分块与转换", tab: "convert" }],
  },
  {
    id: "mcp",
    title: "kdoc mcp Server 与结构感知 RAG 分块",
    shortTitle: "MCP & RAG",
    summary:
      "kdoc mcp 是官方内置的纯 Go stdio MCP Server（JSON-RPC 2.0，兼容 2025-03-26 / 2024-11-05），向 AI Agent 提供 9 个带路径沙盒、权限分层与自愈提示的文档工具。",
    highlights: [
      "路径沙盒（--root）：拦截 .. 穿越、绝对路径逃逸与指向沙盒外的读/写 symlink。",
      "权限分层（--policy / --read-only）：服务端策略始终优先，调用方只能额外收紧；只读模式禁用一切写盘。",
      "9 个工具：kdoc_get_outline、kdoc_read_blocks、kdoc_patch、kdoc_diff、kdoc_validate、kdoc_migrate、kdoc_convert、kdoc_export、kdoc_chunk。",
      "结构感知分块器（Go/TS 1:1 逐字节对称）：绝不跨 section 边界，绝不截断表格/代码块/公式，单块超限标记 oversized: true。",
    ],
    codeBlocks: [
      {
        title: "Claude Desktop / Cursor MCP 配置",
        language: "json",
        code: [
          "{",
          '  "mcpServers": {',
          '    "kdoc": {',
          '      "command": "kdoc",',
          '      "args": [',
          '        "mcp",',
          '        "--root", "/absolute/path/to/docs",',
          '        "--policy", "/absolute/path/to/permissions.json",',
          '        "--read-only"',
          "      ]",
          "    }",
          "  }",
          "}",
        ].join("\n"),
      },
      {
        title: "TypeScript RAG 分块",
        language: "ts",
        code: [
          'import { chunkDocument } from "@jacktea/kdoc-tiptap/chunk";',
          "",
          "const chunks = chunkDocument(doc, {",
          '  documentId: "doc-42",',
          "  maxTokens: 256,",
          "  minTokens: 48,",
          "  overlapBlocks: 1,",
          "});",
        ].join("\n"),
      },
    ],
    tryLinks: [{ label: "交互式调试 RAG 分块器", tab: "convert" }],
  },
];
