# ADR-0002：编辑器框架解耦与零 React 核心挂载策略

- **状态**：已采纳（Accepted）
- **日期**：2026-12-30
- **关联议题**：[jacktea/kdoc#18](https://github.com/jacktea/kdoc/issues/18)（M3.3），关联 [jacktea/kdoc#19](https://github.com/jacktea/kdoc/issues/19)（M3.4）

## 背景

在 M3.3 模块化重构前，`@jacktea/kdoc-editor` 的 `src/core/extensions.ts`（4,059 行）与 `src/react/KdocEditor.tsx`（6,401 行）体量高度膨胀；同时，`@jacktea/kdoc-editor/vanilla`（`mountKdocEditor`）与 `<kdoc-editor>` Web Component 仍通过 `react-dom/client` 挂载完整 React 编辑器外壳，要求宿主安装 React 运行时，且 `package.json` 未将 `react`/`react-dom` 声明为可选 `peerDependencies`。

为降低非 React 宿主（Vue / Svelte / 原生 JS）的接入成本，并避免为了“去掉 React”而重写整套复杂 React 交互浮层（Slash 菜单、块菜单、经典工具栏、取色器、表格浮层、Lightbox/裁剪弹窗、AI 审阅面板等），需要基于实测打包体积明确框架解耦路线。

## 实测打包体积对比

使用可复现脚本 [scripts/measure-editor-decoupling.mjs](../../scripts/measure-editor-decoupling.mjs)（基于工作区 `vite@8.3.8` 在临时目录执行生产构建并计算 Raw JS + Gzip level 9 字节数）：

| 集成形态                                                                    | Raw JS                     | Gzip (lvl 9)               | 相对基线差值 (gzip) |
| --------------------------------------------------------------------------- | -------------------------- | -------------------------- | ------------------- |
| `@jacktea/kdoc-editor/vanilla` + `<kdoc-editor>`（React externalized） | 5592.29 KB (`5,726,504 B`) | 1457.48 KB (`1,492,456 B`) | baseline            |
| `<kdoc-editor>` 自包含（内置 React 19 + ReactDOM）                     | 5899.20 KB (`6,040,780 B`) | 1533.78 KB (`1,570,592 B`) | +76.30 KB (+5.2%)   |
| `@jacktea/kdoc-editor/core`（`mountKdocEditorCore`，**零 React**）     | 4384.79 KB (`4,490,022 B`) | 1019.72 KB (`1,044,194 B`) | -437.76 KB (-30.0%) |

> 注：React externalized 模式要求宿主额外加载 React 与 ReactDOM；绝对字节包含单 chunk 内联的 `@jacktea/kdoc-renderer`（含 `beautiful-mermaid` / `elkjs` / `katex` / `prismjs`）、`@tiptap/core` 与 `@tiptap/pm`。

## 方案权衡

| 方案                                                                         | 优点                                                                   | 缺点 / 风险                                                                      | 结论     |
| ---------------------------------------------------------------------------- | ---------------------------------------------------------------------- | -------------------------------------------------------------------------------- | -------- |
| 方案 A：将 Vanilla / Web Component 全部重写为纯原生 DOM                      | 完整 UI 零 React 依赖                                                  | 需重写全部菜单、工具栏、弹窗、A11y 与键盘焦点逻辑，回归面巨大，双套维护成本极高  | 不采纳   |
| 方案 B：直接让 `<kdoc-editor>` 默认静态打包 React 19                               | 宿主无需安装 React                                                        | 体积增加 +76.30 KB gzip，且在 React 宿主内造成双份 React 运行时与包体浪费              | 不采纳   |
| 方案 C：保留 React 支撑的全功能兼容壳 + 提供零 React `core` 命令式挂载 + 可选 peer | 零破坏性、保留完整 UI；非 React 宿主直连核心立减 **437.76 KB (-30.0%)**；包体守卫继续达标 | 需要清晰告知宿主“仅 `/core` 零 React，全 UI `/vanilla` 与 `<kdoc-editor>` 仍需 React” | **采纳** |

## 最终决策

1. **保留全功能 React 支撑的 Vanilla 与 Web Component 兼容壳**：`mountKdocEditor` 与 `<kdoc-editor>` 继续复用 React 完整 UI，保证与既有 React 宿主零行为漂移。
2. **新增零 React 依赖的核心命令式挂载入口 `mountKdocEditorCore`**（`@jacktea/kdoc-editor/core`）：
   - 直接实例化 `@tiptap/core` `new Editor(...)` 与完整 KDoc V1 Schema、全部原生 DOM NodeView、**Block Permission**、查找替换、AI 建议审阅、`valueCodec` 与受控外部插件注入契约（[editor-extensions.md](../editor-extensions.md)）；
   - 由 `packages/kdoc-editor/tests/core/headlessMount.test.ts` 对 `dist/core/**/*.js` 执行静态扫描，强制保证零 `react`、`react-dom` 或 `@tiptap/react` 导入。
3. **将 `react` 与 `react-dom` 标记为可选 peer 依赖**：
   - 在 `packages/kdoc-editor/package.json` 中保留 `peerDependencies`（`>=18.2.0 <20`，兼容 `boundary.test.ts` 与 React 18/19 宿主），同时新增 `peerDependenciesMeta` 将两者均设为 `{ "optional": true }`，使仅消费 `@jacktea/kdoc-editor/core` 的非 React 项目无需安装 React 也不会产生强 peer 阻断。
4. **模块化拆解与受控扩展注入契约**：
   - `src/core/extensions.ts` 拆分为 `src/core/extensions/` 子模块，并新增 `KdocExternalExtensionConfig` / `composeExternalExtensions` 等 4 槽位受控插件契约，为 M3.4 协同编辑（[#19](https://github.com/jacktea/kdoc/issues/19)）提供稳定 seam。
   - `src/react/KdocEditor.tsx` 拆分为 `src/react/editor/` 子模块（types、portals、media/assets、modals/popovers/actions、lifecycle sync、handle、overlays），主文件仅保留顶层编排职责。

## 后果

- **正面**：
  - 非 React 宿主可直接通过 `mountKdocEditorCore` 获得完整编辑内核与原生 DOM NodeView，省去 React 运行时与全部 React chrome（实测 gzip 体积减少 30.0%）。
  - 所有公开 API（`.`、`./core`、`./react`、`./vanilla`、`./web-component`）保持 100% 向后兼容；`pnpm run check:size` 与现有测试网完整通过。
  - 若未来有独立 CDN 自包含 `<kdoc-editor>` 分发需求，可基于实测数据（+76.30 KB gzip）单独新增可选 bundle 入口而不影响 npm 宿主。
- **约束**：
  - 文档与 README 必须明确区分：`/core`（`mountKdocEditorCore`）为零 React 运行时，而带完整 React UI 的 `KdocEditor`、`/vanilla` 与 `<kdoc-editor>` 仍需宿主提供 React 18/19。
