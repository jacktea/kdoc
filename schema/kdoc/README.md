# KDoc V1 规范

[schema.json](schema.json) 是 KDoc V1 正文的正式 JSON Schema（JSON Schema 2020-12）。`$id` 是稳定标识符，不代表必须在线可下载；校验器从本地读取该文件，不依赖网络解析。KDoc 与编辑器无关：Tiptap JSON 只是编辑器内存结构，不能直接作为持久化的领域正文。

## 根文档

根对象只允许以下四个必填字段，且 `additionalProperties: false`：

```json
{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": []
}
```

`content` 为空数组合法。标题、slug、所属 Space、Locale、审批状态、发布状态等外围元数据属于宿主系统，不写入 KDoc。

## 节点与父子结构

所有对象均封闭（`additionalProperties: false`）；不支持的节点、属性或结构直接失败，不会静默删除或降级。所有块（包括 `listItem`、`taskItem`、`tableRow`、`tableCell`、`tableHeader`、`step`、`tab`、`column`）必须携带 `type` 与 `id`；根文档与 inline 节点没有块 ID。

可独立放入正文流的 `block` 共 24 类：`heading`、`paragraph`、`blockquote`、`codeBlock`、`divider`、`bulletList`、`orderedList`、`taskList`、`image`、`attachment`、`table`、`callout`、`steps`、`tabs`、`details`、`columns`、`snippetRef`、`documentRef`、`documentInclude`、`apiRef`、`embed`、`mathBlock`、`mermaidBlock`、`drawingBlock`。顶层分段容器 `section` 仅允许出现在根 `document.content`（与普通 `block` 混排），不会落入 `$defs/block`，因此不能嵌套在 section 或其他容器中。容器项只能出现在对应父节点下；`inline` 为 `text` / `hardBreak` / `mention` / `inlineMath`。

ID 词法为 `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`，是不透明标识，不限定 UUID 或数据库主键方案。正整数上限统一为 `9007199254740991`（`Number.MAX_SAFE_INTEGER`），保证跨语言 JSON 精确。

