# DocFabric 原生包（`.dfpkg`）载荷契约

本目录定义 DocFabric 原生无损导入导出包（`.dfpkg`，媒体类型 `application/vnd.docfabric.package+zip`）的 JSON 载荷契约。`.dfpkg` 是 ZIP 归档，根 `manifest.json` 描述包类型、范围、版本、统计与文件校验和，其余 JSON 资源与 KDoc 正文遵循对应 Schema。

## Schema 文件

| 文件                    | `$id`                                                            | 校验目标                                                    |
| ----------------------- | ---------------------------------------------------------------- | ----------------------------------------------------------- |
| `manifest.schema.json`  | `https://docfabric.dev/schemas/package/v1/manifest.schema.json`  | 包根 `manifest.json`                                        |
| `space.schema.json`     | `https://docfabric.dev/schemas/package/v1/space.schema.json`     | `space.json`（仅 `kind="space"`）                           |
| `document.schema.json`  | `https://docfabric.dev/schemas/package/v1/document.schema.json`  | `documents/<docId>/document.json`                           |
| `variant.schema.json`   | `https://docfabric.dev/schemas/package/v1/variant.schema.json`   | `documents/<docId>/variants/<locale>.json`（正文引用 KDoc） |
| `resources.schema.json` | `https://docfabric.dev/schemas/package/v1/resources.schema.json` | `#/$defs/{assets,drawings,snippets,files,boards}` 资源清单  |

### 归档结构

- `manifest.json`：必填字段包括 `format`（`docfabric.package`）、`formatVersion`、`kind`（`space`/`document`）、`scope`（`full`/`subtree`/`document`）、`kdocSchemaVersion`、`exportedAt`、`contentMode`（`working_copy`/`approved`）、`locales`、`source`、`stats`、`files`。`files[]` 记录除 `manifest.json` 之外的每个归档成员路径、SHA-256 与字节数。
- `space.json`：`kind="space"` 时包含 `space` 元数据与按先序排列的 `nodes`（文件夹/文档节点）。
- `documents/<docId>/document.json`：文档元数据（`originalId` 等），`documentKind` 可选值为 `kdoc`/`file`/`board`（省略按 `kdoc` 处理）。
- `documents/<docId>/variants/<locale>.json`：locale 变体，包含 `locale`、`title`、`audience`、`sourceState`、`sourceRevisionNo` 与 `body`；`body` 必须通过 KDoc V1 严格校验。
- `resources/{assets,drawings,snippets,files,boards}.json`：资源清单。图片、画板、文件和看板二进制内容存放于 `blobs/<sha256>`，资源项中的 `blobPath` 必须为 `blobs/<对应 sha256>`。
- `files` 与 `boards` 资源及 `documentKind: "file" | "board"` 属于 `formatVersion: 2` 能力；`formatVersion` 当前支持 `1` 和 `2`，`formatVersion: 1` 归档中出现 V2 专属资源或文档类型会被拒绝。

## 版本与兼容性策略

- `formatVersion` 当前接受 `1` 与 `2`；其它值在结构层拒绝（`> 2` 或 `0` 等）。`kdocSchemaVersion` 固定为 `1`，其它值拒绝。
- `formatVersion: 2` 在 V1 基础上扩展文件资源与看板资源（`resources/files.json`、`resources/boards.json` 及 `file`/`board` 文档类型）。V1 归档不得包含 V2 专属条目。
- 包外层对象（`manifest.json`、`space.json`、`document.json`、`variant.json` 顶层与 `resources` 顶层）未设置 `additionalProperties: false`，同版本新增的可选字段可被旧实现忽略；文档正文 `body` 与 Snippet 正文仍按 KDoc V1 严格封闭校验。
- 结构校验之外还有语义补检：例如 manifest `files[]` 路径安全/去重/不得包含 `manifest.json`、`kind` 与 `scope` 的一致性、V1 不得声明 `fileCount`/`boardCount`、资源列表重复 ID、`blobPath` 与 `sha256` 一致、看板 `approved` 必须带 `sourceVersion`、Snippet/变体正文 KDoc 合法性等。
- JS 与 Go 两端只使用共同支持的 Schema 关键字和 RE2/ES 兼容正则；两端对同一用例的结论与诊断保持一致。

## 校验入口

- TypeScript：[scripts/package-contract.mjs](../../scripts/package-contract.mjs)（导出 `createPackageValidator` 与 `runPackageMatrix`）。
- Go：[transfer/pkgschema](../../transfer/pkgschema)（`Validate(target, input)`、`RunMatrix(casesPath)`）与 [cmd/pkgvalidate](../../cmd/pkgvalidate)。
- 共享矩阵：`schema/dfpkg/fixtures/cases.json`，当前包含 48 条用例，覆盖 `manifest`、`space`、`document`、`variant`、`assets`、`drawings`、`snippets`、`files`、`boards` 九类目标。

```bash
# 从仓库根执行
node scripts/package-contract.mjs
go run ./cmd/pkgvalidate schema/dfpkg/fixtures/cases.json
pnpm test:contracts   # 包含 TS/Go 包契约一致性测试
```

`transfer/nativepkg` 在写入与读取归档时执行完整的流式编码、解码、ZIP 炸弹与路径安全防护、`manifest.files[]` 完整性校验、资源引用重映射与 Slug 去重。
