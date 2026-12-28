package docxroundtrip_test

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/json"
	"encoding/xml"
	"errors"
	"flag"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

var updateSamples = flag.Bool("update", false, "regenerate baseline .docx and .snapshot.json fixtures in testdata/baseline")

func unzipAll(t *testing.T, data []byte) map[string][]byte {
	t.Helper()
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		t.Fatalf("zip.NewReader: %v", err)
	}
	out := make(map[string][]byte, len(zr.File))
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			t.Fatalf("open %s: %v", f.Name, err)
		}
		b, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			t.Fatalf("read %s: %v", f.Name, err)
		}
		out[f.Name] = b
		if strings.HasSuffix(f.Name, ".xml") || strings.HasSuffix(f.Name, ".rels") {
			dec := xml.NewDecoder(bytes.NewReader(b))
			for {
				if _, err := dec.Token(); err != nil {
					if err == io.EOF {
						break
					}
					t.Fatalf("invalid XML in %s: %v\n%s", f.Name, err, string(b))
				}
			}
		}
	}
	return out
}

func TestExportSeparatesHeadingDFReqTitleAndInformation(t *testing.T) {
	t.Parallel()

	for _, mode := range []docxroundtrip.ExportMode{docxroundtrip.ExportModeCollaboration, docxroundtrip.ExportModeReview} {
		out, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(mode))
		if err != nil {
			t.Fatalf("Export(%s): %v", mode, err)
		}
		parts := unzipAll(t, out.DocxBytes)
		stylesXML := string(parts["word/styles.xml"])
		docXML := string(parts["word/document.xml"])
		coreXML := string(parts["docProps/core.xml"])
		customXML := string(parts["docProps/custom.xml"])
		rootRels := string(parts["_rels/.rels"])
		contentTypes := string(parts["[Content_Types].xml"])

		// 1. DFReqTitle must exist and contain ZERO outlineLvl (so Word TOC is never polluted).
		reqIdx := strings.Index(stylesXML, `w:styleId="DFReqTitle"`)
		if reqIdx < 0 {
			t.Fatalf("mode %s: styles.xml missing DFReqTitle", mode)
		}
		endIdx := strings.Index(stylesXML[reqIdx:], `</w:style>`)
		dfReqStyle := stylesXML[reqIdx : reqIdx+endIdx]
		if strings.Contains(dfReqStyle, "outlineLvl") {
			t.Fatalf("mode %s: DFReqTitle must have ZERO outlineLvl: %s", mode, dfReqStyle)
		}
		if !strings.Contains(stylesXML, `<w:style w:type="paragraph" w:styleId="Heading1">`) || !strings.Contains(stylesXML, `<w:outlineLvl w:val="0"/>`) {
			t.Fatalf("mode %s: Heading1 style missing outlineLvl", mode)
		}

		// 2. Verify Heading, DFReqTitle (with left indent for nested requirement), and Normal Information separation.
		if !strings.Contains(docXML, `[SYS-001] 供电电压要求`) || !strings.Contains(docXML, `<w:ind w:left="360"/>`) {
			t.Fatalf("mode %s: missing requirement title or nested left indent", mode)
		}
		if !strings.Contains(docXML, "本说明段用于介绍供电与散热指标的适用范围") {
			t.Fatalf("mode %s: missing Information paragraph", mode)
		}

		// 3. Zero hard locks in BOTH collaboration and review modes.
		for _, forbidden := range []string{"documentProtection", "permStart", "permEnd"} {
			if strings.Contains(docXML, forbidden) {
				t.Fatalf("mode %s: must not emit hard lock %q", mode, forbidden)
			}
		}
		if mode == docxroundtrip.ExportModeReview {
			if !strings.Contains(docXML, docxroundtrip.DefaultReviewBannerText) {
				t.Fatalf("review mode missing non-locking review banner")
			}
		}

		// 4. L0 metadata formally registered.
		wantToken := docxroundtrip.FormatCoreFallback(out.Snapshot.ExportID)
		if id, ok := docxroundtrip.ExtractCoreFallback(coreXML); !ok || id != out.Snapshot.ExportID || !strings.Contains(coreXML, wantToken) {
			t.Fatalf("mode %s: core.xml fallback token mismatch: %s", mode, coreXML)
		}
		for _, want := range []string{`name="df_rt_export_id"`, `name="df_rt_mode"`, string(mode), `name="df_rt_base_rev"`} {
			if !strings.Contains(customXML, want) {
				t.Fatalf("mode %s: custom.xml missing %s: %s", mode, want, customXML)
			}
		}
		if !strings.Contains(rootRels, `docProps/core.xml`) || !strings.Contains(rootRels, `docProps/custom.xml`) {
			t.Fatalf("mode %s: _rels/.rels missing docProps registration", mode)
		}
		if !strings.Contains(contentTypes, `/docProps/core.xml`) || !strings.Contains(contentTypes, `/docProps/custom.xml`) {
			t.Fatalf("mode %s: [Content_Types].xml missing docProps override", mode)
		}

		// 5. L1 short bookmarks (<=40 chars), paired, unique, disjoint from blk_*.
		starts := map[string]string{}
		ends := map[string]bool{}
		dec := xml.NewDecoder(bytes.NewReader(parts["word/document.xml"]))
		for {
			tok, err := dec.Token()
			if err == io.EOF {
				break
			}
			if err != nil {
				t.Fatalf("parse document.xml: %v", err)
			}
			se, ok := tok.(xml.StartElement)
			if !ok {
				continue
			}
			switch se.Name.Local {
			case "bookmarkStart":
				var id, name string
				for _, a := range se.Attr {
					if a.Name.Local == "id" {
						id = a.Value
					} else if a.Name.Local == "name" {
						name = a.Value
					}
				}
				if len(name) > docxroundtrip.MaxBookmarkLength {
					t.Fatalf("bookmark %q exceeds 40 chars", name)
				}
				if _, dup := starts[id]; dup {
					t.Fatalf("duplicate bookmark id %q", id)
				}
				starts[id] = name
			case "bookmarkEnd":
				for _, a := range se.Attr {
					if a.Name.Local == "id" {
						ends[a.Value] = true
					}
				}
			}
		}
		for id, name := range starts {
			if !ends[id] {
				t.Fatalf("unclosed bookmarkStart id=%s name=%s", id, name)
			}
		}
		sawBlk := false
		sawSec := false
		sawBlockRT := false
		for _, name := range starts {
			if strings.HasPrefix(name, "blk_") {
				sawBlk = true
			}
			if strings.HasPrefix(name, docxroundtrip.BookmarkPrefixSection) {
				sawSec = true
			}
			if strings.HasPrefix(name, docxroundtrip.BookmarkPrefixBlock) {
				sawBlockRT = true
			}
		}
		if !sawBlk || !sawSec || !sawBlockRT {
			t.Fatalf("expected blk_*, _df_s_*, and _df_b_* bookmarks to coexist (blk=%v sec=%v rtBlk=%v)", sawBlk, sawSec, sawBlockRT)
		}

		// 6. Snapshot degraded block IDs and pure-Go asset fingerprints.
		if len(out.Snapshot.DegradedBlockIDs) != 1 || out.Snapshot.DegradedBlockIDs[0] != "blk-req1-callout" {
			t.Fatalf("expected degradedBlockIds=[blk-req1-callout], got %+v", out.Snapshot.DegradedBlockIDs)
		}
		if len(out.Snapshot.AssetFingerprints) != 2 {
			t.Fatalf("expected 2 asset fingerprints (png + svg), got %+v", out.Snapshot.AssetFingerprints)
		}
		for id, fp := range out.Snapshot.AssetFingerprints {
			if len(fp.SHA256) != 64 || len(fp.DHash) != 16 || fp.Width <= 0 || fp.Height <= 0 {
				t.Fatalf("incomplete fingerprint for %s: %+v", id, fp)
			}
		}
	}
}

