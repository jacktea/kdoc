package main

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/reqif"
)

func buildSampleDocxBytes(t *testing.T) []byte {
	t.Helper()
	var doc map[string]any
	if err := json.Unmarshal([]byte(sampleValidDoc), &doc); err != nil {
		t.Fatal(err)
	}
	bundle, err := transfer.BuildSingleDocumentBundle(context.Background(), &transfer.DocumentContent{
		DocumentID: "doc-1",
		Locale:     "en",
		Title:      "Sample DOCX",
		Slug:       "sample-docx",
		Body:       doc,
	}, nil)
	if err != nil {
		t.Fatal(err)
	}
	res, err := docx.ExportSingleDocument(bundle, docx.Options{})
	if err != nil {
		t.Fatal(err)
	}
	return res.Data
}

func buildSampleReqIFBytes(t *testing.T, zipPkg bool) []byte {
	t.Helper()
	input := reqif.MappedDocument{
		Header: reqif.Header{Identifier: "hdr-1", Title: "Sample ReqIF"},
		Objects: []reqif.MappedObject{
			{
				ID:       "obj-1",
				RoleKind: reqif.RoleRequirement,
				Title:    "REQ-1 Safety",
				BodyKDoc: map[string]any{
					"schema":  "kdoc",
					"version": float64(1),
					"type":    "document",
					"content": []any{
						map[string]any{
							"type":    "paragraph",
							"id":      "rp-1",
							"content": []any{map[string]any{"type": "text", "text": "System must be safe."}},
						},
					},
				},
			},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID:       "spec-1",
				LongName: "System Spec",
				Children: []reqif.MappedHierarchyNode{
					{ID: "h-1", ObjectID: "obj-1"},
				},
			},
		},
	}
	built, media, _, err := reqif.BuildDocument(input, reqif.OMGStandardProfile(), reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatal(err)
	}
	if zipPkg {
		data, err := reqif.WriteReqIFZ(&reqif.Package{
			ReqIFName: "spec.reqif",
			Document:  built,
			Files:     media,
		}, reqif.EncodeOptions{})
		if err != nil {
			t.Fatal(err)
		}
		return data
	}
	data, err := reqif.WriteReqIF(built, reqif.EncodeOptions{})
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func TestConvertCommand(t *testing.T) {
	dir := t.TempDir()

	t.Run("markdown pipe chain convert validate extract", func(t *testing.T) {
		md := "# Hello CLI\n\nThis is a **pipe** test.\n"
		code, kdocOut, errOut := execCLI(t, []string{"convert", "-", "--filename", "hello.md"}, md)
		if code != exitOK {
			t.Fatalf("convert failed %d: %s", code, errOut)
		}
		code, valOut, valErr := execCLI(t, []string{"validate", "-"}, kdocOut)
		if code != exitOK {
			t.Fatalf("validate failed %d: out=%s err=%s doc=%s", code, valOut, valErr, kdocOut)
		}
		code, extOut, extErr := execCLI(t, []string{"extract", "-", "--only", "headings", "--json"}, kdocOut)
		if code != exitOK {
			t.Fatalf("extract failed %d: %s", code, extErr)
		}
		if !strings.Contains(extOut, "Hello CLI") {
			t.Fatalf("expected heading Hello CLI in extracted output, got %q", extOut)
		}
	})

	t.Run("markdown json envelope", func(t *testing.T) {
		md := "---\ntitle: Explicit Doc Title\n---\n\nParagraph text.\n"
		code, out, errOut := execCLI(t, []string{"convert", "-", "--from", "markdown", "--json"}, md)
		if code != exitOK {
			t.Fatalf("convert failed %d: %s", code, errOut)
		}
		var env struct {
			OK             bool           `json:"ok"`
			Format         string         `json:"format"`
			SuggestedTitle string         `json:"suggested_title"`
			ExplicitTitle  string         `json:"explicit_title"`
			Document       map[string]any `json:"document"`
			Warnings       []any          `json:"warnings"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !env.OK || env.Format != "markdown" || env.ExplicitTitle != "Explicit Doc Title" || env.Document == nil {
			t.Fatalf("unexpected envelope: %+v", env)
		}
		if env.Warnings == nil {
			t.Fatalf("expected non-nil warnings slice")
		}
	})

	t.Run("docx auto-detect by magic bytes", func(t *testing.T) {
		docxPath := filepath.Join(dir, "sample.bin")
		if err := os.WriteFile(docxPath, buildSampleDocxBytes(t), 0o644); err != nil {
			t.Fatal(err)
		}
		code, out, errOut := execCLI(t, []string{"convert", docxPath, "--json"}, "")
		if code != exitOK {
			t.Fatalf("docx convert failed %d: out=%s err=%s", code, out, errOut)
		}
		var env struct {
			OK       bool           `json:"ok"`
			Format   string         `json:"format"`
			Document map[string]any `json:"document"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v", err)
		}
		if !env.OK || env.Format != "docx" || env.Document == nil {
			t.Fatalf("unexpected docx envelope: %+v", env)
		}
	})

	t.Run("reqif and reqifz auto-detect and validate", func(t *testing.T) {
		for _, tc := range []struct {
			name   string
			zipPkg bool
		}{
			{"xml", false},
			{"reqifz", true},
		} {
			p := filepath.Join(dir, tc.name+".bin")
			if err := os.WriteFile(p, buildSampleReqIFBytes(t, tc.zipPkg), 0o644); err != nil {
				t.Fatal(err)
			}
			code, out, errOut := execCLI(t, []string{"convert", p, "--json"}, "")
			if code != exitOK {
				t.Fatalf("%s convert failed %d: out=%s err=%s", tc.name, code, out, errOut)
			}
			var env struct {
				OK       bool           `json:"ok"`
				Format   string         `json:"format"`
				Document map[string]any `json:"document"`
			}
			if err := json.Unmarshal([]byte(out), &env); err != nil {
				t.Fatalf("%s bad json: %v", tc.name, err)
			}
			if !env.OK || env.Format != "reqif" {
				t.Fatalf("%s unexpected format: %+v", tc.name, env)
			}
			docBytes, _ := json.Marshal(env.Document)
			if !strings.Contains(string(docBytes), "System must be safe.") {
				t.Fatalf("%s missing requirement body in %s", tc.name, string(docBytes))
			}
			if vc, vout, verr := execCLI(t, []string{"validate", "-"}, string(docBytes)); vc != exitOK {
				t.Fatalf("%s converted doc failed validate (%d): out=%s err=%s", tc.name, vc, vout, verr)
			}
		}
	})

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"convert", "-", "--from", "html"}, "hi"); code != exitUsage {
			t.Fatalf("expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"convert", filepath.Join(dir, "missing.md")}, ""); code != exitRuntime {
			t.Fatalf("expected exit 1, got %d", code)
		}
	})

	t.Run("confluence notion and openapi convert", func(t *testing.T) {
		conf := `<ac:structured-macro ac:name="info"><ac:rich-text-body><p>Hello Confluence</p></ac:rich-text-body></ac:structured-macro>`
		code, out, errOut := execCLI(t, []string{"convert", "-", "--json"}, conf)
		if code != exitOK || !strings.Contains(out, `"format": "confluence"`) {
			t.Fatalf("confluence convert failed (%d): out=%s err=%s", code, out, errOut)
		}

		notionMD := "# Page 0123456789abcdef0123456789abcdef\n\n<aside>💡 Tip text</aside>\n"
		code, out, errOut = execCLI(t, []string{"convert", "-", "--from", "notion", "--json"}, notionMD)
		if code != exitOK || !strings.Contains(out, `"format": "notion"`) || !strings.Contains(out, `"suggested_title": "Page"`) {
			t.Fatalf("notion convert failed (%d): out=%s err=%s", code, out, errOut)
		}

		oa := `{"openapi":"3.0.3","info":{"title":"Pets API","version":"1.0"},"paths":{"/pets":{"get":{"operationId":"listPets","summary":"List pets","responses":{"200":{"description":"OK"}}}}}}`
		code, out, errOut = execCLI(t, []string{"convert", "-", "--json"}, oa)
		if code != exitOK || !strings.Contains(out, `"format": "openapi"`) || !strings.Contains(out, `"listPets"`) {
			t.Fatalf("openapi convert failed (%d): out=%s err=%s", code, out, errOut)
		}

		// Plain Markdown mentioning "openapi" must stay markdown.
		plainMD := "# Guide\n\nWe use openapi specs for REST APIs.\n"
		code, out, errOut = execCLI(t, []string{"convert", "-", "--json"}, plainMD)
		if code != exitOK || !strings.Contains(out, `"format": "markdown"`) {
			t.Fatalf("expected markdown auto-detect, got (%d): out=%s err=%s", code, out, errOut)
		}

		// End-to-end OpenAPI convert -> validate -> export --openapi must match apiDefinitionId by stem.
		oaPath := filepath.Join(dir, "orders.yaml")
		kdocPath := filepath.Join(dir, "orders.kdoc.json")
		oaYAML := "openapi: \"3.0.3\"\ninfo:\n  title: Orders API\npaths:\n  /orders/{orderId}:\n    delete:\n      operationId: cancelOrder\n      summary: Cancel order\n      responses:\n        \"204\":\n          description: Cancelled\n"
		if err := os.WriteFile(oaPath, []byte(oaYAML), 0o644); err != nil {
			t.Fatal(err)
		}
		if code, _, errOut = execCLI(t, []string{"convert", oaPath, "-o", kdocPath}, ""); code != exitOK {
			t.Fatalf("orders convert failed (%d): %s", code, errOut)
		}
		if code, _, errOut = execCLI(t, []string{"validate", kdocPath}, ""); code != exitOK {
			t.Fatalf("orders validate failed (%d): %s", code, errOut)
		}
		code, mdOut, errOut := execCLI(t, []string{"export", kdocPath, "--to", "markdown", "--openapi", oaPath}, "")
		if code != exitOK || !strings.Contains(mdOut, "DELETE /orders/{orderId}") || !strings.Contains(mdOut, "Cancel order") || strings.Contains(mdOut, "api-spec#cancelOrder") {
			t.Fatalf("orders export --openapi did not resolve apiRef (%d): out=%s err=%s", code, mdOut, errOut)
		}

		// Multi-page Notion ZIP must succeed and warn on stderr about emitting only the first page.
		var zbuf bytes.Buffer
		zw := zip.NewWriter(&zbuf)
		for name, body := range map[string]string{
			"Page A 0123456789abcdef0123456789abcdef.md": "# Page A\n\nLink to [Page B](Page%20B%20fedcba9876543210fedcba9876543210.md)\n",
			"Page B fedcba9876543210fedcba9876543210.md": "# Page B\n\nHello B\n",
		} {
			w, err := zw.Create(name)
			if err != nil {
				t.Fatal(err)
			}
			_, _ = w.Write([]byte(body))
		}
		_ = zw.Close()
		zipPath := filepath.Join(dir, "notion-multi.zip")
		if err := os.WriteFile(zipPath, zbuf.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
		code, _, errOut = execCLI(t, []string{"convert", zipPath, "--from", "notion"}, "")
		if code != exitOK || !strings.Contains(errOut, "2 pages") {
			t.Fatalf("expected multi-page Notion ZIP warning on stderr (%d): err=%s", code, errOut)
		}
	})
}
