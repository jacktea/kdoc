package reqif_test

import (
	"bytes"
	"encoding/json"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"testing"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer/docxroundtrip"
	"github.com/jacktea/kdoc/transfer/reqif"
)

func bPtr(v bool) *bool { return &v }

func TestPolarionSanitizedDiffDetectsModificationsAddedAndConflicts(t *testing.T) {
	t.Parallel()

	baseBytes, err := os.ReadFile(filepath.Join("testdata", "polarion_sanitized_baseline.reqifz"))
	if err != nil {
		t.Fatalf("read baseline: %v", err)
	}
	offBytes, err := os.ReadFile(filepath.Join("testdata", "polarion_sanitized_offline.reqifz"))
	if err != nil {
		t.Fatalf("read offline: %v", err)
	}
	profile := reqif.PolarionDoorsCompatProfile()
	basePkg, err := reqif.ReadPackage(baseBytes, reqif.ReadPackageOptions{})
	if err != nil {
		t.Fatalf("ReadPackage baseline: %v", err)
	}
	offPkg, err := reqif.ReadPackage(offBytes, reqif.ReadPackageOptions{})
	if err != nil {
		t.Fatalf("ReadPackage offline: %v", err)
	}
	baseMapped, err := reqif.MapDocument(basePkg.Document, profile, basePkg.Files)
	if err != nil {
		t.Fatalf("MapDocument baseline: %v", err)
	}
	offMapped, err := reqif.MapDocument(offPkg.Document, profile, offPkg.Files)
	if err != nil {
		t.Fatalf("MapDocument offline: %v", err)
	}

	// 1. Clean baseline vs offline: detects modified SYN-101/SYN-102 and added SYN-NEW-1.
	report, err := reqif.Diff(reqif.DiffOptions{
		Base:     baseMapped,
		Imported: offMapped,
		Profile:  profile,
		Snapshot: &reqif.ExportSnapshot{
			ExportID:        "exp-pol-1",
			ProtocolVersion: 1,
			ScopeID:         "spec-pol",
			BaseRevision:    1,
		},
	})
	if err != nil {
		t.Fatalf("Diff clean: %v", err)
	}
	if report.Summary.Added != 1 {
		t.Fatalf("expected 1 added object (SYN-NEW-1), got summary=%+v", report.Summary)
	}
	if report.Summary.Modified == 0 {
		t.Fatalf("expected modified object(s) in polarion offline fixture, got summary=%+v", report.Summary)
	}

	// 2. Inject concurrent edit on Current -> MUST report conflict with defaultSelected=false (no silent overwrite!).
	curMapped, err := reqif.MapDocument(basePkg.Document, profile, basePkg.Files)
	if err != nil {
		t.Fatalf("MapDocument current: %v", err)
	}
	for i := range curMapped.Objects {
		if curMapped.Objects[i].ForeignKey == "SYN-101" {
			curMapped.Objects[i].Title = "Concurrent server title"
		}
	}
	conflictRep, err := reqif.Diff(reqif.DiffOptions{
		Base:     baseMapped,
		Imported: offMapped,
		Current:  curMapped,
		Profile:  profile,
	})
	if err != nil {
		t.Fatalf("Diff conflict: %v", err)
	}
	foundConflict := false
	for _, it := range conflictRep.Items {
		if it.ForeignKey == "SYN-101" && it.Kind == reqif.ChangeConflict && !it.DefaultSelected {
			foundConflict = true
		}
	}
	if !foundConflict {
		t.Fatalf("expected SYN-101 conflict with defaultSelected=false (must never silently overwrite): %+v", conflictRep.Items)
	}
}

