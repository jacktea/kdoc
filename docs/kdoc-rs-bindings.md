# `kdoc-rs` 多端绑定与内嵌 Typst 引擎

本文档记录 Issue #22（M4.3）交付的跨语言绑定、内嵌 Typst 排版引擎、服务端协同会话（`yrs` / `y-sync`）与 Python（PyO3）扩展的架构边界、接口概览及实测指标。

## 定位与边界

不替换已成熟且轻量的纯 TypeScript 同步核心路径（`@jacktea/kdoc-tiptap`、`@jacktea/kdoc-markdown`、`@jacktea/kdoc-renderer`、`@jacktea/kdoc-diff`、`@jacktea/kdoc-editor`、`@jacktea/kdoc-collab`），避免向常规前端引入 WASM 异步初始化、包体膨胀与跨边界序列化开销。六个核心 TS 包保持零改动。

重型离线能力与跨语言运行时通过以下四个独立模块输出：

1. **内嵌 Typst 引擎**（[`crates/kdoc-typst`](../crates/kdoc-typst)，opt-in `embed-compiler` feature）
2. **服务端协同会话**（[`crates/kdoc-yrs`](../crates/kdoc-yrs)，`yrs` + `y-sync`）
3. **拆分懒加载 WASM 包与 Web Worker SDK**（[`crates/kdoc-wasm`](../crates/kdoc-wasm)）
4. **Python PyO3 Wheel**（[`crates/kdoc-py`](../crates/kdoc-py)，`abi3-py39`）

---

## 1. 内嵌 `typst` + `typst-pdf` + `mitex`（`crates/kdoc-typst`）

为管控 Typst `0.x` API 演进风险，编译依赖严格锁死版本并隔离在 opt-in feature（`native-mitex`、`embed-compiler`、`embed-default-fonts`）下，默认 feature 仍仅含 `webp-transcode`：

- `typst = "=0.15.1"` / `typst-layout = "=0.15.1"` / `typst-pdf = "=0.15.1"` / `typst-assets = "=0.15.1"`
- `mitex = "=0.2.4"`

关键能力：

- **内存 `InMemoryWorld`**（[`world.rs`](../crates/kdoc-typst/src/compiler/world.rs)）：直接向 Typst 注入模板、虚拟源码与内存图片字节，彻底消除外部 `typst` CLI `os/exec` 与临时 `--root` 目录。
- **Rust 原生 `mitex` 转译**（[`math.rs`](../crates/kdoc-typst/src/math.rs)、[`mitex_prelude.typ`](../crates/kdoc-typst/src/mitex_prelude.typ)）：在生成阶段调用 `mitex::convert_math` 输出原生 Typst 数学表达式，并通过 `typst_syntax::parse_math` 做诊断校验，移除 `@preview/mitex` 离线包缓存依赖及 Go 侧手工命令白名单。
- **结构化坏块降级**（[`fallback.rs`](../crates/kdoc-typst/src/compiler/fallback.rs)）：直接消费 `typst::diag::SourceDiagnostic`（span + tracepoint）定位出错 **Block** 并执行受控降级，不再正则解析 `stderr`。
- **原生有界线程池与复杂度限制**（[`pool.rs`](../crates/kdoc-typst/src/compiler/pool.rs)、[`mod.rs`](../crates/kdoc-typst/src/compiler/mod.rs)）：`TypstCompilePool` 提供有界工作线程、队列背压（`PoolBusy`）与超时（`CompileTimeout`），`CompileLimits` 限制源码、文档数、每文档 **Block** 数、资源体积、页数与降级轮数，替代子进程 `kill -9`。

### 实测编译耗时

| 运行环境 | 测试内容 | 输出 PDF 大小 | 耗时 |
| --- | --- | --- | --- |
| 原生 Rust（debug，`--all-features`） | 中文（`Hiragino Sans GB.ttc`）+ LaTeX 公式 + 表格 + PNG | 63,209 B | 123.17 ms |
| 浏览器 Chromium Web Worker（`kdoc-typst-wasm`） | 中文 + LaTeX 公式（`\sum`、`\frac`、`pmatrix`）+ PNG（1 页，`usesNativeMitex: true`） | 52,439 B | 82.4–84.7 ms |

---

## 2. 服务端协同会话与 `y-sync` 互操作（`crates/kdoc-yrs`）

[`sync.rs`](../crates/kdoc-yrs/src/sync.rs) 提供 `CollabSession` 封装 `yrs::Doc` 与 `yrs::sync::Message`（`y-websocket` / `y-protocols/sync` v1 二进制帧协议），支撑单进程内完成：

