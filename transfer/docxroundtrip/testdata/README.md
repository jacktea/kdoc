# `pkg/transfer/docxroundtrip/testdata`

## 基线导出样本（自动化生成）

`baseline/` 下存放由测试辅助函数 `buildStandardSampleRequest`（`samples_test.go`）确定性生成的标准样本及对应快照：

- `baseline/sample-collaboration.docx` + `baseline/sample-collaboration.snapshot.json`
- `baseline/sample-review.docx` + `baseline/sample-review.snapshot.json`

再生命令（在 `pkg/` 目录下）：

```bash
CGO_ENABLED=0 GOTOOLCHAIN=local go test ./transfer/docxroundtrip -run TestGenerateOrVerifyBaselineSamples -update
```

## 待人工真机编辑回存清单（供 P2-T187 / S3 回归使用）

以下多办公客户端真机样本需由人工打开 `baseline/*.docx`，执行编辑、重排、克隆、拆分、合并、插入图片/批注并另存后，回存至对应子目录：

| 客户端 | 建议存放目录 | 必测操作 |
| --- | --- | --- |
| Microsoft Word (Windows) | `clients/word-win/` | 改字、中文代码块、插图、重排、复制克隆、拆分/合并、只读条目修改、`review` 仅批注、修订模式 |
| Microsoft Word (macOS) | `clients/word-mac/` | 同上（关注字体替换与中文输入噪声） |
| WPS Writer | `clients/wps/` | 同上（关注 `custom.xml` / 短书签存活与图片重编码 `dHash`） |
| LibreOffice Writer | `clients/libreoffice/` | 同上（关注表级/段内书签边界偏移与 `core.xml` 兜底） |
| Google Docs（导出 `.docx`） | `clients/google-docs/` | 上传编辑再导出 `.docx`（验证 L0/L1 全丢场景下 L2/L3/L4 召回） |
