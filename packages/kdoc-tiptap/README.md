# KDoc / Tiptap Adapter

`@jacktea/kdoc-tiptap` 提供 KDoc V1 与 Tiptap JSON 之间的纯数据双向转换、KDoc 校验辅助、块权限与文档组合工具。KDoc V1 是唯一持久领域格式；Tiptap JSON 只供编辑器内存使用，提交前必须反向转换为 KDoc 并经过校验。

## 安装

```bash
pnpm add @jacktea/kdoc-tiptap
```

## 子路径导出

| 入口                               | 内容                                                                                      |
| ---------------------------------- | ----------------------------------------------------------------------------------------- |
| `@jacktea/kdoc-tiptap`             | `validateKdocDocument`、`kdocToTiptap`、`tiptapToKdoc`、`nodeSpecs` 与 KDoc/Tiptap 类型   |
| `@jacktea/kdoc-tiptap/permissions` | 块权限位、权限配置/解析器、`resolveBlockPermissions`、`validateBlockPermissionChanges` 等 |
| `@jacktea/kdoc-tiptap/compose`     | `composeKdocDocuments`、`decomposeKdocDocument` 及来源映射/权限/边界策略类型              |
| `@jacktea/kdoc-tiptap/schema.json` | 构建时复制的 KDoc V1 JSON Schema，可离线读取                                              |

## 双向转换

```ts
import {
  validateKdocDocument,
  kdocToTiptap,
  tiptapToKdoc,
  type AdapterResult,
  type KDocDocument,
  type TiptapDocument,
} from "@jacktea/kdoc-tiptap";

const kdoc: KDocDocument = {
  schema: "kdoc",
  version: 1,
  type: "document",
  content: [
    {
      type: "paragraph",
      id: "p-1",
      content: [{ type: "text", text: "Hello" }],
    },
  ],
};

const checked = validateKdocDocument(kdoc);
if (!checked.ok) {
  console.error(checked.issues);
}

const forward: AdapterResult<TiptapDocument> = kdocToTiptap(kdoc);
if (forward.ok) {
  const backward: AdapterResult<KDocDocument> = tiptapToKdoc(forward.value);
  if (backward.ok) console.log(backward.value);
}
```

三个函数都同步返回 `{ ok: true, value }` 或 `{ ok: false, issues: [{ path, code, message }] }`。失败时没有部分结果，`path` 是输入上的 JSON Pointer（根为 `""`）。`validateKdocDocument` 只做校验并返回输入副本，不转换为 Tiptap 结构。

## 映射规则

- 根 `document` ↔ `doc`；`divider` ↔ `horizontalRule`。
- 所有块节点（含 `listItem`、`tableRow`、`tableCell`、`step`、`tab`、`column`）的 `id` ↔ `attrs.id`；其余节点与 Marks 的名称、属性、数组顺序和文本分段保持不变。
- 空 `doc` / `paragraph` / `heading` / `codeBlock` 可以省略编辑器 `content`，反向转换恢复为空数组。缺失的 ID 不会自动生成；未知节点、Mark、属性、空值属性或非法父子关系均 fail-closed，不做静默清洗。
- `documentLink` 保留作者文字、格式与 occurrence 属性；两个方向都会拒绝重叠或不连续的 occurrence。
- `snippetRef` 固定精确正整数 `revision`；`image` 只保留 `assetId` 与可选 `altText`（省略、显式空字符串、具体文本三态不同），不接受 URL 或素材版本字段。
- 链接仅接受 KDoc 允许的协议；非白名单 Embed、HTML 节点、重复块 ID、嵌套超限等都会返回结构化诊断。
- 输入必须是有限、无环的 JSON 值，最大嵌套深度 128；拒绝访问器、稀疏数组及非 JSON 值。转换结果与输入独立，不执行 I/O、随机 ID 生成、引用解析或业务权限判断。

## 权限与组合

`@jacktea/kdoc-tiptap/permissions` 定义与 Go `kdoc` 包一致的块级权限模型：

- `BlockPermissionBits` 包含 `edit`、`delete`、`move`、`insertBefore`、`insertAfter`、`insertChild` 六个位。
- 预设 `editable` / `readonly`，支持按 `blockId` 静态覆盖与动态 `resolve` 回调。
- `validateBlockPermissionChanges(baseDoc, nextDoc, policy, options)` 校验变更文档中是否出现越权修改，并支持宿主提供的 `structureConstraint`。

`@jacktea/kdoc-tiptap/compose` 用于将多个来源文档（可固定 revision、只读、带模板头 section）组装为合法 KDoc，并生成可逆的 `sourceMap`；`decomposeKdocDocument` 可按来源拆回并返回插入块与权限违规。

## 正式合同与生成

领域来源为 [schema/kdoc/schema.json](../../schema/kdoc/schema.json)（说明见 [schema/kdoc/README.md](../../schema/kdoc/README.md)）。`scripts/kdoc-tiptap-codegen.mjs` 生成静态 Ajv 校验器与节点元数据，生成文件位于 `src/generated/` 并随仓库提交；生成器输出无 Node、`require`、`eval` 或运行时编译依赖。

```bash
node scripts/kdoc-tiptap-codegen.mjs write   # 更新生成产物
node scripts/kdoc-tiptap-codegen.mjs check   # 校验生成产物与 Schema 一致
```

## 测试与构建

```bash
pnpm --dir packages/kdoc-tiptap test
pnpm --dir packages/kdoc-tiptap lint
pnpm --dir packages/kdoc-tiptap build
pnpm test:contracts   # 根目录，覆盖 TS/Go 跨语言矩阵
```

测试覆盖共享 fixture 全矩阵、所有节点与 Marks、嵌套 ID、空容器、AltText 三态、输入隔离、非法节点/属性/链接诊断，以及权限解析和文档组合/拆解。业务批准状态、实体存在、作用域/权限与素材版本绑定仍由宿主或发布流程处理。
