package docxroundtrip_test

import (
	"context"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/docxroundtrip"
)

func boolP(v bool) *bool { return &v }

func TestPinnedSourceHardLockRegardlessOfHeadWritePermission(t *testing.T) {
	t.Parallel()

	doc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "section", "id": "sec-pin", "content": []any{map[string]any{"type": "paragraph", "id": "p-pin", "content": []any{map[string]any{"type": "text", "text": "原固定基线条款"}}}}},
		},
	}
	out, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ExportID:     "exp-pin-lock",
		Mode:         docxroundtrip.ExportModeCollaboration,
		ScopeType:    docxroundtrip.ScopeTypeSpecification,
		IsComposite:  true,
		ScopeID:      "spec-master",
		BaseRevision: 2,
		Document:     doc,
		SourceScopes: map[string]docxroundtrip.SourceScope{
			"src-pin": {SourceID: "src-pin", SpecID: "spec-child", IncludeMode: docxroundtrip.IncludeModePinned, BaseRevision: 1, PinnedBaselineID: "bl-1"},
		},
		SectionMeta: map[string]docxroundtrip.SectionMeta{
			"sec-pin": {SectionID: "sec-pin", ObjectID: "obj-pin", RoleKind: docxroundtrip.RoleRequirement, SourceID: "src-pin", SourceSpecID: "spec-child", ForeignKey: "PIN-1", Title: "Pinned"},
		},
	})
	if err != nil {
		t.Fatalf("Export: %v", err)
	}
	edited := mutateZipEntries(t, out.DocxBytes, func(name string, data []byte) (bool, []byte) {
		if name != "word/document.xml" {
			return true, data
		}
		return true, []byte(strings.Replace(string(data), `原固定基线条款`, `试图篡改固定基线条款`, 1))
	})

	// Even when HEAD LivePolicy grants FULL EDIT permissions, pinned source MUST reject with pinned_source_readonly.
	fullEditable := kdoc.BlockPermissionConfig{DefaultPermission: kdoc.EditableOverride()}
	rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
		Snapshot:        &out.Snapshot,
		CurrentDocument: doc,
		LivePolicy:      &fullEditable,
	})
	if err != nil {
		t.Fatalf("Analyze: %v", err)
	}
	if len(rep.Items) != 1 || len(rep.Items[0].PermissionViolations) == 0 || rep.Items[0].PermissionViolations[0].Code != docxroundtrip.CodePinnedSourceReadonly {
		t.Fatalf("expected pinned_source_readonly violation on analyze, got %+v", rep.Items)
	}
	if rep.Items[0].DefaultSelected {
		t.Fatalf("pinned item must never be defaultSelected")
	}

	applyRes, err := docxroundtrip.BuildAndValidateNextDocument(rep, doc, []docxroundtrip.ApplyDecision{
		{ItemID: rep.Items[0].ItemID, Action: docxroundtrip.ActionApplyImported},
	}, docxroundtrip.ApplyOptions{
		Snapshot:   &out.Snapshot,
		LivePolicy: fullEditable,
	})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument: %v", err)
	}
	if applyRes.OK || applyRes.ItemResults[0].Accepted || applyRes.ItemResults[0].Violations[0].Code != docxroundtrip.CodePinnedSourceReadonly {
		t.Fatalf("expected pinned_source_readonly rejection on apply, got %+v", applyRes)
	}
	// convert_to_comment must remain allowed!
	commentRes, err := docxroundtrip.BuildAndValidateNextDocument(rep, doc, []docxroundtrip.ApplyDecision{
		{ItemID: rep.Items[0].ItemID, Action: docxroundtrip.ActionConvertToComment},
	}, docxroundtrip.ApplyOptions{
		Snapshot:   &out.Snapshot,
		LivePolicy: fullEditable,
	})
	if err != nil || !commentRes.OK {
		t.Fatalf("convert_to_comment must succeed on pinned item: %+v err=%v", commentRes, err)
	}
}

