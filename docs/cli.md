# `kdoc` CLI 使用指南

`kdoc` 是面向终端用户与 CI 流水线的统一纯 Go 单二进制工具（`CGO_ENABLED=0`），直接复用 `kdoc` 核心校验/迁移/提取/Patch 引擎与 `transfer/*` 多格式转换器，无需编写 Go 或 TypeScript 代码即可操作 **KDoc Document** 与 **Native Package**（`.dfpkg`）。

> 仓库内既有 `cmd/kdocvalidate`、`cmd/kdocmigrate`、`cmd/pkgvalidate` 仅用于内部跨语言契约矩阵测试（`pnpm test:contracts`），与面向终端用户的 `cmd/kdoc` 相互独立。

## 安装

### 方式一：下载预编译二进制（GitHub Releases）

每次版本发布都会在 GitHub Releases 附带 6 个平台的静态二进制压缩包与 `SHA256SUMS` 校验文件：

- `linux/amd64`、`linux/arm64`（`.tar.gz`）
- `darwin/amd64`、`darwin/arm64`（`.tar.gz`）
- `windows/amd64`、`windows/arm64`（`.zip`）

下载后建议先校验哈希，再解压至 `PATH`：

```bash
sha256sum -c SHA256SUMS --ignore-missing
tar -xzf kdoc_<version>_<os>_<arch>.tar.gz
sudo mv kdoc /usr/local/bin/kdoc
kdoc version
```

### 方式二：Go 安装或源码构建

```bash
go install github.com/jacktea/kdoc/cmd/kdoc@latest
# 或在仓库根目录构建
CGO_ENABLED=0 go build -o kdoc ./cmd/kdoc
```

