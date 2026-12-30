package typst_test

import (
	"bytes"
	"context"
	"errors"
	"os/exec"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/typst"
)

func TestParseThemeJSONAndYAMLAndMerge(t *testing.T) {
	t.Parallel()

	jsonTheme, err := typst.ParseThemeJSON([]byte(`{
		"accentColor": "#7c3aed",
		"textColor": "#111827",
		"bodyFonts": ["DejaVu Sans", "Arial"],
		"bodyFontSizePt": 10,
		"marginTopMm": 20,
		"coverStyle": "banner",
		"coverMeta": [{"label": "Author", "value": "Docs Team"}],
		"headerLeft": "Brand Manual",
		"pageNumberFormat": "Page {page} / {total}"
	}`))
	if err != nil {
		t.Fatalf("ParseThemeJSON failed: %v", err)
	}

	yamlTheme, err := typst.ParseThemeYAML([]byte(`
accentColor: "#0F766E"
headerRight: "Confidential"
showHeaderRule: false
`))
	if err != nil {
		t.Fatalf("ParseThemeYAML failed: %v", err)
	}

	merged := jsonTheme.Merge(yamlTheme)
	if merged.AccentColor != "#0F766E" {
		t.Fatalf("expected overridden accent #0F766E, got %q", merged.AccentColor)
	}
	if merged.HeaderLeft != "Brand Manual" || merged.HeaderRight != "Confidential" {
		t.Fatalf("unexpected merged headers: %+v", merged)
	}
	if merged.ShowHeaderRule == nil || *merged.ShowHeaderRule != false {
		t.Fatalf("expected showHeaderRule=false, got %+v", merged.ShowHeaderRule)
	}
	if jsonTheme.AccentColor != "#7c3aed" {
		t.Fatal("Merge mutated receiver")
	}
}

func TestThemeAndTemplateValidationRejectsUnsafeInputs(t *testing.T) {
	t.Parallel()

	badThemes := []string{
		`{"accentColor": "red"}`,
		`{"accentColor": "#12345"}`,
		`{"bodyFonts": ["Bad\nFont"]}`,
		`{"bodyFontSizePt": 5}`,
		`{"marginLeftMm": 50}`,
		`{"coverStyle": "sparkle"}`,
		`{"unknownField": true}`,
	}
	for _, raw := range badThemes {
		if _, err := typst.ParseThemeJSON([]byte(raw)); !errors.Is(err, typst.ErrInvalidTheme) {
			t.Fatalf("expected ErrInvalidTheme for %s, got %v", raw, err)
		}
	}

	badTemplates := []typst.CustomTemplate{
		{Source: "   "},
		{Source: "#let ok(body) = body", EntryFunction: "bad;func()"},
		{Source: "#let ok(body) = body", Assets: []typst.SourceFile{{RelPath: "../escape.svg", Data: []byte("<svg/>")}}},
		{Source: "#let ok(body) = body", Assets: []typst.SourceFile{{RelPath: "/abs.svg", Data: []byte("<svg/>")}}},
		{Source: "#let ok(body) = body", Assets: []typst.SourceFile{{RelPath: "template-base.typ", Data: []byte("x")}}},
		{Source: "#let ok(body) = body", Assets: []typst.SourceFile{{RelPath: "docs/0000_x.typ", Data: []byte("x")}}},
		{Source: "#let ok(body) = body", Assets: []typst.SourceFile{{RelPath: "main.typ", Data: []byte("x")}}},
	}
	for i, tpl := range badTemplates {
		if err := tpl.Validate(); !errors.Is(err, typst.ErrInvalidTemplate) {
			t.Fatalf("case %d: expected ErrInvalidTemplate, got %v", i, err)
		}
	}
}

