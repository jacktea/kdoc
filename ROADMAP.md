# kdoc 产品演进路线图（v0.1 → v1.0）

本文档记录 `kdoc` 从 `v0.0.3` 迈向 `v1.0` 的统一演进路线图，覆盖工程底座加固、双端能力对称、AI-Native 文档内核、企业级审阅与实时协同、生态互操作以及 `kdoc-rs` 跨语言统一内核。

GitHub 跟踪总纲：[jacktea/kdoc#7](https://github.com/jacktea/kdoc/issues/7)

> **当前进度（2027-01）**：M1–M4 全部工程子项（`#8`–`#21` 已关闭，`#22` 实现与 CI/发布工作流已就绪）已完成开发与验证；当前仓库 lockstep 版本为 `0.1.2`。

## 当前基线

- **发布版本**：`v0.0.3`（纯 Go `CGO_ENABLED=0` 文档内核与多格式编解码 + 5 个 `@jacktea/kdoc-*` 自包含 TypeScript/React SDK 包）
- **核心契约**：KDoc V1 封闭 JSON Schema（157 条校验夹具 + 23 条迁移夹具）与 `.dfpkg` 包契约（48 条夹具），Go/TS 双端逐字节一致
- **性能基线**：[PR #6](https://github.com/jacktea/kdoc/pull/6) 已完成 Go 核心校验、转换与容器热点优化，并建立 8 个外部测试包共 34 项公开 API Benchmark 基线（`kdoc` 校验提速 ~100×–204×、`pkgschema` ~133×、`nativepkg` ~51×–60×、`markdown` ~23×–28×）

## 路径排序原则

路线图按 **「价值密度 × 依赖解锁能力 × 风险前置」** 排序推进：

1. **先打通基础对称与零代码入口（M1）**：TS 侧 `markdownToKdoc` / `ApplyBlockOps` / `ExtractIndex` 与统一 `kdoc` CLI 同时解锁 AI/MCP、3-Way Merge、文档站与 `kdoc-rs` 契约对拍；同时提前治理 LTS 版本、跨平台 CI、依赖瘦身与许可证决策。
2. **再构建最具差异化的护城河（M2）**：依托稳定 `blockId` + 封闭 Schema + 原子 Patch 推出官方 MCP Server 与结构感知 RAG 分块，落地前端 3-Way Merge 与 AI 多块行内审阅模式，并并行补齐编辑器高频体验短板。
3. **先建真实浏览器安全网，再动核心架构（M3）**：在 Playwright E2E 兜底下拆解 `KdocEditor.tsx`（6,000+ 行）与 `extensions.ts`（4,000+ 行），抽象受控扩展注入接口后接入 Yjs/CRDT 实时协同。
4. **以“单一核心多端输出”推进生态与 `kdoc-rs`（M4）**：在契约稳定且有 Go 性能基线对照的前提下推进 Schema 增量演进与 `kdoc-rs`，最终释放 WASM、Python（PyO3）与内嵌 Typst 杠杆。

## 依赖与里程碑演进图

```mermaid
flowchart LR
  subgraph M1["M1: v0.1 地基加固与统一 CLI"]
    M11["M1.1 #8 工程底座与瘦身"]
    M12["M1.2 #9 许可与发布治理"]
    M13["M1.3 #10 TS 双端对称核心"]
    M14["M1.4 #11 统一 kdoc CLI"]
  end

  subgraph M2["M2: v0.2-v0.3 AI-Native 与审阅"]
    M21["M2.1 #12 MCP 与 RAG 分块"]
    M22["M2.2 #13 前端 3-Way Merge"]
    M23["M2.3 #14 AI 多块行内审阅"]
    M24["M2.4 #15 编辑器高频补盲"]
  end

  subgraph M3["M3: v0.4-v0.6 质量网与协同"]
    M31["M3.1 #16 Playwright E2E"]
    M32["M3.2 #17 在线文档站与沙盒"]
    M33["M3.3 #18 编辑器模块化重构"]
    M34["M3.4 #19 Yjs 实时协同"]
  end

  subgraph M4["M4: v0.7-v1.0 生态与 kdoc-rs"]
    M41["M4.1 #20 Schema 演进与互操作"]
    M42["M4.2 #21 kdoc-rs 核心引擎"]
    M43["M4.3 #22 WASM / Python / Typst"]
  end

  M13 --> M21
  M14 --> M21
  M13 --> M22
  M22 --> M23
  M11 --> M31
  M24 --> M31
  M14 --> M32
  M22 --> M32
  M23 --> M33
  M24 --> M33
  M31 --> M33
  M33 --> M34
  M13 --> M41
  M13 --> M42
  M14 --> M42
  M42 --> M43
```

## 里程碑与任务清单

### M1: v0.1 地基加固、双端对称与统一 CLI

目标：降低宿主集成摩擦，补齐 TS 侧核心对称能力，发布统一单二进制 `kdoc` CLI。

| 编号 | 任务                                                                                   | Issue                                            | 前置依赖 | 关键代码落点                                                                                                                                          | 验收焦点                                                                                  |
| ---- | -------------------------------------------------------------------------------------- | ------------------------------------------------ | -------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------- |
| M1.1 | 工程底座加固：放宽 LTS 版本矩阵、跨平台 CI、性能防退化门禁与 `mermaid` 依赖瘦身        | [#8](https://github.com/jacktea/kdoc/issues/8)   | 无       | `package.json`、`go.mod`、`.github/workflows/ci.yml`、`packages/kdoc-renderer/`                                                                       | Node 20/22/24 与 Go 最低版本跨平台 CI、Benchmark/体积门禁、可选 `mermaid` 正常降级        |
| M1.2 | 许可证与对外发布治理决策（AGPL-3.0 评估、SemVer 与 LTS 兼容策略）                      | [#9](https://github.com/jacktea/kdoc/issues/9)   | 无       | `LICENSE`、`package.json`、`packages/*/package.json`、`docs/adr/`                                                                                     | 决策 ADR 合入，明确许可定位、SemVer 承诺与发版治理                                        |
| M1.3 | TS 侧双端对称核心补齐：正式 `markdownToKdoc` 解析器、`ApplyBlockOps` 与 `ExtractIndex` | [#10](https://github.com/jacktea/kdoc/issues/10) | 无       | `packages/kdoc-markdown/`、`packages/kdoc-tiptap/`、`packages/kdoc-editor/src/core/markdownPaste.ts`、`packages/kdoc-diff/src/core/inputNormalize.ts` | 新增 Go/TS 跨语言契约矩阵并通过 `pnpm test:contracts`；Diff 支持 `format: "markdown"`     |
| M1.4 | 面向终端用户的统一 `kdoc` CLI 工具（`cmd/kdoc`）                                       | [#11](https://github.com/jacktea/kdoc/issues/11) | 无       | `cmd/kdoc/`、`kdoc/`、`transfer/*`、release workflow                                                                                                  | 单二进制覆盖 validate/migrate/extract/patch/convert/export/diff/pkg，支持 `--json` 与管道 |

### M2: v0.2-v0.3 AI-Native 文档内核与语义审阅

目标：推出官方 MCP Server 与结构感知 RAG 分块，落地前端 3-Way Merge、AI 多块行内审阅与编辑器高频能力补盲。

| 编号 | 任务                                                                      | Issue                                            | 前置依赖 | 关键代码落点                                                                                               | 验收焦点                                                                                     |
| ---- | ------------------------------------------------------------------------- | ------------------------------------------------ | -------- | ---------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| M2.1 | 官方 `kdoc-mcp` Server 与结构感知 RAG 分块器                              | [#12](https://github.com/jacktea/kdoc/issues/12) | #10, #11 | `cmd/kdoc/`、`kdoc/extract.go`、`kdoc/patch.go` 及 TS 对等模块                                             | MCP 端到端闭环（读大纲/局部读/原子 Patch/自愈重试/Diff）；RAG 分块不截断结构块且保留溯源锚点 |
| M2.2 | `@jacktea/kdoc-diff` 升级支持三方语义合并（3-Way Merge）                  | [#13](https://github.com/jacktea/kdoc/issues/13) | #10      | `packages/kdoc-diff/src/core/merge.ts`、`diff.ts`、`KdocDiffView.tsx`、`vanilla/`、`web-component/`        | 对齐 `transfer/reqif/diff.go` 三方语义，支持自动合并、冲突步进、只读保护与 KDoc 校验         |
| M2.3 | 编辑器内 AI 多块行内审阅模式（Suggestion / Track Changes）                | [#14](https://github.com/jacktea/kdoc/issues/14) | #13      | `packages/kdoc-editor/src/core/aiAuthoring.ts`、`blockPermission.ts`、`AiAuthoringPanel.tsx`               | 纯视图装饰层不污染 KDoc/撤销栈；支持逐块/全部 Accept & Reject 与只读权限拦截                 |
| M2.4 | 编辑器高频体验补盲：权限感知查找替换、打印样式、批注线程闭环与移动端/A11y | [#15](https://github.com/jacktea/kdoc/issues/15) | 无       | `packages/kdoc-editor/src/core/annotationHighlight.ts`、`styles/`、`packages/kdoc-renderer/src/styles.css` | 查找替换跳过只读块、`@media print` 无 chrome 残留、批注线程状态机与 ARIA/键盘可达            |

### M3: v0.4-v0.6 质量网、开发者生态与实时协同

目标：建立 Playwright 真实浏览器 E2E 测试网与在线交互文档站，完成编辑器模块化重构并接入 Yjs/CRDT 实时协同。

| 编号 | 任务                                        | Issue                                            | 前置依赖      | 关键代码落点                                                                                            | 验收焦点                                                                                     |
| ---- | ------------------------------------------- | ------------------------------------------------ | ------------- | ------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| M3.1 | 真实浏览器 E2E 测试套件（Playwright）       | [#16](https://github.com/jacktea/kdoc/issues/16) | #8, #15       | `e2e/`、`.github/workflows/ci.yml`、`playground/`                                                       | 覆盖中文 IME、拖拽、剪贴板、表格调整、Shadow DOM 焦点、查找替换与 Diff 合并                  |
| M3.2 | 官方交互式文档站与全功能在线 Playground     | [#17](https://github.com/jacktea/kdoc/issues/17) | #11, #13      | `playground/`、`docs/`、Pages 部署 workflow                                                             | 在线体验 KDoc JSON 校验、2-Way/3-Way Diff、块权限调试、自定义块实验室与 CLI/MCP 指南         |
| M3.3 | `@jacktea/kdoc-editor` 模块化重构与框架解耦 | [#18](https://github.com/jacktea/kdoc/issues/18) | #14, #15, #16 | `packages/kdoc-editor/src/react/KdocEditor.tsx`、`src/core/extensions.ts`、`vanilla/`、`web-component/` | 拆解超大文件并抽象外部插件注入契约；评估/落地 Vanilla 与 Web Component 去 React 硬依赖       |
| M3.4 | 实时协同编辑适配层（CRDT / Yjs 官方插件）   | [#19](https://github.com/jacktea/kdoc/issues/19) | #18           | 可选 `@jacktea/kdoc-collab` 或协同子路径                                                                | 并发拆块/粘贴下 `blockId` 确定性自愈、嵌套深度与权限守卫、Awareness 光标；零侵入非协同包体积 |

### M4: v0.7-v1.0 生态互操作与 `kdoc-rs` 跨语言统一内核

目标：推进 KDoc Schema 增量演进与生态互操作，实现 `kdoc-rs` Rust 核心及 WASM / Python PyO3 / 内嵌 Typst 多端输出。

| 编号 | 任务                                                                       | Issue                                            | 前置依赖 | 关键代码落点                                                | 验收焦点                                                                               |
| ---- | -------------------------------------------------------------------------- | ------------------------------------------------ | -------- | ----------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| M4.1 | KDoc Schema 增量演进提案（V1.x / V2）与生态互操作增强                      | [#20](https://github.com/jacktea/kdoc/issues/20) | #10      | `schema/kdoc/`、`docs/adr/`、`transfer/typst/`、`transfer/` | Schema 演进 ADR 与双端一致夹具；可定制 Typst 模板与至少一个新增生态导入器              |
| M4.2 | `kdoc-rs` 核心引擎：Rust 实现 KDoc 校验、迁移、Patch、Extract 与核心 Codec | [#21](https://github.com/jacktea/kdoc/issues/21) | #10, #11 | 新增 Rust workspace（如 `crates/kdoc-core/`）               | 共享契约矩阵与 Go/TS 100% 一致；输出与 PR #6 Go 基线的同机性能对比报告                 |
| M4.3 | `kdoc-rs` 多端绑定输出：WASM、Python（PyO3）与内嵌 Typst 引擎              | [#22](https://github.com/jacktea/kdoc/issues/22) | #21      | `crates/`（`kdoc-wasm`、`kdoc-py`、Typst 原型）             | WASM 契约通过与体积对比、Python wheel 跑通解析与 RAG 分块、内嵌 `typst` crate 评估原型 |

## 推进节奏与无阻塞前沿（Frontier）查询

当前可直接启动（无前置阻塞）的任务为：**M1.1 (#8)**、**M1.2 (#9，需维护者决策)**、**M1.3 (#10)**、**M1.4 (#11)** 与可并行推进的 **M2.4 (#15)**。

建议首棒优先启动 **M1.3 (#10)**（解锁下游最多：M2.1、M2.2、M4.1、M4.2）或 **M1.4 (#11)**（最快形成终端用户可见产出并解锁 M2.1、M3.2、M4.2）。

随时可通过以下命令查询总纲下当前可立即认领的无阻塞（Frontier）任务：

```bash
gh api --paginate repos/jacktea/kdoc/issues/7/sub_issues \
  --jq '.[] | select(.state == "open" and (.assignees | length) == 0 and .issue_dependencies_summary.blocked_by == 0) | "#\(.number) \(.title)"'
```

> 仓库 Issues 与依赖约定见 [docs/agents/issue-tracker.md](./docs/agents/issue-tracker.md)。
