# ADR-0001：许可证策略与对外发布治理决策

- **状态**：已采纳（Accepted）
- **日期**：2026-12-30
- **关联议题**：[jacktea/kdoc#9](https://github.com/jacktea/kdoc/issues/9)（M1.2），关联 [jacktea/kdoc#7](https://github.com/jacktea/kdoc/issues/7)、[jacktea/kdoc#8](https://github.com/jacktea/kdoc/issues/8)

## 背景

`kdoc` 当前以 `AGPL-3.0-only` 许可发布（见根目录 [LICENSE](../../LICENSE)、根 `package.json` 及 5 个 `packages/kdoc-*/package.json`），当前统一版本号为 `0.0.3`。随着项目按 [ROADMAP.md](../../ROADMAP.md) 从 `v0.1` 迈向 `v1.0`，面向外部开源社区与商业 **Host** 集成方推广时，需要明确三项基础治理决策：

1. 是否继续维持 `AGPL-3.0-only`，还是切换为宽松许可或分层双许可；
2. `0.x` → `1.0.0` 期间 **KDoc Document**（KDoc V1 Schema）、**Migration** 契约、TypeScript SDK 与 Go 模块的 SemVer 稳定性承诺、弃用窗口与 Node.js / Go LTS 最低版本策略；
3. 5 个 `@jacktea/kdoc-*` npm 包与 Go 模块 `github.com/jacktea/kdoc` 的多包发版流程、自动化门禁与依赖许可证合规现状。

## 许可证方案评估矩阵

| 维度                   | 方案 A：维持 `AGPL-3.0-only`（已采纳）                                          | 方案 B：核心规范/校验/基础 SDK 切换 `Apache-2.0` 或 `MIT`                                | 方案 C：分层双许可（开源核心 + 商业高级模块）              |
| ---------------------- | ------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| 开源协同与衍生回馈     | 强 Copyleft，通过网络服务向用户提供修改版时亦须开放源代码，保护社区贡献不闭源化 | 无 Copyleft 约束，下游可自由闭源二次开发或托管商业 SaaS                                  | 核心保持开源，高级企业特性走闭源/商业模块                  |
| 商业 **Host** 接入摩擦 | 较高；闭源商业 SaaS 嵌入需评估 AGPL 传染边界或获取商业授权                      | 极低；符合多数企业合规白名单，利于成为行业默认格式                                       | 中等；需清晰划定开源与商业功能边界及协议范围               |
| 商业化与可持续性       | 可通过“AGPL-3.0-only + 独立商业双授权”支持项目长期维护                          | 难以依靠许可证约束商业托管方回馈或付费                                                   | 具备商业变现路径，但当前过早拆分会增加工程与心智负担       |
| 迁移与治理成本         | 零破坏性变更，无需重写仓库 `LICENSE`、包元信息或重新审计全历史贡献者 CLA        | 需获得全部贡献者许可变更同意，并同步改写 `LICENSE`、各 `package.json`、README 及依赖声明 | 需建立 CLA、仓库/目录权限隔离、独立发版与企业支持 SLA 体系 |

## 最终决策

### 1. 许可证决策（方案 2B）：维持 `AGPL-3.0-only` 并预留商业双许可路径

- **维持现有协议**：仓库根目录 [LICENSE](../../LICENSE)、根 `package.json` 以及全部 5 个 `@jacktea/kdoc-*` 包继续保持 `AGPL-3.0-only`；本次决策**不修改** `LICENSE`、任何 `package.json` 的 `license` 字段或版本号（保持 `0.0.3`）。
- **预留商业双许可路径**：对不愿或无法履行 `AGPL-3.0-only` 源码披露义务的商业 **Host** 或 SaaS 集成方，维护者保留在未来单独签订**商业双许可协议**（Commercial License）的权利。
  - 启用对外商业授权前，须补齐两项前提：① 建立外部贡献者许可协议（CLA）机制以保障版权主体完整；② 消除下述传递依赖合规核查中标出的潜在 `AGPL-3.0-only` / 商业分发兼容性风险（尤其是 `elkjs@0.11.1`）。
- **非发布演示应用备注**：`playground/package.json` 为 `"private": true` 的本地交互演示应用（当前版本 `0.0.3`，未声明 `license` 字段），不参与 npm 发布；仓库整体仍受根目录 [LICENSE](../../LICENSE)（`AGPL-3.0-only`）约束。

### 2. SemVer、兼容性与 LTS 支持窗口

#### KDoc V1 Schema 与 API 稳定性承诺

| 阶段                            | KDoc V1 Schema / **Migration** 契约                                                                                                                                                     | Go 模块与 `@jacktea/kdoc-*` 公开 API                                                                                                   |
| ------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `0.x`（当前 `0.0.3` → `0.9.x`） | 保证 **KDoc Document**（KDoc V1 Schema）向后兼容；校验分层（**Structural Validation**、**Integrity Validation**、**Authoring Validation**）与无损 **Migration** 边界保持 Go/TS 双端一致 | 允许在 minor 版本（`0.y.0`）演进或调整公开 API，但须在 Release Notes 中附带迁移说明；patch 版本（`0.y.z`）仅包含缺陷修复与向后兼容改进 |
| `1.0.0` 及以上                  | 严格遵循 SemVer 2.0.0；不破坏既有 V1 持久化文档可读性，跨主版本变更须提供显式 **Migration** 契约                                                                                        | 严格遵循 SemVer 2.0.0；任何破坏性变更（Breaking Change）在主版本移除前**至少保留 1 个 minor 弃用窗口**（严重安全漏洞修复除外）         |

#### 运行时与工具链 LTS 最低支持窗口

为区分仓库当前配置与对外承诺的目标策略，记录如下：

| 运行时  | 目标最低支持版本（政策承诺，由 [#8](https://github.com/jacktea/kdoc/issues/8) 落地） | 当前仓库现状（M1.1 合入后同步）                                                                        |
| ------- | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------ |
| Node.js | `>=20.19.0`（覆盖 Node 20 / 22 / 24 LTS）                                            | 根 `package.json` 及 5 个 SDK 包 `engines.node` 已更新为 `>=20.19.0`，`.node-version` 固定为 `24.12.0` |
| Go      | `go 1.24`（与直接依赖 `golang.org/x/image v0.34.0` 的 `go 1.24.0` 对齐）             | `go.mod` 已更新为 `go 1.24.0`，`.go-version` 固定为 `1.27.5`                                           |

> M1.1（[#8](https://github.com/jacktea/kdoc/issues/8)）已将 `go.mod`、`engines.node` 与跨平台 CI 矩阵同步对齐至上述最低支持版本策略。

### 3. 多包 Lockstep 发版治理（方案 3A）

- **统一版本号（Lockstep）**：5 个 `@jacktea/kdoc-*` npm 包（`kdoc-markdown`、`kdoc-tiptap`、`kdoc-renderer`、`kdoc-diff`、`kdoc-editor`）、根 `package.json` 与 Go 模块 Git tag（`v*.*.*`）保持严格统一版本；当前版本保持 `0.0.3`，不在本次提前 bump 到 `0.1.0`。
- **暂不引入 Changesets**：继续采用现有轻量发布脚本与工作流，降低发版工具链维护成本；仅当未来各包出现显著分离的发布节奏时再重新评估。
- **标准发版流程**：
  1. 维护者将根与全部 5 个 SDK `package.json` 同步至目标版本（`vX.Y.Z`），提交并推送匹配 `v*.*.*` 的 Git tag（Go 生态消费者直接按该 tag 拉取 `github.com/jacktea/kdoc@vX.Y.Z`）。
  2. GitHub Actions 工作流 [.github/workflows/publish-npm.yml](../../.github/workflows/publish-npm.yml) 触发 `verify` 作业执行 `pnpm verify`（构建、Lint、Go `vet`/测试、TS 测试、跨语言契约矩阵、打包冒烟）。
  3. 校验通过后进入 `publish` 作业，调用 [scripts/publish-sdk.mjs](../../scripts/publish-sdk.mjs)（内部复用 `scripts/pack-sdk.mjs`）：
     - 将包内 `workspace:*` 替换为精确 SemVer 版本号；
     - 按严格依赖拓扑顺序（`kdoc-markdown` → `kdoc-tiptap` → `kdoc-renderer` → `kdoc-diff` → `kdoc-editor`）发布至 `https://registry.npmjs.org`；
     - 具备幂等防重保护（已存在同版本则跳过）；
     - 预发布版本自动推导 dist-tag（首个纯字母段小写或回退 `next`），正式版使用 `latest`；
     - 正式发布启用 `--provenance`（依赖 `id-token: write`）。
  4. Tag 触发的正式发布自动创建或更新 GitHub Release（`gh release create --generate-notes` / `gh release upload --clobber`），附带离线资产：`dist/sdk/*.tgz`、`dist/sdk/manifest.json`、`dist/sdk/kdoc-schema.json`。
  5. 也支持 `workflow_dispatch` 手动指定 `version` 与 `dry_run` 进行预演发布。
- **自动化不变量守卫**：扩展 [scripts/check-sdk-boundaries.mjs](../../scripts/check-sdk-boundaries.mjs)（已接入 `pnpm run lint` 与 CI），强制校验根 `package.json` 及全部 5 个 `packages/kdoc-*/package.json` 的 `version` 完全一致且 `license === "AGPL-3.0-only"`；由 `scripts/check-sdk-boundaries.test.mjs` 提供回归单测。

## 依赖许可证合规核查清单

核查方法：基于当前工作区实际安装的依赖，执行 `go list -m -json all`、`go list -deps ./...`、检查 `go.sum` 及本地 Go module cache 内的 `LICENSE`/`NOTICE` 文件，并读取根与 5 个 SDK `package.json` 对应的 `node_modules` 及 `node_modules/.pnpm` 中全部 187 个 npm 包元数据与许可证正文。

### 一、Go 模块依赖（`go.mod` 与 `go list -m all`）

| 模块                         | 版本                                 | 依赖类型           | 实际构建图 / `go.sum`                       | 许可证（SPDX / 实测）                                    | 与 `AGPL-3.0-only` 兼容性               |
| ---------------------------- | ------------------------------------ | ------------------ | ------------------------------------------- | -------------------------------------------------------- | --------------------------------------- |
| `github.com/srwiley/oksvg`   | `v0.0.0-20221011165216-be6e8873101c` | 直接依赖           | 是                                          | `BSD-3-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `github.com/srwiley/rasterx` | `v0.0.0-20210519020934-456a8d69b780` | 直接依赖           | 是                                          | `BSD-3-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `github.com/yuin/goldmark`   | `v1.7.8`                             | 直接依赖           | 是                                          | `MIT`（本地 `LICENSE` 已核查）                           | 兼容                                    |
| `golang.org/x/image`         | `v0.34.0`                            | 直接依赖           | 是                                          | `BSD-3-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `gopkg.in/yaml.v3`           | `v3.0.1`                             | 直接依赖           | 是                                          | `MIT AND Apache-2.0`（本地 `LICENSE` + `NOTICE` 已核查） | 兼容                                    |
| `golang.org/x/net`           | `v0.48.0`                            | 间接依赖           | 是                                          | `BSD-3-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `golang.org/x/text`          | `v0.32.0`                            | 间接依赖           | 是                                          | `BSD-3-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `gopkg.in/check.v1`          | `v0.0.0-20161208181325-20d25e280405` | 间接依赖           | 仅 `go.sum`（未进入 `go list -deps ./...`） | `BSD-2-Clause`（本地 `LICENSE` 已核查）                  | 兼容                                    |
| `golang.org/x/crypto`        | `v0.46.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |
| `golang.org/x/mod`           | `v0.30.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |
| `golang.org/x/sync`          | `v0.19.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |
| `golang.org/x/sys`           | `v0.39.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |
| `golang.org/x/term`          | `v0.38.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |
| `golang.org/x/tools`         | `v0.39.0`                            | 间接依赖（图裁剪） | 否（不在 `go.sum` 与 `go list -deps`）      | 待核查（本地缓存未下载）                                 | 待核查（官方仓库通常为 `BSD-3-Clause`） |

### 二、npm 直接运行时依赖、Peer 依赖与开发依赖

| 工作区包                        | 分类                       | 依赖包（实装版本）                                                                                                                                                                                     | `license` 字段       | 兼容性                                                   |
| ------------------------------- | -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------- | -------------------------------------------------------- |
| `@jacktea/kdoc-workspace`（根） | `devDependencies`          | `@types/node` (`24.19.2`), `@vitejs/plugin-react` (`6.3.0`), `ajv` (`8.17.1`), `prettier` (`3.10.1`), `react` (`19.3.1`), `react-dom` (`19.3.1`), `vite` (`8.3.8`)                                     | `MIT`                | 兼容（仅开发期）                                         |
| `@jacktea/kdoc-workspace`（根） | `devDependencies`          | `typescript` (`5.9.3`)                                                                                                                                                                                 | `Apache-2.0`         | 兼容（仅开发期）                                         |
| `@jacktea/kdoc-markdown`        | `dependencies`             | `markdown-it` (`15.2.2`, 声明 `^15.2.2`)                                                                                                                                                               | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-markdown`        | `dependencies`             | `yaml` (`2.9.1`, 声明 `^2.9.1`)                                                                                                                                                                        | `ISC`                | 兼容                                                     |
| `@jacktea/kdoc-markdown`        | `devDependencies`          | `@types/node` (`24.19.2`), `prettier` (`3.10.1`), `typescript` (`5.9.3`)                                                                                                                               | `MIT` / `Apache-2.0` | 兼容（仅开发期）                                         |
| `@jacktea/kdoc-tiptap`          | 全部                       | 无外部依赖                                                                                                                                                                                             | —                    | —                                                        |
| `@jacktea/kdoc-renderer`        | `dependencies`             | `@jacktea/kdoc-markdown` (`workspace:*`)                                                                                                                                                               | `AGPL-3.0-only`      | 内部包                                                   |
| `@jacktea/kdoc-renderer`        | `dependencies`             | `beautiful-mermaid` (`1.1.3`)                                                                                                                                                                          | `MIT`                | 直接许可兼容；**但其传递依赖 `elkjs@0.11.1` 见下节风险** |
| `@jacktea/kdoc-renderer`        | `dependencies`             | `katex` (`0.19.4`, 声明 `^0.19.1`)                                                                                                                                                                     | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-renderer`        | `peerDependencies`（可选） | `mermaid`（声明 `>=11 <13`，原核查基线 `12.4.0`）                                                                                                                                                      | `MIT`                | 直接许可兼容；传递依赖见下节                             |
| `@jacktea/kdoc-renderer`        | `dependencies`             | `prismjs` (`1.30.0`)                                                                                                                                                                                   | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-renderer`        | `devDependencies`          | `@types/katex` (`0.16.8`), `happy-dom` (`21.0.4`)                                                                                                                                                      | `MIT`                | 兼容（仅开发期）                                         |
| `@jacktea/kdoc-diff`            | `dependencies`             | `@jacktea/kdoc-markdown`, `@jacktea/kdoc-renderer`, `@jacktea/kdoc-tiptap` (`workspace:*`)                                                                                                             | `AGPL-3.0-only`      | 内部包                                                   |
| `@jacktea/kdoc-diff`            | `peerDependencies`（可选） | `react` (`>=18.2.0 <20`, 实装 `19.3.1`), `react-dom` (`>=18.2.0 <20`, 实装 `19.3.1`)                                                                                                                   | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-diff`            | `devDependencies`          | `@types/node` (`24.19.2`), `@types/react` (`19.3.0`), `@types/react-dom` (`19.3.0`), `happy-dom` (`21.0.4`), `prettier` (`3.10.1`), `react` (`19.3.1`), `react-dom` (`19.3.1`), `typescript` (`5.9.3`) | `MIT` / `Apache-2.0` | 兼容（仅开发期）                                         |
| `@jacktea/kdoc-editor`          | `dependencies`             | `@jacktea/kdoc-diff`, `@jacktea/kdoc-renderer`, `@jacktea/kdoc-tiptap` (`workspace:*`)                                                                                                                 | `AGPL-3.0-only`      | 内部包                                                   |
| `@jacktea/kdoc-editor`          | `dependencies`             | `@tiptap/core` (`3.34.0`), `@tiptap/pm` (`3.34.0`), `@tiptap/react` (`3.34.0`)                                                                                                                         | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-editor`          | `peerDependencies`         | `react` (`>=18.2.0 <20`, 实装 `19.3.1`), `react-dom` (`>=18.2.0 <20`, 实装 `19.3.1`)                                                                                                                   | `MIT`                | 兼容                                                     |
| `@jacktea/kdoc-editor`          | `devDependencies`          | `@types/node` (`24.19.2`), `@types/react` (`19.3.0`), `@types/react-dom` (`19.3.0`), `happy-dom` (`21.0.4`), `prettier` (`3.10.1`), `react` (`19.3.1`), `react-dom` (`19.3.1`), `typescript` (`5.9.3`) | `MIT` / `Apache-2.0` | 兼容（仅开发期）                                         |

### 三、npm 传递依赖全量扫描与风险项

`node_modules/.pnpm` 全量 187 个包许可证分布：`MIT`（129）、`ISC`（34）、`Apache-2.0`（8）、`BSD-3-Clause`（8）、`MPL-2.0`（2）、`(MPL-2.0 OR Apache-2.0)`（1）、`EPL-2.0`（1）、`EPL-2.0 OR GPL-3.0-or-later`（1）、`BSD-2-Clause`（1）、`Unlicense`（1）、缺失 `package.json` `license` 字段（1）。

重点关注项：

| 传递依赖                                                   | 引入路径                                                                                 | 许可证（实测）                                           | 评估与后续动作                                                                                                                                                                                                                             |
| ---------------------------------------------------------- | ---------------------------------------------------------------------------------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `elkjs@0.11.1`                                             | `@jacktea/kdoc-renderer` → `beautiful-mermaid@1.1.3`（运行时 `dependencies`）            | `EPL-2.0`                                                | **潜在不兼容风险**：纯 `EPL-2.0`（无 GPL Secondary License）通常被 FSF 视为与 `GPL-3.0` / `AGPL-3.0` 不兼容。须在后续依赖治理（可结合 [#8](https://github.com/jacktea/kdoc/issues/8)）评估升级/覆盖至 `elkjs@0.12.2+` 或替换为兼容替代方案 |
| `elkjs@0.12.2`                                             | `@jacktea/kdoc-renderer` → `mermaid@12.4.0`（已移至可选 `peerDependencies`: `>=11 <13`） | `EPL-2.0 OR GPL-3.0-or-later`                            | 选用 `GPL-3.0-or-later` 分支可依据 `AGPL-3.0` §13 组合分发；`mermaid` 已移为可选 `peerDependencies`（默认不随包安装），若宿主自行安装或开展商业双授权，需同步确认法务口径与 GPL 告知义务                                                   |
| `khroma@2.1.0`                                             | `@jacktea/kdoc-renderer` → `mermaid@12.4.0`（运行时 `dependencies`）                     | `package.json` 缺失字段；包内 `license` 文件实测为 `MIT` | 兼容；保留版权声明                                                                                                                                                                                                                         |
| `dompurify@3.5.2`                                          | `@jacktea/kdoc-renderer` → `mermaid@12.4.0`（运行时 `dependencies`）                     | `(MPL-2.0 OR Apache-2.0)`                                | 兼容（可选用 `Apache-2.0` 分支）                                                                                                                                                                                                           |
| `lightningcss@1.33.0` / `lightningcss-darwin-arm64@1.33.0` | 根工作区与 `playground` → `vite@8.3.8`（`devDependencies`）                              | `MPL-2.0`                                                | 仅构建/开发期依赖，不随发布 SDK tarball 分发，兼容                                                                                                                                                                                         |

## 后果与后续动作

1. **当前合入效果**：确立单一、可引用的许可证与发布治理基线；`pnpm run lint` 与 CI 自动阻断任何 SDK 包的版本漂移或 `license` 偏离 `AGPL-3.0-only`。
2. **后续跟进（不在本 ADR 本次改动范围内）**：
   - **M1.1（[#8](https://github.com/jacktea/kdoc/issues/8)）**：已落地 Node `>=20.19.0` / Go `1.24.0` 最低支持版本、跨平台 LTS CI 矩阵，以及将 `mermaid` 调整为可选 `peerDependencies`（`>=11 <13`）；`elkjs@0.11.1`（`EPL-2.0`）兼容性整改继续跟进。
   - **未来商业双许可启用前**：补齐 CLA 流程、法务复核 `elkjs` / `AGPL-3.0` §13 组合条款，并在正式使用前补充 `NOTICE` / 第三方许可证汇总。

## 合规补充（M3.4：新增可选协同包 `@jacktea/kdoc-collab`）

自 M3.4（[#19](https://github.com/jacktea/kdoc/issues/19)）起，工作区在原有 5 个核心 SDK 包之外新增第 6 个可选独立包 `@jacktea/kdoc-collab`（接入说明见 [docs/collaboration.md](../collaboration.md)），并纳入 `scripts/check-sdk-boundaries.mjs`、`scripts/check-sdk-size.mjs`、`scripts/pack-sdk.mjs` 与 `scripts/publish-sdk.mjs` 的 lockstep 治理范围：

- **包元信息**：`@jacktea/kdoc-collab`，`license: "AGPL-3.0-only"`，lockstep 版本 `0.0.3`，`engines.node: ">=20.19.0"`，发布拓扑顺序为 `kdoc-markdown` → `kdoc-tiptap` → `kdoc-renderer` → `kdoc-diff` → `kdoc-editor` → `kdoc-collab`。
- **新增外部依赖许可核查（实测自 `node_modules/.pnpm`）**：

| 工作区包               | 分类                                                   | 依赖包（实装版本）                                             | `license` 字段  | 兼容性 |
| ---------------------- | ------------------------------------------------------ | -------------------------------------------------------------- | --------------- | ------ |
| `@jacktea/kdoc-collab` | `dependencies`                                         | `@jacktea/kdoc-editor`, `@jacktea/kdoc-tiptap` (`workspace:*`) | `AGPL-3.0-only` | 内部包 |
| `@jacktea/kdoc-collab` | `dependencies`                                         | `y-prosemirror` (`1.3.7`)                                      | `MIT`           | 兼容   |
| `@jacktea/kdoc-collab` | `peerDependencies` / `devDependencies`                 | `yjs`（声明 `^13.5.38`，实装 `13.6.33`）                       | `MIT`           | 兼容   |
| `@jacktea/kdoc-collab` | `peerDependencies` / `devDependencies`                 | `y-protocols`（声明 `^1.0.1`，实装 `1.0.7`）                   | `MIT`           | 兼容   |
| `@jacktea/kdoc-collab` | 传递依赖（经 `yjs` / `y-protocols` / `y-prosemirror`） | `lib0` (`0.2.121`)                                             | `MIT`           | 兼容   |

## 合规补充（M4.2–M4.3：`kdoc-rs` Rust 内核、WASM npm 包与 Python 绑定）

自 M4.2–M4.3（[#21](https://github.com/jacktea/kdoc/issues/21)、[#22](https://github.com/jacktea/kdoc/issues/22)）起，仓库新增 `kdoc-rs` Rust Workspace（12 个成员 crate）、独立排除的 Python PyO3 绑定（`crates/kdoc-py`）以及两个独立的懒加载 WASM npm 包（`@jacktea/kdoc-codecs-wasm`、`@jacktea/kdoc-typst-wasm`），并与 6 个核心 `@jacktea/kdoc-*` SDK 包保持严格 lockstep 版本（当前 `0.1.2`）与 `AGPL-3.0-only` 许可证：

- **自动化守卫扩展**：`scripts/check-sdk-boundaries.mjs` 已同步校验 `Cargo.toml`（`[workspace.package]`）、`crates/kdoc-py/Cargo.toml`（`[package]`）、`crates/kdoc-py/pyproject.toml`（`[project]`）及 `crates/kdoc-wasm/{codecs,typst}/package.json` 的 `version` 与 `AGPL-3.0-only` 一致性。
- **发布渠道 governance**：
  - **6 个核心 `@jacktea/kdoc-*` SDK 包 + 2 个独立 WASM npm 包（`@jacktea/kdoc-codecs-wasm`、`@jacktea/kdoc-typst-wasm`）**：统一通过 `.github/workflows/publish-npm.yml` 以 npm Trusted Publishing（OIDC + `--provenance`）发布至 npmjs.org；
  - **Go CLI（6 平台）、Python wheels（`abi3-py39`：Linux x86_64/aarch64、macOS arm64、Windows x64）、SDK/WASM tarball 与校验和**：随 `v*.*.*` Git tag 附带至 GitHub Release；
  - **Rust crates**：暂不发布至 crates.io，外部仓库（如 DocFabric）通过 Cargo Git tag 依赖消费；
  - **PyPI**：当前暂缓接入，后续按需补充 Trusted Publishing。

### 新增 Rust / PyO3 直接依赖许可证核查（实测自 `cargo metadata --locked`）

| 依赖 crate | 实装版本 | SPDX 许可证 | 消费 crate | 兼容性 |
| --- | --- | --- | --- | --- |
| `html-escape` | `0.2.15` | `MIT` | `kdoc-importers`, `kdoc-markdown` | 兼容 |
| `image` | `0.25.10` | `MIT OR Apache-2.0` | `kdoc-transfer`（仅可选 `raster-image` feature；`kdoc-codecs-wasm` 与 `kdoc-py` 均未引入） | 兼容 |
| `imagesize` | `0.14.0` / `0.15.0` | `MIT` | `kdoc-docx`, `kdoc-reqif`, `kdoc-transfer`, `kdoc-typst` | 兼容 |
| `js-sys` | `0.3.109` | `MIT OR Apache-2.0` | `kdoc-typst-wasm` | 兼容 |
| `mitex` | `0.2.4` | `Apache-2.0` | `kdoc-typst`（opt-in `native-mitex` / `embed-compiler`） | 兼容 |
| `percent-encoding` | `2.3.2` | `MIT OR Apache-2.0` | `kdoc-docx`, `kdoc-epub`, `kdoc-importers`, `kdoc-markdown`, `kdoc-transfer`, `kdoc-typst` | 兼容 |
| `pulldown-cmark` | `0.13.6` | `MIT` | `kdoc-markdown` | 兼容 |
| `pyo3` | `0.25.1` | `MIT OR Apache-2.0` | `kdoc-py` | 兼容 |
| `quick-xml` | `0.38.4` / `0.41.0` / `0.43.0` | `MIT` | `kdoc-docx`, `kdoc-importers`, `kdoc-reqif`, `kdoc-transfer` | 兼容 |
| `regex` | `1.13.2` | `MIT OR Apache-2.0` | `kdoc-core`, `kdoc-docx`, `kdoc-importers`, `kdoc-markdown`, `kdoc-pkg`, `kdoc-transfer`, `kdoc-typst` | 兼容 |
| `serde` | `1.0.230` | `MIT OR Apache-2.0` | 工作区核心 crate、`kdoc-py` | 兼容 |
| `serde_json` | `1.0.158` | `MIT OR Apache-2.0` | 工作区核心 crate、`kdoc-py` | 兼容 |
| `sha2` | `0.10.9` | `MIT OR Apache-2.0` | `kdoc-codecs-wasm`, `kdoc-docx`, `kdoc-importers`, `kdoc-markdown`, `kdoc-pkg`, `kdoc-reqif`, `kdoc-transfer` | 兼容 |
| `typst` / `typst-assets` / `typst-layout` / `typst-pdf` | `0.15.1` | `Apache-2.0` | `kdoc-typst`（opt-in `embed-compiler`；未开启 `embed-default-fonts`） | 兼容 |
| `wasm-bindgen` | `0.2.132` | `MIT OR Apache-2.0` | `kdoc-codecs-wasm`, `kdoc-typst-wasm` | 兼容 |
| `yaml-rust2` | `0.13.2` | `MIT OR Apache-2.0` | `kdoc-importers`, `kdoc-markdown`, `kdoc-typst` | 兼容 |
| `yrs` | `0.26.0` | `MIT` | `kdoc-yrs` | 兼容 |
| `zip` | `7.4.0` | `MIT` | `kdoc-docx`, `kdoc-epub`, `kdoc-importers`, `kdoc-markdown`, `kdoc-pkg`, `kdoc-reqif`, `kdoc-transfer` | 兼容 |
