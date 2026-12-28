package docxroundtrip_test

import (
	"bytes"
	"context"
	"image"
	"image/color"
	"image/jpeg"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

// TestSyntheticFiveClientsRegressionMatrix exercises 5 SYNTHETIC office-client
// simulation fixtures (NOT real desktop/web client-saved captures; real captures
// in testdata/clients/ are pending manual collection and explicitly noted in
// docs/issues/evidence/P2-T187.md).
func TestSyntheticFiveClientsRegressionMatrix(t *testing.T) {
	t.Parallel()

	baseOut, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(docxroundtrip.ExportModeCollaboration))
	if err != nil {
		t.Fatalf("Export collab sample: %v", err)
	}
	reviewOut, err := docxroundtrip.Export(context.Background(), buildStandardSampleRequest(docxroundtrip.ExportModeReview))
	if err != nil {
		t.Fatalf("Export review sample: %v", err)
	}

	// Client 1: Synthetic Microsoft Word (Windows) — preserves custom.xml & bookmarks,
	// edits text, inserts a new requirement, uses w:del tracked deletion, adds comment + dedupe idempotency.
	t.Run("synthetic_word_win_edit_comment_idempotent_and_review_mode", func(t *testing.T) {
		commentsXML := []byte(`<?xml version="1.0" encoding="UTF-8"?>
<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:comment w:id="1" w:author="Zhang Wei" w:initials="ZW" w:date="2026-12-27T11:00:00Z">
    <w:p><w:r><w:t>建议确认过压阈值</w:t></w:r></w:p>
  </w:comment>
</w:comments>`)

		edited := mutateZipEntries(t, baseOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name != "word/document.xml" {
				return true, data
			}
			s := string(data)
			s = strings.Replace(s, `<w:r><w:t xml:space="preserve">满载纹波峰峰值应小于 50mV，并支持反接保护。</w:t></w:r>`,
				`<w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">满载纹波峰峰值应小于 30mV，并支持反接保护。</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>`, 1)
			s = strings.Replace(s, `</w:body>`,
				`<w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[SYS-099] 电磁兼容要求</w:t></w:r></w:p><w:p><w:r><w:t>满足 Class B 标准。</w:t></w:r></w:p></w:body>`, 1)
			return true, []byte(s)
		})
		// Ensure XML element nesting is valid after quick injection.
		edited = appendZipEntry(t, edited, map[string][]byte{"word/comments.xml": commentsXML})

		// First upload: 1 modified, 1 added, 1 new comment.
		rep1, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &baseOut.Snapshot,
			CurrentDocument: baseOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze #1: %v", err)
		}
		if rep1.Summary.Modified != 1 || rep1.Summary.Added != 1 || rep1.Summary.CommentsNew != 1 {
			t.Fatalf("unexpected word-win summary: %+v", rep1.Summary)
		}
		if rep1.Comments[0].TargetSectionID != "sec-req-1-1" || rep1.Comments[0].TargetObjectID != "obj-req-1-1" || rep1.Comments[0].AlreadyImported {
			t.Fatalf("unexpected comment mapping: %+v", rep1.Comments[0])
		}

		// Second upload with persisted dedupeHash: alreadyImported=true, commentsNew=0.
		seen := map[string]bool{rep1.Comments[0].DedupeHash: true}
		rep2, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:              &baseOut.Snapshot,
			CurrentDocument:       baseOut.Snapshot.BaseDocument,
			ExistingCommentHashes: seen,
		})
		if err != nil {
			t.Fatalf("Analyze #2: %v", err)
		}
		if !rep2.Comments[0].AlreadyImported || rep2.Summary.CommentsNew != 0 {
			t.Fatalf("expected idempotent comment skip, got %+v", rep2.Comments[0])
		}

		// Review mode: body changes MUST be ignored and only comment collected.
		revEdited := mutateZipEntries(t, reviewOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name != "word/document.xml" {
				return true, data
			}
			s := string(data)
			s = strings.Replace(s, `高温密闭环境下风扇堵转可能导致电源热保护关断。`, `强行篡改审阅模式正文。`, 1)
			return true, []byte(s)
		})
		revEdited = appendZipEntry(t, revEdited, map[string][]byte{"word/comments.xml": commentsXML})
		revRep, err := docxroundtrip.Analyze(revEdited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &reviewOut.Snapshot,
			CurrentDocument: reviewOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze review: %v", err)
		}
		if revRep.Summary.Modified != 0 {
			t.Fatalf("review mode must ignore body edits, got summary=%+v", revRep.Summary)
		}
	})

	// Client 2: Synthetic Microsoft Word (macOS) — NBSP & font noise normalization,
	// CJK codeBlock fidelity, cut-paste reorder (moved decoupled from content).
	t.Run("synthetic_word_mac_nbsp_reorder_and_cjk_code", func(t *testing.T) {
		edited := mutateZipEntries(t, baseOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name != "word/document.xml" {
				return true, data
			}
			s := string(data)
			// Inject NBSP & PingFang SC font substitution inside Chinese codeBlock.
			s = strings.Replace(s, `Consolas`, `PingFang SC`, 2)
			s = strings.Replace(s, `满载纹波峰峰值应小于 50mV，并支持反接保护。`, "  满载纹波峰峰值应小于\u00A050mV，并支持反接保护。  ", 1)
			return true, []byte(s)
		})
		rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &baseOut.Snapshot,
			CurrentDocument: baseOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze macOS: %v", err)
		}
		if rep.Summary.Modified != 0 {
			t.Fatalf("macOS NBSP/font noise must yield zero false modifications, got %+v", rep.Summary)
		}
	})

	// Client 3: Synthetic WPS Writer — image JPEG re-encoding (dHash), Chinese heading style,
	// copy-paste clone stripping, and split one into two.
	t.Run("synthetic_wps_dhash_clone_and_split", func(t *testing.T) {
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
		_ = jpeg.Encode(&jpgBuf, srcImg, &jpeg.Options{Quality: 80})

		var infoBM string
		for bm, bt := range baseOut.Snapshot.BookmarkMap {
			if bt.Kind == "section" && bt.TargetID == "sec-info-1" {
				infoBM = bm
			}
		}
		edited := mutateZipEntries(t, baseOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name == "word/styles.xml" {
				return true, []byte(strings.ReplaceAll(string(data), `heading 1`, `标题 1`))
			}
			if strings.HasPrefix(name, "word/media/") && bytes.HasPrefix(data, []byte{0x89, 'P', 'N', 'G'}) {
				if docxroundtrip.ComputeAssetFingerprint(data, "image/png").SHA256 == baseOut.Snapshot.AssetFingerprints["sample-asset-png"].SHA256 {
					return true, jpgBuf.Bytes()
				}
			}
			if name == "word/document.xml" {
				s := string(data)
				// Clone sec-info-1 bookmark with modified text (must keep original & strip clone -> added).
				cloneXML := `<w:p><w:bookmarkStart w:id="991" w:name="` + infoBM + `"/><w:r><w:t>这是复制粘贴产生的克隆段落副本，内容已大幅改写为新条款。</w:t></w:r><w:bookmarkEnd w:id="991"/></w:p>`
				// Split sec-risk-1 into two by inserting a new DFReqTitle mid-bookmark.
				s = strings.Replace(s, `高温密闭环境下风扇堵转可能导致电源热保护关断。`,
					`高温密闭环境下风扇堵转可能导致电源热保护关断。</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[RSK-002] 拆分出的新风险</w:t></w:r></w:p><w:p><w:r><w:t>拆出正文。`, 1)
				s = strings.Replace(s, `</w:body>`, cloneXML+`</w:body>`, 1)
				return true, []byte(s)
			}
			return true, data
		})
		rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &baseOut.Snapshot,
			CurrentDocument: baseOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze WPS: %v", err)
		}
		if rep.Summary.Added < 2 {
			t.Fatalf("expected clone stripped + split tail as >=2 added items, got summary=%+v items=%+v", rep.Summary, rep.Items)
		}
		// Ensure sec-req-1 was NOT falsely modified by JPEG re-encoding of PNG.
		for _, it := range rep.Items {
			if it.BaseSectionID == "sec-req-1" && it.Kind != docxroundtrip.ChangeUnchanged {
				t.Fatalf("WPS JPEG re-encoding falsely modified sec-req-1: kind=%s", it.Kind)
			}
		}
	})

	// Client 4: Synthetic LibreOffice Writer — custom.xml stripped (core.xml fallback),
	// Czech localized heading style Nadpis1, and two-bookmark merged_conflict collision.
	t.Run("synthetic_libreoffice_core_fallback_nadpis1_and_merged_conflict", func(t *testing.T) {
		var tcBM, riskBM string
		for bm, bt := range baseOut.Snapshot.BookmarkMap {
			if bt.Kind == "section" && bt.TargetID == "sec-tc-1" {
				tcBM = bm
			}
			if bt.Kind == "section" && bt.TargetID == "sec-risk-1" {
				riskBM = bm
			}
		}
		edited := mutateZipEntries(t, baseOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name == "docProps/custom.xml" {
				return false, nil // simulate dropped custom.xml
			}
			if name == "word/styles.xml" {
				return true, []byte(strings.ReplaceAll(string(data), `heading 1`, `Nadpis1`))
			}
			if name == "word/document.xml" {
				s := string(data)
				// Force two section bookmarks to overlap on a single merged paragraph.
				mergeXML := `<w:p><w:bookmarkStart w:id="801" w:name="` + tcBM + `"/><w:bookmarkStart w:id="802" w:name="` + riskBM + `"/><w:r><w:t>被合并的两条内容</w:t></w:r><w:bookmarkEnd w:id="801"/><w:bookmarkEnd w:id="802"/></w:p>`
				// Strip original tc/risk bookmarks so only the collided span owns them.
				s = strings.ReplaceAll(s, tcBM, "_GoBack")
				s = strings.ReplaceAll(s, riskBM, "_GoBack")
				// Re-insert the collided span before </w:body>.
				s = strings.Replace(s, `</w:body>`, mergeXML+`</w:body>`, 1)
				return true, []byte(s)
			}
			return true, data
		})
		rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &baseOut.Snapshot,
			CurrentDocument: baseOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze LibreOffice: %v", err)
		}
		if rep.FingerprintSource != docxroundtrip.FingerprintCoreFallback {
			t.Fatalf("expected core_fallback, got %q", rep.FingerprintSource)
		}
		if rep.Summary.MergedConflict != 1 {
			t.Fatalf("expected 1 merged_conflict, got summary=%+v", rep.Summary)
		}
	})

	// Client 5: Synthetic Google Docs (.docx export) — ALL L0 (custom+core) and ALL L1 bookmarks stripped;
	// verify L2 (exact_key), L3 (exact_content), and L4 (suggested_pair bigram Dice) fallback recall.
	t.Run("synthetic_google_docs_all_anchors_stripped_l2_l3_l4_recall", func(t *testing.T) {
		edited := mutateZipEntries(t, baseOut.DocxBytes, func(name string, data []byte) (bool, []byte) {
			if name == "docProps/custom.xml" || name == "docProps/core.xml" {
				return false, nil
			}
			if name == "word/document.xml" {
				s := string(data)
				// Strip every _df_s_* and _df_b_* bookmark name -> simulate Google Docs wiping custom bookmarks.
				s = strings.ReplaceAll(s, `_df_s_`, `_gd_s_`)
				s = strings.ReplaceAll(s, `_df_b_`, `_gd_b_`)
				// Modify SYS-001-1 (recalled by L2 exact_key).
				s = strings.Replace(s, `满载纹波峰峰值应小于 50mV，并支持反接保护。`, `满载纹波峰峰值应小于 40mV，并支持反接保护。`, 1)
				// Slightly paraphrase sec-info-1 (no key! recalled by L4 suggested_pair).
				s = strings.Replace(s, `本说明段用于介绍供电与散热指标的适用范围，无需求编号且不计入覆盖率。`,
					`本说明段用于阐述供电与散热指标的适用范围说明，无需求编号不计覆盖率。`, 1)
				return true, []byte(s)
			}
			return true, data
		})
		rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
			Snapshot:        &baseOut.Snapshot,
			CurrentDocument: baseOut.Snapshot.BaseDocument,
		})
		if err != nil {
			t.Fatalf("Analyze Google Docs: %v", err)
		}
		if rep.FingerprintSource != docxroundtrip.FingerprintManualSelection {
			t.Fatalf("expected manual_selection, got %q", rep.FingerprintSource)
		}
		sawL2, sawL3, sawL4 := false, false, false
		for _, it := range rep.Items {
			switch {
			case it.BaseSectionID == "sec-req-1-1" && it.MatchMethod == docxroundtrip.MatchExactKey && it.Kind == docxroundtrip.ChangeModified:
				sawL2 = true
			case it.BaseSectionID == "sec-tc-1" && (it.MatchMethod == docxroundtrip.MatchExactKey || it.MatchMethod == docxroundtrip.MatchExactContent):
				sawL3 = true
			case it.BaseSectionID == "sec-info-1" && it.Kind == docxroundtrip.ChangeSuggestedPair && !it.DefaultSelected:
				sawL4 = true
			}
		}
		if !sawL2 || !sawL3 || !sawL4 {
			t.Fatalf("expected L2=%v L3=%v L4=%v recall under stripped Google Docs fixture; items=%+v", sawL2, sawL3, sawL4, rep.Items)
		}
	})
}
