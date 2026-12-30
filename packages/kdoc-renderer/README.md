# `@jacktea/kdoc-renderer`

KDoc V1 的共享呈现层：把 KDoc 块数组渲染为规范 HTML、在 HTML 与 KDoc 之间转换、序列化为 Markdown，并提供资源解析适配器、KaTeX 公式与 Mermaid 图表渲染能力。渲染器是同步、无服务访问的；宿主负责解析素材、引用与权限数据。编辑器预览、修订历史、站点渲染等场景应共享同一套块结构、类名、降级文案与样式表。

## 安装

```bash
pnpm add @jacktea/kdoc-renderer
```

## 导出与子路径

| 入口                     | 内容                                                                                                                                                                                     |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@jacktea/kdoc-renderer` | `renderKdocHtml`、`renderBlocks`、`renderInline`、`collectBlockRefs`、`attachExcerptPopovers`、`attachKdocTabs`、编号/代码高亮/公式/Mermaid 工具、`KdocRenderContext` 与类型             |
| `./html`                 | `htmlToKdoc`、`kdocToHtml`、`kdocToHtmlAsync`、`kdocToHtmlDetailedAsync` 及 HTML 导入告警类型                                                                                            |
| `./resource`             | `KdocResourceAdapter`、`createHostUploadResourceAdapter`、`createResourceAdapterFromPreviewHost`、`createExternalUrlResourceAdapter`、`createInlineBase64ResourceAdapter` 与图片来源策略 |
| `./markdown`             | `renderKdocToMarkdown`、`extractKdocSummary`、`rewriteRouteToMarkdownHref` 与选项类型                                                                                                    |
| `./styles.css`           | 编译后的自包含样式表（含 KaTeX CSS 与 `.woff2` 字体）                                                                                                                                    |

## 快速开始

```ts
import "@jacktea/kdoc-renderer/styles.css";
import {
  renderKdocHtml,
  collectBlockRefs,
  type KdocRenderContext,
} from "@jacktea/kdoc-renderer";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";

const doc: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "Hello, KDoc!" }],
    },
  ],
};

const refs = collectBlockRefs(doc.content);

const context: KdocRenderContext = {
  resolveImage: (blockId, attrs) => ({
    src: `/assets/${String(attrs.assetId)}`,
    alt: "图片",
  }),
};

const html = renderKdocHtml(doc.content, { context });
// 调用方负责包裹 .kdoc-body 容器
```

`renderKdocHtml(nodes, options)` 接收 KDoc 块数组（不是整个文档对象）并返回 HTML 片段；`kdocToHtml(doc, options)` 可直接接收 `KDocDocument`、`{ content }` 或块数组，并支持传入 `resourceAdapter` 进行异步资源预解析（`kdocToHtmlAsync` / `kdocToHtmlDetailedAsync`）。`kdocToHtmlDetailedAsync` 返回 `{ html, release }`，宿主应在完成挂载或销毁时调用 `release` 释放 Blob URL 等资源。

## 渲染上下文

`KdocRenderContext` 是宿主与渲染器之间的解析边界，所有回调均返回纯数据：

- `resolveImage(blockId, attrs)` / `resolveDrawing(blockId, attrs)`
- `resolveAttachment(blockId, attrs)`
- `resolveSnippet(blockId, attrs)`（返回精确修订正文与可选嵌套 context，默认展开深度 32）
- `resolveDocument(blockId, attrs, occurrenceId?)`（文档链接/相关文档卡片）
- `resolveExcerpt(blockId)`（冻结摘录；返回 `null` 回退 `resolveDocument`）
- `resolveInclude(blockId, attrs)`（`documentInclude` 展开；默认最大深度 16）
- `resolveEmbed(attrs)` / `resolveApiRef(blockId, attrs)`

`collectBlockRefs(nodes)` 可一次性收集 `images`、`drawings`、`attachments`、`snippets`、`documents`、`embeds` 引用块，便于宿主批量预取。宿主还可用 `blockHref` 将 `#blockId` 链接映射为宿主路由；返回 `undefined` 时降级为作者文字。

## HTML 与 Markdown 转换

- `htmlToKdoc(html, options)` 返回 `{ document, warnings }`。导入会清洗不安全的标签/属性与非法链接，过滤或降级不支持的结构，并通过结构化 `KdocHtmlImportWarning`（如 `unsafe_element_stripped`、`nested_table_flattened`、`image_src_rejected`）报告处理结果。默认图片策略为 `asset-only`，可通过 `imageSourceMode` 或 `resourceAdapter` 切换。
- `renderKdocToMarkdown(docOrNodes, options)` 输出适合阅读器、复制或 `.md` 分发的 Markdown；`extractKdocSummary` 提取纯文本摘要（默认最大 160 字符）。内部复用 `@jacktea/kdoc-markdown` 的语法基元，并处理标题编号、引用解析与图片策略。`documentLinkFormat: "markdown"` 可将内部路由改写为 `.md` 地址。