func TestChildIDInheritancePreventsBypassAndFalseRejectionPlusAddedAndConcurrentMove(t *testing.T) {
	t.Parallel()

	doc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "section", "id": "sec-a", "content": []any{map[string]any{"type": "paragraph", "id": "p-a", "content": []any{map[string]any{"type": "text", "text": "受保护段落A"}}}}},
			map[string]any{"type": "section", "id": "sec-b", "content": []any{map[string]any{"type": "paragraph", "id": "p-b", "content": []any{map[string]any{"type": "text", "text": "可编辑但禁增子块B"}}}}},
			map[string]any{"type": "section", "id": "sec-c", "content": []any{map[string]any{"type": "paragraph", "id": "p-c", "content": []any{map[string]any{"type": "text", "text": "并发移动段落C"}}}}},
		},
	}
	out, err := docxroundtrip.Export(context.Background(), docxroundtrip.ExportRequest{
		ExportID: "exp-perm-001", Mode: docxroundtrip.ExportModeCollaboration,
		ScopeType: docxroundtrip.ScopeTypeSpecification, ScopeID: "spec-perm", BaseRevision: 1,
		Document: doc,
		SectionMeta: map[string]docxroundtrip.SectionMeta{
			"sec-a": {SectionID: "sec-a", ObjectID: "o-a", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-perm", ForeignKey: "P-1", Title: "A"},
			"sec-b": {SectionID: "sec-b", ObjectID: "o-b", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-perm", ForeignKey: "P-2", Title: "B"},
			"sec-c": {SectionID: "sec-c", ObjectID: "o-c", RoleKind: docxroundtrip.RoleRequirement, SourceSpecID: "spec-perm", ForeignKey: "P-3", Title: "C"},
		},
	})
	if err != nil {
		t.Fatalf("Export: %v", err)
	}
	// Strip child block bookmarks (_df_b_) to prove PositionalFallback still prevents bypass/false reject!
	edited := mutateZipEntries(t, out.DocxBytes, func(name string, data []byte) (bool, []byte) {
		if name != "word/document.xml" {
			return true, data
		}
		s := string(data)
		s = strings.ReplaceAll(s, `_df_b_`, `_strip_b_`)
		s = strings.Replace(s, `受保护段落A`, `完全重写的段落A内容尝试绕过编辑锁`, 1)
		s = strings.Replace(s, `可编辑但禁增子块B`, `合法修改的段落B正文`, 1)
		s = strings.Replace(s, `并发移动段落C`, `并发移动后的段落C文字修改`, 1)
		// Insert a new requirement after sec-c.
		s = strings.Replace(s, `</w:body>`,
			`<w:p><w:pPr><w:pStyle w:val="DFReqTitle"/></w:pPr><w:r><w:t>[P-NEW] 越权新增</w:t></w:r></w:p><w:p><w:r><w:t>新增正文</w:t></w:r></w:p></w:body>`, 1)
		return true, []byte(s)
	})

	// Simulate concurrent move: currentDoc puts sec-c BEFORE sec-a!
	currentDoc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			doc["content"].([]any)[2], // sec-c moved to index 0
			doc["content"].([]any)[0], // sec-a
			doc["content"].([]any)[1], // sec-b
		},
	}

	policy := kdoc.BlockPermissionConfig{
		DefaultPermission: kdoc.EditableOverride(),
		Blocks: map[string]kdoc.BlockPermissionOverride{
			// Edit:false, InsertChild:true -> child inherits Edit:false, Delete:true;
			// WITHOUT child ID inheritance this would bypass Edit:false as delete+insert!
			"sec-a": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: boolP(false), InsertChild: boolP(true)}),
			// Edit:true, InsertChild:false -> legal edit must NOT be false-rejected!
			"sec-b": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: boolP(true), InsertChild: boolP(false)}),
			// Move:false -> in-place replace (applyMove=false) must NOT trigger move_forbidden!
			"sec-c": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Move: boolP(false), InsertBefore: boolP(false)}),
		},
	}

	rep, err := docxroundtrip.Analyze(edited, docxroundtrip.AnalyzeOptions{
		Snapshot:        &out.Snapshot,
		CurrentDocument: currentDoc,
		LivePolicy:      &policy,
	})
	if err != nil {
		t.Fatalf("Analyze: %v", err)
	}
	bySec := map[string]docxroundtrip.ItemDiff{}
	var addedItem docxroundtrip.ItemDiff
	for _, it := range rep.Items {
		if it.BaseSectionID != "" {
			bySec[it.BaseSectionID] = it
		} else if it.Kind == docxroundtrip.ChangeAdded {
			addedItem = it
		}
	}

	// sec-a must be blocked with edit_forbidden (NOT bypassed!).
	if len(bySec["sec-a"].PermissionViolations) == 0 || bySec["sec-a"].PermissionViolations[0].Code != kdoc.ViolationEditForbidden {
		t.Fatalf("sec-a must fail with edit_forbidden via child ID inheritance, got %+v", bySec["sec-a"].PermissionViolations)
	}
	// sec-b must have zero violations (NOT false-rejected!).
	if len(bySec["sec-b"].PermissionViolations) != 0 {
		t.Fatalf("sec-b legal edit must pass with zero violations, got %+v", bySec["sec-b"].PermissionViolations)
	}
	// sec-c concurrent move with applyMove=false must pass without move_forbidden!
	if len(bySec["sec-c"].PermissionViolations) != 0 {
		t.Fatalf("sec-c in-place replace must not false-reject move, got %+v", bySec["sec-c"].PermissionViolations)
	}

	// Two-step isolation: apply sec-a (denied), sec-b (accepted), sec-c (accepted, applyMove=false),
	// added (denied when DocumentRoot.InsertChild=false).
	rootLocked := policy
	rootLocked.DocumentRoot = &kdoc.DocumentRootPermission{InsertChild: boolP(false)}
	applyRes, err := docxroundtrip.BuildAndValidateNextDocument(rep, currentDoc, []docxroundtrip.ApplyDecision{
		{ItemID: bySec["sec-a"].ItemID, Action: docxroundtrip.ActionApplyImported},
		{ItemID: bySec["sec-b"].ItemID, Action: docxroundtrip.ActionApplyImported},
		{ItemID: bySec["sec-c"].ItemID, Action: docxroundtrip.ActionApplyImported, ApplyMove: false},
		{ItemID: addedItem.ItemID, Action: docxroundtrip.ActionCreateNew},
	}, docxroundtrip.ApplyOptions{
		Snapshot:   &out.Snapshot,
		LivePolicy: rootLocked,
	})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument: %v", err)
	}
	if applyRes.OK {
		t.Fatalf("expected applyRes.OK=false because sec-a and addedItem were denied")
	}
	if applyRes.ItemResults[0].Accepted || !applyRes.ItemResults[1].Accepted || !applyRes.ItemResults[2].Accepted || applyRes.ItemResults[3].Accepted {
		t.Fatalf("unexpected single-item isolation results: %+v", applyRes.ItemResults)
	}
	if applyRes.ItemResults[3].Violations[0].Code != kdoc.ViolationInsertChildForbidden {
		t.Fatalf("expected insert_child_forbidden for added item, got %+v", applyRes.ItemResults[3].Violations)
	}
	// Verify finalNextDoc contains sec-b & sec-c updates while leaving sec-a untouched!
	if len(applyRes.FinalViolations) != 0 {
		t.Fatalf("expected zero finalViolations after isolating denied items, got %+v", applyRes.FinalViolations)
	}

	// Verify WithStructureValidator is invoked on finalNextDoc.
	structRes, err := docxroundtrip.BuildAndValidateNextDocument(rep, currentDoc, []docxroundtrip.ApplyDecision{
		{ItemID: bySec["sec-b"].ItemID, Action: docxroundtrip.ActionApplyImported},
	}, docxroundtrip.ApplyOptions{
		Snapshot:   &out.Snapshot,
		LivePolicy: policy,
		PermissionOptions: []kdoc.PermissionOption{
			kdoc.WithStructureValidator(func(doc kdoc.Document) []kdoc.StructureViolation {
				return []kdoc.StructureViolation{{Code: "host_rule_violation", Message: "blocked by host rule", Path: "/content"}}
			}),
		},
	})
	if err != nil || structRes.OK || structRes.ItemResults[0].Violations[0].Code != "host_rule_violation" {
		t.Fatalf("expected WithStructureValidator violation, got %+v err=%v", structRes, err)
	}
}

