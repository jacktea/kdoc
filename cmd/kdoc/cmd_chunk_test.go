package main

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
)

func TestRunChunkJSONAndFlags(t *testing.T) {
	dir := t.TempDir()
	docPath := filepath.Join(dir, "doc.json")
	doc := map[string]any{
		"schema":  "kdoc",
		"version": 1,
		"type":    "document",
		"content": []any{
			map[string]any{
				"type":    "heading",
				"id":      "h1",
				"attrs":   map[string]any{"level": 1},
				"content": []any{map[string]any{"type": "text", "text": "Intro"}},
			},
			map[string]any{
				"type":  "drawingBlock",
				"id":    "drw1",
				"attrs": map[string]any{"drawingId": "d1", "version": 1, "title": "Diagram"},
			},
		},
	}
	docBytes, _ := json.Marshal(doc)
	if err := os.WriteFile(docPath, docBytes, 0o644); err != nil {
		t.Fatal(err)
	}
	dtPath := filepath.Join(dir, "dt.json")
	if err := os.WriteFile(dtPath, []byte(`{"d1:1":"NodeA -> NodeB"}`), 0o644); err != nil {
		t.Fatal(err)
	}

	var stdout, stderr bytes.Buffer
	code := run([]string{
		"chunk", docPath,
		"--document-id", "doc-99",
		"--max-tokens", "256",
		"--min-tokens", "10",
		"--overlap-blocks", "1",
		"--drawing-texts", dtPath,
		"--json",
	}, nil, &stdout, &stderr)
	if code != exitOK {
		t.Fatalf("expected exit 0, got %d (stderr=%s stdout=%s)", code, stderr.String(), stdout.String())
	}

	var resp struct {
		OK         bool                 `json:"ok"`
		DocumentID string               `json:"document_id"`
		Count      int                  `json:"count"`
		Chunks     []kdoc.DocumentChunk `json:"chunks"`
	}
	if err := json.Unmarshal(stdout.Bytes(), &resp); err != nil {
		t.Fatalf("invalid json: %v (%s)", err, stdout.String())
	}
	if !resp.OK || resp.DocumentID != "doc-99" || resp.Count != 1 || len(resp.Chunks) != 1 {
		t.Fatalf("unexpected response: %+v", resp)
	}
	if !strings.Contains(resp.Chunks[0].Text, "NodeA -> NodeB") {
		t.Fatalf("missing drawing text overlay: %q", resp.Chunks[0].Text)
	}
}