func TestExportRejectsUnexpandedDocumentInclude(t *testing.T) {
	t.Parallel()

	doc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{
				"type": "section", "id": "s1",
				"content": []any{
					map[string]any{"type": "documentInclude", "id": "inc-1", "attrs": map[string]any{"documentId": "target-doc"}},
				},
			},
		},
	}
	_, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		Document: doc,
	})
	if !errors.Is(err, docxroundtrip.ErrUnexpandedDocumentInclude) {
		t.Fatalf("expected ErrUnexpandedDocumentInclude, got %v", err)
	}
}

func TestPureGoAssetFingerprintReencodeResilience(t *testing.T) {
	t.Parallel()

	img1 := image.NewRGBA(image.Rect(0, 0, 128, 64))
	img2 := image.NewRGBA(image.Rect(0, 0, 128, 64))
	for y := 0; y < 64; y++ {
		for x := 0; x < 128; x++ {
			v := uint8(x * 255 / 128)
			img1.Set(x, y, color.RGBA{R: v, G: uint8(y * 3), B: 120, A: 255})
			img2.Set(x, y, color.RGBA{R: 255 - v, G: uint8(255 - y*3), B: 40, A: 255})
		}
	}
	var pngBuf, jpgBuf, diffBuf bytes.Buffer
	_ = png.Encode(&pngBuf, img1)
	_ = jpeg.Encode(&jpgBuf, img1, &jpeg.Options{Quality: 85})
	_ = png.Encode(&diffBuf, img2)

	fpPNG := docxroundtrip.ComputeAssetFingerprint(pngBuf.Bytes(), "image/png")
	fpJPG := docxroundtrip.ComputeAssetFingerprint(jpgBuf.Bytes(), "image/jpeg")
	fpDiff := docxroundtrip.ComputeAssetFingerprint(diffBuf.Bytes(), "image/png")

	if fpPNG.SHA256 == fpJPG.SHA256 {
		t.Fatalf("expected re-encoded JPEG to have distinct SHA-256")
	}
	distSame, err := docxroundtrip.DHashHammingDistance(fpPNG.DHash, fpJPG.DHash)
	if err != nil || distSame > 4 {
		t.Fatalf("expected small dHash distance after JPEG re-encode, got %d (err=%v)", distSame, err)
	}
	distDiff, err := docxroundtrip.DHashHammingDistance(fpPNG.DHash, fpDiff.DHash)
	if err != nil || distDiff < 16 {
		t.Fatalf("expected large dHash distance for contrasting image, got %d (err=%v)", distDiff, err)
	}
}

