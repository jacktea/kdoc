# `transfer/docxroundtrip/testdata`

本目录存放 Word 往返导出/导入测试使用的样本与快照。

## 基线导出样本（自动化生成）

`baseline/` 下存放由测试辅助函数 `buildStandardSampleRequest`（`samples_test.go`）确定性生成的标准样本及对应快照：

- `baseline/sample-collaboration.docx` + `baseline/sample-collaboration.snapshot.json`
- `baseline/sample-review.docx` + `baseline/sample-review.snapshot.json`

在仓库根目录重新生成：

```bash
CGO_ENABLED=0 GOTOOLCHAIN=local go test ./transfer/docxroundtrip -run TestGenerateOrVerifyBaselineSamples -update
```

不带 `-update` 运行同一测试会逐字节校验基线 `.docx`（图片栅格化条目除外）与快照，并验证基线文件可被往返解析钩子正常解析。相关回归测试：

```bash
go test ./transfer/docxroundtrip
```

## 真实客户端编辑回存样本（待补充）

当前仓库只提交了确定性基线样本；`clients/` 下的真实客户端回存样本尚未收集。需要通过人工在以下客户端打开 `baseline/*.docx`，编辑、重排、克隆、拆分/合并、插入图片/批注并另存后，按表格回存：

| 客户端                      | 建议存放目录           | 必测操作                                                                                   |
| --------------------------- | ---------------------- | ------------------------------------------------------------------------------------------ |
| Microsoft Word (Windows)    | `clients/word-win/`    | 改字、中文代码块、插图、重排、复制克隆、拆分/合并、只读条目修改、`review` 仅批注、修订模式 |
| Microsoft Word (macOS)      | `clients/word-mac/`    | 同上（关注字体替换与中文输入噪声）                                                         |
| WPS Writer                  | `clients/wps/`         | 同上（关注 `custom.xml` / 短书签存活与图片重编码 `dHash`）                                 |
| LibreOffice Writer          | `clients/libreoffice/` | 同上（关注表级/段内书签边界偏移与 `core.xml` 兜底）                                        |
| Google Docs（导出 `.docx`） | `clients/google-docs/` | 上传编辑再导出 `.docx`（验证指纹全部丢失时的降级对齐与图片召回）                           |

`TestSyntheticFiveClientsRegressionMatrix` 目前使用合成的五客户端模拟样本覆盖上述编辑噪声与差异对齐场景，不依赖这些人工样本。
