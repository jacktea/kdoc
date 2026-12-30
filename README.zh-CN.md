# kdoc

[English](./README.md) | 简体中文

**kdoc** 是一套面向技术文档与结构化内容场景的多语言工具集，包含封闭严格的 **KDoc V1 文档规范**、纯 Go（`CGO_ENABLED=0`）校验与多格式转换库（`github.com/jacktea/kdoc`），以及 6 个模块化 TypeScript/React SDK 包（`@jacktea/kdoc-*`，其中 `@jacktea/kdoc-collab` 为可选协同适配包）。

## 核心特性

- **严谨、编辑器无关的文档契约**：基于 JSON Schema 2020-12 定义封闭的节点/标记/属性集合、稳定块 ID 与文档引用，并在 Go 与 TypeScript 双端通过同一套测试矩阵保持校验语义一致。
- **双模式富文本编辑器（`@jacktea/kdoc-editor`）**：同时提供现代块式编辑体验（块手柄、拖拽排序、斜杠菜单、选区气泡）与传统顶部工具栏模式（`variant="classic"`），并内置 **Custom Block SDK**，支持业务自定义块在导出时无损映射为标准 KDoc V1。
- **语义级多视图对比与合并（`@jacktea/kdoc-diff`）**：提供融合、并排与 Markdown 源码三视图对比，支持逐块合并决策、章节大纲与变更步进。
- **跨框架嵌入与自包含样式**：提供 React 组件、框架无关命令式挂载（`vanilla`）以及 Shadow DOM Web Component（`<kdoc-editor>`、`<kdoc-diff>`）；样式与 KaTeX `.woff2` 字体已编译打包，宿主无需配置 Tailwind CSS。
- **纯 Go 内核与多格式编解码（`CGO_ENABLED=0`）**：支持校验、迁移、块级索引提取、Copy-on-Write 块级 Patch、权限规则检查，以及 Markdown、DOCX、Word 往返差异对齐、Typst PDF、EPUB、OMG ReqIF 1.2 和 `.dfpkg` 归档格式转换。

## 包与模块

### TypeScript / npm（`@jacktea/kdoc-*`）

| 包名                     | 说明                                                                          |
| ------------------------ | ----------------------------------------------------------------------------- |
| `@jacktea/kdoc-markdown` | 共享 Markdown 语法基元与容器块序列化工具                                      |
| `@jacktea/kdoc-tiptap`   | KDoc ↔ Tiptap 适配器、校验、权限与组合工具，导出 `./schema.json`              |
| `@jacktea/kdoc-renderer` | HTML/Markdown 渲染器、HTML 编解码、资源适配器及自包含 KaTeX 样式              |
| `@jacktea/kdoc-diff`     | 语义级多视图文档对比与合并（React / Vanilla / Web Component）                 |
| `@jacktea/kdoc-editor`   | 块式/传统双模式富文本编辑器与 Custom Block SDK（React / Vanilla / WC）        |
| `@jacktea/kdoc-collab`   | 可选的 Yjs CRDT 实时协同编辑适配层（详见[协同指南](./docs/collaboration.md)） |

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

各包样式均为自包含产物（内置字体与渲染布局）。使用时按需引入对应包的样式文件：

