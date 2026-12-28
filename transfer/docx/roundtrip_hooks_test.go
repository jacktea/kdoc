package docx_test

import (
	"archive/zip"
	"bytes"
	"context"
	"io"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
)

func TestZeroValueOptionsByteIdenticalAndNoDocProps(t *testing.T) {
	t.Parallel()

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "h-1",
				"attrs":   map[string]any{"level": float64(1), "numbering": true},
				"content": []any{map[string]any{"type": "text", "text": "Intro"}},
			},
			map[string]any{
				"type":    "paragraph",
				"id":      "p-1",
				"content": []any{map[string]any{"type": "text", "text": "Hello world"}},
			},
			map[string]any{
				"type":    "codeBlock",
				"id":      "cb-1",
				"attrs":   map[string]any{"language": "go"},
				"content": []any{map[string]any{"type": "text", "text": "println(1)"}},
			},
		},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-zero", Locale: "zh-CN", Title: "Zero Opt", Body: body,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle: %v", err)
	}
	res1, err := docx.ExportSingleDocument(bundle, docx.Options{})
	if err != nil {
		t.Fatalf("Export #1: %v", err)
	}
	res2, err := docx.ExportSingleDocument(bundle, docx.Options{})
	if err != nil {
		t.Fatalf("Export #2: %v", err)
	}
	if !bytes.Equal(res1.Data, res2.Data) {
		t.Fatalf("zero-value docx export is not byte-for-byte deterministic")
	}
	parts := validateAllXMLParts(t, res1.Data)
	if _, ok := parts["docProps/core.xml"]; ok {
		t.Fatalf("zero-value export must not emit docProps/core.xml")
	}
	if _, ok := parts["docProps/custom.xml"]; ok {
		t.Fatalf("zero-value export must not emit docProps/custom.xml")
	}
	if strings.Contains(string(parts["word/styles.xml"]), "DFHeadingNum") {
		t.Fatalf("zero-value export must not emit DFHeadingNum style")
	}
	if strings.Contains(string(parts["word/document.xml"]), "DFHeadingNum") {
		t.Fatalf("zero-value export must not emit DFHeadingNum run style")
	}
}

func TestStartsWithH1PenetratesSection(t *testing.T) {
	t.Parallel()

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "section",
				"id":   "sec-1",
				"content": []any{
					map[string]any{
						"type":    "heading",
						"id":      "h-sec-1",
						"attrs":   map[string]any{"level": float64(1)},
						"content": []any{map[string]any{"type": "text", "text": "Chapter One"}},
					},
				},
			},
		},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-sec-h1", Locale: "zh-CN", Title: "Should Not Duplicate", Body: body,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle: %v", err)
	}
	res, err := docx.ExportSingleDocument(bundle, docx.Options{
		PrependTitleIfMissing: true,
		RoundTrip:             &docx.RoundTripRenderOptions{},
	})
	if err != nil {
		t.Fatalf("ExportSingleDocument: %v", err)
	}
	parts := validateAllXMLParts(t, res.Data)
	docXML := string(parts["word/document.xml"])
	if strings.Contains(docXML, "Should Not Duplicate") {
		t.Fatalf("startsWithH1 failed to penetrate top-level section:\n%s", docXML)
	}
	if got := strings.Count(docXML, `<w:pStyle w:val="Heading1"/>`); got != 1 {
		t.Fatalf("expected exactly 1 Heading1, got %d:\n%s", got, docXML)
	}
}

func TestDocPropsRegistrationInRelsAndContentTypes(t *testing.T) {
	t.Parallel()

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "Body"}}},
		},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-props", Locale: "zh-CN", Title: "Props Doc", Body: body,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle: %v", err)
	}
	res, err := docx.ExportSingleDocument(bundle, docx.Options{
		DocProps: &docx.DocProperties{
			Core: &docx.CoreProperties{
				Title:       "Props Doc",
				Creator:     "DocFabric",
				Description: "Spec overview [df-rt:v1:exp-123]",
				Created:     "2026-01-01T00:00:00Z",
				Modified:    "2026-01-01T00:00:00Z",
			},
			Custom: []docx.CustomProperty{
				{Name: "df_rt_version", Value: "1"},
				{Name: "df_rt_export_id", Value: "exp-123"},
				{Name: "df_rt_mode", Value: "collaboration"},
			},
		},
	})
	if err != nil {
		t.Fatalf("ExportSingleDocument: %v", err)
	}
	parts := validateAllXMLParts(t, res.Data)
	coreXML := string(parts["docProps/core.xml"])
	customXML := string(parts["docProps/custom.xml"])
	rootRels := string(parts["_rels/.rels"])
	contentTypes := string(parts["[Content_Types].xml"])

	if !strings.Contains(coreXML, "[df-rt:v1:exp-123]") {
		t.Fatalf("core.xml missing fallback fingerprint: %s", coreXML)
	}
	if !strings.Contains(customXML, `name="df_rt_export_id"`) || !strings.Contains(customXML, `exp-123`) {
		t.Fatalf("custom.xml missing df_rt_export_id: %s", customXML)
	}
	for _, want := range []string{`Target="docProps/core.xml"`, `Target="docProps/custom.xml"`} {
		if !strings.Contains(rootRels, want) {
			t.Fatalf("_rels/.rels missing %s: %s", want, rootRels)
		}
	}
	for _, want := range []string{`PartName="/docProps/core.xml"`, `PartName="/docProps/custom.xml"`} {
		if !strings.Contains(contentTypes, want) {
			t.Fatalf("[Content_Types].xml missing %s: %s", want, contentTypes)
		}
	}
}

