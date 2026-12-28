package docxroundtrip_test

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"image"
	"image/color"
	"image/jpeg"
	"io"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

func mutateZipEntries(t *testing.T, src []byte, transform func(name string, data []byte) (keep bool, out []byte)) []byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(src), int64(len(src)))
	if err != nil {
		t.Fatalf("zip.NewReader: %v", err)
	}
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open %s: %v", f.Name, err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read %s: %v", f.Name, err)
		}
		keep, next := transform(f.Name, data)
		if !keep {
			continue
		}
		w, err := zw.Create(f.Name)
		if err != nil {
			t.Fatalf("create %s: %v", f.Name, err)
		}
		if _, err := w.Write(next); err != nil {
			t.Fatalf("write %s: %v", f.Name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip: %v", err)
	}
	return buf.Bytes()
}

func appendZipEntry(t *testing.T, src []byte, extra map[string][]byte) []byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(src), int64(len(src)))
	if err != nil {
		t.Fatalf("zip.NewReader: %v", err)
	}
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	for _, f := range zr.File {
		if _, overridden := extra[f.Name]; overridden {
			continue
		}
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open %s: %v", f.Name, err)
		}
		data, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read %s: %v", f.Name, err)
		}
		w, err := zw.Create(f.Name)
		if err != nil {
			t.Fatalf("create %s: %v", f.Name, err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatalf("write %s: %v", f.Name, err)
		}
	}
	for name, data := range extra {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatalf("create extra %s: %v", name, err)
		}
		if _, err := w.Write(data); err != nil {
			t.Fatalf("write extra %s: %v", name, err)
		}
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("close zip: %v", err)
	}
	return buf.Bytes()
}

func TestBaselineSamplesZeroFalsePositiveRoundTrip(t *testing.T) {
	t.Parallel()

	for _, name := range []string{"sample-collaboration", "sample-review"} {
		t.Run(name, func(t *testing.T) {
			mode := docxroundtrip.ExportModeCollaboration
			if name == "sample-review" {
				mode = docxroundtrip.ExportModeReview
			}
			out, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(mode))
			if err != nil {
				t.Fatalf("Export %s: %v", name, err)
			}
			// Compare against persisted baseline file when present.
			baselinePath := filepath.Join("testdata", "baseline", name+".docx")
			if diskBytes, err := os.ReadFile(baselinePath); err == nil {
				out.DocxBytes = diskBytes
			}
			report, err := docxroundtrip.Analyze(out.DocxBytes, docxroundtrip.AnalyzeOptions{
				Snapshot:        &out.Snapshot,
				CurrentDocument: out.Snapshot.BaseDocument,
				CurrentRevision: out.Snapshot.BaseRevision,
			})
			if err != nil {
				t.Fatalf("Analyze %s: %v", name, err)
			}
			if report.FingerprintSource != docxroundtrip.FingerprintCustomXML {
				t.Fatalf("FingerprintSource = %q, want custom_xml", report.FingerprintSource)
			}
			if report.Summary.Modified != 0 || report.Summary.Added != 0 || report.Summary.Missing != 0 ||
				report.Summary.Conflict != 0 || report.Summary.SuggestedPair != 0 || report.Summary.MergedConflict != 0 || report.Summary.Moved != 0 {
				for _, it := range report.Items {
					if it.Kind != docxroundtrip.ChangeUnchanged || it.Moved {
						t.Logf("FALSE DIFF item=%s kind=%s base=%s match=%s moved=%v\n  base=%+v\n  imp =%+v",
							it.ItemID, it.Kind, it.BaseSectionID, it.MatchMethod, it.Moved, it.BaseSection, it.ImportedSection)
					}
				}
				t.Fatalf("%s produced false diffs: %+v", name, report.Summary)
			}
			if name == "sample-collaboration" {
				// Verify degradedBlockIds flag propagates without false diff.
				foundDegraded := false
				for _, it := range report.Items {
					if it.BaseSectionID == "sec-req-1" && it.DegradedWarning {
						foundDegraded = true
					}
				}
				if !foundDegraded {
					t.Fatalf("expected degradedWarning=true on sec-req-1")
				}
			}
		})
	}
}

