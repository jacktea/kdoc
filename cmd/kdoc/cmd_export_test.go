package main

import (
	"archive/zip"
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jacktea/kdoc/transfer/nativepkg"
)

func assertJSONErrorEnvelope(t *testing.T, raw, wantCode string) {
	t.Helper()
	var env struct {
		OK    *bool `json:"ok"`
		Error struct {
			Code    string `json:"code"`
			Message string `json:"message"`
		} `json:"error"`
	}
	if err := json.Unmarshal([]byte(raw), &env); err != nil {
		t.Fatalf("expected JSON error envelope on stdout, got parse error %v: %q", err, raw)
	}
	if env.OK == nil || *env.OK {
		t.Fatalf("expected ok=false in JSON error envelope, got %q", raw)
	}
	if wantCode != "" && env.Error.Code != wantCode {
		t.Fatalf("expected error.code=%q, got %q (raw=%q)", wantCode, env.Error.Code, raw)
	}
	if env.Error.Message == "" {
		t.Fatalf("expected non-empty error.message in JSON error envelope, got %q", raw)
	}
}

func TestExportWithThemeCustomTemplateAndOpenAPI(t *testing.T) {
	dir := t.TempDir()
	docPath := filepath.Join(dir, "doc.json")
	if err := os.WriteFile(docPath, []byte(`{
		"schema":"kdoc","version":1,"type":"document",
		"content":[
			{"type":"heading","id":"h1","attrs":{"level":1},"content":[{"type":"text","text":"API Guide"}]},
			{"type":"apiRef","id":"a1","attrs":{"apiDefinitionId":"orders","operationId":"getOrder"}}
		]
	}`), 0o644); err != nil {
		t.Fatal(err)
	}
	specPath := filepath.Join(dir, "orders.yaml")
	if err := os.WriteFile(specPath, []byte("openapi: \"3.0.3\"\ninfo:\n  title: Orders\npaths:\n  /orders/{id}:\n    get:\n      operationId: getOrder\n      summary: Get single order\n      responses:\n        \"200\":\n          description: OK\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	themePath := filepath.Join(dir, "theme.json")
	if err := os.WriteFile(themePath, []byte(`{"accentColor":"#7C3AED","headerLeft":"ACME"}`), 0o644); err != nil {
		t.Fatal(err)
	}
	tplPath := filepath.Join(dir, "brand.typ")
	if err := os.WriteFile(tplPath, []byte("#import \"/template-base.typ\" as base\n// brand-wrapper-marker\n#let docfabric-handbook(..args) = base.docfabric-handbook(..args)\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	code, mdOut, errOut := execCLI(t, []string{"export", docPath, "--to", "markdown", "--openapi", "orders=" + specPath}, "")
	if code != exitOK || !strings.Contains(mdOut, "Get single order") {
		t.Fatalf("markdown export with --openapi failed (%d): out=%s err=%s", code, mdOut, errOut)
	}

	code, typOut, errOut := execCLI(t, []string{"export", docPath, "--to", "typst", "--theme", themePath, "--template", tplPath, "--openapi", "orders=" + specPath}, "")
	if code != exitOK || !strings.Contains(typOut, `accent-color: "#7C3AED"`) || !strings.Contains(typOut, `header-left: "ACME"`) || !strings.Contains(typOut, "Get single order") {
		t.Fatalf("typst export with theme/template/openapi failed (%d): out=%s err=%s", code, typOut, errOut)
	}

	if _, err := exec.LookPath("typst"); err == nil {
		pdfPath := filepath.Join(dir, "out.pdf")
		code, _, pdfErr := execCLI(t, []string{"export", docPath, "--to", "pdf", "--theme", themePath, "--template", tplPath, "--openapi", "orders=" + specPath, "-o", pdfPath}, "")
		if code != exitOK {
			t.Fatalf("pdf export with aliased custom template failed (%d): err=%s", code, pdfErr)
		}
		pdfBytes, err := os.ReadFile(pdfPath)
		if err != nil || !bytes.HasPrefix(pdfBytes, []byte("%PDF-")) {
			t.Fatalf("expected valid PDF output, err=%v len=%d", err, len(pdfBytes))
		}
	}
}

// 1x1 transparent PNG bytes.
var samplePNGBytes = []byte{
	0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
	0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
	0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
	0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
	0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41,
	0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
	0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00,
	0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
	0x42, 0x60, 0x82,
}

func buildSingleDocWithAssetDfpkg(t *testing.T, path string) {
	t.Helper()
	imgSum := sha256.Sum256(samplePNGBytes)
	imgSHA := hex.EncodeToString(imgSum[:])
	coverSum := sha256.Sum256(append(append([]byte{}, samplePNGBytes...), []byte("cover")...))
	coverBytes := append(append([]byte{}, samplePNGBytes...), []byte("cover")...)
	coverSHA := hex.EncodeToString(coverSum[:])

	var doc1 map[string]any
	if err := json.Unmarshal([]byte(`{
		"schema":"kdoc","version":1,"type":"document",
		"content":[
			{"type":"heading","id":"h-1","attrs":{"level":1},"content":[{"type":"text","text":"Single Doc Heading"}]},
			{"type":"paragraph","id":"p-1","content":[{"type":"text","text":"Hello single dfpkg"}]},
			{"type":"image","id":"img-1","attrs":{"assetId":"asset-1","altText":"Embedded Diagram"}}
		]
	}`), &doc1); err != nil {
		t.Fatal(err)
	}

	parentNull := (*string)(nil)
	doc1ID := "doc-1"
	slug1 := "single-doc"
	defaultLoc := "en"
	coverID := "cover-1"
	altText := "Embedded Diagram"

	input := nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:        nativepkg.KindSpace,
			Scope:       nativepkg.ScopeFull,
			ContentMode: nativepkg.ContentModeWorkingCopy,
			ExportedAt:  time.Date(2026, 12, 30, 0, 0, 0, 0, time.UTC),
			Locales:     []string{"en"},
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:        "space-single",
				Name:              "Single Space Title",
				Slug:              "single-space",
				Description:       "Single-doc space metadata test",
				DefaultAudience:   "Internal",
				DefaultLocale:     &defaultLoc,
				CoverImageAssetID: &coverID,
			},
			Nodes: []nativepkg.SpaceNode{
				{
					OriginalID:       doc1ID,
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindKDoc,
					ParentOriginalID: parentNull,
					Position:         1,
					DocumentID:       &doc1ID,
				},
			},
		},
		Documents: []nativepkg.DocumentBundle{
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:   doc1ID,
					DocumentKind: nativepkg.DocumentKindKDoc,
					Slug:         &slug1,
				},
				Variants: []nativepkg.Variant{
					{
						Locale:      "en",
						Title:       "Single Doc Title",
						Audience:    "Internal",
						SourceState: nativepkg.ContentModeWorkingCopy,
						Body:        doc1,
					},
				},
			},
		},
		Assets: []nativepkg.AssetEntry{
			{
				OriginalID:     "asset-1",
				Name:           "diagram.png",
				MediaType:      "image/png",
				ByteSize:       int64(len(samplePNGBytes)),
				SHA256:         imgSHA,
				DefaultAltText: &altText,
				BlobPath:       "blobs/" + imgSHA,
			},
			{
				OriginalID: coverID,
				Name:       "cover.png",
				MediaType:  "image/png",
				ByteSize:   int64(len(coverBytes)),
				SHA256:     coverSHA,
				BlobPath:   "blobs/" + coverSHA,
			},
		},
		BlobStreams: map[string]func() (io.ReadCloser, error){
			imgSHA: func() (io.ReadCloser, error) {
				return io.NopCloser(bytes.NewReader(samplePNGBytes)), nil
			},
			coverSHA: func() (io.ReadCloser, error) {
				return io.NopCloser(bytes.NewReader(coverBytes)), nil
			},
		},
	}

	var buf bytes.Buffer
	if _, err := nativepkg.WritePackage(&buf, input); err != nil {
		t.Fatalf("WritePackage: %v", err)
	}
	if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
}

