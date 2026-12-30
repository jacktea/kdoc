package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/jacktea/kdoc/transfer/nativepkg"
)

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

		// Binary without -o and with --json must exit 2.
		if code, _, _ := execCLI(t, []string{"export", "-", "--to", "docx", "--json"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("expected exit 2 when binary export combines --json without -o, got %d", code)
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

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"export", "-"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("missing --to expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"export", "-", "--to", "html"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("bad --to expected exit 2, got %d", code)
		}
		badPkg := filepath.Join(dir, "bad.dfpkg")
		if err := os.WriteFile(badPkg, []byte("not a dfpkg"), 0o644); err != nil {
			t.Fatal(err)
		}
		if code, _, _ := execCLI(t, []string{"export", badPkg, "--to", "markdown"}, ""); code != exitValidation {
			t.Fatalf("corrupt .dfpkg expected exit 3, got %d", code)
		}
	})
}