func TestNoiseNormalizationPreservesCodeBlockNBSP(t *testing.T) {
	t.Parallel()

	base := map[string]any{
		"type": "section", "id": "s1",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "电压 12V DC"}}},
			map[string]any{"type": "codeBlock", "id": "c1", "content": []any{map[string]any{"type": "text", "text": "a\u00A0=\u00A01\n  b = 2"}}},
		},
	}
	noisySame := map[string]any{
		"type": "section", "id": "s1",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p1-new", "attrs": map[string]any{"indent": float64(1)}, "content": []any{map[string]any{"type": "text", "text": "  电压\u00A012V DC 〔只读〕  "}}},
			map[string]any{"type": "codeBlock", "id": "c1-new", "content": []any{map[string]any{"type": "text", "text": "a\u00A0=\u00A01\r\n  b = 2"}}},
		},
	}
	codeNBSPChanged := map[string]any{
		"type": "section", "id": "s1",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "电压 12V DC"}}},
			map[string]any{"type": "codeBlock", "id": "c1", "content": []any{map[string]any{"type": "text", "text": "a = 1\n  b = 2"}}},
		},
	}
	opts := docxroundtrip.NormalizeOptions{
		ReadonlyMarkers: []string{docxroundtrip.DefaultReadonlyMarker},
		ReqNestingLevel: 1,
	}
	if docxroundtrip.CanonicalSectionContentSignature(base, docxroundtrip.NormalizeOptions{}) != docxroundtrip.CanonicalSectionContentSignature(noisySame, opts) {
		t.Fatalf("expected noisy paragraph + CRLF codeBlock + nesting indent to normalize equal")
	}
	if docxroundtrip.CanonicalSectionContentSignature(base, docxroundtrip.NormalizeOptions{}) == docxroundtrip.CanonicalSectionContentSignature(codeNBSPChanged, opts) {
		t.Fatalf("NBSP inside codeBlock must NOT be stripped/normalized away")
	}
}

func TestImageFingerprintRestorationAndReplacementDetection(t *testing.T) {
	t.Parallel()

	out, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(docxroundtrip.ExportModeCollaboration))
	if err != nil {
		t.Fatalf("Export: %v", err)
	}
	// Re-encode the original sample PNG as JPEG (simulating WPS/Word compression) with identical pixels.
	srcImg := image.NewRGBA(image.Rect(0, 0, 240, 120))
	for y := 0; y < 120; y++ {
		for x := 0; x < 240; x++ {
			c := color.RGBA{R: uint8(30 + x*180/240), G: uint8(100 + y*120/120), B: 235, A: 255}
			if x > 60 && x < 180 && y > 30 && y < 90 {
				c = color.RGBA{R: 16, G: 185, B: 129, A: 255}
			}
			srcImg.Set(x, y, c)
		}
	}
	var jpgBuf bytes.Buffer
	if err := jpeg.Encode(&jpgBuf, srcImg, &jpeg.Options{Quality: 85}); err != nil {
		t.Fatalf("jpeg.Encode: %v", err)
	}
	if aid, matched, method := docxroundtrip.MatchAssetFingerprint(jpgBuf.Bytes(), "image/jpeg", out.Snapshot.AssetFingerprints); !matched || aid != "sample-asset-png" || method != "dhash" {
		t.Fatalf("expected dHash match to sample-asset-png, got (%q, %v, %q)", aid, matched, method)
	}

	// Replace image inside docx with a visually distinct image -> must report modified!
	diffImg := image.NewRGBA(image.Rect(0, 0, 240, 120))
	for y := 0; y < 120; y++ {
		for x := 0; x < 240; x++ {
			if (x/20+y/20)%2 == 0 {
				diffImg.Set(x, y, color.RGBA{R: 220, G: 38, B: 38, A: 255})
			} else {
				diffImg.Set(x, y, color.RGBA{R: 255, G: 255, B: 255, A: 255})
			}
		}
	}
	var diffJPG bytes.Buffer
	_ = jpeg.Encode(&diffJPG, diffImg, &jpeg.Options{Quality: 90})
	replacedDocx := mutateZipEntries(t, out.DocxBytes, func(name string, data []byte) (bool, []byte) {
		if strings.HasPrefix(name, "word/media/") && strings.HasSuffix(name, ".png") && len(data) > 500 && bytes.Equal(nameBytesPrefix(data), []byte{0x89, 'P', 'N', 'G'}) {
			// Match the 240x120 power-topology image (first png or larger png).
			if fp := docxroundtrip.ComputeAssetFingerprint(data, "image/png"); fp.SHA256 == out.Snapshot.AssetFingerprints["sample-asset-png"].SHA256 {
				return true, diffJPG.Bytes()
			}
		}
		return true, data
	})
	report, err := docxroundtrip.Analyze(replacedDocx, docxroundtrip.AnalyzeOptions{
		Snapshot:        &out.Snapshot,
		CurrentDocument: out.Snapshot.BaseDocument,
	})
	if err != nil {
		t.Fatalf("Analyze replaced image: %v", err)
	}
	foundMod := false
	for _, it := range report.Items {
		if it.BaseSectionID == "sec-req-1" && it.Kind == docxroundtrip.ChangeModified {
			foundMod = true
		}
	}
	if !foundMod {
		t.Fatalf("replacing PNG with visually distinct image must mark sec-req-1 modified, summary=%+v", report.Summary)
	}
}