func TestHeadingNumberingReversibleStripping(t *testing.T) {
	t.Parallel()

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "heading", "id": "h1",
				"attrs":   map[string]any{"level": float64(1), "numbering": true},
				"content": []any{map[string]any{"type": "text", "text": "Overview"}},
			},
			map[string]any{
				"type": "heading", "id": "h2",
				"attrs":   map[string]any{"level": float64(2), "numbering": true, "numberingStart": float64(5)},
				"content": []any{map[string]any{"type": "text", "text": "Architecture"}},
			},
			map[string]any{
				"type": "heading", "id": "h3",
				"attrs":   map[string]any{"level": float64(1)},
				"content": []any{map[string]any{"type": "text", "text": "2026 Roadmap"}},
			},
		},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-num-rt", Locale: "zh-CN", Title: "Num RT", Body: body,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle: %v", err)
	}
	res, err := docx.ExportSingleDocument(bundle, docx.Options{
		RoundTrip: &docx.RoundTripRenderOptions{MarkHeadingNumbers: true},
	})
	if err != nil {
		t.Fatalf("ExportSingleDocument: %v", err)
	}
	parsed, err := docx.Parse(res.Data, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{StripHeadingNumbers: true},
	})
	if err != nil {
		t.Fatalf("docx.Parse: %v", err)
	}
	blocks := parsed.Body["content"].([]any)
	h0 := blocks[0].(map[string]any)
	if got := inlinePlainText(h0["content"]); got != "Overview" {
		t.Fatalf("expected stripped heading 0 'Overview', got %q", got)
	}
	if h0["attrs"].(map[string]any)["numbering"] != true {
		t.Fatalf("expected numbering=true on heading 0, got %+v", h0["attrs"])
	}
	h1 := blocks[1].(map[string]any)
	if got := inlinePlainText(h1["content"]); got != "Architecture" {
		t.Fatalf("expected stripped heading 1 'Architecture', got %q", got)
	}
	h1Attrs := h1["attrs"].(map[string]any)
	if h1Attrs["numbering"] != true || h1Attrs["numberingStart"] != float64(5) {
		t.Fatalf("expected numbering=true & numberingStart=5 on heading 1, got %+v", h1Attrs)
	}
	h2 := blocks[2].(map[string]any)
	if got := inlinePlainText(h2["content"]); got != "2026 Roadmap" {
		t.Fatalf("must not strip year prefix from '2026 Roadmap', got %q", got)
	}

	// Verify pure helper fallback when DFHeadingNum style is stripped (e.g. Google Docs).
	if pfx, rest, ok := docx.StripHeadingNumberPrefix("1.5 Architecture", 2, 2); !ok || pfx != "1.5 " || rest != "Architecture" {
		t.Fatalf("StripHeadingNumberPrefix(1.5) = (%q, %q, %v)", pfx, rest, ok)
	}
	if _, _, ok := docx.StripHeadingNumberPrefix("2026 Roadmap", 1, 2); ok {
		t.Fatalf("StripHeadingNumberPrefix must not strip '2026 Roadmap'")
	}
}