func TestReqIFDiffAll11Roles12RelationsArchInstancesScopeFilterAndPinned(t *testing.T) {
	t.Parallel()

	pngImg := image.NewRGBA(image.Rect(0, 0, 40, 20))
	for y := 0; y < 20; y++ {
		for x := 0; x < 40; x++ {
			pngImg.Set(x, y, color.RGBA{R: uint8(x * 6), G: 120, B: uint8(y * 10), A: 255})
		}
	}
	var pngBuf, jpgBuf bytes.Buffer
	_ = png.Encode(&pngBuf, pngImg)
	_ = jpeg.Encode(&jpgBuf, pngImg, &jpeg.Options{Quality: 88})
	pngFP := reqif.ComputeAssetFingerprint(pngBuf.Bytes(), "image/png")

	baseBody := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p-1", "content": []any{map[string]any{"type": "text", "text": "Original spec text"}}},
		},
	}
	impBodySame := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "paragraph", "id": "p-new-1", "content": []any{map[string]any{"type": "text", "text": "Original spec text"}}},
		},
	}

	base := &reqif.MappedDocument{
		Header: reqif.Header{Identifier: "h1", Title: "SE RoundTrip"},
		Objects: []reqif.MappedObject{
			{ID: "obj-req", TypeID: "req", RoleKind: reqif.RoleRequirement, ForeignKey: "SYS-1", Title: "Voltage", BodyKDoc: baseBody,
				Attributes: map[string]any{"reviewDate": "2026-12-27T08:00:00+08:00", "score": 1.234, "tags": []string{"a", "b"}, "internalOnly": "KEEP_ME"}},
			{ID: "obj-pin", TypeID: "req", RoleKind: reqif.RoleInterfaceReq, ForeignKey: "ICD-1", Title: "Pinned IF", BodyKDoc: baseBody},
			{ID: "obj-hidden", TypeID: "req", RoleKind: reqif.RoleRisk, ForeignKey: "RSK-99", Title: "Unexported internal risk"},
			{ID: "obj-comp", TypeID: "cmp", RoleKind: reqif.RoleComponent, ForeignKey: "CI-1", Title: "Controller"},
			{ID: "obj-h", TypeID: "hd", RoleKind: reqif.RoleHeading, Title: "Chapter 1"},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID: "spec-arch-pbs", LongName: "PBS-View", ViewKind: "physical",
				Children: []reqif.MappedHierarchyNode{
					{ID: "hn-1", ObjectID: "obj-comp", InstanceKey: "BMS.U1"},
					{ID: "hn-2", ObjectID: "obj-comp", InstanceKey: "MCU.U3"},
				},
			},
		},
		Relations: []reqif.MappedRelation{
			{
				ID: "rel-1", TypeID: "allocated_to", SourceID: "obj-req", TargetID: "obj-comp",
				Attributes: map[string]any{
					"df_source_endpoint_kind": "spec_object",
					"df_target_endpoint_kind": "arch_node",
					"df_target_arch_node_id":  "hn-1",
				},
			},
			{
				ID: "rel-unexp", TypeID: "has_hazard", SourceID: "obj-req", TargetID: "obj-hidden",
			},
		},
		AttrMetaByType: map[string]map[string]reqif.AttributeMeta{
			"": {"score": {Kind: reqif.DatatypeReal, Accuracy: intPtr(2), IsEditable: true}},
		},
	}
	imp := &reqif.MappedDocument{
		Header: reqif.Header{Identifier: "h1", Title: "SE RoundTrip"},
		Objects: []reqif.MappedObject{
			{ID: "obj-req", TypeID: "req", RoleKind: reqif.RoleRequirement, ForeignKey: "SYS-1", Title: "Voltage", BodyKDoc: impBodySame,
				Attributes: map[string]any{"reviewDate": "2026-12-27T00:00:00Z", "score": 1.234, "tags": []string{"b", "a"}}}, // internalOnly omitted by ScopeFilter!
			{ID: "obj-pin", TypeID: "req", RoleKind: reqif.RoleInterfaceReq, ForeignKey: "ICD-1", Title: "Tampered Pinned IF", BodyKDoc: impBodySame},
			{ID: "obj-comp", TypeID: "cmp", RoleKind: reqif.RoleComponent, ForeignKey: "CI-1", Title: "Controller"},
			{ID: "obj-h", TypeID: "hd", RoleKind: reqif.RoleHeading, Title: "Chapter 1"},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID: "spec-arch-pbs", LongName: "PBS-View", ViewKind: "physical",
				Children: []reqif.MappedHierarchyNode{
					{ID: "hn-1", ObjectID: "obj-comp", InstanceKey: "BMS.U1"},
					{ID: "hn-2", ObjectID: "obj-comp", InstanceKey: "MCU.U4"}, // renamed InstanceKey!
				},
			},
		},
		Relations: []reqif.MappedRelation{
			{
				ID: "rel-1", TypeID: "allocated_to", SourceID: "obj-req", TargetID: "obj-comp",
				Attributes: map[string]any{
					"df_source_endpoint_kind": "spec_object",
					"df_target_endpoint_kind": "arch_node",
					"df_target_arch_node_id":  "hn-2", // changed target arch node!
				},
			},
		},
	}

	snap := &reqif.ExportSnapshot{
		ExportID:        "exp-se-1",
		ProtocolVersion: 1,
		ScopeID:         "spec-arch-pbs",
		IsComposite:     true,
		BaseRevision:    3,
		SourceScopes: map[string]reqif.SourceScope{
			"src-pin": {SourceID: "src-pin", SpecID: "spec-icd", IncludeMode: reqif.IncludeModePinned, BaseRevision: 1, PinnedBaselineID: "bl-1"},
		},
		ScopeFilter: &reqif.ExportScopeFilter{
			ExportedObjectIDs: []string{"obj-req", "obj-pin", "obj-comp", "obj-h"},
			ExportedAttributesByType: map[string][]string{
				"req": {"title", "foreignKey", "bodyKdoc", "reviewDate", "score", "tags"},
			},
		},
		SectionMeta: map[string]reqif.SectionMeta{
			"obj-pin": {SectionID: "sec-pin", ObjectID: "obj-pin", RoleKind: reqif.RoleInterfaceReq, SourceID: "src-pin", SourceSpecID: "spec-icd", IncludeMode: reqif.IncludeModePinned},
		},
		AssetFingerprints: map[string]reqif.AssetFingerprint{
			"orig-img": pngFP,
		},
	}

	// Verify XHTML image fingerprint restoration via MapDocumentWithOptions.
	xhtmlDoc := &reqif.Document{
		Header: reqif.Header{Identifier: "h-img"},
		Content: reqif.Content{
			Datatypes: []reqif.DatatypeDefinition{
				{Kind: reqif.DatatypeXHTML, Identifier: "dt_x", LongName: "XHTML"},
			},
			SpecTypes: []reqif.SpecType{
				{Kind: reqif.SpecTypeObject, Identifier: "st_req", LongName: "Requirement", SpecAttributes: []reqif.AttributeDefinition{
					{Kind: reqif.DatatypeXHTML, Identifier: "ad_text", LongName: "ReqIF.Text", DatatypeRef: "dt_x"},
				}},
			},
			SpecObjects: []reqif.SpecObject{
				{Identifier: "o1", TypeRef: "st_req", Values: []reqif.AttributeValue{
					{Kind: reqif.DatatypeXHTML, DefinitionRef: "ad_text", XHTMLValue: `<xhtml:div><xhtml:object data="files/reenc.jpg" type="image/jpeg"/></xhtml:div>`},
				}},
			},
		},
	}
	imgMapped, err := reqif.MapDocumentWithOptions(xhtmlDoc, reqif.OMGStandardProfile(), reqif.MapOptions{
		PackageFiles:      map[string][]byte{"files/reenc.jpg": jpgBuf.Bytes()},
		KnownFingerprints: map[string]reqif.AssetFingerprint{"orig-img": pngFP},
	})
	if err != nil {
		t.Fatalf("MapDocumentWithOptions: %v", err)
	}
	imgBlock := imgMapped.Objects[0].BodyKDoc["content"].([]any)[0].(map[string]any)
	if got := imgBlock["attrs"].(map[string]any)["assetId"]; got != "orig-img" {
		t.Fatalf("expected restored assetId 'orig-img', got %v", got)
	}

	rep, err := reqif.Diff(reqif.DiffOptions{
		Base:     base,
		Imported: imp,
		Snapshot: snap,
		Profile:  reqif.OMGStandardProfile(),
	})
	if err != nil {
		t.Fatalf("Diff SE: %v", err)
	}
	for _, it := range rep.Items {
		if it.BaseObjectID == "obj-hidden" {
			t.Fatalf("ScopeFilter must NOT report unexported obj-hidden as missing: %+v", it)
		}
		if it.BaseObjectID == "obj-req" && it.Kind != reqif.ChangeUnchanged {
			t.Fatalf("obj-req must be unchanged (UTC date + set enum + omitted internalOnly filtered), got kind=%s diffs=%+v", it.Kind, it.AttributeDiffs)
		}
		if it.BaseObjectID == "obj-pin" {
			if len(it.PermissionViolations) == 0 || it.PermissionViolations[0].Code != reqif.CodePinnedSourceReadonly {
				t.Fatalf("obj-pin must be blocked with pinned_source_readonly, got %+v", it.PermissionViolations)
			}
		}
	}
	// Verify second Component ArchitectureNode InstanceKey change was tracked independently.
	sawHN2 := false
	for _, it := range rep.Items {
		if it.HierarchyChange != nil && it.HierarchyChange.HierarchyID == "hn-2" && it.HierarchyChange.InstanceKey == "MCU.U4" && it.HierarchyChange.Kind == "moved" {
			sawHN2 = true
		}
	}
	if !sawHN2 {
		t.Fatalf("expected independent architecture node hn-2 InstanceKey change MCU.U3->MCU.U4: %+v", rep.Items)
	}
	// Verify rel-unexp NOT reported removed under ScopeFilter, while rel-1 arch_node endpoint change detected.
	sawRel1 := false
	for _, rd := range rep.RelationDiffs {
		if rd.RelationID == "rel-unexp" {
			t.Fatalf("ScopeFilter must NOT report rel-unexp removed: %+v", rd)
		}
		if rd.RelationID == "rel-1" && rd.Kind == "modified" && rd.TargetEndpointKind == "arch_node" && rd.TargetArchNodeID == "hn-2" {
			sawRel1 = true
		}
	}
	if !sawRel1 {
		t.Fatalf("expected rel-1 polymorphic arch_node modification, got %+v", rep.RelationDiffs)
	}
}

