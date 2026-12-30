# 交互式文档站与在线 Playground 部署指南

`playground/` 是纯静态、零后端的 React + Vite 应用，整合了全部 6 个 `@jacktea/kdoc-*` TypeScript SDK 包的在线演示沙盒与结构化文档站。所有 CSS 与 KaTeX `.woff2` 字体均随构建产物打包至 `playground/dist/assets/`，不依赖外部 CDN 或 Tailwind CSS，可直接部署至 GitHub Pages 或任意静态托管平台。

## 内置沙盒与路由

使用 Hash 路由（无需服务端 SPA rewrite），支持深链直达：

| Hash 路由                       | 导航测试 ID            | 能力说明                                                                                                                                                                                                      |
| ------------------------------- | ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `#editor`                       | `pg-nav-editor`        | 块式/传统双模式编辑、预设文档切换、AI 多块审阅（2-Way / 3-Way）、批注侧栏、查找替换、只读块锁与实时 KDoc V1 校验徽章                                                                                          |
| `#json`                         | `pg-nav-json`          | KDoc V1 JSON 双向编辑、行号标尺与错误行高亮、7 类一键故障注入、三层诊断分层标签（Structural / Integrity / Authoring）、可点击 JSON Pointer 跳行、`extractIndex` 摘要与同步回编辑器                            |
| `#diff`                         | `pg-nav-diff`          | 2-Way / 3-Way 语义对比与合并沙盒（综合冲突、删除/修改冲突、代码并发修改、Markdown 源码对比）、仅看冲突开关、冲突步进、只读锁保护、合并校验与载入编辑器                                                        |
| `#permissions`                  | `pg-nav-permissions`   | 6 位块权限（`edit` / `delete` / `move` / `insertBefore` / `insertAfter` / `insertChild`）可视化矩阵、基于 `resolveBlockPermissions` 的容器继承演示、策略预设、`onPermissionDenied` 实时日志与查找替换跳过验证 |
| `#custom-blocks`                | `pg-nav-custom-blocks` | 同时注册 `leaf`（`sampleRequirement`）与 `container`（`decisionBox`）自定义业务块，实时预览无损导出的 KDoc V1 JSON（零私有节点泄漏检测）与 HTML 渲染                                                          |
| `#convert`                      | `pg-nav-convert`       | `KDoc → Markdown & HTML`、`Markdown → KDoc → Canonical MD`、`HTML → KDoc`（展示安全清洗与嵌套展平告警），以及可调 `maxTokens` / `overlapBlocks` 的结构感知 RAG 分块对比器（`chunkDocument`）                  |
| `#collab`                       | `pg-nav-collab`        | 基于 `@jacktea/kdoc-collab` 的双窗（Alice / Bob）Yjs CRDT 实时协同演练场：双向编辑同步、远端光标与块级聚焦态、离线并发拆分与重连确定性收敛校验                                                                |
| `#docs`（`#docs?section=<id>`） | `pg-nav-docs`          | 涵盖架构、KDoc V1 Schema、`.dfpkg`、6 个 TS 包（含可选 `@jacktea/kdoc-collab`）、Diff & 3-Way、Go 核心库、`kdoc` CLI 与 `kdoc mcp` 的可搜索文档站，附可复制代码与「在沙盒中体验」跳转按钮                     |

## 本地开发

```bash
pnpm install
pnpm run build:packages
pnpm run dev:playground
```

默认监听 `http://localhost:5190`。

## 生产静态构建与 `VITE_BASE_PATH`

`playground/vite.config.ts` 读取环境变量 `VITE_BASE_PATH` 作为 Vite `base`：

```ts
export default defineConfig({
  base: process.env.VITE_BASE_PATH ?? "./",
  plugins: [react()],
});
```

- **相对路径构建（默认 `./`，适合本地直接预览、子目录或通用静态托管）**：

  ```bash
  pnpm run build
  ```

  产物位于 `playground/dist/`。

- **仓库子路径构建（如 GitHub Pages `https://<user>.github.io/kdoc/`）**：

  ```bash
  VITE_BASE_PATH=/kdoc/ pnpm --dir playground run build
  ```

  构建后请确认 `playground/dist/index.html` 中的 JS / CSS 引用以及 `playground/dist/assets/index-*.css` 中的 KaTeX `.woff2` 字体 URL 均以 `/kdoc/assets/` 为前缀，且可正常加载。

## GitHub Pages 自动部署

仓库已提供 [`.github/workflows/pages.yml`](../.github/workflows/pages.yml)：

1. 当变更推送到 `main`（命中 `playground/**`、`packages/**`、`schema/**`、`docs/**`、`scripts/**`、`package.json`、`pnpm-lock.yaml` 或工作流文件本身）或手动触发 `workflow_dispatch` 时运行。
2. 先构建 6 个 `@jacktea/kdoc-*` SDK 包（`pnpm run build:packages`），再以 `VITE_BASE_PATH="/${{ github.event.repository.name }}/"` 构建 `playground/dist`。
3. 在 `playground/dist` 中生成 `.nojekyll`，通过 `actions/upload-pages-artifact@v3` 与 `actions/deploy-pages@v4` 发布。

首次启用时，请在 GitHub 仓库的 **Settings → Pages → Build and deployment → Source** 中选择 **GitHub Actions**。

## 回归测试

Playground 的纯逻辑辅助函数（Hash 路由、JSON Pointer 定位与诊断分层、预设与故障注入用例、自定义业务块无损往返）可通过 Node 直接运行：

```bash
node scripts/run-ts-tests.mjs playground/tests/playground.test.ts
```