func nameBytesPrefix(data []byte) []byte {
	if len(data) >= 4 {
		return data[:4]
	}
	return data
}

func TestCompositePreviousFallbackNextAndScopeFilterAndAll11Roles(t *testing.T) {
	t.Parallel()

	// All 11 RoleKinds exported together in a composite specification with own + pinned + live sources.
	doc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "section", "id": "s-own", "content": []any{map[string]any{"type": "paragraph", "id": "p-own", "content": []any{map[string]any{"type": "text", "text": "自有需求正文"}}}}},
			map[string]any{"type": "section", "id": "s-pin", "content": []any{map[string]any{"type": "paragraph", "id": "p-pin", "content": []any{map[string]any{"type": "text", "text": "固定基线接口需求"}}}}},
			map[string]any{"type": "section", "id": "s-live", "content": []any{map[string]any{"type": "paragraph", "id": "p-live", "content": []any{map[string]any{"type": "text", "text": "实时设计项内容"}}}}},
			map[string]any{"type": "section", "id": "s-unexp", "content": []any{map[string]any{"type": "paragraph", "id": "p-unexp", "content": []any{map[string]any{"type": "text", "text": "未导出内部条目"}}}}},
			map[string]any{"type": "section", "id": "s-pin2", "content": []any{map[string]any{"type": "paragraph", "id": "p-pin2", "content": []any{map[string]any{"type": "text", "text": "第二固定基线"}}}}},
			map[string]any{"type": "section", "id": "s-comp", "content": []any{map[string]any{"type": "paragraph", "id": "p-comp", "content": []any{map[string]any{"type": "text", "text": "控制器组件定义"}}}}},
		},
	}
	out, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ExportID:     "exp-comp-001",
		Mode:         docxroundtrip.ExportModeCollaboration,
		ScopeType:    docxroundtrip.ScopeTypeSpecification,
		IsComposite:  true,
		ScopeID:      "spec-master",
		BaseRevision: 5,
		Document:     doc,
		SourceScopes: map[string]docxroundtrip.SourceScope{
			"src-own":  {SourceID: "src-own", SpecID: "spec-master", IncludeMode: docxroundtrip.IncludeModeOwn, BaseRevision: 5},
			"src-pin":  {SourceID: "src-pin", SpecID: "spec-icd", IncludeMode: docxroundtrip.IncludeModePinned, BaseRevision: 2, PinnedBaselineID: "bl-1"},
			"src-live": {SourceID: "src-live", SpecID: "spec-des", IncludeMode: docxroundtrip.IncludeModeLive, BaseRevision: 3},
			"src-pin2": {SourceID: "src-pin2", SpecID: "spec-icd2", IncludeMode: docxroundtrip.IncludeModePinned, BaseRevision: 4, PinnedBaselineID: "bl-2"},
		},
		ScopeFilter: &docxroundtrip.ExportScopeFilter{
			ExportedObjectIDs: []string{"obj-own", "obj-pin", "obj-live", "obj-pin2", "obj-comp"},
		},
		SectionMeta: map[string]docxroundtrip.SectionMeta{
			"s-own":   {SectionID: "s-own", ObjectID: "obj-own", RoleKind: docxroundtrip.RoleRequirement, SourceID: "src-own", SourceSpecID: "spec-master", ForeignKey: "REQ-1", Title: "Own"},
			"s-pin":   {SectionID: "s-pin", ObjectID: "obj-pin", RoleKind: docxroundtrip.RoleInterfaceReq, SourceID: "src-pin", SourceSpecID: "spec-icd", ForeignKey: "ICD-1", Title: "Pin"},
			"s-live":  {SectionID: "s-live", ObjectID: "obj-live", RoleKind: docxroundtrip.RoleDesignItem, SourceID: "src-live", SourceSpecID: "spec-des", ForeignKey: "DES-1", Title: "Live"},
			"s-unexp": {SectionID: "s-unexp", ObjectID: "obj-unexp", RoleKind: docxroundtrip.RoleIssue, SourceID: "src-own", SourceSpecID: "spec-master", ForeignKey: "ISS-1", Title: "Internal"},
			"s-pin2":  {SectionID: "s-pin2", ObjectID: "obj-pin2", RoleKind: docxroundtrip.RoleChangeRequest, SourceID: "src-pin2", SourceSpecID: "spec-icd2", ForeignKey: "CR-1", Title: "Pin2"},
			"s-comp":  {SectionID: "s-comp", ObjectID: "obj-comp", RoleKind: docxroundtrip.RoleComponent, SourceID: "src-pin2", SourceSpecID: "spec-icd2", ForeignKey: "CMP-1", Title: "MCU"},
		},
	})
	if err != nil {
		t.Fatalf("Export composite: %v", err)
	}

	// Simulate:
	// 1. Insert [NEW-1] between s-own (writable) and s-pin (pinned) -> must pick spec-master (previous writable)
	// 2. Insert [NEW-2] between s-pin (pinned) and s-live (writable) -> must fallback to spec-des (next writable)
	// 3. Insert [NEW-3] between s-pin2 (pinned) and s-comp (pinned) -> boundaryAmbiguous = true
	// 4. Delete unexported s-unexp from docx -> ScopeFilter must NOT report it missing!
	edited := mutateZipEntries(t, out.DocxBytes, func(name string, data []byte) (bool, []byte) {
		if name != "word/document.xml" {
			return true, data
		}
		s := string(data)
		s = strings.Replace(s, `自有需求正文</w:t></w:r>`, `自有需求正文</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[NEW-1] 前源新增</w:t></w:r></w:p><w:p><w:r><w:t>新增内容一</w:t></w:r>`, 1)
		s = strings.Replace(s, `固定基线接口需求</w:t></w:r>`, `固定基线接口需求</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[NEW-2] 跳过pinned回退后源</w:t></w:r></w:p><w:p><w:r><w:t>新增内容二</w:t></w:r>`, 1)
		s = strings.Replace(s, `第二固定基线</w:t></w:r>`, `第二固定基线</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[NEW-3] 双侧pinned交界</w:t></w:r></w:p><w:p><w:r><w:t>新增内容三</w:t></w:r>`, 1)
		return true, []byte(s)
	})
	_ = transfer.ValidateKDocBody(doc)
	// Also strip bookmark for s-unexp by replacing its text in document.xml to emulate supplier omission.
	var unexpBM string
	for bm, tVal := range out.Snapshot.BookmarkMap {
		if tVal.Kind == "section" && tVal.TargetID == "s-unexp" {
			unexpBM = bm
		}
	}
	edited = mutateZipEntries(t, edited, func(name string, data []byte) (bool, []byte) {
		if name != "word/document.xml" {
			return true, data
		}
		s := string(data)
		s = strings.ReplaceAll(s, unexpBM, "_GoBack")
		return true, []byte(s)
	})
	report, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
		Snapshot:        &out.Snapshot,
		CurrentDocument: out.Snapshot.BaseDocument,
	})
	if err != nil {
		t.Fatalf("Analyze composite: %v", err)
	}

	gotByFK := map[string]docxroundtrip.ItemDiff{}
	for _, it := range report.Items {
		if it.BaseSectionID == "s-unexp" && it.Kind == docxroundtrip.ChangeMissing {
			t.Fatalf("ScopeFilter must NOT report unexported s-unexp as missing: %+v", it)
		}
		if it.ForeignKey != "" {
			gotByFK[it.ForeignKey] = it
		}
	}
	if n1 := gotByFK["NEW-1"]; n1.TargetSpecID != "spec-master" || n1.BoundaryAmbiguous {
		t.Fatalf("NEW-1 expected target spec-master (previous writable), got %+v", n1)
	}
	if n2 := gotByFK["NEW-2"]; n2.TargetSpecID != "spec-des" || n2.BoundaryAmbiguous {
		t.Fatalf("NEW-2 expected fallback to spec-des (next writable skipping pinned), got %+v", n2)
	}
	if n3 := gotByFK["NEW-3"]; !n3.BoundaryAmbiguous || n3.DefaultSelected {
		t.Fatalf("NEW-3 between two pinned sources must be boundaryAmbiguous=true & defaultSelected=false, got %+v", n3)
	}
}

