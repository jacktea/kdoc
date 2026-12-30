# ADR-0003：KDoc Schema 增量演进提案（V1.x / V2）

- **状态**：已采纳（Accepted — V1.x 扩展已落地；V2 变更归入路线图）
- **日期**：2026-12-30
- **关联议题**：[jacktea/kdoc#20](https://github.com/jacktea/kdoc/issues/20)（M4.1），关联 [jacktea/kdoc#7](https://github.com/jacktea/kdoc/issues/7)、[ADR-0001](./0001-licensing-and-release-governance.md)

## 背景

随着 `kdoc` 向复杂技术手册、学术/专利文档、企业知识库迁移（Confluence、Notion）以及 API 文档中心延伸，业务方提出了五类高频结构需求：

1. 上下标 **Mark**（`sub` / `sup`），用于化学式、数学索引、专利编号与角标引用；
2. 表格列水平对齐（左/中/右），保留 GFM 表格、Confluence 与 HTML 表格的对齐语义；
3. 代码块行号显示与高亮行标注（`showLineNumbers` / `highlightLines`）；
4. 受控 **Embed** 白名单扩展机制（覆盖 `figma`、`bilibili`、`codesandbox` 等高频平台及未来企业自建平台）；
5. 脚注（`footnote`），支持学术/法律/技术文档的文末注释与跳转。

依据 [schema/kdoc/MIGRATION.md](../../schema/kdoc/MIGRATION.md) 与 [ADR-0001](./0001-licensing-and-release-governance.md) 的兼容性承诺，本次演进必须严格区分：**向后兼容的 V1.x 增量扩展** 与 **需要显式迁移步骤的 V2 变更**。

## V1.x vs V2 分界准则

| 判定维度 | V1.x 增量扩展（不升级 `version`） | V2 变更（`version: 2` + 显式 **Migration**） |
| --- | --- | --- |
| 根信封 | 保持 `{ schema: "kdoc", version: 1, type: "document", content: [...] }` 不变 | 若需新增根级槽位（如 `footnotes`），必须升版本 |
| 既有文档可读性 | 全部历史 V1 **KDoc Document** 无需改动即通过 **Authoring Validation** 与 **Migration**，且不补默认值 | 若改变现有节点必填字段、含义或移除属性，必须升版本并提供源 Schema 与逐步转换 |
| 跨块不变量 | 仅涉及局部封闭属性或无属性 **Mark** | 若引入新的跨块引用完整性不变量（定义/引用配对、孤立检测、级联 Patch 规则），应归入 V2 |
| 校验关键字子集 | 严格留在 Go/TS 双端共享校验器支持子集内（禁用 `uniqueItems` 等未映射关键字） | 可在升版本同步扩充校验器关键字与错误码 |
| 开放可扩展性 | 维持封闭白名单模型（`additionalProperties: false`），不接受任意 URL/HTML/脚本 | 开放命名空间扩展须附带 **Host** 能力协商契约 |

## 五项高频需求评审矩阵

| 需求 | 分级结论 | 理由 |
| --- | --- | --- |
| 上下标 **Mark**（`sub` / `sup`） | **V1.x（已采纳）** | 封闭无 `attrs` 的行内 **Mark**，与 `bold`/`italic`/`underline`/`strike`/`code` 同构；`codeBlock` 内 `codeText` 天然禁用；旧文档不受影响 |
| 表格列对齐（`tableCell` / `tableHeader` `align`） | **V1.x（已采纳）** | 落于单元格可选 `attrs.align`（`left`/`center`/`right`），与 `colwidth` 同构，避免放在 `table.attrs` 造成合并单元格/增删列时网格错位 |
| 代码块行号/高亮行（`showLineNumbers` / `highlightLines`） | **V1.x（已采纳）** | `codeBlock.attrs` 上纯可选属性，省略时保持既有渲染输出逐字节不变；导出器（Typst/PDF/DOCX/EPUB/Markdown）可安全忽略或自然呈现 |
| **Embed** 白名单扩展（`figma`、`bilibili`、`codesandbox`） | **V1.x（已采纳）** | 延续 `provider` discriminator 封闭模型，仅记录受控 `provider` + 严格正则校验的 `resourceId`，拒绝任意 URL/iframe/HTML |
| 通用企业自建 **Embed** Provider 动态注册机制 | **V2（路线图）** | 涉及 `x-*` 命名空间开放枚举与跨 **Host** 渲染能力协商，破坏 V1 封闭 Schema 的跨端确定性校验；V1 现阶段保持封闭白名单 + `KdocRenderContext.resolveEmbed` 渲染钩子 |
| 脚注（`footnote`） | **V2（路线图）** | 涉及跨块配对（引用 ↔ 定义）、孤立/重复/循环检测、**Block Patch** 级联删除、**Composed Document** 与 **Frozen Excerpt** 重编号，或需根级 `footnotes` 槽位破坏封闭根对象 |

## 已采纳的 V1.x 增量变更规范

全部变更加于 `schema/kdoc/schema.json`（`version` 保持 `1`，不补默认值，**Migration** 原样深拷贝）：

### 1. 上下标 **Mark**：`sub` 与 `sup`

- 在 `$defs/mark/oneOf` 增加 `{ "$ref": "#/$defs/sub" }` 与 `{ "$ref": "#/$defs/sup" }`。
- 定义均为封闭对象且不允许 `attrs`：
  - `sub`: `{ "type": "object", "properties": { "type": { "const": "sub" } }, "required": ["type"], "additionalProperties": false }`
  - `sup`: `{ "type": "object", "properties": { "type": { "const": "sup" } }, "required": ["type"], "additionalProperties": false }`
- `codeBlock` 内的 `codeText` 继续禁止任何 **Mark**（含 `sub`/`sup`）。
- **Canonical Markdown** 对无原生语法的 `sub`/`sup` 采取自然降级保留正文文本，不注入 `<sub>`/`<sup>` 原始 HTML。
- 富格式导出与渲染：HTML 渲染为 `<sub class="kdoc-sub">` / `<sup class="kdoc-sup">`；Typst 渲染为 `#sub[...]` / `#super[...]`；DOCX 映射 `<w:vertAlign w:val="subscript|superscript"/>`；EPUB 输出 `<sub>`/`<sup>`。

### 2. 表格列对齐：`tableCell.attrs.align` / `tableHeader.attrs.align`

- 两个节点的可选 `attrs.properties` 新增：
  ```json
  "align": {
    "enum": ["left", "center", "right"],
    "description": "Horizontal alignment for this table cell; omitted means left."
  }
  ```
- 仅在显式指定对齐时写入 `align`，省略表示 `left`（**Migration** 不补默认值）。
- 选择单元格而非 `table.attrs.columnAligns[]` 的原因：与 `colwidth` 设计一致，在编辑合并单元格（`colspan`/`rowspan`）、插删列及 **Block Patch** 时无需额外维护跨数组索引同步。
- Markdown 对称解析（Go `transfer/markdown` 与 TS `@jacktea/kdoc-markdown`）从 GFM 分隔行（`:---`、`:---:`、`---:`）读取列对齐写入对应单元格 `attrs.align`（`AlignNone` 省略）；导出时按首行/表头对齐状态生成对应分隔行。
- HTML Codec 约定：`data-align` 往返解析至单元格 `attrs.align`，保持既有 `<th style="text-align: center">` 落到子段落的向后兼容行为。

### 3. 代码块行号与高亮行：`codeBlock.attrs`

- 在 `$defs/codeBlock/properties/attrs/properties` 新增两个可选字段：
  ```json
  "showLineNumbers": {
    "type": "boolean",
    "description": "Whether to show 1-based line numbers; omitted means false."
  },
  "highlightLines": {
    "type": "array",
    "minItems": 1,
    "maxItems": 200,
    "items": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100000
    },
    "description": "1-based line numbers to highlight."
  }
  ```
- 刻意**不使用 `uniqueItems`**：避免引入当前 Go/TS 共享校验器 `toIssue` 未映射的 JSON Schema 关键字。重复行号由渲染层/编辑器通过集合去重幂等处理。
- 渲染层在两者均未启用时保持既有 HTML 输出逐字节不变；任一启用时在 `<figure>` 输出 `data-line-numbers="true"` / `data-highlight-lines="..."`，并对 Prism 高亮结果执行栈平衡按行切分包裹 `<span class="kdoc-code-line">`。
- Typst `df-codeblock` 通过可选参数 `show-line-numbers` 与 `highlight-lines` 渲染行号列与高亮行底色。

### 4. 受控 **Embed** 白名单扩展

在 `$defs/embed/properties/attrs/oneOf`（沿用 `provider` discriminator 封闭模型）新增三个平台分支：

| `provider` | `resourceId` 严格正则 | 规范外链形态 |
| --- | --- | --- |
| `figma` | `^(?:file\|design\|proto\|board)/[A-Za-z0-9]{10,64}$` | `https://www.figma.com/<type>/<key>` |
| `bilibili` | `^BV[0-9A-Za-z]{10}$` | `https://www.bilibili.com/video/<bvid>` |
| `codesandbox` | `^[A-Za-z0-9][A-Za-z0-9_-]{2,63}$` | `https://codesandbox.io/s/<id>` |

仍严格禁止任意 URL、查询参数、iframe 标签、HTML 与脚本。

## V2 演进提案（仅设计归档，暂不落地代码）

### 1. 脚注（`footnote`）

#### 推荐建模方案（待 KDoc V2 启用）

- **Inline 引用节点**：`footnoteRef`（无 **Block ID**，仅 `{ type: "footnoteRef", attrs: { footnoteId } }`），位于文本类 **Block** 的 `content` 中；渲染时按文档出现序动态编号（`1, 2, ...`），不固化易失效的展示序号。
- **独立定义容器**：在根对象或专有顶层容器中引入封闭 `footnoteDef`（携带稳定 **Block ID** 与 `footnoteId`，`content` 允许 `1..N` 受限 **Block**，禁止嵌套 `footnoteDef`、**Section**、**Document Include**）。
  - 备选方案 A：在根对象新增可选 `footnotes: footnoteDef[]`（需将根对象升级至 `version: 2`）；
  - 备选方案 B：作为仅顶层允许的 `footnoteDef` **Block** 与 **Section** 并列（需在 **Authoring Validation** 禁止放入其他容器）。
- **必须新增的语义校验不变量（Go/TS 双端一致）**：
  - `footnote_ref_missing_def`：引用目标 `footnoteId` 不存在；
  - `footnote_def_duplicate_id`：同一文档存在重复 `footnoteId`；
  - `footnote_def_unused`（告警级，或写入时可配）：未被任何正文引用的定义；
  - `footnote_nested_forbidden`：脚注定义内部嵌套脚注引用或定义。
- **编辑与合成边界**：
  - **Block Patch**：删除含 `footnoteRef` 的块时显式报错或返回受影响定义提示；
  - **Composed Document**：拼装时按来源前缀重映射 `footnoteId` 并回写 `Compose Source Map`；
  - **Frozen Excerpt**：剥离或内联展开脚注正文，不向宿主页面暴露内部 **Block ID**。
- **V1 → V2 **Migration** 契约要求**：
  - 冻结 V1 正式 `schema.json` 为 `schema/kdoc/v1/schema.json` 并在 `kdoc/migration.go` 与 `scripts/kdoc-migration.mjs` 注册显式 `v1 → v2` 步骤；
  - 所有既有 V1 文档在无脚注字段时逐值无损升级（仅将 `version` 由 `1` 改为 `2`，保持全部 **Block ID**、`altText` 三态、**Mark** 与引用不变）；
  - 升版本前后均执行对应版本校验，任何失败返回 `document: null`。
- **V1 现阶段推荐替代方案**：在 V2 发布前，使用新增的 `sup` **Mark** 叠加 `link` **Mark**（`href: "#fn-1"`）指向文末对应 **Block ID** 的段落，可完全复用既有锚点校验与渲染能力。

### 2. 通用企业自建 **Embed** Provider 注册机制

在 V2 中评估引入受控命名空间 `provider: "x-<vendor>-<kind>"` + **Host** 提供的 `EmbedProviderManifest`（含 `resourceIdPattern`、`sandboxPolicy`、`fallbackLabel`），并在 **Structural Validation** 层保留格式校验、在 **Host** 业务校验层执行白名单登记核验，防止未登记的任意域名或资源标识泄漏到渲染端。

## 影响范围与验证

1. **契约与生成产物**：`schema/kdoc/schema.json`、`schema/kdoc/README.md`、`schema/kdoc/MIGRATION.md`、`schema/kdoc/fixtures/cases.json`、`schema/kdoc/migration/cases.json`、`schema/kdoc/symmetry/markdown-cases.json`，通过 `pnpm run codegen` 同步 `kdoc/schema.gen.go`、`transfer/pkgschema/schema.gen.go`、`packages/kdoc-tiptap/src/generated/{validator.js,nodes.ts}`。
2. **双端核心与转换器**：Go `kdoc`、`transfer/{markdown,docx,epub,typst}` 与 TS `@jacktea/{kdoc-markdown,kdoc-tiptap,kdoc-renderer,kdoc-diff,kdoc-editor}` 同步支持上述 V1.x 扩展。
3. **验证门禁**：`pnpm run codegen:check`、`pnpm run test:contracts`（校验 + 迁移 + Markdown/Patch/Extract/Chunk 对称性）、`pnpm run test:go`、`pnpm run test:ts`、`pnpm run check:size`。