func TestReqIFHierarchyReboundPermissionGateAndJSONIsomorphism(t *testing.T) {
	t.Parallel()

	// P3 SpecHierarchy.IDENTIFIER rebound to different object -> must emit hierarchy_rebound conflict.
	base := &reqif.MappedDocument{
		Objects: []reqif.MappedObject{{ID: "o-old", RoleKind: reqif.RoleRequirement, Title: "Old"}},
		Specifications: []reqif.MappedSpecification{
			{ID: "s1", Children: []reqif.MappedHierarchyNode{{ID: "h-1", ObjectID: "o-old"}}},
		},
	}
	imp := &reqif.MappedDocument{
		Objects: []reqif.MappedObject{{ID: "o-rebound", RoleKind: reqif.RoleRequirement, Title: "Rebound"}},
		Specifications: []reqif.MappedSpecification{
			{ID: "s1", Children: []reqif.MappedHierarchyNode{{ID: "h-1", ObjectID: "o-rebound"}}},
		},
	}
	reboundRep, err := reqif.Diff(reqif.DiffOptions{Base: base, Imported: imp})
	if err != nil {
		t.Fatalf("Diff rebound: %v", err)
	}
	if reboundRep.Items[0].Kind != reqif.ChangeConflict {
		t.Fatalf("hierarchy_rebound must yield conflict, got %+v", reboundRep.Items[0])
	}

	// Permission gate: child ID inheritance prevents Edit:false bypass & prevents Edit:true false reject.
	currentDoc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "section", "id": "sec-ro", "content": []any{map[string]any{"type": "paragraph", "id": "p-ro", "content": []any{map[string]any{"type": "text", "text": "Locked text"}}}}},
			map[string]any{"type": "section", "id": "sec-ok", "content": []any{map[string]any{"type": "paragraph", "id": "p-ok", "content": []any{map[string]any{"type": "text", "text": "Editable text"}}}}},
		},
	}
	permBase := &reqif.MappedDocument{
		Objects: []reqif.MappedObject{
			{ID: "sec-ro", RoleKind: reqif.RoleRequirement, Title: "RO", BodyKDoc: map[string]any{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{map[string]any{"type": "paragraph", "id": "p-ro", "content": []any{map[string]any{"type": "text", "text": "Locked text"}}}}}},
			{ID: "sec-ok", RoleKind: reqif.RoleRequirement, Title: "OK", BodyKDoc: map[string]any{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{map[string]any{"type": "paragraph", "id": "p-ok", "content": []any{map[string]any{"type": "text", "text": "Editable text"}}}}}},
		},
	}
	permImp := &reqif.MappedDocument{
		Objects: []reqif.MappedObject{
			{ID: "sec-ro", RoleKind: reqif.RoleRequirement, Title: "RO", BodyKDoc: map[string]any{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{map[string]any{"type": "paragraph", "id": "b_brand_new_1", "content": []any{map[string]any{"type": "text", "text": "Totally rewritten bypassing lock"}}}}}},
			{ID: "sec-ok", RoleKind: reqif.RoleRequirement, Title: "OK", BodyKDoc: map[string]any{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{map[string]any{"type": "paragraph", "id": "b_brand_new_2", "content": []any{map[string]any{"type": "text", "text": "Legally updated text"}}}}}},
		},
	}
	policy := kdoc.BlockPermissionConfig{
		DefaultPermission: kdoc.EditableOverride(),
		Blocks: map[string]kdoc.BlockPermissionOverride{
			"sec-ro": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(false), InsertChild: bPtr(true)}),
			"sec-ok": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), InsertChild: bPtr(false)}),
		},
	}
	permRep, err := reqif.Diff(reqif.DiffOptions{
		Base:            permBase,
		Imported:        permImp,
		CurrentDocument: currentDoc,
		LivePolicy:      &policy,
	})
	if err != nil {
		t.Fatalf("Diff perm: %v", err)
	}
	applyRes, err := reqif.BuildAndValidateNextDocument(permRep, currentDoc, []reqif.RoundTripApplyDecision{
		{ItemID: permRep.Items[0].ItemID, Action: reqif.ActionApplyImported},
		{ItemID: permRep.Items[1].ItemID, Action: reqif.ActionApplyImported},
	}, reqif.ApplyOptions{LivePolicy: policy})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument: %v", err)
	}
	if applyRes.OK || applyRes.ItemResults[0].Accepted || !applyRes.ItemResults[1].Accepted {
		t.Fatalf("expected sec-ro rejected & sec-ok accepted, got %+v", applyRes.ItemResults)
	}
	if applyRes.ItemResults[0].Violations[0].Code != kdoc.ViolationEditForbidden {
		t.Fatalf("expected edit_forbidden for sec-ro bypass attempt, got %+v", applyRes.ItemResults[0].Violations)
	}

	// JSON wire-schema isomorphism check against docxroundtrip.ImportReport.
	reqifJSON, _ := json.Marshal(permRep)
	docxJSON, _ := json.Marshal(&docxroundtrip.ImportReport{
		ProtocolVersion:   1,
		SourceFormat:      "docx",
		ExportMode:        docxroundtrip.ExportModeCollaboration,
		ScopeType:         docxroundtrip.ScopeTypeSpecification,
		ScopeID:           "s",
		FingerprintSource: docxroundtrip.FingerprintCustomXML,
		Warnings:          []string{},
		Items:             []docxroundtrip.ItemDiff{},
		Comments:          []docxroundtrip.CommentDelta{},
	})
	var rKeysMap, dKeysMap map[string]any
	_ = json.Unmarshal(reqifJSON, &rKeysMap)
	_ = json.Unmarshal(docxJSON, &dKeysMap)
	rKeys := sortedMapKeyNames(rKeysMap)
	dKeys := sortedMapKeyNames(dKeysMap)
	if !reflect.DeepEqual(rKeys, dKeys) {
		t.Fatalf("RoundTripImportReport JSON keys mismatch:\nreqif=%v\ndocx =%v", rKeys, dKeys)
	}
}