- **双向 `y-sync` 握手与更新同步**：`encode_sync_step1` / `handle_sync_message` 直接与 `@jacktea/kdoc-collab` 交换 `SyncStep1`、`SyncStep2`、`Update` 与 `Awareness` 二进制消息。
- **权威校验与 **Block Permission** 拦截**：所有远端更新在落入权威文档前执行 fail-closed 的 **Authoring Validation** 与 **Block Permission** 检查。
- **规范化快照与实时检索/RAG**：`snapshot_kdoc()`、`extract_index()`（输出 **Document Index**）与 `chunk_document()`。
- **AI Agent / MCP 流式写入**：`apply_block_ops()`（在启用默认 `markdown` feature 时支持 Markdown **Block** 解析），原子应用 **Block Patch** 并返回可直接广播的 `y-sync` `Update` 帧。

回归测试见 [`node_yjs_interop.rs`](../crates/kdoc-yrs/tests/node_yjs_interop.rs)（驱动真实 JS `@jacktea/kdoc-collab` + `y-protocols/sync` 完成双向互操作与权限拦截验证）。

---

## 3. 拆分 WASM 包与 Web Worker SDK（`crates/kdoc-wasm`）

构建脚本：[`scripts/build-kdoc-wasm.mjs`](../scripts/build-kdoc-wasm.mjs)（使用 `wasm-pack` `--profile wasm-release` 构建，并通过工作区 `rolldown` 打包 TS Worker）。

### 包体积与依赖审计报告

数据来源：`crates/kdoc-wasm/dist/size-report.json`（注：当前构建机未安装 `wasm-opt`，故为 `--no-opt` 产物体积；执行 `strip` 后体积一并列出作为参考）。

| 产物 | Raw | Gzip | Brotli | 说明 |
| --- | --- | --- | --- | --- |
| `kdoc_codecs_wasm_bg.wasm` | 4,735,137 B（4.52 MiB） | 1,434,391 B（1.37 MiB） | 1,035,758 B（0.99 MiB） | `strip` 后 Brotli 约 0.81 MiB |
| `kdoc_codecs_wasm.js` | 21,530 B | 3,269 B | 2,931 B | Glue JS |
| `kdoc_typst_wasm_bg.wasm` | 31,439,328 B（29.98 MiB） | 10,057,872 B（9.59 MiB） | 7,423,073 B（7.08 MiB） | `strip` 后 Brotli 约 6.01 MiB；**零内置中文字体** |
| `kdoc_typst_wasm.js` | 13,156 B | 3,279 B | 2,931 B | Glue JS |

依赖审计（`cargo tree -p kdoc-codecs-wasm`）：

- 零 `resvg`、`usvg`、`image` 与 `typst` 依赖（`kdoc-docx` 与 `kdoc-reqif` 均配置 `default-features = false`）。

### 宿主 `ImageRasterizer` 与 `<kdoc-diff>` 直连

- `kdoc-codecs-wasm` 覆盖浏览器离线 **Native Package**（`.dfpkg`）打包/验包、DOCX 导出/解析、Word 往返预检（导出、媒体任务收集、生成 **Round-Trip Snapshot** 与 **Round-Trip Import Report** 并返回供 `<kdoc-diff>` 直接消费的 `kdocDiff` 结构、应用合并决策）、EPUB、ReqIF、Confluence、Notion 与 OpenAPI 导入。
- [`rasterizer.ts`](../crates/kdoc-wasm/ts/rasterizer.ts) 通过浏览器 `OffscreenCanvas` / `createImageBitmap`（SVG 回退 `HTMLImageElement`）执行 SVG 光栅化与图片解码，在 Rust 侧实现 `ImageRasterizer` trait 并生成 `v2:canvas:<16hex>` 感知哈希。
- [`codecsClient.ts`](../crates/kdoc-wasm/ts/codecsClient.ts) 提供 `KdocCodecsClient` 与 `bindRoundtripToKdocDiff`。

### 按需字体加载方案（`CacheStorage` / `OPFS`）

`kdoc-typst-wasm` 禁止打包中文字体（`typst-assets/fonts` 与 CJK 字体均未打入 WASM）。[`fontLoader.ts`](../crates/kdoc-wasm/ts/fontLoader.ts) 实现：