> 可选依赖：**导出 PDF（`export --to pdf`）**需要本机安装 `typst` CLI（[https://typst.app](https://typst.app)）并通过 `PATH` 可见或以 `--typst-bin` 指定；缺失时会返回错误码 `EXPORT_RENDERER_UNAVAILABLE` 并以退出码 `1` 退出。`export --to typst` 生成 `.typ` 源文件为纯 Go 实现，无需外部二进制。

## 退出码

| 退出码 | 含义 |
| --- | --- |
| `0` | 执行成功 |
| `1` | I/O、运行时、JSON 解析/格式转换失败，或外部渲染器不可用（如 `EXPORT_RENDERER_UNAVAILABLE`） |
| `2` | 参数或用法错误（未知子命令、非法枚举值、缺少必需参数、同时从 stdin 读取两个输入等） |
| `3` | 领域校验失败（`validate` 非法）、版本不支持/迁移拒绝（`migrate`）、**Block Patch** 被拒（`patch`），或 `.dfpkg` 完整性/Schema/路径安全校验失败（`pkg`） |

所有子命令均支持 `--json` 机器可读输出；在 `--json` 模式下，结构化结果与错误信封统一写入 `stdout`。

## 子命令速查

| 命令 | 用法与说明 |
| --- | --- |
| `validate` | `kdoc validate [file\|-] [--layer all\|authoring\|formal\|integrity\|structure] [--json]`<br>`all` 与 `authoring` 均等价于 **Authoring Validation**（`formal`）；`integrity` 对应 **Integrity Validation**；`structure` 对应 **Structural Validation**。省略文件或传入 `-` 时从 stdin 读取。 |
| `migrate` | `kdoc migrate [file\|-] [--output\|-o path] [--json]`<br>执行 **Migration** 版本分发校验，仅当 `status == "current"` 时输出目标文档；否则不写入 `-o` 文件并以退出码 `3` 失败。 |
| `extract` | `kdoc extract [file\|-] [--only all\|plain\|blocks\|headings\|links\|assets\|drawings] [--drawing-texts path.json] [--json]`<br>提取 **Document Index**（纯文本、顶层块分块文本、标题大纲、**Document Link**、**Asset** 与 **Drawing** 引用）。 |
| `chunk` | `kdoc chunk [file\|-] [--max-tokens N] [--min-tokens N] [--overlap-blocks N] [--document-id ID] [--drawing-texts path.json] [--json]`<br>执行结构感知 RAG 分块，不截断表格/代码块/公式/嵌套容器并保留精确 `top_level_block_id` 溯源锚点。详见 [`docs/mcp.md`](./mcp.md)。 |
| `mcp` | `kdoc mcp [--root <dir>] [--policy <permissions.json>] [--max-bytes <N>] [--read-only]`<br>启动官方 stdio MCP Server（JSON-RPC 2.0，9 个文档读写/校验/转换/分块工具）。配置与安全边界详见 [`docs/mcp.md`](./mcp.md)。 |
| `patch` | `kdoc patch [file\|-] --ops <ops.json\|-> [--output\|-o path] [--in-place] [--json]`<br>按原子 **Block Patch** 序列修改文档副本（禁止文档与 `--ops` 同时从 stdin 读取，且 `--in-place` 不能与 `-o` 或 stdin 混用）。失败时输出包含 `code`、`op_index`、`op`、`target_block_id`、`enclosing_block_id`、`enclosing_block_type`、`path`、`issues` 的自愈诊断并返回退出码 `3`。 |
| `convert` | `kdoc convert [file\|-] [--from auto\|markdown\|docx\|reqif\|confluence\|notion\|openapi] [--filename name] [--output\|-o path] [--json]`<br>自动按扩展名或内容识别 Markdown、DOCX、ReqIF（`.reqif`/`.reqifz`）、Confluence Storage Format（`.xhtml`/`<ac:`）、Notion Export（单页 `.md` 或 `.zip`）与 OpenAPI 3.x（JSON/YAML）。默认向 `stdout` 输出纯 **KDoc Document** JSON 以便管道串联；`--json` 输出含 `format`、`suggested_title`、`explicit_title`、`document`、`warnings` 的信封。 |
| `export` | `kdoc export [file\|-] --to markdown\|docx\|typst\|pdf\|epub\|reqif [--output\|-o path] [--title title] [--template builtin\|path.typ] [--theme path.json\|yaml] [--openapi [apiDefId=]path]... [--typst-bin path] [--font-dir path] [--json]`<br>同时支持单个 KDoc JSON（含 stdin）和 `.dfpkg` 归档作为输入。`--template` / `--theme` 支持 Typst/PDF 品牌模板与主题定制；可重复传入 `--openapi` 解析导出时的 **API Reference** 块。`--to typst` 输出到 `stdout` 或 `.typ` 文件时写入合并源码，输出到目录时写入 `main.typ` 与资源文件。二进制格式在未传 `-o` 且未传 `--json` 时直接写入 `stdout`（与 `--json` 联用时必须指定 `-o`）。 |
| `diff` | `kdoc diff <left> <right> [--mode auto\|kdoc\|reqif\|docx-roundtrip] [--snapshot path.json] [--json]`<br>`kdoc` 模式支持 KDoc JSON 或 Markdown 文件，按 **Block ID** 执行语义对比（`added`、`removed`、`modified`、`moved`、`unchanged`）；`reqif` 与 `docx-roundtrip` 模式分别复用三方 **Round-Trip Import Report** 对比引擎。 |
| `pkg verify` | `kdoc pkg verify <file.dfpkg> [--json]`<br>对 **Native Package**（`.dfpkg`）执行安全性、SHA-256 哈希、Schema 与 KDoc 契约校验。 |
| `pkg unpack` | `kdoc pkg unpack <file.dfpkg> -o <dir> [--json]`<br>按确定性目录结构（`manifest.json`、`space.json`、`documents/`、`resources/`、`blobs/`）安全解包 `.dfpkg`。 |
| `pkg pack` | `kdoc pkg pack <dir> -o <out.dfpkg> [--json]`<br>从解包目录重新校验并打包生成 `.dfpkg`；严格拒绝 `..` 路径穿越、绝对路径、符号链接、非法 ID/locale 与错误哈希文件名。 |
| `version` | `kdoc version [--json]`（也支持顶层 `-v` / `--version`） |
| `help` | `kdoc help [subcommand]`（也支持 `-h` / `--help`） |

## 管道串联示例

```bash
# Markdown -> KDoc V1 -> 校验
kdoc convert guide.md | kdoc validate -

# Markdown -> KDoc V1 -> 提取标题大纲
kdoc convert guide.md | kdoc extract - --only headings --json

# 校验通过后提取大纲（推荐 CI 用法）
kdoc convert guide.md -o doc.json
kdoc validate doc.json && kdoc extract doc.json --only headings --json

# 使用 stdin 传入 Patch 操作并原子写回文件
echo '[{"op":"insert_after","target_block_id":"p-1","markdown":"新增段落"}]' \
  | kdoc patch doc.json --ops - --in-place --json

# 导出 Typst 源码或 PDF（需要本地安装 typst）
kdoc export doc.json --to typst -o build/typst/
kdoc export doc.json --to pdf -o build/doc.pdf

# .dfpkg 解包 -> 编辑 -> 重打包 -> 校验
kdoc pkg unpack space.dfpkg -o ./unpacked
kdoc pkg pack ./unpacked -o ./repacked.dfpkg
kdoc pkg verify ./repacked.dfpkg --json
```

## CI 集成示例（GitHub Actions）

```yaml
name: Docs Check
on: [push, pull_request]

jobs:
  validate-docs:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install kdoc CLI
        env:
          KDOC_VERSION: "0.1.0"
        run: |
          curl -fsSL -O "https://github.com/jacktea/kdoc/releases/download/v${KDOC_VERSION}/kdoc_${KDOC_VERSION}_linux_amd64.tar.gz"
          curl -fsSL -O "https://github.com/jacktea/kdoc/releases/download/v${KDOC_VERSION}/SHA256SUMS"
          sha256sum -c SHA256SUMS --ignore-missing
          tar -xzf "kdoc_${KDOC_VERSION}_linux_amd64.tar.gz"
          sudo mv kdoc /usr/local/bin/kdoc
      - name: Validate KDoc JSON and Markdown conversions
        run: |
          for f in docs-src/*.json; do
            kdoc validate "$f" --layer formal
          done
          for f in docs-src/*.md; do
            kdoc convert "$f" | kdoc validate -
          done
      - name: Verify native packages
        run: |
          for p in packages/*.dfpkg; do
            kdoc pkg verify "$p" --json
          done
```