```tsx
import "@jacktea/kdoc-renderer/styles.css";
import "@jacktea/kdoc-diff/styles.css";
import "@jacktea/kdoc-editor/styles.css";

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
      <KdocEditor
        defaultValue={doc}
        variant="block"
        onKdocChange={(next) => console.log(next)}
      />
      <KdocDiffView
        left={{ label: "修改前", format: "kdoc", content: doc }}
        right={{ label: "修改后", format: "kdoc", content: doc }}
      />
      <div className="kdoc-body" dangerouslySetInnerHTML={{ __html: html }} />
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

常用 Go 核心入口：

- `kdoc.NewFormal().Validate(doc)` — 完整写入/编写校验；`ValidateIntegrity` 校验已存内容兼容性；`ValidateStructure` 仅校验结构。
- `kdoc.NewMigrator(kdoc.FormalSchemaResource()).Migrate(doc)` — 版本分发校验，并返回深拷贝的 V1 文档。
- `kdoc.ExtractIndex(doc)` — 提取纯文本、标题、文档链接、素材与画板引用。
- `kdoc.ApplyBlockOps(doc, ops, parser)` — Copy-on-Write 块级插入/替换/删除/移动操作。
- `kdoc.ResolveBlockPermissions` / `ValidateBlockPermissionChanges` — 共享块权限策略与变更校验。

## 文档导航

- [交互式文档站与在线 Playground](./docs/playground.md) — 零后端静态沙盒（JSON 三层诊断、3-Way 合并、6 位块权限、自定义业务块实验室、格式转换与 RAG 分块对比器、可搜索文档站）与 GitHub Pages 部署说明。
- [产品演进路线图](./ROADMAP.md) — 里程碑规划、依赖路径与关联 GitHub Issues。
- [ADR-0001：许可证与发布治理决策](./docs/adr/0001-licensing-and-release-governance.md) — `AGPL-3.0-only` 决策、lockstep SemVer、LTS 兼容窗口与依赖许可核查。
- [`kdoc` CLI 使用指南](./docs/cli.md) — 统一命令行工具、退出码、管道串联与 CI 示例。
- [`kdoc mcp` Server 与 RAG 分块指南](./docs/mcp.md) — 官方 stdio MCP Server、客户端配置、安全边界与 Go/TS 分块示例。
- [KDoc V1 规范](./schema/kdoc/README.md) — 节点契约、Marks、校验分层与示例。
- [KDoc 迁移边界](./schema/kdoc/MIGRATION.md) — 版本分发与当前版本无损处理。
- [`.dfpkg` 包契约](./schema/dfpkg/README.md) — 归档载荷 Schema 与校验入口。
- [实时协同编辑指南（`@jacktea/kdoc-collab`）](./docs/collaboration.md) — 可选 Yjs CRDT 适配层、确定性 blockId 自愈、协同不变量守卫与多人光标接入说明。
- 各包指南：[markdown](./packages/kdoc-markdown/README.md)、[tiptap](./packages/kdoc-tiptap/README.md)、[renderer](./packages/kdoc-renderer/README.md)、[diff](./packages/kdoc-diff/README.md)、[editor](./packages/kdoc-editor/README.md)、[collab](./packages/kdoc-collab/README.md)。

## 本地开发

环境要求：Go `1.27+`、Node.js `24+`、`pnpm`（`12.21.0`）。

```bash
pnpm install          # 安装工作区依赖
pnpm dev:playground   # 启动交互演示 Playground（http://localhost:5190）
pnpm codegen          # 重新生成 Go/TS 校验器、KaTeX 资源与样式产物
pnpm build            # 构建全部 6 个 SDK 包与 Playground
pnpm test             # 运行包构建、Go/TS 测试与契约校验
pnpm verify           # 运行构建、Lint、Go/TS 测试、契约校验与打包冒烟
```

常用定向命令：

```bash
pnpm test:go          # Go vet 与测试
pnpm test:ts          # 各包单元测试
pnpm test:contracts   # TS/Go Schema、校验、迁移与 .dfpkg 一致性测试
pnpm pack:sdk         # 打包 6 个 SDK 包的离线 tarball
```

## 目录结构

```text
schema/       规范 JSON Schema（KDoc V1、.dfpkg）、fixtures 与迁移用例
kdoc/         Go 核心库（校验、迁移、索引提取、块级 Patch、权限规则）
transfer/     Go 多格式转换器（Markdown、DOCX、Typst、EPUB、ReqIF、.dfpkg）
cmd/          统一 kdoc CLI（cmd/kdoc）与跨语言契约矩阵工具
packages/     6 个 @jacktea/kdoc-* TypeScript SDK 包
playground/   独立的 React + Vite 交互演示应用
scripts/      代码生成、样式编译、契约测试与打包脚本
```

## 开源协议

基于 [AGPL-3.0-only](./LICENSE) 许可发布（强 Copyleft；未来保留面向商业 **Host** 的单独商业双许可路径）。6 个 `@jacktea/kdoc-*` 包与 Go 模块 `github.com/jacktea/kdoc` 遵循 lockstep 统一版本与 SemVer：`0.x` 阶段保障 KDoc V1 Schema 向后兼容，`1.0.0` 起破坏性变更至少保留 1 个 minor 弃用窗口，目标 LTS 最低支持策略为 Node.js `>=20.19.0` 与 Go `1.24`（详见 [ADR-0001](./docs/adr/0001-licensing-and-release-governance.md)）。