func readZipEntries(t *testing.T, data []byte) map[string][]byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatalf("zip.NewReader: %v", err)
	}
	entries := make(map[string][]byte, len(zr.File))
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatal(err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatal(err)
		}
		entries[f.Name] = b
	}
	return entries
}

func buildSampleDfpkgFile(t *testing.T, path string, multiDoc bool) {
	t.Helper()
	var doc1, doc2 map[string]any
	if err := json.Unmarshal([]byte(sampleValidDoc), &doc1); err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal([]byte(`{
		"schema":"kdoc","version":1,"type":"document",
		"content":[{"type":"heading","id":"h-2","attrs":{"level":1},"content":[{"type":"text","text":"Second Doc"}]},
		{"type":"paragraph","id":"p-2","content":[{"type":"text","text":"Second body"}]}]
	}`), &doc2); err != nil {
		t.Fatal(err)
	}

	var buf bytes.Buffer
	parentNull := (*string)(nil)
	doc1ID := "doc-1"
	doc2ID := "doc-2"
	slug1 := "first-doc"
	slug2 := "second-doc"
	defaultLoc := "en"

	input := nativepkg.PackageInput{
		Config: nativepkg.WriterConfig{
			Kind:        nativepkg.KindSpace,
			Scope:       nativepkg.ScopeFull,
			ContentMode: nativepkg.ContentModeWorkingCopy,
			ExportedAt:  time.Date(2026, 12, 30, 0, 0, 0, 0, time.UTC),
			Locales:     []string{"en"},
		},
		Space: &nativepkg.SpaceSnapshot{
			Space: nativepkg.SpaceMetadata{
				OriginalID:      "space-1",
				Name:            "Demo Space",
				Slug:            "demo-space",
				Description:     "CLI test space",
				DefaultAudience: "Internal",
				DefaultLocale:   &defaultLoc,
			},
			Nodes: []nativepkg.SpaceNode{
				{
					OriginalID:       doc1ID,
					Kind:             nativepkg.NodeKindDocument,
					DocumentKind:     nativepkg.DocumentKindKDoc,
					ParentOriginalID: parentNull,
					Position:         1,
					DocumentID:       &doc1ID,
				},
			},
		},
		Documents: []nativepkg.DocumentBundle{
			{
				Document: nativepkg.DocumentMetadata{
					OriginalID:   doc1ID,
					DocumentKind: nativepkg.DocumentKindKDoc,
					Slug:         &slug1,
				},
				Variants: []nativepkg.Variant{
					{
						Locale:      "en",
						Title:       "First Doc",
						Audience:    "Internal",
						SourceState: nativepkg.ContentModeWorkingCopy,
						Body:        doc1,
					},
				},
			},
		},
	}

	if multiDoc {
		input.Space.Nodes = append(input.Space.Nodes, nativepkg.SpaceNode{
			OriginalID:       doc2ID,
			Kind:             nativepkg.NodeKindDocument,
			DocumentKind:     nativepkg.DocumentKindKDoc,
			ParentOriginalID: parentNull,
			Position:         2,
			DocumentID:       &doc2ID,
		})
		input.Documents = append(input.Documents, nativepkg.DocumentBundle{
			Document: nativepkg.DocumentMetadata{
				OriginalID:   doc2ID,
				DocumentKind: nativepkg.DocumentKindKDoc,
				Slug:         &slug2,
			},
			Variants: []nativepkg.Variant{
				{
					Locale:      "en",
					Title:       "Second Doc",
					Audience:    "Internal",
					SourceState: nativepkg.ContentModeWorkingCopy,
					Body:        doc2,
				},
			},
		})
	}

	if _, err := nativepkg.WritePackage(&buf, input); err != nil {
		t.Fatalf("WritePackage: %v", err)
	}
	if err := os.WriteFile(path, buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestExportCommand(t *testing.T) {
	dir := t.TempDir()

	t.Run("markdown stdout and file", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"export", "-", "--to", "markdown", "--title", "My Guide"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("expected 0, got %d (stderr=%q)", code, errOut)
		}
		if !strings.Contains(out, "Hello KDoc") {
			t.Fatalf("expected markdown body, got %q", out)
		}
	})

	t.Run("typst single file and directory", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"export", "-", "--to", "typst"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("typst stdout failed %d: %s", code, errOut)
		}
		if !strings.Contains(out, "Hello KDoc") {
			t.Fatalf("expected typst content, got %q", out)
		}

		typDir := filepath.Join(dir, "typst-out")
		if err := os.MkdirAll(typDir, 0o755); err != nil {
			t.Fatal(err)
		}
		code, out, errOut = execCLI(t, []string{"export", "-", "--to", "typst", "-o", typDir, "--json"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("typst dir failed %d: out=%s err=%s", code, out, errOut)
		}
		if _, err := os.Stat(filepath.Join(typDir, "main.typ")); err != nil {
			t.Fatalf("expected main.typ in output dir: %v", err)
		}
	})

	t.Run("pdf missing typst returns EXPORT_RENDERER_UNAVAILABLE", func(t *testing.T) {
		pdfPath := filepath.Join(dir, "out.pdf")
		code, out, _ := execCLI(t, []string{
			"export", "-",
			"--to", "pdf",
			"--typst-bin", filepath.Join(dir, "definitely-missing-typst"),
			"-o", pdfPath,
			"--json",
		}, sampleValidDoc)
		if code != exitRuntime {
			t.Fatalf("expected exit 1, got %d (out=%q)", code, out)
		}
		if !strings.Contains(out, "EXPORT_RENDERER_UNAVAILABLE") {
			t.Fatalf("expected EXPORT_RENDERER_UNAVAILABLE in error output, got %q", out)
		}
	})

	t.Run("binary formats docx epub reqif and dfpkg input", func(t *testing.T) {
		docxPath := filepath.Join(dir, "out.docx")
		code, out, errOut := execCLI(t, []string{"export", "-", "--to", "docx", "-o", docxPath, "--json"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("docx export failed %d: out=%s err=%s", code, out, errOut)
		}
		data, err := os.ReadFile(docxPath)
		if err != nil || len(data) < 4 || string(data[:2]) != "PK" {
			t.Fatalf("expected valid docx zip file, err=%v len=%d", err, len(data))
		}

		// Binary without -o and with --json must exit 2 with JSON error envelope.
		if code, out, _ := execCLI(t, []string{"export", "-", "--to", "docx", "--json"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("expected exit 2 when binary export combines --json without -o, got %d", code)
		} else {
			assertJSONErrorEnvelope(t, out, "USAGE_ERROR")
		}
		// Binary without -o without --json writes raw bytes to stdout.
		code, rawOut, errOut := execCLI(t, []string{"export", "-", "--to", "epub"}, sampleValidDoc)
		if code != exitOK || len(rawOut) < 4 || rawOut[:2] != "PK" {
			t.Fatalf("epub stdout failed: code=%d len=%d err=%q", code, len(rawOut), errOut)
		}

		// ReqIF XML and ReqIFZ.
		reqifPath := filepath.Join(dir, "out.reqif")
		code, _, errOut = execCLI(t, []string{"export", "-", "--to", "reqif", "-o", reqifPath}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("reqif export failed %d: %s", code, errOut)
		}
		reqifData, _ := os.ReadFile(reqifPath)
		if !strings.Contains(string(reqifData), "REQ-IF") {
			t.Fatalf("expected REQ-IF XML, got %q", string(reqifData))
		}

		reqifzPath := filepath.Join(dir, "out.reqifz")
		code, _, errOut = execCLI(t, []string{"export", "-", "--to", "reqif", "-o", reqifzPath}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("reqifz export failed %d: %s", code, errOut)
		}
		rzData, _ := os.ReadFile(reqifzPath)
		if len(rzData) < 4 || string(rzData[:2]) != "PK" {
			t.Fatalf("expected zip bytes for reqifz")
		}

		// .dfpkg multi-doc archive input.
		dfpkgPath := filepath.Join(dir, "space.dfpkg")
		buildSampleDfpkgFile(t, dfpkgPath, true)
		mdZipPath := filepath.Join(dir, "space-md.zip")
		code, _, errOut = execCLI(t, []string{"export", dfpkgPath, "--to", "markdown", "-o", mdZipPath, "--json"}, "")
		if code != exitOK {
			t.Fatalf("dfpkg markdown export failed %d: %s", code, errOut)
		}
		mzData, _ := os.ReadFile(mdZipPath)
		if len(mzData) < 4 || string(mzData[:2]) != "PK" {
			t.Fatalf("expected zip output for multi-doc dfpkg markdown export")
		}
	})

	t.Run("single-document dfpkg preserves space metadata and assets across formats", func(t *testing.T) {
		singlePkg := filepath.Join(dir, "single-space.dfpkg")
		buildSingleDocWithAssetDfpkg(t, singlePkg)

		// markdown produces Space zip containing the doc and embedded asset.
		mdZipPath := filepath.Join(dir, "single-md.zip")
		code, _, errOut := execCLI(t, []string{"export", singlePkg, "--to", "markdown", "-o", mdZipPath, "--json"}, "")
		if code != exitOK {
			t.Fatalf("single dfpkg markdown failed %d: %s", code, errOut)
		}
		mdBytes, err := os.ReadFile(mdZipPath)
		if err != nil {
			t.Fatal(err)
		}
		mdEntries := readZipEntries(t, mdBytes)
		var hasDocMD, hasAssetPNG bool
		for name, content := range mdEntries {
			if strings.HasSuffix(name, ".md") && strings.Contains(string(content), "Hello single dfpkg") {
				hasDocMD = true
			}
			if strings.Contains(name, "assets/") && bytes.Equal(content, samplePNGBytes) {
				hasAssetPNG = true
			}
		}
		if !hasDocMD || !hasAssetPNG {
			t.Fatalf("expected markdown zip to contain doc and asset, entries=%v", len(mdEntries))
		}

		// docx preserves Space title on cover page.
		docxPath := filepath.Join(dir, "single.docx")
		code, _, errOut = execCLI(t, []string{"export", singlePkg, "--to", "docx", "-o", docxPath}, "")
		if code != exitOK {
			t.Fatalf("single dfpkg docx failed %d: %s", code, errOut)
		}
		docxBytes, _ := os.ReadFile(docxPath)
		docxEntries := readZipEntries(t, docxBytes)
		if !strings.Contains(string(docxEntries["word/document.xml"]), "Single Space Title") {
			t.Fatalf("expected single-doc dfpkg docx to preserve space name on cover")
		}

		// typst directory preserves Space title and stages cover image asset.
		typDir := filepath.Join(dir, "single-typst")
		code, _, errOut = execCLI(t, []string{"export", singlePkg, "--to", "typst", "-o", typDir + "/", "--json"}, "")
		if code != exitOK {
			t.Fatalf("single dfpkg typst failed %d: %s", code, errOut)
		}
		mainTyp, err := os.ReadFile(filepath.Join(typDir, "main.typ"))
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(mainTyp), "Single Space Title") {
			t.Fatalf("expected single-doc dfpkg typst to preserve space name, got %q", string(mainTyp))
		}
		if !strings.Contains(string(mainTyp), "cover-image") {
			t.Fatalf("expected single-doc dfpkg typst to include space cover image reference")
		}

		// epub preserves Space title and cover image asset.
		epubPath := filepath.Join(dir, "single.epub")
		code, _, errOut = execCLI(t, []string{"export", singlePkg, "--to", "epub", "-o", epubPath}, "")
		if code != exitOK {
			t.Fatalf("single dfpkg epub failed %d: %s", code, errOut)
		}
		epubBytes, _ := os.ReadFile(epubPath)
		epubEntries := readZipEntries(t, epubBytes)
		if !strings.Contains(string(epubEntries["OEBPS/content.opf"]), "Single Space Title") {
			t.Fatalf("expected single-doc dfpkg epub to preserve space title")
		}
		var hasCoverAsset bool
		for name, content := range epubEntries {
			if strings.Contains(name, "cover") && bytes.Contains(content, []byte("cover")) {
				hasCoverAsset = true
			}
		}
		if !hasCoverAsset {
			t.Fatalf("expected single-doc dfpkg epub to embed space cover asset")
		}

		// reqifz preserves embedded image asset bytes via ResolveAsset.
		reqifzPath := filepath.Join(dir, "single.reqifz")
		code, _, errOut = execCLI(t, []string{"export", singlePkg, "--to", "reqif", "-o", reqifzPath}, "")
		if code != exitOK {
			t.Fatalf("single dfpkg reqifz failed %d: %s", code, errOut)
		}
		rzBytes, _ := os.ReadFile(reqifzPath)
		rzEntries := readZipEntries(t, rzBytes)
		var foundEmbedded bool
		for name, content := range rzEntries {
			if strings.HasPrefix(name, "files/") && bytes.Equal(content, samplePNGBytes) {
				foundEmbedded = true
			}
		}
		if !foundEmbedded {
			t.Fatalf("expected reqifz to contain embedded PNG asset under files/, got keys=%d", len(rzEntries))
		}
	})

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"export", "-"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("missing --to expected exit 2, got %d", code)
		}
		if code, out, _ := execCLI(t, []string{"export", "-", "--to", "html", "--json"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("bad --to expected exit 2, got %d", code)
		} else {
			assertJSONErrorEnvelope(t, out, "USAGE_ERROR")
		}
		badPkg := filepath.Join(dir, "bad.dfpkg")
		if err := os.WriteFile(badPkg, []byte("not a dfpkg"), 0o644); err != nil {
			t.Fatal(err)
		}
		if code, out, _ := execCLI(t, []string{"export", badPkg, "--to", "markdown", "--json"}, ""); code != exitValidation {
			t.Fatalf("corrupt .dfpkg expected exit 3, got %d", code)
		} else {
			assertJSONErrorEnvelope(t, out, "")
		}
	})
}