## 资源适配器与安全边界

- 内置图片策略：
  - `createHostUploadResourceAdapter`：宿主持久化上传/读取（默认 8 MiB 上限、MIME 校验，支持释放回调与去重）；
  - `createExternalUrlResourceAdapter`：无后端直连，默认仅接受 `https://` 图片，拒绝 `javascript:`/`vbscript:`/`file:` 及外链 SVG；
  - `createInlineBase64ResourceAdapter`：受控 Base64 内联，默认 2 MiB、仅光栅图片 MIME，默认拒绝 SVG。
- `imageSourceMode` 为 `asset-only`（默认）或 `external-allowed`；`allowLoopbackHttp` 仅放行回环地址 HTTP 图片，`allowedImageSchemes` 可显式增加自定义协议白名单，始终拦截危险协议。
- 所有文本与属性值均转义，不输出原始 HTML；链接只允许 `http(s)://`、`mailto:`、`#anchor`，非法值降级为纯文本或作者文字。
- 冻结摘录正文以不发射块 ID 的方式渲染，避免进入宿主页面 ID 空间；摘录内链接在渲染期被抑制。
- `mention` 只渲染中性 `@` 标记，不暴露 `userId`；图片/附件 URL 由宿主解析，渲染器不拼接存储端点。
- `renderLatexToHtml(latex, options)` 使用 KaTeX（`trust: false`、`strict: false`、`output: "htmlAndMathml"`），永不抛出；无效公式返回 `{ ok: false, html, error }`。`ensureKdocKatexFonts()` 可把 KaTeX 字体样式注入宿主文档。

## Mermaid 图表

核心图型（flowchart、sequence、state、class、ER、XY chart）由 `beautiful-mermaid` 同步渲染，零 DOM 依赖，无需安装 `mermaid`。扩展图型（pie、gantt、mindmap、gitGraph、timeline 等）或语法变体通过可选 `peerDependencies` 中的 `mermaid`（`>=11 <13`）或显式注入的加载器在浏览器端渐进渲染。

宿主可通过 `registerMermaidLoader` 注册全局加载器，或在 `attachKdocMermaid`、`renderMermaidInBrowser`、`renderMermaidToPng` 中传入 `options.mermaidLoader` 按需加载：

```ts
import {
  registerMermaidLoader,
  attachKdocMermaid,
} from "@jacktea/kdoc-renderer";

registerMermaidLoader(() => import("mermaid"));
attachKdocMermaid(root);
```

未安装且未注入 `mermaid` 时，核心图型仍正常同步渲染；扩展图型会优雅降级（`ok: false` 并返回说明原因的 `error`），不会阻塞 Vite/Rollup/esbuild/Webpack 打包。所有渲染输出均经过 SVG 清洗（`sanitizeMermaidSvg`）。

## 样式与结构

- 样式作用域为 `.kdoc-body`；可覆盖 `--kdoc-*` 变量，或通过 `--reader-*` / `--preview-*` 接入宿主主题。样式表自包含，不要求 Tailwind CSS。
- 块级类名：`kdoc-p`、`kdoc-heading`/`kdoc-h1..6`、`kdoc-blockquote`、`kdoc-code`、`kdoc-list`/`kdoc-list-item`、`kdoc-tasklist`/`kdoc-task`、`kdoc-steps`/`kdoc-step`、`kdoc-image`、`kdoc-attachment`、`kdoc-table-scroll`/`kdoc-table`/`kdoc-th`/`kdoc-td`、`kdoc-callout`、`kdoc-tabs`/`kdoc-tab`、`kdoc-details`、`kdoc-snippet`、`kdoc-ref-card`、`kdoc-missing`。编辑器复用同一组类名，保证只读预览与读者端排版一致。
- 代码高亮支持 `SUPPORTED_CODE_LANGUAGES` 中的语言；未知语言安全降级为纯文本代码块。
- 默认界面文案为中文，可通过 `labels` 或 `locale`（`zh`/`en`）切换。

## 命令

```bash
pnpm --dir packages/kdoc-renderer test
pnpm --dir packages/kdoc-renderer lint
pnpm --dir packages/kdoc-renderer build   # 同时生成 dist/styles.css 与字体
```

根目录 `pnpm codegen` 会同步生成 KaTeX 资源与样式产物。