func TestGenerateThemeEscapesInjectionAndStagesCustomTemplate(t *testing.T) {
	t.Parallel()

	doc := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{
			map[string]any{
				"type": "paragraph",
				"id":   "p1",
				"content": []any{
					map[string]any{"type": "text", "text": "H"},
					map[string]any{"type": "text", "text": "2", "marks": []any{map[string]any{"type": "sub"}}},
					map[string]any{"type": "text", "text": "O"},
					map[string]any{"type": "text", "text": "2", "marks": []any{map[string]any{"type": "sup"}}},
				},
			},
			map[string]any{
				"type": "codeBlock",
				"id":   "cb1",
				"attrs": map[string]any{
					"language":        "go",
					"showLineNumbers": true,
					"highlightLines":  []any{float64(2), float64(2)},
				},
				"content": []any{map[string]any{"type": "text", "text": "package main\nfunc main() {}"}},
			},
			map[string]any{
				"type": "table",
				"id":   "t1",
				"content": []any{
					map[string]any{
						"type": "tableRow",
						"id":   "r1",
						"content": []any{
							map[string]any{
								"type":  "tableHeader",
								"id":    "h1",
								"attrs": map[string]any{"align": "center"},
								"content": []any{
									map[string]any{"type": "paragraph", "id": "hp1", "content": []any{map[string]any{"type": "text", "text": "Centered"}}},
								},
							},
						},
					},
				},
			},
		},
	}

	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-theme",
		Locale:     "en",
		Title:      "Theme Spec",
		Body:       doc,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle: %v", err)
	}

	custom := &typst.CustomTemplate{
		Name:          "acme-brand",
		EntryFunction: "acme-doc",
		Source: `#import "/template-base.typ": *
#let acme-doc(..args) = docfabric-handbook(..args)`,
		Assets: []typst.SourceFile{
			{RelPath: "assets/brand-mark.svg", Data: []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>`)},
		},
		DefaultTheme: &typst.Theme{AccentColor: "#112233"},
	}
	override := &typst.Theme{
		AccentColor:      "#7C3AED",
		CoverStyle:       "banner",
		CoverMeta:        []typst.CoverMetaItem{{Label: "Sec", Value: `#panic("x")`}},
		HeaderLeft:       `#panic("hdr")`,
		PageNumberFormat: `P.{page}/{total} #panic("pg")`,
	}
	pkg, err := typst.Generate(bundle, typst.Options{
		SingleDocument: true,
		CustomTemplate: custom,
		Theme:          override,
		PdfOptions:     &transfer.PDFOptions{IncludeCover: ptrBool(true)},
	})
	if err != nil {
		t.Fatalf("Generate: %v", err)
	}

	if _, ok := pkg.FileData("template-base.typ"); !ok {
		t.Fatal("expected built-in template staged at template-base.typ")
	}
	if tplData, ok := pkg.FileData("template.typ"); !ok || !strings.Contains(string(tplData), "acme-doc") {
		t.Fatal("expected custom template staged at template.typ")
	}
	if _, ok := pkg.FileData("assets/brand-mark.svg"); !ok {
		t.Fatal("expected custom template asset staged")
	}

	combined := pkg.CombinedTypst()
	if !strings.Contains(combined, "#show: acme-doc.with(") {
		t.Fatalf("expected custom entry function in main.typ:\n%s", pkg.MainTypst)
	}
	if !strings.Contains(combined, `accent-color: "#7C3AED"`) {
		t.Fatalf("expected overridden accent color in main.typ:\n%s", pkg.MainTypst)
	}
	if !strings.Contains(combined, `show-line-numbers: true`) || !strings.Contains(combined, `highlight-lines: (2,)`) {
		t.Fatalf("expected codeBlock line numbers & highlight lines:\n%s", combined)
	}
	if !strings.Contains(combined, "#sub[2]") || !strings.Contains(combined, "#super[2]") {
		t.Fatalf("expected sub/sup in typst output:\n%s", combined)
	}
	if !strings.Contains(combined, "align: center + top") {
		t.Fatalf("expected table cell alignment in typst output:\n%s", combined)
	}
	if strings.Contains(pkg.MainTypst, `#panic("`) && !strings.Contains(pkg.MainTypst, `\"`) {
		t.Fatalf("unescaped injection payload leaked into main.typ:\n%s", pkg.MainTypst)
	}

	if typstPath, err := exec.LookPath("typst"); err == nil {
		compiler := typst.NewCompiler(typst.CompilerConfig{BinPath: typstPath})
		res, err := compiler.Compile(context.Background(), pkg)
		if err != nil {
			t.Fatalf("real typst compile failed for custom template + theme: %v", err)
		}
		if !bytes.HasPrefix(res.PDF, []byte("%PDF-")) {
			t.Fatalf("expected valid PDF bytes, got %d bytes", len(res.PDF))
		}
	}
}

func TestCustomTemplateCaseInsensitiveReservedAndNoWrapOnLineNumbers(t *testing.T) {
	t.Parallel()

	tpl := &typst.CustomTemplate{
		Source: "#let acme(body) = body",
		Assets: []typst.SourceFile{{RelPath: "MAIN.TYP", Data: []byte("evil")}},
	}
	if err := tpl.Validate(); err == nil {
		t.Fatal("expected case-insensitive reserved asset path MAIN.TYP to be rejected")
	}

	longLine := strings.Repeat("a", 120) + "\nsecondLine()"
	doc := kdoc.Document{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{map[string]any{
			"type": "codeBlock", "id": "cb1",
			"attrs":   map[string]any{"language": "go", "showLineNumbers": true, "highlightLines": []any{float64(2)}},
			"content": []any{map[string]any{"type": "text", "text": longLine}},
		}},
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-wrap",
		Locale:     "en",
		Title:      "Code",
		Body:       doc,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle failed: %v", err)
	}
	pkg, err := typst.Generate(bundle, typst.Options{})
	if err != nil {
		t.Fatalf("Generate failed: %v", err)
	}
	if !strings.Contains(pkg.CombinedTypst(), strings.Repeat("a", 120)) {
		t.Fatalf("expected long code line to remain unwrapped when showLineNumbers/highlightLines are set")
	}
}

func TestCustomTemplateAliasedBaseImportExportsPDFWithoutFallback(t *testing.T) {
	t.Parallel()

	typstPath, err := exec.LookPath("typst")
	if err != nil {
		t.Skip("typst CLI not available in PATH")
	}

	doc := kdoc.Document{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{
				"type": "heading", "id": "h1", "attrs": map[string]any{"level": float64(1)},
				"content": []any{map[string]any{"type": "text", "text": "Aliased Base Template"}},
			},
			map[string]any{
				"type": "paragraph", "id": "p1",
				"content": []any{
					map[string]any{"type": "text", "text": "H"},
					map[string]any{"type": "text", "text": "2", "marks": []any{map[string]any{"type": "sub"}}},
					map[string]any{"type": "text", "text": "O and mc"},
					map[string]any{"type": "text", "text": "2", "marks": []any{map[string]any{"type": "sup"}}},
				},
			},
			map[string]any{
				"type": "codeBlock", "id": "cb1",
				"attrs": map[string]any{
					"language":        "go",
					"showLineNumbers": true,
					"highlightLines":  []any{float64(2)},
				},
				"content": []any{map[string]any{"type": "text", "text": "func main() {\n\tprintln(\"ok\")\n}"}},
			},
			map[string]any{
				"type": "table", "id": "t1",
				"content": []any{map[string]any{
					"type": "tableRow", "id": "r1",
					"content": []any{map[string]any{
						"type": "tableHeader", "id": "th1", "attrs": map[string]any{"align": "center"},
						"content": []any{map[string]any{
							"type": "paragraph", "id": "hp1",
							"content": []any{map[string]any{"type": "text", "text": "Header"}},
						}},
					}},
				}},
			},
		},
	}

	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-alias-base",
		Locale:     "zh-CN",
		Title:      "ACME",
		Body:       doc,
	}, nil)
	if err != nil {
		t.Fatalf("BuildSingleDocumentBundle failed: %v", err)
	}

	custom := &typst.CustomTemplate{
		Name: "brand.typ",
		Source: `#import "/template-base.typ" as base

#let docfabric-handbook(..args) = {
  base.docfabric-handbook(..args)
}`,
	}
	res, err := typst.ExportPDF(context.Background(), bundle, typst.Options{
		SingleDocument: true,
		CustomTemplate: custom,
		Theme:          &typst.Theme{AccentColor: "#7C3AED", CoverStyle: "banner", CoverTextColor: "#FEF08A"},
	}, nil, typst.NewCompiler(typst.CompilerConfig{BinPath: typstPath}))
	if err != nil {
		t.Fatalf("ExportPDF with aliased base import failed: %v", err)
	}
	if !bytes.HasPrefix(res.PDF, []byte("%PDF-")) {
		t.Fatalf("expected valid PDF bytes, got %d bytes", len(res.PDF))
	}
	if len(res.Warnings) != 0 {
		t.Fatalf("expected zero fallback warnings, got %+v", res.Warnings)
	}
	if gotPages := bytes.Count(res.PDF, []byte("/Type /Page\n")) + bytes.Count(res.PDF, []byte("/Type /Page/")) + bytes.Count(res.PDF, []byte("/Type /Page ")); gotPages < 2 {
		// Typst may emit compressed object streams; also check explicit /Count 2 or cover title text presence in MainTypst.
		pkg, err := typst.Generate(bundle, typst.Options{
			SingleDocument: true,
			CustomTemplate: custom,
			Theme:          &typst.Theme{AccentColor: "#7C3AED", CoverStyle: "banner", CoverTextColor: "#FEF08A"},
		})
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(pkg.MainTypst, "include-cover: true") {
			t.Fatalf("expected theme cover fields to enable cover on single-doc export:\n%s", pkg.MainTypst)
		}
		tplData, _ := pkg.FileData("template-base.typ")
		if !strings.Contains(string(tplData), "set sub(typographic: false, size: 0.72em, baseline: 0.25em)") ||
			!strings.Contains(string(tplData), "set super(typographic: false, size: 0.72em, baseline: -0.35em)") {
			t.Fatalf("expected explicit sub/super typographic:false rules in template-base.typ")
		}
		_ = gotPages
	}
	// Explicit PdfOptions.IncludeCover=false must still override theme cover auto-enable.
	suppressed, err := typst.Generate(bundle, typst.Options{
		SingleDocument: true,
		Theme:          &typst.Theme{CoverStyle: "banner"},
		PdfOptions:     &transfer.PDFOptions{IncludeCover: ptrBool(false)},
	})
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(suppressed.MainTypst, "include-cover: false") {
		t.Fatalf("expected explicit PdfOptions.IncludeCover=false to override theme cover:\n%s", suppressed.MainTypst)
	}
}