func TestRelaxedCodeBlockChineseFidelityAndEditedCaption(t *testing.T) {
	t.Parallel()

	// 1. Code block whose Chinese comment run lost monospace font (e.g. Word/WPS font substitution).
	docXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:tbl>
      <w:tblPr>
        <w:tblW w:w="9028" w:type="dxa"/>
        <w:tblBorders>
          <w:top w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
          <w:left w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
          <w:bottom w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
          <w:right w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/>
        </w:tblBorders>
      </w:tblPr>
      <w:tblGrid><w:gridCol w:w="9028"/></w:tblGrid>
      <w:tr><w:tc>
        <w:tcPr><w:tcW w:w="9028" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="F8FAFC"/></w:tcPr>
        <w:p><w:r><w:rPr><w:rFonts w:ascii="PingFang SC" w:eastAsia="PingFang SC"/><w:b/><w:color w:val="64748B"/></w:rPr><w:t>go</w:t></w:r></w:p>
        <w:p><w:r><w:rPr><w:rFonts w:ascii="Microsoft YaHei" w:eastAsia="Microsoft YaHei"/></w:rPr><w:t>// 中文注释保真</w:t></w:r></w:p>
        <w:p><w:r><w:rPr><w:rFonts w:ascii="Consolas"/></w:rPr><w:t>fmt.Println("你好")</w:t></w:r></w:p>
      </w:tc></w:tr>
    </w:tbl>
  </w:body>
</w:document>`
	pkg := buildCustomDocx(t, map[string]string{"word/document.xml": docXML})

	// Strict default parser treats it as 1x1 table (preserving zero-regression legacy contract).
	strictParsed, err := docx.Parse(pkg, docx.ParseOptions{})
	if err != nil {
		t.Fatalf("strict Parse: %v", err)
	}
	if strictParsed.Body["content"].([]any)[0].(map[string]any)["type"] != "table" {
		t.Fatalf("default parser should remain unchanged")
	}

	// Opt-in RelaxedCodeBlockDetection preserves it as codeBlock with Chinese text intact.
	rtParsed, err := docx.Parse(pkg, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{RelaxedCodeBlockDetection: true},
	})
	if err != nil {
		t.Fatalf("roundtrip Parse: %v", err)
	}
	blk := rtParsed.Body["content"].([]any)[0].(map[string]any)
	if blk["type"] != "codeBlock" {
		t.Fatalf("expected codeBlock with RelaxedCodeBlockDetection, got %+v", blk)
	}
	if txt := inlinePlainText(blk["content"]); !strings.Contains(txt, "中文注释保真") || !strings.Contains(txt, "你好") {
		t.Fatalf("lost Chinese text in codeBlock: %q", txt)
	}

	// 2. Edited image caption folds into altText when PreferEditedImageCaption is enabled.
	pngBytes := makeTestPNG(100, 50)
	imgBody := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{"type": "image", "id": "img1", "attrs": map[string]any{"assetId": "a1", "altText": "Old Caption"}},
		},
	}
	bundle, _ := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-cap-edit", Locale: "zh-CN", Title: "Cap", Body: imgBody,
	}, transfer.FuncResolver{
		Asset: func(_ context.Context, assetID string) (*transfer.ExportAsset, error) {
			return &transfer.ExportAsset{AssetID: assetID, Filename: "a.png", MediaType: "image/png", ByteSize: int64(len(pngBytes)), Data: pngBytes}, nil
		},
	})
	exp, err := docx.ExportSingleDocument(bundle, docx.Options{})
	if err != nil {
		t.Fatalf("ExportSingleDocument image: %v", err)
	}
	// Replace visible Caption text while leaving docPr descr="Old Caption".
	editedBytes := replaceZipEntryText(t, exp.Data, "word/document.xml",
		`>Old Caption</w:t>`, `>Edited Caption</w:t>`)
	capParsed, err := docx.Parse(editedBytes, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{PreferEditedImageCaption: true},
	})
	if err != nil {
		t.Fatalf("docx.Parse edited caption: %v", err)
	}
	capBlocks := capParsed.Body["content"].([]any)
	if len(capBlocks) != 1 || capBlocks[0].(map[string]any)["type"] != "image" {
		t.Fatalf("expected single folded image block, got %+v", capBlocks)
	}
	if got := capBlocks[0].(map[string]any)["attrs"].(map[string]any)["altText"]; got != "Edited Caption" {
		t.Fatalf("expected updated altText 'Edited Caption', got %q", got)
	}
}

func replaceZipEntryText(t *testing.T, zipData []byte, entryName, oldSub, newSub string) []byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(zipData), int64(len(zipData)))
	if err != nil {
		t.Fatalf("zip.NewReader: %v", err)
	}
	var out bytes.Buffer
	zw := zip.NewWriter(&out)
	replaced := false
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open %s: %v", f.Name, err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read %s: %v", f.Name, err)
		}
		if f.Name == entryName {
			s := string(data)
			if !strings.Contains(s, oldSub) {
				t.Fatalf("entry %s missing %q", entryName, oldSub)
			}
			data = []byte(strings.ReplaceAll(s, oldSub, newSub))
			replaced = true
		}
		w, err := zw.Create(f.Name)
		if err != nil {
			t.Fatalf("create %s: %v", f.Name, err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatalf("write %s: %v", f.Name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip: %v", err)
	}
	if !replaced {
		t.Fatalf("entry %s not found", entryName)
	}
	return out.Bytes()
}
