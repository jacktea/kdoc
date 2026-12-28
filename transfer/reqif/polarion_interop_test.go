package reqif_test

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/reqif"
)

func TestPolarionSanitizedInteropFixtures(t *testing.T) {
	t.Parallel()

	baseBytes, err := os.ReadFile(filepath.Join("testdata", "polarion_sanitized_baseline.reqifz"))
	if err != nil {
		t.Fatalf("read baseline fixture: %v", err)
	}
	offBytes, err := os.ReadFile(filepath.Join("testdata", "polarion_sanitized_offline.reqifz"))
	if err != nil {
		t.Fatalf("read offline fixture: %v", err)
	}

	basePkg, err := reqif.ReadPackage(baseBytes, reqif.ReadPackageOptions{})
	if err != nil {
		t.Fatalf("ReadPackage baseline: %v", err)
	}
	if got := reqif.DetectPreset(basePkg.Document); got != reqif.PresetPolarionDoorsCompat {
		t.Fatalf("DetectPreset = %q, want %q", got, reqif.PresetPolarionDoorsCompat)
	}

	profile := reqif.PolarionDoorsCompatProfile()
	mapped, err := reqif.MapDocument(basePkg.Document, profile, basePkg.Files)
	if err != nil {
		t.Fatalf("MapDocument baseline: %v", err)
	}
	if len(mapped.Objects) != 2 {
		t.Fatalf("expected 2 objects, got %d", len(mapped.Objects))
	}
	if len(mapped.Specifications) != 1 || len(mapped.Specifications[0].Children) != 1 || len(mapped.Specifications[0].Children[0].Children) != 1 {
		t.Fatalf("expected 2-level SPEC-HIERARCHY, got %+v", mapped.Specifications)
	}
	if len(mapped.ReadonlyAttrRefs) != 10 {
		t.Fatalf("expected 10 readonly attribute refs parsed from READONLY-ATTRIBUTES, got %d", len(mapped.ReadonlyAttrRefs))
	}
	if len(mapped.ToolExtensions) != 1 {
		t.Fatalf("expected 1 TOOL-EXTENSION block preserved, got %d", len(mapped.ToolExtensions))
	}
	for _, needle := range []string{"DOORS-RIF-DEFINITION", "READONLY-ATTRIBUTES", "POLARION-REQIF-DEFINITION"} {
		if !strings.Contains(mapped.ToolExtensions[0].InnerXML, needle) {
			t.Fatalf("TOOL-EXTENSION missing %q: %s", needle, mapped.ToolExtensions[0].InnerXML)
		}
	}

	byForeignID := map[string]reqif.MappedObject{}
	for _, obj := range mapped.Objects {
		byForeignID[obj.ForeignKey] = obj
	}
	syn101, ok := byForeignID["SYN-101"]
	if !ok || syn101.Title != "[SAMPLE] REQ-1 Power Supply" || syn101.CreatedBy != "sample-author" {
		t.Fatalf("unexpected SYN-101 mapping: %+v", syn101)
	}
	if _, ok := byForeignID["SYN-102"]; !ok {
		t.Fatalf("missing SYN-102 foreign key mapping: %+v", byForeignID)
	}

	// Re-encode and verify tool extensions survive verbatim.
	reEnc, err := reqif.EncodeXML(basePkg.Document, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML baseline: %v", err)
	}
	reDec, err := reqif.DecodeXML(reEnc, reqif.DecodeOptions{})
	if err != nil {
		t.Fatalf("DecodeXML round-trip: %v", err)
	}
	if len(reDec.ToolExtensions) != 1 || reDec.ToolExtensions[0].InnerXML != basePkg.Document.ToolExtensions[0].InnerXML {
		t.Fatalf("TOOL-EXTENSIONS changed during round-trip")
	}

	// Offline edited package must detect modified title/body and new object rmf-sample-new-0001.
	offPkg, err := reqif.ReadPackage(offBytes, reqif.ReadPackageOptions{})
	if err != nil {
		t.Fatalf("ReadPackage offline: %v", err)
	}
	offMapped, err := reqif.MapDocument(offPkg.Document, profile, offPkg.Files)
	if err != nil {
		t.Fatalf("MapDocument offline: %v", err)
	}
	if len(offMapped.Objects) != 3 {
		t.Fatalf("expected 3 objects in offline fixture, got %d", len(offMapped.Objects))
	}
	foundNew := false
	for _, obj := range offMapped.Objects {
		if obj.ID == "rmf-sample-new-0001" && obj.ForeignKey == "SYN-NEW-1" {
			foundNew = true
		}
	}
	if !foundNew {
		t.Fatalf("missing rmf-sample-new-0001 / SYN-NEW-1 in offline mapped objects: %+v", offMapped.Objects)
	}
}

func TestOMGStandardVsPolarionCompatExportMapping(t *testing.T) {
	t.Parallel()

	sample := reqif.MappedDocument{
		Header: reqif.Header{Identifier: "h1", Title: "Preset Diff"},
		Objects: []reqif.MappedObject{
			{
				ID:         "req-1",
				RoleKind:   reqif.RoleRequirement,
				ForeignKey: "SYS-001",
				Title:      "Voltage",
				BodyKDoc: map[string]any{
					"schema": "kdoc", "version": float64(1), "type": "document",
					"content": []any{
						map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "12V DC"}}},
					},
				},
			},
		},
	}

	omgDoc, _, _, err := reqif.BuildDocument(sample, reqif.OMGStandardProfile(), reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatalf("BuildDocument omg_standard: %v", err)
	}
	omgXML, _ := reqif.EncodeXML(omgDoc, reqif.EncodeOptions{})
	if !strings.Contains(string(omgXML), `LONG-NAME="ReqIF.Name"`) {
		t.Fatalf("omg_standard must map Requirement title to ReqIF.Name: %s", omgXML)
	}

	polDoc, _, _, err := reqif.BuildDocument(sample, reqif.PolarionDoorsCompatProfile(), reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatalf("BuildDocument polarion_doors_compat: %v", err)
	}
	polXML, _ := reqif.EncodeXML(polDoc, reqif.EncodeOptions{})
	if !strings.Contains(string(polXML), `LONG-NAME="ReqIF.ChapterName"`) {
		t.Fatalf("polarion_doors_compat must map Requirement title to ReqIF.ChapterName: %s", polXML)
	}
	if !strings.Contains(string(polXML), `READONLY-ATTRIBUTES`) {
		t.Fatalf("polarion_doors_compat must emit READONLY-ATTRIBUTES hints: %s", polXML)
	}
}