| 节点                    | content                                      | attrs                                                                                                                                                                                                                               |
| ----------------------- | -------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| document                | 0..N `section` / `block`；仅根可用           | 不允许                                                                                                                                                                                                                              |
| section                 | 1..N `block`；仅根 `document.content` 可用   | 不允许                                                                                                                                                                                                                              |
| heading                 | 0..N inline                                  | 必填 `level`（整数 1..6）；可选 `align`（`left`/`center`/`right`/`justify`）、`indent`（整数 1..6）、`numbering`（布尔）、`numberingStart`（正整数 1..9007199254740991）                                                            |
| paragraph               | 0..N inline                                  | 可省略；可选 `align`、`indent`（整数 1..6）                                                                                                                                                                                         |
| blockquote              | 1..N `block`                                 | 不允许                                                                                                                                                                                                                              |
| codeBlock               | 0..N 无 Marks 的 `codeText`（`type:"text"`） | `attrs` 必填（可 `{}`）；可选 `language`（1..64 位字母/数字/`_+.#-`）、`wrap`（布尔）、`title`（≤200 字符）、`collapsed`（布尔）、`height`（整数 px 80..2000）、`showLineNumbers`（布尔）、`highlightLines`（1..200 项整数数组，每项 1..100000） |
| divider                 | 不允许                                       | 不允许                                                                                                                                                                                                                              |
| bulletList              | 1..N `listItem`                              | 不允许                                                                                                                                                                                                                              |
| orderedList             | 1..N `listItem`                              | 必填 `start`（正整数）                                                                                                                                                                                                              |
| listItem                | 1..N `block`，支持嵌套列表                   | 不允许                                                                                                                                                                                                                              |
| taskList                | 1..N `taskItem`                              | 不允许                                                                                                                                                                                                                              |
| taskItem                | 1..N `block`                                 | 必填布尔 `checked`                                                                                                                                                                                                                  |
| image                   | 不允许                                       | 必填 `assetId`；可选字符串 `altText`；可选显示属性 `width`/`height`（整数 px 1..2000）与 `align`（`left`/`center`/`right`）                                                                                                         |
| attachment              | 不允许                                       | 必填 `assetId`                                                                                                                                                                                                                      |
| table                   | 1..N `tableRow`                              | 可省略；可选外框 `borderStyle`（`none`/`solid`/`dashed`/`dotted`）、`borderWidth`（1..8）、`borderColor`（6 位 hex）、`borderOpacity`（1..100）                                                                                     |
| tableRow                | 1..N `tableCell` / `tableHeader`             | 不允许                                                                                                                                                                                                                              |
| tableCell / tableHeader | 1..N `block`                                 | 可选 `colspan`/`rowspan`（1..1000）、`colwidth`（非空整数数组，每项 1..2000，按跨列各列给出宽度）、`backgroundColor`（6 位 hex）、`backgroundOpacity`（1..100）、四边边框 `borderStyle`/`borderWidth`/`borderColor`/`borderOpacity` 与水平对齐 `align`（`left`/`center`/`right`） |
| callout                 | 1..N `block`                                 | 必填 `kind`（`info`/`tip`/`warning`/`danger`）                                                                                                                                                                                      |
| steps                   | 1..N `step`                                  | 不允许                                                                                                                                                                                                                              |
| step                    | 1..N `block`                                 | 不允许                                                                                                                                                                                                                              |
| tabs                    | 1..N `tab`                                   | 不允许                                                                                                                                                                                                                              |
| tab                     | 1..N `block`                                 | 必填非空字符串 `label`                                                                                                                                                                                                              |
| details                 | 1..N `block`                                 | 必填非空字符串 `summary`                                                                                                                                                                                                            |
| columns                 | 2..6 `column`                                | 可省略；可选 `gap`（整数 px 0..64）                                                                                                                                                                                                 |
| column                  | 1..N `block`；仅 columns 下可用              | 可省略；可选 `width`（整数百分比权重 10..90，省略表示等宽）                                                                                                                                                                         |
| snippetRef              | 不允许                                       | 必填 `snippetId`、`revision`（正整数）                                                                                                                                                                                              |
| documentRef             | 不允许                                       | 必填 `documentId`；可选 `blockId`（语义校验要求写入时非空）                                                                                                                                                                         |
| documentInclude         | 不允许                                       | 必填 `documentId`；可选 `blockId`、正整数 `revision`、`headingOffset`（0..5，省略为 0）                                                                                                                                             |
| apiRef                  | 不允许                                       | 必填 `apiDefinitionId`；可选非空字符串 `operationId`                                                                                                                                                                                |
| embed                   | 不允许                                       | 必填 `provider` + `resourceId`：`youtube`（11 位字母/数字/`_`/`-`）、`vimeo`（1..12 位正十进制数字字符串）、`figma`（`^(?:file\|design\|proto\|board)/[A-Za-z0-9]{10,64}$`）、`bilibili`（`^BV[0-9A-Za-z]{10}$`）或 `codesandbox`（`^[A-Za-z0-9][A-Za-z0-9_-]{2,63}$`） |
| mathBlock               | 不允许                                       | 必填字符串 `latex`；可选 `align`（`left`/`center`/`right`，省略为 center）                                                                                                                                                          |
| mermaidBlock            | 不允许                                       | 必填字符串 `code`；可选 `align`（同上）                                                                                                                                                                                             |
| drawingBlock            | 不允许                                       | 必填 `drawingId`、正整数 `version`；可选 `title`（≤200 字符）、`width`（1..2000）、`align`（省略为 center）                                                                                                                         |
| text                    | 不允许；必填非空字符串 `text`                | 不允许；可选 `marks` 数组                                                                                                                                                                                                           |
| hardBreak               | 不允许                                       | 不允许                                                                                                                                                                                                                              |
| mention                 | 不允许                                       | 必填 `userId`（ID 词法）                                                                                                                                                                                                            |
| inlineMath              | 不允许                                       | 必填非空字符串 `latex`                                                                                                                                                                                                              |

补充约定：