func sortedMapKeyNames(m map[string]any) []string {
	out := make([]string, 0, len(m))
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

func intPtr(v int) *int { return &v }

func TestReqIFReadonlyBuiltinAttrMiddleAddAndMovePosition(t *testing.T) {
	t.Parallel()

	simpleDoc := func(secID, pID, txt string) map[string]any {
		return map[string]any{
			"schema": "kdoc", "version": float64(1), "type": "document",
			"content": []any{
				map[string]any{"type": "paragraph", "id": pID, "content": []any{map[string]any{"type": "text", "text": txt}}},
			},
		}
	}

	base := &reqif.MappedDocument{
		AttrMetaByType: map[string]map[string]reqif.AttributeMeta{
			"Requirement": {
				"ReqIF.ForeignID": {Kind: reqif.DatatypeString, IsEditable: false},
				"ReqIF.Name":      {Kind: reqif.DatatypeString, IsEditable: true},
			},
		},
		Objects: []reqif.MappedObject{
			{ID: "o1", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-1", Title: "One", Attributes: map[string]any{"mixedDate": "2026-01-01T00:00:00Z"}, BodyKDoc: simpleDoc("s1", "p1", "Body 1")},
			{ID: "o2", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-2", Title: "Two", BodyKDoc: simpleDoc("s2", "p2", "Body 2")},
			{ID: "o3", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-3", Title: "Three", BodyKDoc: simpleDoc("s3", "p3", "Body 3")},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID: "spec-1", LongName: "SRS",
				Children: []reqif.MappedHierarchyNode{
					{ID: "h1", ObjectID: "o1"},
					{ID: "h2", ObjectID: "o2"},
					{ID: "h3", ObjectID: "o3"},
				},
			},
		},
	}

	imp := &reqif.MappedDocument{
		AttrMetaByType: base.AttrMetaByType,
		Objects: []reqif.MappedObject{
			{ID: "o1", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-1-MOD", Title: "One", Attributes: map[string]any{"mixedDate": "2026-02-01T00:00:00Z"}, BodyKDoc: simpleDoc("s1", "p1", "Body 1")},
			{ID: "o-mid", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-MID", Title: "Middle", BodyKDoc: simpleDoc("sm", "pm", "Mid body")},
			{ID: "o3", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-3", Title: "Three", BodyKDoc: simpleDoc("s3", "p3", "Body 3")},
			{ID: "o2", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-2", Title: "Two", BodyKDoc: simpleDoc("s2", "p2", "Body 2")},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID: "spec-1", LongName: "SRS",
				Children: []reqif.MappedHierarchyNode{
					{ID: "h1", ObjectID: "o1"},
					{ID: "h-mid", ObjectID: "o-mid"},
					{ID: "h3", ObjectID: "o3"},
					{ID: "h2", ObjectID: "o2"},
				},
			},
		},
	}
	cur := &reqif.MappedDocument{
		AttrMetaByType: base.AttrMetaByType,
		Objects: []reqif.MappedObject{
			{ID: "o1", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-1", Title: "One", Attributes: map[string]any{"mixedDate": "not-a-date"}, BodyKDoc: simpleDoc("s1", "p1", "Body 1")},
			{ID: "o2", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-2", Title: "Two", BodyKDoc: simpleDoc("s2", "p2", "Body 2")},
			{ID: "o3", RoleKind: reqif.RoleRequirement, TypeID: "t-req", TypeName: "Requirement", ForeignKey: "SYS-3", Title: "Three", BodyKDoc: simpleDoc("s3", "p3", "Body 3")},
		},
		Specifications: base.Specifications,
	}

	curDoc := map[string]any{
		"schema": "kdoc", "version": float64(1), "type": "document",
		"content": []any{
			map[string]any{"type": "section", "id": "h1", "content": []any{map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "Body 1"}}}}},
			map[string]any{"type": "section", "id": "h2", "content": []any{map[string]any{"type": "paragraph", "id": "p2", "content": []any{map[string]any{"type": "text", "text": "Body 2"}}}}},
			map[string]any{"type": "section", "id": "h3", "content": []any{map[string]any{"type": "paragraph", "id": "p3", "content": []any{map[string]any{"type": "text", "text": "Body 3"}}}}},
		},
	}

	snap := &reqif.ExportSnapshot{
		ExportID: "exp-ro-move",
		ScopeID:  "spec-1",
		SectionMeta: map[string]reqif.SectionMeta{
			"o1": {SectionID: "h1", ObjectID: "o1", RoleKind: reqif.RoleRequirement, SourceSpecID: "spec-1"},
			"o2": {SectionID: "h2", ObjectID: "o2", RoleKind: reqif.RoleRequirement, SourceSpecID: "spec-1"},
			"o3": {SectionID: "h3", ObjectID: "o3", RoleKind: reqif.RoleRequirement, SourceSpecID: "spec-1"},
		},
	}
	rep, err := reqif.Diff(reqif.DiffOptions{
		Base:            base,
		Imported:        imp,
		Current:         cur,
		Snapshot:        snap,
		CurrentDocument: curDoc,
		Profile:         reqif.OMGStandardProfile(),
	})
	if err != nil {
		t.Fatalf("Diff: %v", err)
	}
	var addedItem, o1Item, o3Item *reqif.RoundTripItemDiff
	for i := range rep.Items {
		it := &rep.Items[i]
		switch it.ForeignKey {
		case "SYS-1", "SYS-1-MOD":
			o1Item = it
		case "SYS-MID":
			addedItem = it
		case "SYS-3":
			o3Item = it
		}
	}
	if o1Item == nil {
		t.Fatalf("missing o1 diff")
	}
	sawROFK := false
	for _, ad := range o1Item.AttributeDiffs {
		if ad.AttributeName == "foreignKey" && ad.Status == "read_only" {
			sawROFK = true
		}
		if ad.AttributeName == "mixedDate" && ad.ReqIFDatatype != reqif.DatatypeString {
			t.Fatalf("mixedDate with non-date current value must infer string, got %s", ad.ReqIFDatatype)
		}
	}
	if !sawROFK {
		t.Fatalf("expected foreignKey marked read_only when ReqIF.ForeignID IsEditable=false: %+v", o1Item.AttributeDiffs)
	}
	if addedItem == nil || o3Item == nil {
		t.Fatalf("missing added/moved items")
	}

	policy := kdoc.BlockPermissionConfig{
		DefaultPermission: kdoc.EditableOverride(),
		DocumentRoot:      &kdoc.DocumentRootPermission{InsertChild: bPtr(true)},
		Blocks: map[string]kdoc.BlockPermissionOverride{
			"h1": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), InsertAfter: bPtr(false)}),
			"h2": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), InsertBefore: bPtr(false)}),
			"h3": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), InsertAfter: bPtr(true)}),
		},
	}
	resAdd, err := reqif.BuildAndValidateNextDocument(rep, curDoc, []reqif.RoundTripApplyDecision{
		{ItemID: addedItem.ItemID, Action: reqif.ActionCreateNew},
	}, reqif.ApplyOptions{Snapshot: snap, LivePolicy: policy})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument add: %v", err)
	}
	if resAdd.OK {
		t.Fatalf("expected middle-of-document insertion blocked by neighbor h1/h2 permissions, got OK")
	}

	openPolicy := kdoc.BlockPermissionConfig{
		DefaultPermission: kdoc.EditableOverride(),
		DocumentRoot:      &kdoc.DocumentRootPermission{InsertChild: bPtr(true)},
		Blocks: map[string]kdoc.BlockPermissionOverride{
			"h1": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), Move: bPtr(true), InsertAfter: bPtr(true)}),
			"h2": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), Move: bPtr(true), InsertBefore: bPtr(true), InsertAfter: bPtr(true)}),
			"h3": kdoc.PartialOverride(kdoc.BlockPermissionPatch{Edit: bPtr(true), Move: bPtr(true), InsertBefore: bPtr(true), InsertAfter: bPtr(true)}),
		},
	}
	resMove, err := reqif.BuildAndValidateNextDocument(rep, curDoc, []reqif.RoundTripApplyDecision{
		{ItemID: o3Item.ItemID, Action: reqif.ActionApplyImported, ApplyMove: true},
	}, reqif.ApplyOptions{Snapshot: snap, LivePolicy: openPolicy})
	if err != nil {
		t.Fatalf("BuildAndValidateNextDocument move: %v", err)
	}
	if !resMove.OK {
		t.Fatalf("expected move allowed: %+v", resMove.ItemResults)
	}
	finalContent := resMove.FinalNextDoc["content"].([]any)
	gotOrder := []string{}
	for _, r := range finalContent {
		gotOrder = append(gotOrder, r.(map[string]any)["id"].(string))
	}
	if !reflect.DeepEqual(gotOrder, []string{"h1", "h3", "h2"}) {
		t.Fatalf("expected moved order [h1 h3 h2], got %v", gotOrder)
	}
}
