# `kdoc mcp` Server 与结构感知 RAG 分块指南

`kdoc mcp` 是官方内置的纯 Go **MCP (Model Context Protocol)** stdio Server（JSON-RPC 2.0，NDJSON 逐行帧），让 AI Agent 能够安全地读取 **KDoc Document** 大纲、按 **Block ID** 局部读取、执行带 **Block Permission** 与自愈提示的原子 **Block Patch**、查看语义 Diff、校验/迁移/转换/导出文档，以及生成结构感知 RAG 分块。

> 协议兼容性：支持 `2025-03-26` 与 `2024-11-05`；`stdout` 仅输出单行 JSON-RPC 2.0 响应，诊断日志仅写入 `stderr`。

## 启动参数

```bash
kdoc mcp [--root <dir>] [--policy <permissions.json>] [--max-bytes <N>] [--read-only]
```

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `--root <dir>` | `.` | 沙盒根目录；启动时通过 `filepath.Abs` + `filepath.EvalSymlinks` 固化，所有读写路径必须严格位于该目录内。 |
| `--policy <file>` | 无 | 加载 `kdoc.BlockPermissionConfig` JSON 作为服务端强策略；调用方在 `kdoc_patch` 中传入的 `permissions` 仅能额外收紧，无法绕过服务端策略。 |
| `--max-bytes <N>` | `10485760` (10 MiB) | 同时限制单行 JSON-RPC 请求帧大小与文件读取大小（使用限长 `bufio.Reader`，不受默认 64KB `bufio.Scanner` 限制）。 |
| `--read-only` | `false` | 禁用所有磁盘写操作（`kdoc_patch` `write: true`，以及带 `output_path` 的迁移/转换/导出）；干跑 Patch 仍可用。 |

## 客户端配置示例

### Claude Desktop（`claude_desktop_config.json`）

```json
{
  "mcpServers": {
    "kdoc": {
      "command": "kdoc",
      "args": [
        "mcp",
        "--root", "/absolute/path/to/docs",
        "--policy", "/absolute/path/to/permissions.json"
      ]
    }
  }
}
```

### Cursor（`.cursor/mcp.json`）

```json
{
  "mcpServers": {
    "kdoc": {
      "command": "kdoc",
      "args": ["mcp", "--root", "${workspaceFolder}/docs", "--read-only"]
    }
  }
}
```

### 通用 stdio MCP 客户端

直接以子进程方式启动 `kdoc mcp --root /path/to/workspace`，按换行符分隔（NDJSON）收发 JSON-RPC 2.0 消息：

1. 发送 `initialize`（`protocolVersion: "2025-03-26"` 或 `"2024-11-05"`）
2. 发送 `notifications/initialized`（无回包）
3. 调用 `tools/list` 发现 9 个工具
4. 调用 `tools/call` 执行具体操作

## 工具参考（9 个工具）

| 工具名 | 参数 | 返回与说明 |
| --- | --- | --- |
| `kdoc_get_outline` | `path` 或 `doc` | 返回 `headings`、顶层块目录（`block_id`, `type`, `text_preview`, `child_count`）及 `stats`（`links`/`assets`/`drawings` 计数）。 |
| `kdoc_read_blocks` | `path` 或 `doc`, `block_ids`, `format?: "kdoc"\|"markdown"\|"both"` | 递归定位任意深度块，返回块内容、`top_level_block_id`、`enclosing_replaceable_block_id` 与 `missing_block_ids`。 |
| `kdoc_patch` | `path` 或 `doc`, `ops`, `write?`, `permissions?` | 原子执行 **Block Patch**。权限违例返回 `isError: true` + `code: "permission_denied"` + `violations`；结构错误返回完整 `PatchError` 字段与自愈 `suggestion`（如改写 `enclosing_block_id`）。 |
| `kdoc_diff` | `left_path`/`left_doc`, `right_path`/`right_doc` | 按 **Block ID** 执行语义对比，返回 `summary` 与 `entries`。 |
| `kdoc_validate` | `path` 或 `doc`, `layer?: "authoring"\|"integrity"\|"structure"\|"all"` | 默认 `authoring`，返回 `{ ok, layer, issues }`。 |
| `kdoc_migrate` | `path` 或 `doc`, `output_path?` | 执行版本分发校验并可选原子写入 `output_path`。 |
| `kdoc_convert` | `path` 或 `content`, `from?: "auto"\|"markdown"\|"docx"\|"reqif"`, `filename?`, `output_path?` | 转换为合法 KDoc V1 文档并返回 `warnings`。 |
| `kdoc_export` | `path` 或 `doc`, `to: "markdown"\|"docx"\|"typst"\|"pdf"\|"epub"\|"reqif"`, `title?`, `output_path?` | 文本格式可直返 `content`；二进制格式（`docx`、`pdf`、`epub`、`.reqifz`）需传入沙盒 `output_path`。 |
| `kdoc_chunk` | `path` 或 `doc`, `document_id?`, `max_tokens?`, `min_tokens?`, `overlap_blocks?` | 调用结构感知 RAG 分块器返回带溯源锚点的分块数组。 |

## 安全边界

- **路径沙盒**：拦截空路径、NUL 字节、`..` 穿越、绝对路径逃逸与指向沙盒外的读/写 symlink（新建文件会沿已存在父目录执行 `EvalSymlinks` 校验）。
- **权限分层**：服务端 `--policy` 始终优先执行；调用方传入的 `permissions` 仅能额外收紧权限，无法放宽服务端只读块。
- **限流防护**：单行请求帧与文件读取均受 `--max-bytes` 严格约束，超限帧会被流式丢弃并返回 `-32600` 错误，避免内存溢出。
- **只读模式**：开启 `--read-only` 后所有写盘操作返回 `isError: true` 与 `code: "read_only_mode"`。

## 结构感知 RAG 分块器

Go（`kdoc.ChunkDocument` / `kdoc.EstimateTokens`）与 TypeScript（`@jacktea/kdoc-tiptap` 的 `chunkDocument` / `estimateTokens`，亦从 `@jacktea/kdoc-tiptap/chunk` 与 `@jacktea/kdoc-tiptap/extract` 导出）通过 `schema/kdoc/symmetry/chunk-cases.json` 保持 1:1 逐字节对称：

- **绝不跨 `section` 边界**：顶层 `section` 独立切分，重置标题栈与重叠缓冲。
- **绝不截断原子块**：长表格、`codeBlock`、`mathBlock`、`mermaidBlock`、`callout`、`details`、`tabs`、`columns` 等整体保留；单块超过 `maxTokens` 时独立输出并标记 `oversized: true`。
- **完整溯源锚点**：每块携带 `headingPath`、`topLevelBlockId`、`topLevelBlockIds`、`blockIds`、`blockTypes`、`tokenCount` 及可选 `documentId` / `sectionId`。

### CLI

```bash
kdoc chunk doc.json --document-id doc-42 --max-tokens 512 --overlap-blocks 1 --json
```

### Go 示例

```go
chunks := kdoc.ChunkDocument(doc, kdoc.ChunkOptions{
	DocumentID:    "doc-42",
	MaxTokens:     512,
	MinTokens:     64,
	OverlapBlocks: 1,
})
```

### TypeScript 示例

```ts
import { chunkDocument } from "@jacktea/kdoc-tiptap/chunk";

const chunks = chunkDocument(doc, {
  documentId: "doc-42",
  maxTokens: 512,
  minTokens: 64,
  overlapBlocks: 1,
});
```
