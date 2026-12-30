package main

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

func TestDiffCommand(t *testing.T) {
	dir := t.TempDir()

	t.Run("kdoc semantic diff detects added removed modified moved unchanged", func(t *testing.T) {
		leftDoc := `{
			"schema":"kdoc","version":1,"type":"document",
			"content":[
				{"type":"paragraph","id":"keep","content":[{"type":"text","text":"Same"}]},
				{"type":"paragraph","id":"mod","content":[{"type":"text","text":"Before"}]},
				{"type":"paragraph","id":"mv-a","content":[{"type":"text","text":"Move A"}]},
				{"type":"paragraph","id":"mv-b","content":[{"type":"text","text":"Move B"}]},
				{"type":"paragraph","id":"del","content":[{"type":"text","text":"Gone"}]}
			]
		}`
		rightDoc := `{
			"schema":"kdoc","version":1,"type":"document",
			"content":[
				{"type":"paragraph","id":"keep","content":[{"type":"text","text":"Same"}]},
				{"type":"paragraph","id":"mod","content":[{"type":"text","text":"After"}]},
				{"type":"paragraph","id":"mv-b","content":[{"type":"text","text":"Move B"}]},
				{"type":"paragraph","id":"mv-a","content":[{"type":"text","text":"Move A"}]},
				{"type":"paragraph","id":"add","content":[{"type":"text","text":"New"}]}
			]
		}`
		lp := filepath.Join(dir, "left.json")
		rp := filepath.Join(dir, "right.json")
		if err := os.WriteFile(lp, []byte(leftDoc), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rp, []byte(rightDoc), 0o644); err != nil {
			t.Fatal(err)
		}

		code, out, errOut := execCLI(t, []string{"diff", lp, rp, "--json"}, "")
		if code != exitOK {
			t.Fatalf("kdoc diff failed %d: out=%s err=%s", code, out, errOut)
		}
		var res struct {
			OK      bool   `json:"ok"`
			Mode    string `json:"mode"`
			Summary struct {
				Added     int `json:"added"`
				Removed   int `json:"removed"`
				Modified  int `json:"modified"`
				Moved     int `json:"moved"`
				Unchanged int `json:"unchanged"`
			} `json:"summary"`
			Entries []struct {
				ID     string `json:"id"`
				Status string `json:"status"`
			} `json:"entries"`
		}
		if err := json.Unmarshal([]byte(out), &res); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !res.OK || res.Mode != "kdoc" {
			t.Fatalf("unexpected header: %+v", res)
		}
		if res.Summary.Added != 1 || res.Summary.Removed != 1 || res.Summary.Modified != 1 || res.Summary.Moved != 1 || res.Summary.Unchanged != 2 {
			t.Fatalf("unexpected summary: %+v entries=%+v", res.Summary, res.Entries)
		}
	})

	t.Run("kdoc diff supports markdown files", func(t *testing.T) {
		lm := filepath.Join(dir, "a.md")
		rm := filepath.Join(dir, "b.md")
		if err := os.WriteFile(lm, []byte("# Title\n\nAlpha\n"), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rm, []byte("# Title\n\nBeta\n"), 0o644); err != nil {
			t.Fatal(err)
		}
		code, out, errOut := execCLI(t, []string{"diff", lm, rm}, "")
		if code != exitOK {
			t.Fatalf("md diff failed %d: %s", code, errOut)
		}
		if !strings.Contains(out, "kdoc diff") {
			t.Fatalf("unexpected human diff output: %q", out)
		}
	})

	t.Run("reqif diff auto-detected", func(t *testing.T) {
		rp1 := filepath.Join(dir, "base.reqif")
		rp2 := filepath.Join(dir, "imp.reqif")
		data := buildSampleReqIFBytes(t, false)
		if err := os.WriteFile(rp1, data, 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(rp2, data, 0o644); err != nil {
			t.Fatal(err)
		}
		code, out, errOut := execCLI(t, []string{"diff", rp1, rp2, "--json"}, "")
		if code != exitOK {
			t.Fatalf("reqif diff failed %d: out=%s err=%s", code, out, errOut)
		}
		var res struct {
			OK     bool           `json:"ok"`
			Mode   string         `json:"mode"`
			Report map[string]any `json:"report"`
		}
		if err := json.Unmarshal([]byte(out), &res); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !res.OK || res.Mode != "reqif" || res.Report == nil {
			t.Fatalf("unexpected reqif diff response: %+v", res)
		}
	})

	t.Run("docx-roundtrip diff via docxroundtrip.Export", func(t *testing.T) {
		var doc map[string]any
		if err := json.Unmarshal([]byte(sampleValidDoc), &doc); err != nil {
			t.Fatal(err)
		}
		exported, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
			Title:    "Round-Trip Spec",
			Locale:   "en",
			Document: doc,
		})
		if err != nil {
			t.Fatalf("docxroundtrip.Export: %v", err)
		}
		docPath := filepath.Join(dir, "base.json")
		docxPath := filepath.Join(dir, "roundtrip.docx")
		snapPath := filepath.Join(dir, "snapshot.json")
		if err := os.WriteFile(docPath, []byte(sampleValidDoc), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(docxPath, exported.DocxBytes, 0o644); err != nil {
			t.Fatal(err)
		}
		snapBytes, err := json.Marshal(exported.Snapshot)
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(snapPath, snapBytes, 0o644); err != nil {
			t.Fatal(err)
		}

		code, out, errOut := execCLI(t, []string{"diff", docPath, docxPath, "--mode", "docx-roundtrip", "--snapshot", snapPath, "--json"}, "")
		if code != exitOK {
			t.Fatalf("docx-roundtrip diff failed %d: out=%s err=%s", code, out, errOut)
		}
		var res struct {
			OK     bool           `json:"ok"`
			Mode   string         `json:"mode"`
			Report map[string]any `json:"report"`
		}
		if err := json.Unmarshal([]byte(out), &res); err != nil {
			t.Fatalf("bad json: %v (%q)", err, out)
		}
		if !res.OK || res.Mode != "docx-roundtrip" || res.Report == nil {
			t.Fatalf("unexpected docx-roundtrip response: %+v", res)
		}
	})

	t.Run("errors", func(t *testing.T) {
		if code, _, _ := execCLI(t, []string{"diff", "only-one.json"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2 for 1 arg, got %d", code)
		}
		if code, out, _ := execCLI(t, []string{"diff", "a", "b", "--mode", "bogus", "--json"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2 for bad mode, got %d", code)
		} else {
			assertJSONErrorEnvelope(t, out, "USAGE_ERROR")
		}
		if code, out, _ := execCLI(t, []string{"diff", "a.json", "b.docx", "--mode", "docx-roundtrip", "--json"}, ""); code != exitUsage {
			t.Fatalf("expected exit 2 when docx-roundtrip misses --snapshot, got %d", code)
		} else {
			assertJSONErrorEnvelope(t, out, "USAGE_ERROR")
		}
	})
}