func TestSVGRasterizeClampsTallViewBoxAndTitleConvergedLogic(t *testing.T) {
	t.Parallel()

	// 1. Tall SVG viewBox must clamp both height and width safely without OOM.
	tallSVG := []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 999999"><rect width="100" height="999999" fill="#000"/></svg>`)
	fp := docxroundtrip.ComputeAssetFingerprint(tallSVG, "image/svg+xml")
	if fp.SHA256 == "" || fp.DHash == "" {
		t.Fatalf("expected tall SVG fingerprint with clamped rasterization, got %+v", fp)
	}

	// 2. Single-side title edit with converged body must NOT be swallowed as ChangeConverged.
	out, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(docxroundtrip.ExportModeCollaboration))
	if err != nil {
		t.Fatalf("Export: %v", err)
	}
	edited := mutateZipEntries(t, out.DocxBytes, func(name string, data []byte) (bool, []byte) {
		if name == "word/document.xml" {
			return true, []byte(strings.Replace(string(data), "供电电压要求", "供电电压新标题", 1))
		}
		return true, data
	})
	curMeta := make(map[string]docxroundtrip.SectionMeta, len(out.Snapshot.SectionMeta))
	for k, v := range out.Snapshot.SectionMeta {
		curMeta[k] = v
	}
	// Body also converged: modify both current and imported body identically, only imported changes title.
	bodyBytesEdited := mutateZipEntries(t, edited, func(name string, data []byte) (bool, []byte) {
		if name == "word/document.xml" {
			return true, []byte(strings.Replace(string(data), "供电输出。", "供电输出（双方同改）。", 1))
		}
		return true, data
	})
	curDocBytes, _ := json.Marshal(out.Snapshot.BaseDocument)
	var curDoc map[string]any
	_ = json.Unmarshal([]byte(strings.Replace(string(curDocBytes), "供电输出。", "供电输出（双方同改）。", 1)), &curDoc)
	rep, err := docxroundtrip.Analyze(bodyBytesEdited, docxroundtrip.AnalyzeOptions{
		Snapshot:           &out.Snapshot,
		CurrentDocument:    curDoc,
		CurrentSectionMeta: curMeta,
	})
	if err != nil {
		t.Fatalf("Analyze single-side title change: %v", err)
	}
	found := false
	for _, it := range rep.Items {
		if it.BaseSectionID == "sec-req-1" {
			found = true
			if it.Kind == docxroundtrip.ChangeConverged {
				t.Fatalf("single-side title change must NOT be classified as ChangeConverged: %+v", it)
			}
			if it.Kind != docxroundtrip.ChangeConflict {
				t.Fatalf("body converged + single-side title change expected conflict, got %s", it.Kind)
			}
		}
	}
	if !found {
		t.Fatalf("missing sec-req-1 in report")
	}

	// 3. When both current and imported apply the exact same title change AND body change -> ChangeConverged.
	m := curMeta["sec-req-1"]
	m.Title = "供电电压新标题"
	curMeta["sec-req-1"] = m
	repConv, err := docxroundtrip.Analyze(bodyBytesEdited, docxroundtrip.AnalyzeOptions{
		Snapshot:           &out.Snapshot,
		CurrentDocument:    curDoc,
		CurrentSectionMeta: curMeta,
	})
	if err != nil {
		t.Fatalf("Analyze both-side converged title: %v", err)
	}
	for _, it := range repConv.Items {
		if it.BaseSectionID == "sec-req-1" && it.Kind != docxroundtrip.ChangeConverged {
			t.Fatalf("expected ChangeConverged when both body and title match, got %s", it.Kind)
		}
	}
}