func TestChildBlockBookmarkAnchorPreservedForPermissionValidation(t *testing.T) {
	t.Parallel()

	curDoc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{
				"type": "section", "id": "sec-1",
				"content": []any{
					map[string]any{"type": "paragraph", "id": "blk-p1", "content": []any{map[string]any{"type": "text", "text": "Allowed child"}}},
					map[string]any{"type": "paragraph", "id": "blk-locked", "content": []any{map[string]any{"type": "text", "text": "Locked child"}}},
				},
			},
		},
	}
	rep := &docxroundtrip.ImportReport{
		ProtocolVersion: 1,
		SourceFormat:    "docx",
		ExportMode:      docxroundtrip.ExportModeCollaboration,
		Items: []docxroundtrip.ItemDiff{
			{
				ItemID:            "it-1",
				Kind:              docxroundtrip.ChangeModified,
				BaseSectionID:     "sec-1",
				ImportedBlockPins: map[int]string{0: "blk-locked"},
				ImportedSection: map[string]any{
					"type": "section", "id": "sec-1",
					"content": []any{
						map[string]any{"type": "paragraph", "id": "imp-x", "content": []any{map[string]any{"type": "text", "text": "Completely rewritten locked child!"}}},
					},
				},
			},
		},
	}
	policy := kdoc.BlockPermissionConfig{
		DefaultPermission: kdoc.EditableOverride(),
		DocumentRoot:      &kdoc.DocumentRootPermission{InsertChild: boolP(true)},
		Blocks: map[string]kdoc.BlockPermissionOverride{
			"sec-1":      kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: boolP(true), Delete: boolP(true)}),
			"blk-p1":     kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: boolP(true), Delete: boolP(true)}),
			"blk-locked": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: boolP(false), Delete: boolP(false)}),
		},
	}
	res, err := docxroundtrip.BuildAndValidateNextDocument(rep, curDoc, []docxroundtrip.ApplyDecision{
		{ItemID: "it-1", Action: docxroundtrip.ActionApplyImported},
	}, docxroundtrip.ApplyOptions{LivePolicy: policy})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument: %v", err)
	}
	if res.OK {
		t.Fatalf("expected rewrite of bookmark-pinned blk-locked to be rejected, got OK")
	}
	if len(res.ItemResults) != 1 || res.ItemResults[0].Accepted {
		t.Fatalf("expected item rejected via child bookmark anchor inheritance: %+v", res.ItemResults)
	}
}
