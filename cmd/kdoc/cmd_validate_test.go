package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sampleValidDoc = `{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": [
    {
      "type": "heading",
      "id": "h-1",
      "attrs": { "level": 1 },
      "content": [{ "type": "text", "text": "Title" }]
    },
    {
      "type": "paragraph",
      "id": "p-1",
      "content": [{ "type": "text", "text": "Hello KDoc" }]
    }
  ]
}`

const sampleDeepNestedDoc = `{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": [
    {
      "type": "blockquote",
      "id": "b-1",
      "content": [
        {
          "type": "blockquote",
          "id": "b-2",
          "content": [
            {
              "type": "blockquote",
              "id": "b-3",
              "content": [
                {
                  "type": "blockquote",
                  "id": "b-4",
                  "content": [
                    { "type": "paragraph", "id": "p-1", "content": [{ "type": "text", "text": "Deep" }] }
                  ]
                }
              ]
            }
          ]
        }
      ]
    }
  ]
}`

const sampleDuplicateIDDoc = `{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": [
    { "type": "paragraph", "id": "dup-1", "content": [{ "type": "text", "text": "One" }] },
    { "type": "paragraph", "id": "dup-1", "content": [{ "type": "text", "text": "Two" }] }
  ]
}`

func TestValidateCommand(t *testing.T) {
	dir := t.TempDir()
	validPath := filepath.Join(dir, "valid.json")
	if err := os.WriteFile(validPath, []byte(sampleValidDoc), 0o644); err != nil {
		t.Fatal(err)
	}

	t.Run("valid file and stdin", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"validate", validPath}, "")
		if code != exitOK {
			t.Fatalf("expected 0, got %d (stderr=%q)", code, errOut)
		}
		if !strings.Contains(out, "valid") {
			t.Fatalf("expected valid message, got %q", out)
		}

		code, out, errOut = execCLI(t, []string{"validate", "-", "--json"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("expected 0, got %d (stderr=%q)", code, errOut)
		}
		var res struct {
			OK      bool   `json:"ok"`
			Layer   string `json:"layer"`
			Verdict string `json:"verdict"`
			Issues  []any  `json:"issues"`
		}
		if err := json.Unmarshal([]byte(out), &res); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !res.OK || res.Layer != "formal" || res.Verdict != "valid" || len(res.Issues) != 0 {
			t.Fatalf("unexpected result: %+v", res)
		}
	})

	t.Run("layers formal vs integrity vs structure", func(t *testing.T) {
		// 4-deep callout nesting fails formal/all, passes integrity and structure.
		code, out, _ := execCLI(t, []string{"validate", "-", "--layer", "all", "--json"}, sampleDeepNestedDoc)
		if code != exitValidation {
			t.Fatalf("formal/all expected exit 3 for deep nesting, got %d (out=%q)", code, out)
		}
		code, out, errOut := execCLI(t, []string{"validate", "-", "--layer", "integrity", "--json"}, sampleDeepNestedDoc)
		if code != exitOK {
			t.Fatalf("integrity expected exit 0 for deep nesting, got %d (out=%q stderr=%q)", code, out, errOut)
		}

		// Duplicate IDs fail integrity, pass structure.
		code, _, _ = execCLI(t, []string{"validate", "-", "--layer", "integrity"}, sampleDuplicateIDDoc)
		if code != exitValidation {
			t.Fatalf("integrity expected exit 3 for duplicate IDs, got %d", code)
		}
		code, out, errOut = execCLI(t, []string{"validate", "-", "--layer", "structure", "--json"}, sampleDuplicateIDDoc)
		if code != exitOK {
			t.Fatalf("structure expected exit 0 for duplicate IDs, got %d (out=%q stderr=%q)", code, out, errOut)
		}
	})

	t.Run("usage and runtime errors", func(t *testing.T) {
		code, _, _ := execCLI(t, []string{"validate", "--layer", "bogus", "-"}, sampleValidDoc)
		if code != exitUsage {
			t.Fatalf("expected exit 2 for bad layer, got %d", code)
		}

		code, _, _ = execCLI(t, []string{"validate", filepath.Join(dir, "missing.json")}, "")
		if code != exitRuntime {
			t.Fatalf("expected exit 1 for missing file, got %d", code)
		}

		code, _, _ = execCLI(t, []string{"validate", "-"}, "{not json")
		if code != exitRuntime {
			t.Fatalf("expected exit 1 for malformed json, got %d", code)
		}

		code, _, _ = execCLI(t, []string{"validate", "a.json", "b.json"}, "")
		if code != exitUsage {
			t.Fatalf("expected exit 2 for extra args, got %d", code)
		}
	})
}
