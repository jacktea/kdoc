# kdoc

[English](./README.md) | 简体中文

**kdoc** 是一套面向技术文档与结构化内容场景的多语言工具集，包含封闭严格的 **KDoc V1 文档规范**、纯 Go（`CGO_ENABLED=0`）校验与多格式转换库（`github.com/jacktea/kdoc`），以及 5 个模块化 TypeScript/React SDK 包（`@jacktea/kdoc-*`）。

## 核心特性

- **严谨、编辑器无关的文档契约**：基于 JSON Schema 2020-12 定义封闭的节点/标记/属性集合、稳定块 ID 与文档引用，并在 Go 与 TypeScript 双端通过同一套测试矩阵保持校验语义一致。
- **双模式富文本编辑器（`@jacktea/kdoc-editor`）**：同时提供现代块式编辑体验（块手柄、拖拽排序、斜杠菜单、选区气泡）与传统顶部工具栏模式（`variant="classic"`），并内置 **Custom Block SDK**，支持业务自定义块在导出时无损映射为标准 KDoc V1。
- **语义级多视图对比与合并（`@jacktea/kdoc-diff`）**：提供融合、并排与 Markdown 源码三视图对比，支持逐块合并决策、章节大纲与变更步进。
- **跨框架嵌入与自包含样式**：提供 React 组件、框架无关命令式挂载（`vanilla`）以及 Shadow DOM Web Component（`<kdoc-editor>`、`<kdoc-diff>`）；内置编译后 CSS 与 KaTeX `.woff2` 字体，宿主无需配置 Tailwind CSS。
- **纯 Go 内核与多格式编解码（`CGO_ENABLED=0`）**：支持校验、迁移、块级索引提取、Copy-on-Write 块级 Patch、权限规则检查，以及 Markdown、DOCX、Word 往返差异对齐、Typst PDF、EPUB、OMG ReqIF 1.2 和 `.dfpkg` 归档格式转换。

## 包与模块

### TypeScript / npm（`@jacktea/kdoc-*`）

| 包名                     | 说明                                                                   |
| ------------------------ | ---------------------------------------------------------------------- |
| `@jacktea/kdoc-markdown` | 共享 Markdown 转义、围栏、Mark 排序与容器语法基元                      |
| `@jacktea/kdoc-tiptap`   | KDoc ↔ Tiptap 适配器、权限与组合工具，导出 `./schema.json`             |
| `@jacktea/kdoc-renderer` | HTML/Markdown 渲染器、资源适配器、HTML 双向编解码及自包含 KaTeX 样式   |
| `@jacktea/kdoc-diff`     | 语义级多视图文档对比与合并（React / Vanilla / Web Component）          |
| `@jacktea/kdoc-editor`   | 块式/传统双模式富文本编辑器与 Custom Block SDK（React / Vanilla / WC） |

### Go 模块（`github.com/jacktea/kdoc`）

| 子包                     | 说明                                                           |
| ------------------------ | -------------------------------------------------------------- |
| `kdoc`                   | 校验、迁移、索引提取、块级 Patch、权限与嵌套规则检查           |
| `transfer`               | 通用导入导出模型、标题编号与安全防护工具                       |
| `transfer/markdown`      | KDoc ↔ Markdown 双向转换（单文件与 ZIP）                       |
| `transfer/docx`          | KDoc ↔ OOXML `.docx` 导入导出（样式、表格、OMML 公式）         |
| `transfer/docxroundtrip` | Word 往返导出、流式解析、资源指纹与三方对齐                    |
| `transfer/typst`         | 基于 Typst CLI 的 KDoc → PDF 排版引擎（支持 `mitex` 离线公式） |
| `transfer/epub`          | KDoc → EPUB 电子书导出器                                       |
| `transfer/reqif`         | OMG ReqIF 1.2（`.reqif` / `.reqifz`）编解码与三方差异引擎      |
| `transfer/nativepkg`     | 流式 `.dfpkg` 归档编解码与完整性校验                           |
| `transfer/pkgschema`     | `.dfpkg` 归档清单与资源 JSON Schema 校验器                     |

## 快速上手

### 前端（TypeScript / React）

```bash
pnpm add @jacktea/kdoc-editor @jacktea/kdoc-diff @jacktea/kdoc-renderer @jacktea/kdoc-tiptap
```

```tsx
import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";
import "@jacktea/kdoc-editor/theme.css";

import { KdocEditor } from "@jacktea/kdoc-editor";
import { KdocDiffView } from "@jacktea/kdoc-diff";
import { renderKdocHtml } from "@jacktea/kdoc-renderer";
import type { KDocDocument } from "@jacktea/kdoc-tiptap";

const doc: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "你好，KDoc！" }],
    },
  ],
};

const html = renderKdocHtml(doc.content);

export function Example() {
  return (
    <>
      <KdocEditor defaultValue={doc} variant="block" />
      <KdocDiffView
        left={{ label: "修改前", format: "kdoc", content: doc }}
        right={{ label: "修改后", format: "kdoc", content: doc }}
      />
    </>
  );
}
```

### Go

```bash
go get github.com/jacktea/kdoc
```

```go
package main

import (
	"fmt"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/markdown"
)

func main() {
	doc := kdoc.Document{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "paragraph",
				"id":      "p-1",
				"content": []any{map[string]any{"type": "text", "text": "你好，KDoc！"}},
			},
		},
	}

	verdict, issues := kdoc.NewFormal().Validate(doc)
	if verdict != kdoc.VerdictValid {
		panic(fmt.Sprintf("invalid document: %+v", issues))
	}

	md, err := markdown.RenderKDoc(doc, markdown.Options{})
	if err != nil {
		panic(err)
	}
	fmt.Println(md)
}
```

## 本地开发

环境要求：Go `1.27+`、Node.js `24+`、`pnpm`（`12.21.0`）。

```bash
pnpm install          # 安装工作区依赖
pnpm dev:playground   # 启动交互演示 Playground（http://localhost:5190）
pnpm codegen          # 重新生成 Go/TS 校验器、KaTeX 资源与样式产物
pnpm build            # 构建全部 5 个 SDK 包与 Playground
pnpm verify           # 运行构建、Lint、Go/TS 测试、跨语言契约校验与打包冒烟
```

## 目录结构

```text
schema/       规范 JSON Schema 与跨语言一致性测试矩阵
kdoc/         Go 核心库（校验、迁移、索引提取、块级 Patch、权限规则）
transfer/     Go 多格式转换器（Markdown、DOCX、Typst、EPUB、ReqIF、.dfpkg）
cmd/          跨语言一致性校验 CLI
packages/     5 个 @jacktea/kdoc-* TypeScript SDK 包
playground/   独立的 React + Vite 交互演示应用
scripts/      代码生成、样式编译、契约测试与打包脚本
```

## 开源协议

基于 [AGPL-3.0-only](./LICENSE) 许可发布。