func TestGenerateOrVerifyBaselineSamples(t *testing.T) {
	dir := filepath.Join("testdata", "baseline")
	samples := []struct {
		mode docxroundtrip.ExportMode
		name string
	}{
		{docxroundtrip.ExportModeCollaboration, "sample-collaboration"},
		{docxroundtrip.ExportModeReview, "sample-review"},
	}

	for _, s := range samples {
		out, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(s.mode))
		if err != nil {
			t.Fatalf("Export(%s): %v", s.mode, err)
		}
		snapJSON, err := json.MarshalIndent(out.Snapshot, "", "  ")
		if err != nil {
			t.Fatalf("marshal snapshot: %v", err)
		}
		snapJSON = append(snapJSON, '\n')

		docxPath := filepath.Join(dir, s.name+".docx")
		snapPath := filepath.Join(dir, s.name+".snapshot.json")
		if *updateSamples {
			if err := os.MkdirAll(dir, 0o755); err != nil {
				t.Fatalf("mkdir %s: %v", dir, err)
			}
			if err := os.WriteFile(docxPath, out.DocxBytes, 0o644); err != nil {
				t.Fatalf("write %s: %v", docxPath, err)
			}
			if err := os.WriteFile(snapPath, snapJSON, 0o644); err != nil {
				t.Fatalf("write %s: %v", snapPath, err)
			}
			continue
		}

		existingDocx, err := os.ReadFile(docxPath)
		if err != nil {
			t.Fatalf("read %s (run with -update to generate): %v", docxPath, err)
		}
		assertBaselineDocxMatch(t, docxPath, existingDocx, out.DocxBytes)
		existingSnap, err := os.ReadFile(snapPath)
		if err != nil {
			t.Fatalf("read %s: %v", snapPath, err)
		}
		if !bytes.Equal(existingSnap, snapJSON) {
			t.Fatalf("%s differs from current snapshot output (run with -update if intentional)", snapPath)
		}
		// Ensure the baseline .docx parses cleanly with round-trip opt-in hooks.
		parsed, err := docx.Parse(existingDocx, docx.ParseOptions{
			FileName: s.name + ".docx",
			RoundTrip: &docx.RoundTripParseOptions{
				StripHeadingNumbers:       true,
				RelaxedCodeBlockDetection: true,
				PreferEditedImageCaption:  true,
			},
		})
		if err != nil {
			t.Fatalf("docx.Parse(%s): %v", docxPath, err)
		}
		if parsed.Body == nil || len(parsed.Images) != 2 {
			t.Fatalf("unexpected parsed result for %s: images=%d", docxPath, len(parsed.Images))
		}
	}
}

