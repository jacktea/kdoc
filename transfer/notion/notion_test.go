package notion_test

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"image"
	"image/color"
	"image/png"
	"io/fs"
	"strings"
	"testing"
	"time"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/markdown"
	"github.com/jacktea/kdoc/transfer/notion"
)

func makeTinyPNG(t *testing.T) []byte {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, 4, 4))
	img.Set(0, 0, color.RGBA{R: 37, G: 99, B: 235, A: 255})
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func makeZip(t *testing.T, entries map[string][]byte) []byte {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for name, data := range entries {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatal(err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

func TestParseNotionMarkdownAndIDInheritance(t *testing.T) {
	t.Parallel()

	sample := `# Engineering Handbook 0123456789abcdef0123456789abcdef

Owner: Platform Team
Status: Active

<aside>
💡 Keep schemas strictly validated.
</aside>

<aside>
⚠️ Do not ship raw HTML.
</aside>

<details>
<summary>Release checklist</summary>
Run tests before tagging.
</details>

Water is H<sub>2</sub>O and foot<sup>1</sup> with <u>under</u> and <mark>key</mark>.
`
	parsed, err := notion.ParseMarkdown([]byte(sample), notion.ParseOptions{
		FileName: "Engineering Handbook 0123456789abcdef0123456789abcdef.md",
	})
	if err != nil {
		t.Fatalf("ParseMarkdown failed: %v", err)
	}
	if parsed.NotionPageID != "0123456789abcdef0123456789abcdef" {
		t.Fatalf("unexpected page ID: %q", parsed.NotionPageID)
	}
	if parsed.SuggestedTitle != "Engineering Handbook" {
		t.Fatalf("unexpected title: %q", parsed.SuggestedTitle)
	}
	if parsed.Properties["Owner"] != "Platform Team" || parsed.Properties["Status"] != "Active" {
		t.Fatalf("unexpected properties: %+v", parsed.Properties)
	}
	verdict, issues := kdoc.NewFormal().Validate(parsed.Body)
	if verdict != kdoc.VerdictValid {
		t.Fatalf("invalid KDoc: %+v", issues)
	}
	raw, _ := json.Marshal(parsed.Body)
	js := string(raw)
	for _, want := range []string{`"kind":"tip"`, `"kind":"warning"`, `"type":"details"`, `"type":"sub"`, `"type":"sup"`, `"type":"underline"`, `"type":"highlight"`} {
		if !strings.Contains(js, want) {
			t.Fatalf("expected %s in KDoc:\n%s", want, js)
		}
	}

	reimported, err := notion.ParseMarkdown([]byte(sample), notion.ParseOptions{
		FileName:     "Engineering Handbook 0123456789abcdef0123456789abcdef.md",
		PreviousBody: parsed.Body,
	})
	if err != nil {
		t.Fatalf("reimport failed: %v", err)
	}
	if parsed.Body["content"].([]any)[0].(map[string]any)["id"] != reimported.Body["content"].([]any)[0].(map[string]any)["id"] {
		t.Fatal("expected inherited block ID on heading")
	}
}

func TestParseNotionNestedArchiveAndCrossPageLinks(t *testing.T) {
	t.Parallel()

	pngData := makeTinyPNG(t)
	inner := makeZip(t, map[string][]byte{
		"Workspace aaaabbbbccccddddeeeeffff00001111/Home 11112222333344445555666677778888.md":  []byte("# Home\n\nSee [Guide](Guide%2099998888777766665555444433332222.md).\n\n![Pic](pic.png)\n"),
		"Workspace aaaabbbbccccddddeeeeffff00001111/Guide 99998888777766665555444433332222.md": []byte("# Guide\n\nWelcome!\n"),
		"Workspace aaaabbbbccccddddeeeeffff00001111/pic.png":                                   pngData,
		"__MACOSX/._ignore": []byte("junk"),
	})
	outer := makeZip(t, map[string][]byte{
		"Export-Part-1.zip": inner,
	})

	arch, err := notion.ParseArchive(outer, notion.ArchiveParseOptions{})
	if err != nil {
		t.Fatalf("ParseArchive failed: %v", err)
	}
	if arch.State != transfer.ImportArchiveStateReady {
		t.Fatalf("expected ready archive, got %s: %+v", arch.State, arch.BlockingErrors)
	}
	if arch.DocumentCount != 2 || arch.ImageCount != 1 {
		t.Fatalf("unexpected counts: docs=%d imgs=%d", arch.DocumentCount, arch.ImageCount)
	}
	if arch.LinkStats.Resolved != 1 {
		t.Fatalf("expected 1 resolved cross-page link, got %+v", arch.LinkStats)
	}
	for _, doc := range arch.OrderedDocs {
		if verdict, issues := kdoc.NewFormal().Validate(doc.Parsed.Body); verdict != kdoc.VerdictValid {
			t.Fatalf("doc %s invalid: %+v", doc.EntryPath, issues)
		}
	}
	now := time.Now().UTC()
	job := "job-1"
	preview := arch.ToArchiveImportPreview(&job, &now)
	if preview.Format != "archive_notion" || preview.State != transfer.ImportArchiveStateReady {
		t.Fatalf("unexpected preview: %+v", preview)
	}
}

func TestParseNotionArchiveSecurityBoundaries(t *testing.T) {
	t.Parallel()

	// Path traversal must block.
	traversal := makeZip(t, map[string][]byte{
		"../evil.md": []byte("# Evil"),
	})
	arch, err := notion.ParseArchive(traversal, notion.ArchiveParseOptions{})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if arch.State != transfer.ImportArchiveStateBlocked || arch.BlockingErrors[0].Code != transfer.ImportBlockingCodeImportArchiveUnsafe {
		t.Fatalf("expected blocked traversal archive, got %+v", arch)
	}

	// Symlink entry must block (SetMode uses os.ModeSymlink; Go's zip Writer encodes it in ExternalAttrs).
	var symBuf bytes.Buffer
	zw := zip.NewWriter(&symBuf)
	hdr := &zip.FileHeader{Name: "link.md", Method: zip.Deflate}
	hdr.SetMode(fs.ModeSymlink | 0o777)
	w, err := zw.CreateHeader(hdr)
	if err != nil {
		t.Fatal(err)
	}
	_, _ = w.Write([]byte("/etc/passwd"))
	_ = zw.Close()

	symArch, err := notion.ParseArchive(symBuf.Bytes(), notion.ArchiveParseOptions{})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if symArch.State != transfer.ImportArchiveStateBlocked {
		t.Fatalf("expected symlink entry to be blocked, got %+v", symArch.State)
	}

	// Zip bomb exceeding expansion ratio must block.
	bomb := makeZip(t, map[string][]byte{
		"huge.md": bytes.Repeat([]byte("A"), 256*1024),
	})
	bombArch, err := notion.ParseArchive(bomb, notion.ArchiveParseOptions{MaxExpansionRatio: 2, MaxMarkdownEntryBytes: 1 << 20})
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if bombArch.State != transfer.ImportArchiveStateBlocked {
		t.Fatalf("expected zip-bomb expansion to be blocked, got %+v", bombArch.State)
	}
}

func TestParseMarkdownPreservesCodeAndExpandsNestedTags(t *testing.T) {
	t.Parallel()

	md := strings.Join([]string{
		"# Code Safety",
		"",
		"```html",
		"<aside>keep literal</aside>",
		"<details><summary>keep</summary>literal</details>",
		"<sub>not a mark</sub>",
		"```",
		"",
		"Inline `<sup>literal</sup>` and nested <u><sup>combo</sup></u>.",
		"",
		"> <details><summary>Nested Toggle</summary>Inside quote</details>",
		"",
		"End.",
	}, "\n")
	parsed, err := notion.ParseMarkdown([]byte(md), notion.ParseOptions{FileName: "Code Safety.md"})
	if err != nil {
		t.Fatalf("ParseMarkdown failed: %v", err)
	}
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(parsed.Body); err != nil {
		t.Fatal(err)
	}
	s := buf.String()
	if strings.Contains(s, "NOTIONMARK") || strings.Contains(s, "NOTIONDETAILSBLOCK") || strings.Contains(s, "NOTIONFENCE") || strings.Contains(s, "NOTIONCODE") {
		t.Fatalf("leftover placeholder token in body: %s", s)
	}
	if !strings.Contains(s, "<aside>keep literal</aside>") || !strings.Contains(s, "<sup>literal</sup>") {
		t.Fatalf("code examples were mutated: %s", s)
	}
	if !strings.Contains(s, `"type":"underline"`) || !strings.Contains(s, `"type":"sup"`) {
		t.Fatalf("expected nested underline+sup marks: %s", s)
	}
	if !strings.Contains(s, `"type":"details"`) {
		t.Fatalf("expected nested details node to expand: %s", s)
	}
}

func TestNotionMarkdownRoundTripValidation(t *testing.T) {
	t.Parallel()

	md := "# Notion RT\n\n<aside>💡 Callout body</aside>\n\n| L | C | R |\n| :--- | :---: | ---: |\n| 1 | 2 | 3 |\n"
	parsed, err := notion.ParseMarkdown([]byte(md), notion.ParseOptions{FileName: "Notion RT.md"})
	if err != nil {
		t.Fatal(err)
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "rt-notion",
		Locale:     "en",
		Title:      "Notion RT",
		Body:       parsed.Body,
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	mdRes, err := markdown.ExportSingleDocument(bundle, markdown.Options{})
	if err != nil {
		t.Fatal(err)
	}
	reparsed, err := markdown.Parse(mdRes.Data, markdown.ParseOptions{FileName: "rt.md"})
	if err != nil {
		t.Fatalf("re-parse exported markdown failed: %v\nmd:\n%s", err, string(mdRes.Data))
	}
	if err := transfer.ValidateKDocBody(reparsed.Body); err != nil {
		t.Fatalf("round-tripped KDoc invalid: %v", err)
	}
}