1. `detectRequiredFontGroups(doc)` 扫描 **KDoc Document** 或文本内容，按需返回 `latin` / `math` / `cjk` 字体组，纯英文无公式文档零 CJK 流量。
2. `KdocTypstFontLoader` 按需从 CDN/静态地址拉取 `.ttf` / `.otf` / `.ttc`，支持持久化至 `CacheStorage`（默认）或 `OPFS`（不可用时回退内存），并对并发请求去重。
3. 浏览器 Playwright E2E（[`run-wasm-e2e.mjs`](../crates/kdoc-wasm/e2e/run-wasm-e2e.mjs)）已验证：首次编译仅发起 1 次 HTTP 字体请求（`latin.otf: 1`、`math.otf: 1`、`cjk.ttc: 1`），`CacheStorage` 与 `OPFS` 两种后端在二次创建客户端时均命中本地缓存（`cacheHit: true`），无重复网络拉取。

### 独立 npm 包发布与 Trusted Publishing 配置

两个拆分 WASM 产物已封装为独立可发布 npm 包（不改动 6 个核心 `@jacktea/kdoc-*` SDK 包）：

- `@jacktea/kdoc-codecs-wasm`（[`crates/kdoc-wasm/codecs/package.json`](../crates/kdoc-wasm/codecs/package.json)）
- `@jacktea/kdoc-typst-wasm`（[`crates/kdoc-wasm/typst/package.json`](../crates/kdoc-wasm/typst/package.json)）

```bash
# 本地打包并 dry-run 校验（先执行 pnpm run build:wasm 或自动触发构建）
pnpm run pack:wasm
pnpm run publish:wasm:dry-run

# 首次在 npmjs.com 创建包名（配置 Trusted Publisher 前，可选择先发轻量占位模板）
node scripts/publish-wasm-npm.mjs --bootstrap-placeholder
# 若希望首版直接发本地完整构建：
# node scripts/publish-wasm-npm.mjs --version 0.1.2
```

在 npmjs.com 为两个包完成首次发布后，分别在 Package Settings → **Trusted Publisher** 中绑定：

- Organization / user：`jacktea`
- Repository：`kdoc`
- Workflow filename：`publish-npm.yml`
- Environment：留空

绑定完成后，推送 `v*.*.*` Git tag 即可由 [`.github/workflows/publish-npm.yml`](../.github/workflows/publish-npm.yml) 自动完成 OIDC `--provenance` 发布，并同步将 CLI、SDK、WASM 与多平台 Python wheel 上传至 GitHub Release。

> **Rust crate 消费方式**：暂不发布至 crates.io，外部仓库（如 DocFabric）通过 Cargo Git tag 依赖引入（如 `kdoc-core = { git = "https://github.com/jacktea/kdoc.git", tag = "v0.1.2" }`）。**PyPI 发布**：当前暂缓，Python wheel 随 GitHub Release 分发。

---

## 4. Python 绑定（`crates/kdoc-py`，PyO3 / maturin）

[`crates/kdoc-py`](../crates/kdoc-py) 基于 PyO3（`abi3-py39`，兼容 Python ≥ 3.9）与 `maturin` 构建独立 wheel，精简掉未使用的 `kdoc-importers` / `kdoc-transfer` 与 `image` 解码器后：

- 实测 wheel 产物：`kdoc_rs-0.1.2-cp39-abi3-macosx_14_0_arm64.whl`（**1,871,928 B / 1.79 MiB**）
- 覆盖 API：`validate`、`migrate`、`apply_block_ops`、`parse_markdown`、`render_markdown`、`parse_docx`、`parse_reqif`、`inspect_dfpkg`、`extract_index`、`chunk_document`（支持传入自定义 Python `token_counter` 回调）与 `estimate_tokens`。

### 构建与使用

```bash
# macOS 若 Xcode 27 链接器触发 dyld LINKEDIT 8 字节对齐检查，可显式指定 CommandLineTools：
DEVELOPER_DIR=/Library/Developer/CommandLineTools MACOSX_DEPLOYMENT_TARGET=14.0 \
  uvx maturin build --release -m crates/kdoc-py/Cargo.toml --out crates/kdoc-py/dist

pip install crates/kdoc-py/dist/*.whl
python -m unittest discover -s crates/kdoc-py/tests -v
python crates/kdoc-py/examples/rag_pipeline.py
```

端到端示例 [`rag_pipeline.py`](../crates/kdoc-py/examples/rag_pipeline.py) 演示 Markdown、DOCX 与 ReqIF 的解析、**Authoring Validation**、**Document Index** 提取，以及保留 `block_ids` 与 `heading_path` 溯源锚点的结构感知分块。