- 上表 `attrs` 标为“不允许”的节点不能传入空 `attrs`；`codeBlock.attrs` 必填但可以为 `{}`，`paragraph` 没有 `attrs` 时不写入该键。
- 叶节点不能传入空 `content`；空段落用 `content: []`，不要使用空 `text`。容器内容为空同样不合法（各容器 `minItems: 1`）。
- Schema 不检查表格行宽一致或合并单元格的 map 一致性；写入侧合并完整性由编辑器命令保证，渲染端需定义越界合并的降级行为。
- 不存在 `html` / `rawHTML` 或任意扩展节点；文本中的 `<script>` 等内容只是普通文字，由渲染端负责转义。

## 结构容器嵌套限制

结构容器集合为 `STRUCTURAL_CONTAINERS = { details, tabs, callout, steps, table, blockquote, columns }`；普通列表（`bulletList`/`orderedList`/`taskList`）与顶层 `section` 不计入嵌套深度。写入校验最大嵌套深度为 `3`，并拒绝：

- `nested_table`：表格内嵌表格
- `nested_tabs`：标签页内嵌标签页
- `nested_columns`：分栏内嵌分栏
- `columns_in_table`：表格内嵌分栏
- `max_nesting_depth`：结构容器嵌套深度 ≥ 4

`columns` 内嵌 `table`、`image`、列表、`callout` 等合法块是允许的。`ValidateIntegrity` 层为了兼容历史快照，刻意不执行上述写时嵌套限制。

## Marks 与文本格式

仅 `text` 节点可以携带 Marks，共 11 类，均为封闭对象：

| Mark                                                               | attrs                                                                                                                                             |
| ------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bold` / `italic` / `underline` / `strike` / `code` / `sub` / `sup` | 不允许                                                                                                                                            |
| `link`                                              | 必填 `href`：小写 `http://`、`https://`、`mailto:` 或 `#块ID`；拒绝协议相对地址、`javascript:`/`data:`、空白、尖括号、双引号与反斜线              |
| `highlight`                                         | 可选 `attrs`：`color`（6 位 hex，`^#[0-9a-fA-F]{6}$`）、`opacity`（整数 1..100）；省略 `attrs` 使用消费端受控默认样式                             |
| `documentLink`                                      | 必填 `occurrenceId`、`documentId`；可选 `blockId`。同一 `occurrenceId` 必须对应单个文本块内相邻且目标一致的连续文本范围，且不能与任何 `link` 重叠 |
| `textStyle`                                         | 必填 `attrs`：可选 `color`（6 位 hex）、`fontSize`（整数 10..72）；其它键（如 `fontFamily`）会失败。结构上允许空 `attrs`，编辑器不应产生空 mark   |

Marks 顺序不定义样式优先级；Schema 不合并重复 Marks。`codeBlock` 内的 `codeText` 不允许任何 Marks。`documentLink` 的 occurrence 约束与 `documentRef` 的 `blockId` 非空要求属于语义补检层，详见下文校验说明。

段落与标题支持块级排版属性：

- `align`：`left` / `center` / `right` / `justify`，缺省为左对齐。
- `indent`：整数档位 1..6；`indent: 0` 非法，省略表示无缩进。KDoc 只存档位，渲染端按约定映射为固定步长（本仓库编辑器使用 `2em × n`）。
- 标题额外支持 `numbering` 与 `numberingStart`，用于多级自动编号；`codeBlock`、列表、表格、引用等块没有 `align`/`indent`。

## 图片、表格与显示属性

显示属性仅影响呈现，不改变素材解析或文档结构：

- **图片**：`width`/`height` 为整数 CSS px（1..2000），只给一边时另一边按固有宽高比自适应；`align` 取 `left`/`center`/`right`，缺省为左置。`altText` 三态语义：省略表示采用素材默认值，空字符串表示显式空覆写，非空字符串表示上下文覆写；`null` 非法。`assetId` 是唯一字节引用，`src`/`url`/`assetVersionId` 均非法。
- **单元格**：`colspan`/`rowspan`（1..1000）、`colwidth`（非空整数数组，每项 1..2000，按跨列逐列给出解析后的 px；不允许 `null` 项）、`backgroundColor`（6 位 hex）、`backgroundOpacity`（1..100）、四边统一的 `borderStyle`/`borderWidth`/`borderColor`/`borderOpacity`。只给 `backgroundOpacity` 不给 `backgroundColor` 时按无底色处理。
- **表格外框**：`table.attrs` 支持同一组四边框字段；显式 `borderStyle: "none"` 表示明确不画边框，与未设置区分。
- **文字背景**：`highlight` 的 `color` + `opacity` 作为背景色与 alpha 呈现，不影响文字本身。
- **相邻单元格边框冲突**：属于渲染约定，本仓库按更宽优先、等宽时 `solid > dashed > dotted > none`、仍相同按文档序（靠上/靠左优先）处理；透明度不参与冲突比较。

