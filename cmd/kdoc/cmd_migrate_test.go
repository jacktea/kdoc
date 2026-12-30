package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestMigrateCommand(t *testing.T) {
	dir := t.TempDir()

	t.Run("current v1 stdout and file", func(t *testing.T) {
		code, out, errOut := execCLI(t, []string{"migrate", "-"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		var doc map[string]any
		if err := json.Unmarshal([]byte(out), &doc); err != nil {
			t.Fatalf("expected valid json doc on stdout: %v (%q)", err, out)
		}
		if doc["schema"] != "kdoc" || doc["version"] != float64(1) {
			t.Fatalf("unexpected doc: %+v", doc)
		}

		outPath := filepath.Join(dir, "migrated.json")
		code, out, errOut = execCLI(t, []string{"migrate", "-", "-o", outPath, "--json"}, sampleValidDoc)
		if code != exitOK {
			t.Fatalf("expected exit 0, got %d (stderr=%q)", code, errOut)
		}
		var env struct {
			OK     bool   `json:"ok"`
			Status string `json:"status"`
			Output string `json:"output"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !env.OK || env.Status != "current" || env.Output != outPath {
			t.Fatalf("unexpected envelope: %+v", env)
		}
		if _, err := os.Stat(outPath); err != nil {
			t.Fatalf("expected output file to exist: %v", err)
		}
	})

	t.Run("unsupported version and invalid reject without writing output", func(t *testing.T) {
		outPath := filepath.Join(dir, "should-not-exist.json")
		unsupported := `{"schema":"kdoc","version":99,"type":"document","content":[]}`
		code, out, _ := execCLI(t, []string{"migrate", "-", "-o", outPath, "--json"}, unsupported)
		if code != exitValidation {
			t.Fatalf("expected exit 3, got %d (out=%q)", code, out)
		}
		var env struct {
			OK     bool   `json:"ok"`
			Status string `json:"status"`
			Issues []any  `json:"issues"`
		}
		if err := json.Unmarshal([]byte(out), &env); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if env.OK || env.Status != "unsupported_version" {
			t.Fatalf("unexpected envelope: %+v", env)
		}
		if _, err := os.Stat(outPath); !os.IsNotExist(err) {
			t.Fatalf("must not write output file on rejected migration")
		}

		invalidDoc := `{"schema":"kdoc","version":1,"type":"document","content":[{"type":"unknownBlock","id":"u-1"}]}`
		code, _, _ = execCLI(t, []string{"migrate", "-", "-o", outPath}, invalidDoc)
		if code != exitValidation {
			t.Fatalf("expected exit 3 for invalid doc, got %d", code)
		}
		if _, err := os.Stat(outPath); !os.IsNotExist(err) {
			t.Fatalf("must not write output file on invalid migration")
		}
	})

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"migrate", "-"}, "{broken"); code != exitRuntime {
			t.Fatalf("expected exit 1, got %d", code)
		}
		if code, _, _ := execCLI(t, []string{"migrate", "a.json", "b.json"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2, got %d", code)
		}
	})
}
