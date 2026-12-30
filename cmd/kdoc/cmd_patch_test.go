package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const sampleListDoc = `{
  "schema": "kdoc",
  "version": 1,
  "type": "document",
  "content": [
    {
      "type": "bulletList",
      "id": "list-1",
      "content": [
        {
          "type": "listItem",
          "id": "li-1",
          "content": [
            { "type": "paragraph", "id": "p-1", "content": [{ "type": "text", "text": "Item 1" }] }
          ]
        }
      ]
    }
  ]
}`

func TestPatchCommand(t *testing.T) {
	dir := t.TempDir()
	docPath := filepath.Join(dir, "doc.json")
	if err := os.WriteFile(docPath, []byte(sampleValidDoc), 0o644); err != nil {
		t.Fatal(err)
	}
	opsPath := filepath.Join(dir, "ops.json")
	opsJSON := `[{"op":"insert_after","target_block_id":"p-1","markdown":"Inserted paragraph"}]`
	if err := os.WriteFile(opsPath, []byte(opsJSON), 0o644); err != nil {
		t.Fatal(err)
	}

	t.Run("patch stdout and stdin ops", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"patch", docPath, "--ops", opsPath}, "")
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		if !strings.Contains(out, "Inserted paragraph") {
			t.Fatalf("expected inserted text in stdout, got %q", out)
		}

		code, out, errOut = execCLI(t, []string{"patch", docPath, "--ops", "-", "--json"}, opsJSON)
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		var env struct {
			OK               bool           `json:"ok"`
			AffectedBlockIDs []string       `json:"affected_block_ids"`
			Doc              map[string]any `json:"doc"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !env.OK || len(env.AffectedBlockIDs) == 0 || env.Doc == nil {
			t.Fatalf("unexpected envelope: %+v", env)
		}
	})

	t.Run("patch in-place", func(t *testing.T) {
		target := filepath.Join(dir, "inplace.json")
		if err := os.WriteFile(target, []byte(sampleValidDoc), 0o644); err != nil {
			t.Fatal(err)
		}
		code, out, errOut := execCLI(t, []string{"patch", target, "--ops", opsPath, "--in-place", "--json"}, "")
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		updated, err := os.ReadFile(target)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(updated), "Inserted paragraph") {
			t.Fatalf("expected updated file on disk, got %q", string(updated))
		}
		if !strings.Contains(out, `"affected_block_ids"`) {
			t.Fatalf("expected affected_block_ids in json output, got %q", out)
		}
	})

	t.Run("patch error emits self-healing diagnostic", func(t *testing.T) {
		listPath := filepath.Join(dir, "list.json")
		if err := os.WriteFile(listPath, []byte(sampleListDoc), 0o644); err != nil {
			t.Fatal(err)
		}
		badOps := `[{"op":"delete","target_block_id":"li-1"}]`
		code, out, _ := execCLI(t, []string{"patch", listPath, "--ops", "-", "--json"}, badOps)
		if code != exitValidation {
			t.Fatalf("expected exit 3, got %d (out=%q)", code, out)
		}
		var env struct {
			OK    bool `json:"ok"`
			Error struct {
				Code               string `json:"code"`
				OpIndex            int    `json:"op_index"`
				Op                 string `json:"op"`
				TargetBlockID      string `json:"target_block_id"`
				EnclosingBlockID   string `json:"enclosing_block_id"`
				EnclosingBlockType string `json:"enclosing_block_type"`
				Path               string `json:"path"`
				Issues             []any  `json:"issues"`
			} `json:"error"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if env.OK || env.Error.Code == "" || env.Error.Op != "delete" || env.Error.TargetBlockID != "li-1" {
			t.Fatalf("unexpected patch diagnostic: %+v", env)
		}
		if env.Error.EnclosingBlockID != "list-1" || env.Error.EnclosingBlockType != "bulletList" {
			t.Fatalf("expected enclosing container hint list-1/bulletList, got %+v", env.Error)
		}
		if env.Error.Issues == nil {
			t.Fatalf("expected non-nil issues slice in patch diagnostic")
		}
	})

	t.Run("usage guards", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"patch", docPath}, ""); code != exitUsage {
			t.Fatalf("missing --ops: expected 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"patch", "-", "--ops", "-"}, ""); code != exitUsage {
			t.Fatalf("both stdin: expected 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"patch", "-", "--ops", opsPath, "--in-place"}, sampleValidDoc); code != exitUsage {
			t.Fatalf("in-place with stdin: expected 2, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"patch", docPath, "--ops", opsPath, "--in-place", "-o", filepath.Join(dir, "x.json")}, ""); code != exitUsage {
			t.Fatalf("in-place with -o: expected 2, got %d", code)
		}
	})
}
