package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sampleRichDoc = `{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": [
    {
      "type": "heading",
      "id": "h-1",
      "attrs": { "level": 1 },
      "content": [{ "type": "text", "text": "Architecture" }]
    },
    {
      "type": "paragraph",
      "id": "p-1",
      "content": [
        { "type": "text", "text": "See " },
        {
          "type": "text",
          "text": "Spec",
          "marks": [
            {
              "type": "documentLink",
              "attrs": { "occurrenceId": "occ-1", "documentId": "doc-2", "blockId": "b-9" }
            }
          ]
        }
      ]
    },
    {
      "type": "image",
      "id": "img-1",
      "attrs": { "assetId": "asset-42" }
    },
    {
      "type": "drawingBlock",
      "id": "drw-1",
      "attrs": { "drawingId": "draw-7", "version": 3 }
    }
  ]
}`

func TestExtractCommand(t *testing.T) {
	dir := t.TempDir()
	drawingTextsPath := filepath.Join(dir, "drawings.json")
	if err := os.WriteFile(drawingTextsPath, []byte(`{"draw-7:3":"System Diagram Text"}`), 0o644); err != nil {
		t.Fatal(err)
	}

	t.Run("all with drawing texts json", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"extract", "-", "--drawing-texts", drawingTextsPath, "--json"}, sampleRichDoc)
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		var idx map[string]any
		if err := json.Unmarshal([]byte(out), &idx); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		plain, _ := idx["plain_text"].(string)
		if !strings.Contains(plain, "Architecture") || !strings.Contains(plain, "System Diagram Text") {
			t.Fatalf("expected heading and drawing text in plain_text, got %q", plain)
		}
	})

	t.Run("only selectors", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"extract", "-", "--only", "plain"}, sampleRichDoc)
		if code != exitOK {
			t.Fatalf("plain exit %d: %s", code, errOut)
		}
		if !strings.Contains(out, "Architecture") {
			t.Fatalf("expected Architecture in plain output, got %q", out)
		}

		for _, only := range []string{"blocks", "headings", "links", "assets", "drawings"} {
			code, out, errOut := execCLI(t, []string{"extract", "-", "--only", only, "--json"}, sampleRichDoc)
			if code != exitOK {
				t.Fatalf("--only %s exit %d: %s", only, code, errOut)
			}
			var arr []any
			if err := json.Unmarshal([]byte(out), &arr); err != nil {
				t.Fatalf("--only %s expected json array, got %q (%v)", only, out, err)
			}
			if len(arr) == 0 {
				t.Fatalf("--only %s expected non-empty array", only)
			}
		}

		code, out, errOut = execCLI(t, []string{"extract", "-", "--only", "headings"}, sampleRichDoc)
		if code != exitOK || !strings.Contains(out, "Architecture") || !strings.Contains(out, "h-1") {
			t.Fatalf("headings human output unexpected: code=%d out=%q err=%q", code, out, errOut)
		}

		code, out, errOut = execCLI(t, []string{"extract", "-", "--only", "all"}, sampleRichDoc)
		if code != exitOK || !strings.Contains(out, "asset-42") || !strings.Contains(out, "draw-7:3") {
			t.Fatalf("all human output unexpected: code=%d out=%q err=%q", code, out, errOut)
		}
	})

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"extract", "-", "--only", "nope"}, sampleRichDoc); code != exitUsage {
			t.Fatalf("expected exit 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"extract", "-"}, `[]`); code != exitValidation {
			t.Fatalf("expected exit 3 for non-object JSON, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"extract", "-"}, `{bad`); code != exitRuntime {
			t.Fatalf("expected exit 1 for malformed JSON, got %d", code)
		}
	})
}