## 引用、嵌入与解析边界

- `snippetRef` 使用 `{ snippetId, revision }`，`revision` 必须是精确正整数，拒绝省略、字符串、`latest`、范围或小数。宿主需验证该修订存在、已批准且调用者有权使用。
- `documentRef` 使用 `{ documentId, blockId }`；完整写入校验要求 `blockId` 非空，表示引用目标文档的特定块/段落。结构 Schema 为兼容已存正文仍将 `blockId` 标为可选。
- `documentInclude` 使用 `{ documentId, blockId?, revision?, headingOffset? }`；省略 `revision` 表示展开实时最新内容，省略 `blockId` 表示整篇展开。
- `image` / `attachment` 只保存 `assetId`；宿主在渲染或发布解析时将其绑定到具体素材版本并快照有效 AltText。KDoc 本身不是已解析的发布快照。
- `embed` 只保存受控 `provider` + `resourceId`，不接受 URL、iframe、HTML、脚本或任意参数。
- Schema 只校验 ID 字段是否存在、类型与嵌套结构，不证明实体存在、归属/Locale 一致、已批准、权限、无循环引用或外部资源可用；这些由宿主业务校验负责。

## 校验与诊断

共享校验器分两层：

1. **结构层**：`schema.json` 的封闭关键字子集解释/编译，错误带 JSON Pointer 路径（`~` 与 `/` 转义为 `~0`、`~1`）。
2. **语义补检层**（仅结构通过后运行）：整树重复块 ID（`duplicate_block_id`）、`documentLink` occurrence 一致性、写入时的 `documentRef.blockId` 非空要求（`document_ref_block_id_required`）以及结构容器嵌套限制。

接口位置：

- TypeScript：[scripts/kdoc-validator.mjs](../../scripts/kdoc-validator.mjs) 导出 `createKDocValidator()`，返回 `{ validate, validateStructure, validateIntegrity }`。
- Go：[kdoc](../../kdoc) 包使用 `kdoc.NewFormal()`，提供 `Validate`、`ValidateStructure`、`ValidateIntegrity`。
- `ValidateIntegrity` 用于已存内容兼容性：包含结构、重复块 ID 与 `documentLink` occurrence 检查，但排除写时新增的 `documentRef.blockId` 与嵌套限制。

诊断按 JSON Pointer 排序：数字段优先并按整数值比较，同值按原 token 的 UTF-8 字节比较；其他段按 UTF-8 字节比较，短前缀优先。共享矩阵当前包含 170 条校验用例（4 条基线 + 166 条参数化用例）与 24 条迁移用例，TS/Go 双端必须给出完全一致的结论与诊断。

最小示例见 [valid.json](examples/valid.json) 与 [invalid.json](examples/invalid.json)；完整用例在 [fixtures/cases.json](fixtures/cases.json)（`fixtures/cases/` 下的文件必须在该文件中登记）。

```bash
# 从仓库根执行
pnpm test:contracts   # TS/Go 契约与一致性校验
pnpm test:go          # Go vet + 全部 Go 测试（含矩阵复算）
pnpm test:ts          # 各 TS 包单元测试
pnpm verify           # 完整构建、Lint、测试、契约校验与打包冒烟

# 直接运行跨语言矩阵 CLI
go run ./cmd/kdocvalidate schema/kdoc/fixtures/cases.json schema/kdoc/schema.json
go run ./cmd/kdocmigrate schema/kdoc/migration/cases.json schema/kdoc/schema.json
```

版本迁移与无损复制规则见 [MIGRATION.md](MIGRATION.md)。