// assertBaselineDocxMatch compares every ZIP entry of a baseline .docx strictly
// byte-for-byte, except word/media/image2.png (rasterized from SVG via floating-point
// oksvg/rasterx, where arm64 FMADD vs amd64 SSE2 can differ by 1 ULP in anti-aliased
// pixels), which is checked for identical dimensions, dHash, and <= 2/255 per channel.
func assertBaselineDocxMatch(t *testing.T, docxPath string, wantBytes, gotBytes []byte) {
	t.Helper()
	wantParts := unzipAll(t, wantBytes)
	gotParts := unzipAll(t, gotBytes)

	wantKeys := make([]string, 0, len(wantParts))
	for k := range wantParts {
		wantKeys = append(wantKeys, k)
	}
	gotKeys := make([]string, 0, len(gotParts))
	for k := range gotParts {
		gotKeys = append(gotKeys, k)
	}
	sort.Strings(wantKeys)
	sort.Strings(gotKeys)
	if strings.Join(wantKeys, "\n") != strings.Join(gotKeys, "\n") {
		t.Fatalf("%s ZIP entries differ:\nwant: %v\ngot:  %v", docxPath, wantKeys, gotKeys)
	}

	for _, name := range wantKeys {
		want := wantParts[name]
		got := gotParts[name]
		if bytes.Equal(want, got) {
			continue
		}
		if name != "word/media/image2.png" {
			t.Fatalf("%s entry %s differs byte-for-byte from current exporter output (run with -update if intentional)", docxPath, name)
		}
		wantImg, err := png.Decode(bytes.NewReader(want))
		if err != nil {
			t.Fatalf("%s decode baseline %s: %v", docxPath, name, err)
		}
		gotImg, err := png.Decode(bytes.NewReader(got))
		if err != nil {
			t.Fatalf("%s decode generated %s: %v", docxPath, name, err)
		}
		if wantImg.Bounds() != gotImg.Bounds() {
			t.Fatalf("%s entry %s bounds differ: want %v, got %v", docxPath, name, wantImg.Bounds(), gotImg.Bounds())
		}
		wantFP := docxroundtrip.ComputeAssetFingerprint(want, "image/png")
		gotFP := docxroundtrip.ComputeAssetFingerprint(got, "image/png")
		dist, err := docxroundtrip.DHashHammingDistance(wantFP.DHash, gotFP.DHash)
		if err != nil || dist != 0 {
			t.Fatalf("%s entry %s dHash mismatch: dist=%d err=%v (want=%s got=%s)", docxPath, name, dist, err, wantFP.DHash, gotFP.DHash)
		}
		bounds := wantImg.Bounds()
		var maxDiff uint32
		for y := bounds.Min.Y; y < bounds.Max.Y; y++ {
			for x := bounds.Min.X; x < bounds.Max.X; x++ {
				wr, wg, wb, wa := wantImg.At(x, y).RGBA()
				gr, gg, gb, ga := gotImg.At(x, y).RGBA()
				for _, pair := range [][2]uint32{{wr >> 8, gr >> 8}, {wg >> 8, gg >> 8}, {wb >> 8, gb >> 8}, {wa >> 8, ga >> 8}} {
					var d uint32
					if pair[0] > pair[1] {
						d = pair[0] - pair[1]
					} else {
						d = pair[1] - pair[0]
					}
					if d > maxDiff {
						maxDiff = d
					}
				}
			}
		}
		if maxDiff > 2 {
			t.Fatalf("%s entry %s max RGBA channel diff=%d exceeds tolerance 2", docxPath, name, maxDiff)
		}
	}
}

