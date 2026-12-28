# `@jacktea/kdoc-markdown`

KDoc → Markdown 的共享语法核心。本包提供转义、围栏、Mark 排序与容器块序列化基元，被 `@jacktea/kdoc-renderer` 的 Markdown 输出和 `@jacktea/kdoc-diff` 的 Markdown 源码对比共同复用；它不解析 KDoc、不读取宿主上下文、不依赖 DOM，也不生成最终导出文件。

## 安装

```bash
pnpm add @jacktea/kdoc-markdown
```

## 子路径导出

| 入口                     | 内容                                                                                                                                                                                                                                                    |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `@jacktea/kdoc-markdown` | 重导出 `primitives` 与 `containers` 的全部内容                                                                                                                                                                                                          |
| `./primitives`           | `MARK_ORDER`、`markOrder`、`NATURAL_DEGRADATION_MARKS`、`applyNaturalDegradationMark`、`escapeBracketText`、`escapeTableCellPipes`、`wrapInlineCode`、`codeFenceFor`、`prefixLines`、`indentContinuationLines`、`CALLOUT_ALERT_TAGS`、`calloutAlertTag` |
| `./containers`           | `serializeCalloutMarkdown`、`serializeDetailsMarkdown`、`serializeTabsMarkdown`、`serializeStepsMarkdown`、`serializeSectionMarkdown`、`serializeDocumentIncludeMarkdown` 及对应输入类型                                                                |

## 规范 Markdown 形态

| KDoc 结构         | 输出形态                                                        | 说明                                                                                                 |
| ----------------- | --------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `callout`         | `> [!NOTE]` / `[!TIP]` / `[!WARNING]` / `[!CAUTION]` + 引用正文 | `info→NOTE`、`tip→TIP`、`warning→WARNING`、`danger→CAUTION`；未知 kind 回退 `NOTE`，不附加本地化标签 |
| `details`         | `> **summary**` + 引用正文                                      | 静态展开；summary 为空时使用调用方提供的兜底文案                                                     |
| `tabs`/`tab`      | 每个 Tab 展开为 `#### label` 小节                               | 顺序静态展开                                                                                         |
| `steps`/`step`    | 普通有序列表 `1. `，步骤间空行                                  | 不使用私有围栏                                                                                       |
| `section`         | 透明展开正文                                                    | 不额外产生包装语法                                                                                   |
| `documentInclude` | 有解析正文时透明展开；否则输出中性引用占位                      | 支持 `documentId`、`blockId`、`revision` 与占位文案                                                  |
| `underline`       | 自然降级为作者文本                                              | 不注入 `<u>`，保持可移植 Markdown                                                                    |
| inline marks      | `**` / `*` / `~~` / 反引号 / `==`                               | 共用 `MARK_ORDER`；`code` 按最长反引号 run 自动加长围栏                                              |
| 表格              | GFM 表格 + `\|` 转义                                            | 使用 `escapeTableCellPipes`                                                                          |
| 代码/数学/Mermaid | ` ```lang ` / `$$…$$` / ` ```mermaid `                          | 围栏长度由 `codeFenceFor` 决定                                                                       |

## 用法

````ts
import {
  serializeCalloutMarkdown,
  serializeStepsMarkdown,
  codeFenceFor,
} from "@jacktea/kdoc-markdown";

const callout = serializeCalloutMarkdown({
  kind: "warning",
  body: "注意限流",
  firstBlockIsParagraph: true,
});

const steps = serializeStepsMarkdown({
  steps: ["申请密钥", "调用接口"],
});

const fence = codeFenceFor("```ts\nconst x = 1;\n```");
````

容器序列化函数接受可选的 `suffix` 参数，用于在正文后追加独立行的块元数据（例如源码对比使用的 `<!-- id=... -->`）。`suffix` 会先裁掉前导空白再输出。

## 使用边界

- 本包只负责 Markdown 语法层；标题编号、图片/附件解析、Snippet/文档引用、API/Embed、分栏块以及源码 Diff 元数据由调用方按宿主职责处理。
- `@jacktea/kdoc-renderer` 的 `renderKdocToMarkdown` 与 `@jacktea/kdoc-diff` 的 `kdocToMarkdown` 复用本包，二者对同一结构的容器语法输出保持一致。
- Go 侧导出由 `transfer/markdown` 独立实现，格式约定需与前端保持对齐，但两者不共享代码。
- 本包不定义或扩展 KDoc Schema；KDoc V1 合同见 [schema/kdoc/schema.json](../../schema/kdoc/schema.json)。

## 测试

```bash
pnpm --dir packages/kdoc-markdown test
pnpm --dir packages/kdoc-markdown lint
pnpm --dir packages/kdoc-markdown build
```

容器与语法基元用例位于 `packages/kdoc-markdown/tests/containers.test.ts`；渲染端与源码 Diff 的逐字节对齐断言位于 `packages/kdoc-diff/tests/markdownAlignment.test.ts`。
