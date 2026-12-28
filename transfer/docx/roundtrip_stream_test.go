package docx_test

import (
	"archive/zip"
	"bytes"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
)

func buildRoundTripStreamDocx(t *testing.T, parts map[string][]byte) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for name, data := range parts {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatalf("create %s: %v", name, err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatalf("write %s: %v", name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip: %v", err)
	}
	return buf.Bytes()
}

func TestRoundTripStreamBookmarksCommentsLocalizedStylesAndCustomProps(t *testing.T) {
	t.Parallel()

	pngBytes := makeTestPNG(120, 60)

	stylesXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
  <w:style w:type="paragraph" w:styleId="CustomCZH1"><w:name w:val="Nadpis1"/><w:basedOn w:val="Normal"/></w:style>
  <w:style w:type="paragraph" w:styleId="DFReqTitle"><w:name w:val="DFReqTitle"/><w:basedOn w:val="Normal"/></w:style>
  <w:style w:type="paragraph" w:styleId="CapCZ"><w:name w:val="Titulek"/><w:basedOn w:val="Normal"/></w:style>
</w:styles>`

	coreXML := `<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <dc:title>Localized Spec</dc:title>
  <dc:description>Summary [df-rt:v1:exp-stream-001]</dc:description>
</cp:coreProperties>`

	customXML := `<?xml version="1.0" encoding="UTF-8"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/custom-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="2" name="df_rt_version"><vt:lpwstr>1</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="3" name="df_rt_export_id"><vt:lpwstr>exp-stream-001</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="4" name="df_rt_scope_type"><vt:lpwstr>specification</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="5" name="df_rt_is_composite"><vt:lpwstr>true</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="6" name="df_rt_scope_id"><vt:lpwstr>spec-master</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="7" name="df_rt_base_rev"><vt:lpwstr>42</vt:lpwstr></property>
  <property fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}" pid="8" name="df_rt_mode"><vt:lpwstr>collaboration</vt:lpwstr></property>
</Properties>`

	commentsXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:comment w:id="10" w:author="Alice" w:initials="AL" w:date="2026-12-27T08:00:00Z">
    <w:p><w:r><w:t>请复核供电指标</w:t></w:r></w:p>
  </w:comment>
  <w:comment w:id="11" w:author="Bob" w:initials="BB" w:date="2026-12-27T09:00:00Z">
    <w:p><w:r><w:t>孤立批注</w:t></w:r></w:p>
  </w:comment>
  <w:comment w:id="12" w:author="Carol" w:initials="CR" w:date="2026-12-27T10:00:00Z">
    <w:p><w:r><w:t>嵌套在删除修订里的闭合批注</w:t></w:r></w:p>
  </w:comment>
</w:comments>`

	relsXML := `<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rImg1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/fig1.png"/>
</Relationships>`

	// Covers:
	// 1. Body-level bookmarkStart + localized Nadpis1 heading + inline bookmarkEnd
	// 2. DFReqTitle + paragraph + w:del containing bookmarkEnd & commentRangeEnd (no half-open span!)
	// 3. Table with tbl-level and tr-level bookmarkStart + spacer paragraph carrying bookmarkEnd
	// 4. Image + caption paragraph carrying bookmarkEnd (folded before closing!)
	// 5. Orphan comment #11 in comments.xml without range markers
	docXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
  xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
  xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
  xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
  xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
    <w:bookmarkStart w:id="1" w:name="_df_s_head"/>
    <w:p>
      <w:pPr><w:pStyle w:val="CustomCZH1"/></w:pPr>
      <w:r><w:t>总体要求</w:t></w:r>
      <w:bookmarkEnd w:id="1"/>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="DFReqTitle"/><w:ind w:left="360"/></w:pPr>
      <w:bookmarkStart w:id="2" w:name="_df_s_req1"/>
      <w:commentRangeStart w:id="10"/>
      <w:r><w:t>[SYS-001] 供电电压</w:t></w:r>
    </w:p>
    <w:p>
      <w:commentRangeStart w:id="12"/>
      <w:r><w:t>保留正文</w:t></w:r>
      <w:del w:author="Dave" w:date="2026-12-27T07:30:00Z">
        <w:r><w:delText>已删文本</w:delText></w:r>
        <w:commentRangeEnd w:id="12"/>
        <w:commentRangeEnd w:id="10"/>
        <w:bookmarkEnd w:id="2"/>
      </w:del>
      <w:r><w:commentReference w:id="10"/></w:r>
    </w:p>
    <w:tbl>
      <w:bookmarkStart w:id="3" w:name="_df_s_tbl"/>
      <w:tr>
        <w:bookmarkStart w:id="4" w:name="_df_b_tblrow"/>
        <w:tc><w:p><w:r><w:t>单元格A</w:t></w:r></w:p></w:tc>
        <w:bookmarkEnd w:id="4"/>
      </w:tr>
    </w:tbl>
    <w:p><w:pPr><w:spacing w:after="80"/></w:pPr><w:bookmarkEnd w:id="3"/></w:p>
    <w:p>
      <w:bookmarkStart w:id="5" w:name="_df_s_img"/>
      <w:r><w:drawing><wp:inline><wp:extent cx="952500" cy="476250"/><wp:docPr id="1" name="Picture 1" descr="原图说明"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rImg1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>
    </w:p>
    <w:p>
      <w:pPr><w:pStyle w:val="CapCZ"/></w:pPr>
      <w:r><w:t>新图注说明</w:t></w:r>
      <w:bookmarkEnd w:id="5"/>
    </w:p>
    <w:bookmarkStart w:id="6" w:name="_df_s_delblk"/>
    <w:del w:author="Eve" w:date="2026-12-27T07:45:00Z">
      <w:p><w:r><w:delText>整段删除</w:delText></w:r></w:p>
      <w:bookmarkEnd w:id="6"/>
    </w:del>
    <w:sectPr/>
  </w:body>
</w:document>`

	pkg := buildRoundTripStreamDocx(t, map[string][]byte{
		"word/document.xml":            []byte(docXML),
		"word/styles.xml":              []byte(stylesXML),
		"word/comments.xml":            []byte(commentsXML),
		"word/_rels/document.xml.rels": []byte(relsXML),
		"word/media/fig1.png":          pngBytes,
		"docProps/core.xml":            []byte(coreXML),
		"docProps/custom.xml":          []byte(customXML),
	})

	// 1. Default zero-value Parse must still emit comment_removed warning and leave RoundTrip nil.
	defParsed, err := docx.Parse(pkg, docx.ParseOptions{})
	if err != nil {
		t.Fatalf("default Parse failed: %v", err)
	}
	if defParsed.RoundTrip != nil {
		t.Fatalf("expected RoundTrip nil in zero-value mode")
	}
	sawCommentRemoved := false
	for _, w := range defParsed.Warnings {
		if w.Code == transfer.ImportWarningCommentRemoved {
			sawCommentRemoved = true
		}
	}
	if !sawCommentRemoved {
		t.Fatalf("expected comment_removed warning in default mode, got %+v", defParsed.Warnings)
	}

	// 2. RoundTrip mode parses everything and suppresses comment_removed.
	rtParsed, err := docx.Parse(pkg, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{
			StripHeadingNumbers:       true,
			RelaxedCodeBlockDetection: true,
			PreferEditedImageCaption:  true,
		},
	})
	if err != nil {
		t.Fatalf("roundtrip Parse failed: %v", err)
	}
	for _, w := range rtParsed.Warnings {
		if w.Code == transfer.ImportWarningCommentRemoved {
			t.Fatalf("roundtrip mode must suppress comment_removed warning, got %+v", rtParsed.Warnings)
		}
	}
	rt := rtParsed.RoundTrip
	if rt == nil {
		t.Fatal("expected non-nil RoundTrip parse data")
	}

	// Verify all 7 df_rt_* custom properties + core.xml description.
	wantCustom := map[string]string{
		"df_rt_version":      "1",
		"df_rt_export_id":    "exp-stream-001",
		"df_rt_scope_type":   "specification",
		"df_rt_is_composite": "true",
		"df_rt_scope_id":     "spec-master",
		"df_rt_base_rev":     "42",
		"df_rt_mode":         "collaboration",
	}
	for k, want := range wantCustom {
		if got := rt.CustomProperties[k]; got != want {
			t.Fatalf("custom prop %s = %q, want %q", k, got, want)
		}
	}
	if !strings.Contains(rt.CoreDescription, "[df-rt:v1:exp-stream-001]") {
		t.Fatalf("unexpected CoreDescription: %q", rt.CoreDescription)
	}

	// Verify localized heading Nadpis1 -> heading 1 and DFReqTitle meta.
	blocks := rtParsed.Body["content"].([]any)
	if len(blocks) != 5 {
		t.Fatalf("expected 5 top-level blocks (heading, reqTitle, reqBody, table, image), got %d: %+v", len(blocks), blocks)
	}
	if blocks[0].(map[string]any)["type"] != "heading" {
		t.Fatalf("expected Nadpis1 mapped to heading, got %+v", blocks[0])
	}
	if rt.BlockMeta[0].StyleName != "heading 1" {
		t.Fatalf("expected normalized style name 'heading 1', got %q", rt.BlockMeta[0].StyleName)
	}
	if !rt.BlockMeta[1].IsReqTitleStyle || rt.BlockMeta[1].IndentTwips != 360 {
		t.Fatalf("expected DFReqTitle meta with indent 360, got %+v", rt.BlockMeta[1])
	}
	// Verify deleted text never leaked into paragraph body.
	if bodyTxt := inlinePlainText(blocks[2].(map[string]any)["content"]); strings.Contains(bodyTxt, "已删文本") || bodyTxt != "保留正文" {
		t.Fatalf("unexpected reqBody text %q", bodyTxt)
	}
	// Verify edited caption folded into image altText.
	if alt := blocks[4].(map[string]any)["attrs"].(map[string]any)["altText"]; alt != "新图注说明" {
		t.Fatalf("expected folded caption '新图注说明', got %v", alt)
	}

	// Verify bookmark spans (none half-open!).
	bmByName := map[string]docx.RoundTripBookmarkSpan{}
	for _, bm := range rt.Bookmarks {
		bmByName[bm.Name] = bm
		if bm.Unclosed {
			t.Fatalf("bookmark %s must not be unclosed: %+v", bm.Name, bm)
		}
	}
	if bm := bmByName["_df_s_head"]; bm.StartBlock != 0 || bm.EndBlock != 0 || bm.Empty {
		t.Fatalf("_df_s_head = %+v, want [0..0]", bm)
	}
	if bm := bmByName["_df_s_req1"]; bm.StartBlock != 1 || bm.EndBlock != 2 || bm.Empty {
		t.Fatalf("_df_s_req1 = %+v, want [1..2]", bm)
	}
	if bm := bmByName["_df_s_tbl"]; bm.StartBlock != 3 || bm.EndBlock != 3 || bm.Empty {
		t.Fatalf("_df_s_tbl = %+v, want [3..3]", bm)
	}
	if bm := bmByName["_df_b_tblrow"]; bm.StartBlock != 3 || bm.EndBlock != 3 || bm.Empty {
		t.Fatalf("_df_b_tblrow = %+v, want [3..3]", bm)
	}
	if bm := bmByName["_df_s_img"]; bm.StartBlock != 4 || bm.EndBlock != 4 || bm.Empty {
		t.Fatalf("_df_s_img = %+v, want [4..4]", bm)
	}
	if bm := bmByName["_df_s_delblk"]; !bm.Empty {
		t.Fatalf("_df_s_delblk expected empty span, got %+v", bm)
	}

	// Verify comments (10 anchored [1..2], 11 unanchored, 12 anchored [2..2]).
	if len(rt.Comments) != 3 {
		t.Fatalf("expected 3 comments, got %+v", rt.Comments)
	}
	if rt.Comments[0].Author != "Alice" || !rt.Comments[0].Anchored || rt.Comments[0].StartBlock != 1 || rt.Comments[0].EndBlock != 2 {
		t.Fatalf("comment 10 = %+v", rt.Comments[0])
	}
	if rt.Comments[1].Anchored || rt.Comments[1].StartBlock != -1 {
		t.Fatalf("comment 11 should be unanchored: %+v", rt.Comments[1])
	}
	if !rt.Comments[2].Anchored || rt.Comments[2].StartBlock != 2 || rt.Comments[2].EndBlock != 2 {
		t.Fatalf("comment 12 (closed inside w:del) = %+v", rt.Comments[2])
	}

	// Verify tracked changes summary captured both deletions.
	if len(rt.TrackedChanges) != 2 {
		t.Fatalf("expected 2 tracked change summaries, got %+v", rt.TrackedChanges)
	}
	if rt.TrackedChanges[0].Kind != "del" || rt.TrackedChanges[0].Author != "Dave" || !strings.Contains(rt.TrackedChanges[0].Text, "已删文本") {
		t.Fatalf("tracked[0] = %+v", rt.TrackedChanges[0])
	}
}

func TestRoundTripConsecutiveListsAcrossSectionsIsolateBookmarks(t *testing.T) {
	t.Parallel()

	numberingXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="1">
    <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
  </w:abstractNum>
  <w:abstractNum w:abstractNumId="2">
    <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl>
  </w:abstractNum>
  <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
  <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
</w:numbering>`
	docXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:bookmarkStart w:id="1" w:name="_df_s_a"/>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Sec A item</w:t></w:r></w:p>
    <w:bookmarkEnd w:id="1"/>
    <w:bookmarkStart w:id="2" w:name="_df_s_b"/>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>Sec B item</w:t></w:r></w:p>
    <w:bookmarkEnd w:id="2"/>
  </w:body>
</w:document>`
	raw := buildRoundTripStreamDocx(t, map[string][]byte{
		"[Content_Types].xml":          []byte(`<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>`),
		"_rels/.rels":                  []byte(`<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`),
		"word/_rels/document.xml.rels": []byte(`<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>`),
		"word/numbering.xml":           []byte(numberingXML),
		"word/document.xml":            []byte(docXML),
	})
	parsed, err := docx.Parse(raw, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{},
	})
	if err != nil {
		t.Fatalf("ParseDocument: %v", err)
	}
	bmByName := map[string]docx.RoundTripBookmarkSpan{}
	for _, bm := range parsed.RoundTrip.Bookmarks {
		bmByName[bm.Name] = bm
	}
	if a := bmByName["_df_s_a"]; a.StartBlock != 0 || a.EndBlock != 0 {
		t.Fatalf("_df_s_a must stay strictly on block 0, got %+v", a)
	}
	if b := bmByName["_df_s_b"]; b.StartBlock != 1 || b.EndBlock != 1 {
		t.Fatalf("_df_s_b must stay strictly on block 1, got %+v", b)
	}
}

func TestNestedListReturningToSameTopLevelStaysUnified(t *testing.T) {
	t.Parallel()

	numberingXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:abstractNum w:abstractNumId="1">
    <w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl>
    <w:lvl w:ilvl="1"><w:numFmt w:val="decimal"/><w:lvlText w:val="%2."/></w:lvl>
  </w:abstractNum>
  <w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
</w:numbering>`
	docXML := `<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Top 1</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Nested 1.1</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Top 2</w:t></w:r></w:p>
  </w:body>
</w:document>`
	raw := buildRoundTripStreamDocx(t, map[string][]byte{
		"[Content_Types].xml":          []byte(`<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>`),
		"_rels/.rels":                  []byte(`<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`),
		"word/_rels/document.xml.rels": []byte(`<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>`),
		"word/numbering.xml":           []byte(numberingXML),
		"word/document.xml":            []byte(docXML),
	})
	parsed, err := docx.Parse(raw, docx.ParseOptions{RoundTrip: &docx.RoundTripParseOptions{}})
	if err != nil {
		t.Fatalf("Parse: %v", err)
	}
	content, ok := parsed.Body["content"].([]any)
	if !ok {
		t.Fatalf("expected content slice, got %T", parsed.Body["content"])
	}
	if len(content) != 1 {
		t.Fatalf("expected 1 unified top-level bulletList block when returning from nested item, got %d blocks: %+v", len(content), content)
	}
}