func TestExportCompositePinnedSourcesAllItemRolesAndScopeFilter(t *testing.T) {
	t.Parallel()

	doc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{
				"type": "section", "id": "sec-if-1",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "p-if-1", "content": []any{map[string]any{"type": "text", "text": "CAN-FD 5Mbps 报文接口"}}},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-des-1",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "p-des-1", "content": []any{map[string]any{"type": "text", "text": "双余度电源设计"}}},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-cr-1",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "p-cr-1", "content": []any{map[string]any{"type": "text", "text": "ECN-2026-01 变更单"}}},
				},
			},
			map[string]any{
				"type": "section", "id": "sec-task-1",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "p-task-1", "content": []any{map[string]any{"type": "text", "text": "完成 HIL 验证环境搭建"}}},
				},
			},
		},
	}

	out, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ExportID:     "exp-comp-001",
		Mode:         docxroundtrip.ExportModeCollaboration,
		ScopeType:    docxroundtrip.ScopeTypeSpecification,
		IsComposite:  true,
		ScopeID:      "spec-master-001",
		Title:        "总控汇编主规范",
		BaseRevision: 9,
		CutTxSeq:     108,
		Document:     doc,
		SourceScopes: map[string]docxroundtrip.SourceScope{
			"src-own":    {SourceID: "src-own", SpecID: "spec-master-001", IncludeMode: docxroundtrip.IncludeModeOwn, BaseRevision: 9, CutTxSeq: 108},
			"src-pinned": {SourceID: "src-pinned", SpecID: "spec-icd-001", IncludeMode: docxroundtrip.IncludeModePinned, BaseRevision: 4, CutTxSeq: 60, PinnedBaselineID: "bl-icd-v1"},
			"src-live":   {SourceID: "src-live", SpecID: "spec-des-001", IncludeMode: docxroundtrip.IncludeModeLive, BaseRevision: 7, CutTxSeq: 108},
		},
		ComposeSourceMap: map[string]any{"version": 1},
		ScopeFilter: &docxroundtrip.ExportScopeFilter{
			ExportedObjectIDs:        []string{"obj-if-1", "obj-des-1", "obj-cr-1", "obj-task-1"},
			ExportedAttributesByType: map[string][]string{"interface_req": {"title", "bodyKdoc", "supplierStatus"}},
		},
		SectionMeta: map[string]docxroundtrip.SectionMeta{
			"sec-if-1":   {SectionID: "sec-if-1", ObjectID: "obj-if-1", RoleKind: docxroundtrip.RoleInterfaceReq, SourceID: "src-pinned", ForeignKey: "ICD-001", Title: "高压互锁接口"},
			"sec-des-1":  {SectionID: "sec-des-1", ObjectID: "obj-des-1", RoleKind: docxroundtrip.RoleDesignItem, SourceID: "src-live", ReqNestingLevel: 1, ForeignKey: "DES-001", Title: "电源架构设计"},
			"sec-cr-1":   {SectionID: "sec-cr-1", ObjectID: "obj-cr-1", RoleKind: docxroundtrip.RoleChangeRequest, SourceSpecID: "spec-master-001", SourceID: "src-own", ForeignKey: "CR-001", Title: "电压阈值变更"},
			"sec-task-1": {SectionID: "sec-task-1", ObjectID: "obj-task-1", RoleKind: docxroundtrip.RoleTask, SourceSpecID: "spec-master-001", SourceID: "src-own", ForeignKey: "TSK-001", Title: "HIL 联调任务"},
		},
	})
	if err != nil {
		t.Fatalf("Export composite: %v", err)
	}

	parts := unzipAll(t, out.DocxBytes)
	docXML := string(parts["word/document.xml"])
	customXML := string(parts["docProps/custom.xml"])

	// All newly added heavy SE item roles must render DFReqTitle instead of silently dropping titles.
	for _, want := range []string{
		"[ICD-001] 高压互锁接口",
		"[DES-001] 电源架构设计",
		"[CR-001] 电压阈值变更",
		"[TSK-001] HIL 联调任务",
	} {
		if !strings.Contains(docXML, want) {
			t.Fatalf("document.xml missing rendered DFReqTitle %q", want)
		}
	}
	// When SourceSpecID is omitted in SectionMeta, it must backfill from SourceScopes (never overwritten by master ScopeID).
	if got := out.Snapshot.SectionMeta["sec-if-1"].SourceSpecID; got != "spec-icd-001" {
		t.Fatalf("sec-if-1 SourceSpecID = %q, want %q", got, "spec-icd-001")
	}
	if got := out.Snapshot.SectionMeta["sec-des-1"].SourceSpecID; got != "spec-des-001" {
		t.Fatalf("sec-des-1 SourceSpecID = %q, want %q", got, "spec-des-001")
	}
	// Pinned source must automatically be flagged ReadOnly in snapshot and rendered with readonly soft hint.
	if !out.Snapshot.SectionMeta["sec-if-1"].ReadOnly || out.Snapshot.SectionMeta["sec-if-1"].IncludeMode != docxroundtrip.IncludeModePinned {
		t.Fatalf("pinned source section must force ReadOnly=true & IncludeMode=pinned, got %+v", out.Snapshot.SectionMeta["sec-if-1"])
	}
	if !strings.Contains(customXML, `name="df_rt_is_composite"`) || !strings.Contains(customXML, `<vt:lpwstr>true</vt:lpwstr>`) {
		t.Fatalf("custom.xml missing df_rt_is_composite=true: %s", customXML)
	}
	if !out.Snapshot.IsComposite || out.Snapshot.CutTxSeq != 108 || len(out.Snapshot.SourceScopes) != 3 || out.Snapshot.ScopeFilter == nil {
		t.Fatalf("snapshot missing composite/sourceScopes/scopeFilter fields: %+v", out.Snapshot)
	}

	// Single pinned child source (master spec with zero own sections) must still mark IsComposite=true.
	singlePinnedDoc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{
				"type": "section", "id": "sec-only-pin",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "p-only-pin", "content": []any{map[string]any{"type": "text", "text": "Only pinned child content"}}},
				},
			},
		},
	}
	singlePinnedOut, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ExportID:  "exp-single-pinned",
		Mode:      docxroundtrip.ExportModeCollaboration,
		ScopeType: docxroundtrip.ScopeTypeSpecification,
		ScopeID:   "spec-wrapper-master",
		Document:  singlePinnedDoc,
		SourceScopes: map[string]docxroundtrip.SourceScope{
			"src-only-pin": {SourceID: "src-only-pin", SpecID: "spec-child-only", IncludeMode: docxroundtrip.IncludeModePinned, BaseRevision: 3, PinnedBaselineID: "bl-child-v1"},
		},
		SectionMeta: map[string]docxroundtrip.SectionMeta{
			"sec-only-pin": {SectionID: "sec-only-pin", ObjectID: "obj-only-pin", RoleKind: docxroundtrip.RoleRequirement, SourceID: "src-only-pin", ForeignKey: "PIN-001", Title: "Pinned Only"},
		},
	})
	if err != nil {
		t.Fatalf("Export single pinned child: %v", err)
	}
	if !singlePinnedOut.Snapshot.IsComposite {
		t.Fatalf("single pinned child source must set IsComposite=true")
	}
	if got := singlePinnedOut.Snapshot.SectionMeta["sec-only-pin"].SourceSpecID; got != "spec-child-only" {
		t.Fatalf("single pinned SourceSpecID = %q, want %q", got, "spec-child-only")
	}
	if !singlePinnedOut.Snapshot.SectionMeta["sec-only-pin"].ReadOnly {
		t.Fatalf("single pinned section must force ReadOnly=true")
	}

	// Reject legacy invalid scopeType values (such as removed "component").
	_, err = docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ScopeType: docxroundtrip.ScopeType("component"),
		Document:  doc,
	})
	if !errors.Is(err, docxroundtrip.ErrInvalidExportRequest) {
		t.Fatalf("expected ErrInvalidExportRequest for legacy scopeType=component, got %v", err)
	}
}