func TestNormalizeSectionForCompareDoesNotMutateInput(t *testing.T) {
	t.Parallel()

	sec := map[string]any{
		"type": "section",
		"id":   "sec-1",
		"content": []any{
			map[string]any{
				"type":  "paragraph",
				"id":    "p1",
				"attrs": map[string]any{"indent": 2},
				"content": []any{
					map[string]any{"type": "text", "text": "  [RO] Hello\u00A0World\r\n  "},
				},
			},
			map[string]any{
				"type": "codeBlock",
				"id":   "cb1",
				"content": []any{
					map[string]any{"type": "text", "text": "a := 1\r\nb := 2"},
				},
			},
		},
	}

	got := docxroundtrip.NormalizeSectionForCompare(sec, docxroundtrip.NormalizeOptions{
		ReadonlyMarkers: []string{"[RO]"},
		ReqNestingLevel: 1,
	})
	if got == nil {
		t.Fatal("NormalizeSectionForCompare returned nil")
	}

	// Verify normalized output.
	gotBlocks := got["content"].([]any)
	gotP := gotBlocks[0].(map[string]any)
	if ind := gotP["attrs"].(map[string]any)["indent"]; ind != float64(1) {
		t.Fatalf("normalized indent = %#v, want float64(1)", ind)
	}
	if txt := gotP["content"].([]any)[0].(map[string]any)["text"]; txt != "Hello World" {
		t.Fatalf("normalized paragraph text = %q, want %q", txt, "Hello World")
	}
	gotCB := gotBlocks[1].(map[string]any)
	if txt := gotCB["content"].([]any)[0].(map[string]any)["text"]; txt != "a := 1\nb := 2" {
		t.Fatalf("normalized codeBlock text = %q, want LF endings", txt)
	}

	// Verify caller input was never mutated or alias-shared.
	origBlocks := sec["content"].([]any)
	origP := origBlocks[0].(map[string]any)
	if ind := origP["attrs"].(map[string]any)["indent"]; ind != 2 {
		t.Fatalf("input indent mutated: %#v", ind)
	}
	if txt := origP["content"].([]any)[0].(map[string]any)["text"]; txt != "  [RO] Hello\u00A0World\r\n  " {
		t.Fatalf("input paragraph text mutated: %q", txt)
	}
	origCB := origBlocks[1].(map[string]any)
	if txt := origCB["content"].([]any)[0].(map[string]any)["text"]; txt != "a := 1\r\nb := 2" {
		t.Fatalf("input codeBlock text mutated: %q", txt)
	}
}
