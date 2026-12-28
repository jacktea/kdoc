package reqif_test

import (
	"bytes"
	"strings"
	"testing"

	"github.com/jacktea/kdoc/transfer/reqif"
)

func boolP(v bool) *bool          { return &v }
func int64P(v int64) *int64       { return &v }
func intP(v int) *int             { return &v }
func float64P(v float64) *float64 { return &v }

func TestAllSevenDatatypesAndFourSpecTypesRoundTrip(t *testing.T) {
	t.Parallel()

	unknownExt := `<VENDOR-CUSTOM xmlns="https://example.invalid/vendor/reqif/v1"><SETTING key="mode">strict</SETTING><FLAG/></VENDOR-CUSTOM>`
	doc := &reqif.Document{
		Header: reqif.Header{
			Identifier:   "hdr_omg_1",
			Comment:      "Round-trip test",
			CreationTime: "2026-02-01T08:00:00+08:00",
			ReqIFToolID:  "DocFabric",
			ReqIFVersion: "1.0",
			SourceToolID: "DocFabric",
			Title:        "OMG 1.2 Full Model",
		},
		Content: reqif.Content{
			Datatypes: []reqif.DatatypeDefinition{
				{Kind: reqif.DatatypeString, Identifier: "dt_str", LongName: "String", MaxLength: int64P(200)},
				{Kind: reqif.DatatypeInteger, Identifier: "dt_int", LongName: "Integer", IntMin: int64P(-100), IntMax: int64P(1000)},
				{Kind: reqif.DatatypeReal, Identifier: "dt_real", LongName: "Real", Accuracy: intP(3), RealMin: float64P(0.0), RealMax: float64P(999.5)},
				{Kind: reqif.DatatypeBoolean, Identifier: "dt_bool", LongName: "Boolean"},
				{Kind: reqif.DatatypeDate, Identifier: "dt_date", LongName: "Date"},
				{
					Kind: reqif.DatatypeEnumeration, Identifier: "dt_enum", LongName: "Priority",
					SpecifiedValues: []reqif.EnumValue{
						{Identifier: "ev_high", LongName: "High", Key: "1", OtherContent: "H"},
						{Identifier: "ev_med", LongName: "Medium", Key: "2", OtherContent: "M"},
						{Identifier: "ev_low", LongName: "Low", Key: "3", OtherContent: "L"},
					},
				},
				{Kind: reqif.DatatypeXHTML, Identifier: "dt_xhtml", LongName: "XHTML"},
			},
			SpecTypes: []reqif.SpecType{
				{
					Kind: reqif.SpecTypeObject, Identifier: "sot_req", LongName: "Requirement",
					SpecAttributes: []reqif.AttributeDefinition{
						{Kind: reqif.DatatypeString, Identifier: "ad_name", LongName: "ReqIF.Name", DatatypeRef: "dt_str", IsEditable: boolP(true)},
						{Kind: reqif.DatatypeInteger, Identifier: "ad_score", LongName: "Score", DatatypeRef: "dt_int"},
						{Kind: reqif.DatatypeReal, Identifier: "ad_voltage", LongName: "Voltage", DatatypeRef: "dt_real"},
						{Kind: reqif.DatatypeBoolean, Identifier: "ad_safety", LongName: "Safety", DatatypeRef: "dt_bool"},
						{Kind: reqif.DatatypeDate, Identifier: "ad_due", LongName: "DueDate", DatatypeRef: "dt_date"},
						{Kind: reqif.DatatypeEnumeration, Identifier: "ad_prio", LongName: "Priority", DatatypeRef: "dt_enum", MultiValued: boolP(false)},
						{Kind: reqif.DatatypeEnumeration, Identifier: "ad_tags", LongName: "Tags", DatatypeRef: "dt_enum", MultiValued: boolP(true)},
						{Kind: reqif.DatatypeXHTML, Identifier: "ad_text", LongName: "ReqIF.Text", DatatypeRef: "dt_xhtml"},
					},
				},
				{
					Kind: reqif.SpecTypeSpecification, Identifier: "sp_srs", LongName: "SRS",
					SpecAttributes: []reqif.AttributeDefinition{
						{Kind: reqif.DatatypeString, Identifier: "ad_spec_title", LongName: "ReqIF.Name", DatatypeRef: "dt_str"},
					},
				},
				{
					Kind: reqif.SpecTypeRelation, Identifier: "rt_verifies", LongName: "verifies",
					SpecAttributes: []reqif.AttributeDefinition{
						{Kind: reqif.DatatypeBoolean, Identifier: "ad_suspect", LongName: "Suspect", DatatypeRef: "dt_bool"},
					},
				},
				{
					Kind: reqif.SpecTypeRelationGroup, Identifier: "rgt_default", LongName: "Default Group",
				},
			},
			SpecObjects: []reqif.SpecObject{
				{
					Identifier: "obj_2", TypeRef: "sot_req",
					Values: []reqif.AttributeValue{
						{Kind: reqif.DatatypeString, DefinitionRef: "ad_name", StringValue: "Child Requirement"},
					},
				},
				{
					Identifier: "obj_1", TypeRef: "sot_req",
					Values: []reqif.AttributeValue{
						{Kind: reqif.DatatypeString, DefinitionRef: "ad_name", StringValue: "Power Supply"},
						{Kind: reqif.DatatypeInteger, DefinitionRef: "ad_score", IntegerValue: int64P(42)},
						{Kind: reqif.DatatypeReal, DefinitionRef: "ad_voltage", RealValue: float64P(12.25)},
						{Kind: reqif.DatatypeBoolean, DefinitionRef: "ad_safety", BooleanValue: boolP(true)},
						{Kind: reqif.DatatypeDate, DefinitionRef: "ad_due", DateValue: "2026-06-30T16:00:00+08:00"},
						{Kind: reqif.DatatypeEnumeration, DefinitionRef: "ad_prio", EnumValueRefs: []string{"ev_high"}},
						{Kind: reqif.DatatypeEnumeration, DefinitionRef: "ad_tags", EnumValueRefs: []string{"ev_high", "ev_low"}},
						{Kind: reqif.DatatypeXHTML, DefinitionRef: "ad_text", XHTMLValue: `<xhtml:div><xhtml:p>Supply <xhtml:strong>12V</xhtml:strong> DC.</xhtml:p></xhtml:div>`},
					},
				},
			},
			SpecRelations: []reqif.SpecRelation{
				{
					Identifier: "rel_1", TypeRef: "rt_verifies", SourceRef: "obj_2", TargetRef: "obj_1",
					Values: []reqif.AttributeValue{
						{Kind: reqif.DatatypeBoolean, DefinitionRef: "ad_suspect", BooleanValue: boolP(false)},
					},
				},
			},
			Specifications: []reqif.Specification{
				{
					Identifier: "spec_1", LongName: "System Spec", TypeRef: "sp_srs",
					Children: []reqif.SpecHierarchy{
						{
							Identifier: "hier_1", ObjectRef: "obj_1",
							Children: []reqif.SpecHierarchy{
								{Identifier: "hier_2", ObjectRef: "obj_2"},
							},
						},
					},
				},
			},
			SpecRelationGroups: []reqif.RelationGroup{
				{
					Identifier: "rg_1", LongName: "SRS Links", TypeRef: "rgt_default",
					SourceSpecificationRef: "spec_1", TargetSpecificationRef: "spec_1",
					SpecRelationRefs: []string{"rel_1"},
				},
			},
		},
		ToolExtensions: []reqif.RawXMLFragment{
			{InnerXML: unknownExt},
		},
	}

	if warnings := doc.Validate(); len(warnings) != 0 {
		t.Fatalf("expected zero validation warnings, got %+v", warnings)
	}

	enc1, err := reqif.EncodeXML(doc, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML #1: %v", err)
	}
	decoded, err := reqif.DecodeXML(enc1, reqif.DecodeOptions{})
	if err != nil {
		t.Fatalf("DecodeXML: %v", err)
	}
	enc2, err := reqif.EncodeXML(decoded, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML #2: %v", err)
	}
	if !bytes.Equal(enc1, enc2) {
		t.Fatalf("canonical EncodeXML is not idempotent:\n--- enc1 ---\n%s\n--- enc2 ---\n%s", enc1, enc2)
	}

	// Verify all 7 datatypes and 4 spec types survived.
	if len(decoded.Content.Datatypes) != 7 {
		t.Fatalf("expected 7 datatypes, got %d", len(decoded.Content.Datatypes))
	}
	if len(decoded.Content.SpecTypes) != 4 {
		t.Fatalf("expected 4 spec types, got %d", len(decoded.Content.SpecTypes))
	}
	if len(decoded.Content.SpecObjects) != 2 || decoded.Content.SpecObjects[0].Identifier != "obj_1" {
		t.Fatalf("expected sorted spec objects [obj_1, obj_2], got %+v", decoded.Content.SpecObjects)
	}
	if len(decoded.Content.SpecRelations) != 1 || decoded.Content.SpecRelations[0].SourceRef != "obj_2" || decoded.Content.SpecRelations[0].TargetRef != "obj_1" {
		t.Fatalf("relation direction not preserved: %+v", decoded.Content.SpecRelations)
	}
	if len(decoded.Content.SpecRelationGroups) != 1 || len(decoded.Content.SpecRelationGroups[0].SpecRelationRefs) != 1 {
		t.Fatalf("relation group not preserved: %+v", decoded.Content.SpecRelationGroups)
	}
	if len(decoded.ToolExtensions) != 1 || decoded.ToolExtensions[0].InnerXML != unknownExt {
		t.Fatalf("unknown TOOL-EXTENSION not preserved verbatim: %+v", decoded.ToolExtensions)
	}

	// Verify UTC date normalization.
	utc, err := reqif.NormalizeDateUTC("2026-06-30T16:00:00+08:00")
	if err != nil || utc != "2026-06-30T08:00:00Z" {
		t.Fatalf("NormalizeDateUTC = (%q, %v), want 2026-06-30T08:00:00Z", utc, err)
	}
}

func TestDocumentValidateDetectsOutOfRangeWithoutTruncation(t *testing.T) {
	t.Parallel()

	doc := &reqif.Document{
		Content: reqif.Content{
			Datatypes: []reqif.DatatypeDefinition{
				{Kind: reqif.DatatypeString, Identifier: "dt_s", MaxLength: int64P(5)},
				{Kind: reqif.DatatypeInteger, Identifier: "dt_i", IntMin: int64P(0), IntMax: int64P(10)},
				{Kind: reqif.DatatypeReal, Identifier: "dt_r", RealMin: float64P(1.0), RealMax: float64P(2.0)},
				{Kind: reqif.DatatypeDate, Identifier: "dt_d"},
				{Kind: reqif.DatatypeEnumeration, Identifier: "dt_e", SpecifiedValues: []reqif.EnumValue{{Identifier: "ok"}}},
			},
			SpecTypes: []reqif.SpecType{
				{
					Kind: reqif.SpecTypeObject, Identifier: "t1",
					SpecAttributes: []reqif.AttributeDefinition{
						{Kind: reqif.DatatypeString, Identifier: "as", LongName: "S", DatatypeRef: "dt_s"},
						{Kind: reqif.DatatypeInteger, Identifier: "ai", LongName: "I", DatatypeRef: "dt_i"},
						{Kind: reqif.DatatypeReal, Identifier: "ar", LongName: "R", DatatypeRef: "dt_r"},
						{Kind: reqif.DatatypeDate, Identifier: "ad", LongName: "D", DatatypeRef: "dt_d"},
						{Kind: reqif.DatatypeEnumeration, Identifier: "ae", LongName: "E", DatatypeRef: "dt_e", MultiValued: boolP(false)},
					},
				},
			},
			SpecObjects: []reqif.SpecObject{
				{
					Identifier: "o1", TypeRef: "t1",
					Values: []reqif.AttributeValue{
						{Kind: reqif.DatatypeString, DefinitionRef: "as", StringValue: "too-long-string"},
						{Kind: reqif.DatatypeInteger, DefinitionRef: "ai", IntegerValue: int64P(99)},
						{Kind: reqif.DatatypeReal, DefinitionRef: "ar", RealValue: float64P(0.2)},
						{Kind: reqif.DatatypeDate, DefinitionRef: "ad", DateValue: "not-a-date"},
						{Kind: reqif.DatatypeEnumeration, DefinitionRef: "ae", EnumValueRefs: []string{"ok", "missing"}},
					},
				},
			},
		},
	}

	ws := doc.Validate()
	codes := make(map[string]bool)
	for _, w := range ws {
		codes[w.Code] = true
	}
	for _, want := range []string{
		"string_max_length_exceeded",
		"integer_above_max",
		"real_below_min",
		"invalid_date_format",
		"enum_multi_value_violation",
		"unknown_enum_value_ref",
	} {
		if !codes[want] {
			t.Errorf("expected validation warning %q, got %+v", want, ws)
		}
	}
	if got := doc.Content.SpecObjects[0].Values[0].StringValue; !strings.EqualFold(got, "too-long-string") {
		t.Fatalf("Validate must not truncate string values, got %q", got)
	}
}

func TestMultiViewArchitectureReuseAndHeavySEMappingRoundTrip(t *testing.T) {
	t.Parallel()

	profile := reqif.OMGStandardProfile()
	// Verify coverage default policy: only requirement and interface_req default to true.
	if !reqif.DefaultCountsInCoverage(reqif.RoleRequirement) || !reqif.DefaultCountsInCoverage(reqif.RoleInterfaceReq) {
		t.Fatalf("requirement and interface_req must default to countsInCoverage=true")
	}
	for _, nonCov := range []reqif.RoleKind{
		reqif.RoleHeading, reqif.RoleDesignItem, reqif.RoleInformation,
		reqif.RoleTestCase, reqif.RoleRisk, reqif.RoleIssue,
		reqif.RoleChangeRequest, reqif.RoleTask, reqif.RoleComponent,
	} {
		if reqif.DefaultCountsInCoverage(nonCov) {
			t.Fatalf("role %q must default to countsInCoverage=false", nonCov)
		}
	}

	// Single Component definition reused across two physical assembly occurrences (BMS.U1 and MCU.U3),
	// plus an Interface Requirement linked via exposes with dual-end anchoring metadata.
	input := reqif.MappedDocument{
		Header: reqif.Header{Identifier: "hdr_arch_1", Title: "PBS + ICD RoundTrip"},
		Objects: []reqif.MappedObject{
			{
				ID:         "comp-tja1043",
				RoleKind:   reqif.RoleComponent,
				ForeignKey: "CI-IC-1043",
				Title:      "CAN Transceiver TJA1043",
				Attributes: map[string]any{
					"elementKind": "cots",
					"safetyLevel": "ASIL-D",
				},
			},
			{
				ID:         "if-can-001",
				RoleKind:   reqif.RoleInterfaceReq,
				ForeignKey: "ICD-001",
				Title:      "BMS CAN-FD Bus Interface",
				BodyKDoc: map[string]any{
					"schema": "kdoc", "version": float64(1), "type": "document",
					"content": []any{
						map[string]any{"type": "paragraph", "id": "p1", "content": []any{map[string]any{"type": "text", "text": "5Mbps CAN-FD"}}},
					},
				},
			},
		},
		Relations: []reqif.MappedRelation{
			{
				ID:       "rel-exp-1",
				TypeID:   "exposes",
				TypeName: "exposes",
				SourceID: "if-can-001",
				TargetID: "comp-tja1043",
				Attributes: map[string]any{
					"df_anchored_source_rev": int64(3),
					"df_anchored_target_rev": int64(2),
					"df_manual_suspect":      false,
				},
			},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID:       "spec-pbs",
				LongName: "Vehicle Physical Architecture (PBS)",
				ViewKind: "physical",
				Children: []reqif.MappedHierarchyNode{
					{ID: "node-bms-u1", ObjectID: "comp-tja1043", InstanceKey: "BMS.U1"},
					{ID: "node-mcu-u3", ObjectID: "comp-tja1043", InstanceKey: "MCU.U3"},
				},
			},
			{
				ID:       "spec-icd",
				LongName: "Vehicle ICD",
				Children: []reqif.MappedHierarchyNode{
					{ID: "h-if-1", ObjectID: "if-can-001"},
				},
			},
		},
	}

	built, _, _, err := reqif.BuildDocument(input, profile, reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatalf("BuildDocument: %v", err)
	}
	if warnings := built.Validate(); len(warnings) != 0 {
		t.Fatalf("expected 0 validation warnings, got %+v", warnings)
	}
	rawXML, err := reqif.EncodeXML(built, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML: %v", err)
	}
	// OMG ReqIF 1.2 XSD requires EMBEDDED-VALUE/@KEY to be xsd:integer; multi-valued string enum
	// options must NOT emit non-integer KEY="..." attributes.
	if strings.Contains(string(rawXML), `EMBEDDED-VALUE`) {
		t.Fatalf("string-labeled enum options must not emit non-integer EMBEDDED-VALUE KEY: %s", rawXML)
	}
	decoded, err := reqif.DecodeXML(rawXML, reqif.DecodeOptions{})
	if err != nil {
		t.Fatalf("DecodeXML: %v", err)
	}
	mapped, err := reqif.MapDocument(decoded, profile, nil)
	if err != nil {
		t.Fatalf("MapDocument: %v", err)
	}

	// Single Component definition must survive without duplication while both occurrence instance keys round-trip.
	if len(mapped.Objects) != 2 {
		t.Fatalf("expected 2 spec objects (no component duplication), got %d", len(mapped.Objects))
	}
	byID := map[string]reqif.MappedObject{}
	for _, o := range mapped.Objects {
		byID[o.ID] = o
	}
	if byID["comp-tja1043"].RoleKind != reqif.RoleComponent || byID["comp-tja1043"].Attributes["safetyLevel"] != "ASIL-D" {
		t.Fatalf("component mapping or custom attributes lost: %+v", byID["comp-tja1043"])
	}
	if byID["if-can-001"].RoleKind != reqif.RoleInterfaceReq {
		t.Fatalf("interface_req role lost: %+v", byID["if-can-001"])
	}
	if len(mapped.Specifications) != 2 || mapped.Specifications[0].ViewKind != "physical" {
		t.Fatalf("architecture viewKind not preserved: %+v", mapped.Specifications)
	}
	pbsChildren := mapped.Specifications[0].Children
	if len(pbsChildren) != 2 || pbsChildren[0].InstanceKey != "BMS.U1" || pbsChildren[1].InstanceKey != "MCU.U3" ||
		pbsChildren[0].ObjectID != "comp-tja1043" || pbsChildren[1].ObjectID != "comp-tja1043" {
		t.Fatalf("multi-occurrence PBS instance keys not preserved: %+v", pbsChildren)
	}
	if len(mapped.Relations) != 1 || mapped.Relations[0].TypeID != "exposes" ||
		mapped.Relations[0].Attributes["df_anchored_source_rev"] != int64(3) ||
		mapped.Relations[0].Attributes["df_anchored_target_rev"] != int64(2) {
		t.Fatalf("relation dual-end anchor attributes not preserved: %+v", mapped.Relations)
	}
}

func TestBuildAndMapCustomAttributesNoLossNoCollisionAndExactViewKind(t *testing.T) {
	t.Parallel()

	profile := reqif.PolarionDoorsCompatProfile()
	unknownExt := `<VENDOR-META xmlns="https://example.invalid/ext"><TAG>keep</TAG></VENDOR-META>`

	input := reqif.MappedDocument{
		Header: reqif.Header{Identifier: "hdr_robust_1", Title: "Robust RoundTrip"},
		Objects: []reqif.MappedObject{
			{
				ID:         "obj-a",
				RoleKind:   reqif.RoleRequirement,
				ForeignKey: "REQ-001",
				Title:      "Item A",
				CreatedBy:  "alice",
				CreatedOn:  "2026-01-10T10:00:00Z",
				ModifiedBy: "bob",
				ModifiedOn: "2026-02-10T12:30:00+08:00",
				Attributes: map[string]any{
					"voltage": int64(12),                  // int mixed with float on obj-b -> must widen to REAL without dropping
					"mixed":   int64(42),                  // int mixed with string on obj-b -> must widen to STRING with warning
					"tags":    []string{"High", "Safety"}, // multi-valued enum slice -> must round-trip as []string
					"安全等级":    "ASIL-D",                   // non-ASCII attr 1
					"验证方式":    "HIL",                      // non-ASCII attr 2 (same length, must NOT collide)
				},
			},
			{
				ID:         "obj-b",
				RoleKind:   reqif.RoleRequirement,
				ForeignKey: "REQ-002",
				Title:      "Item B",
				Attributes: map[string]any{
					"voltage": float64(12.5),
					"mixed":   "N/A",
					"tags":    []string{"Low"},
					"安全等级":    "ASIL-B",
					"验证方式":    "MIL",
				},
			},
			{
				ID:         "comp-1",
				RoleKind:   reqif.RoleComponent,
				ForeignKey: "CI-001",
				Title:      "FCC Module",
			},
		},
		Relations: []reqif.MappedRelation{
			{
				ID:       "rel-node-1",
				TypeID:   "allocated_to",
				TypeName: "allocated_to",
				SourceID: "obj-a",
				TargetID: "comp-1", // legal SPEC-OBJECT-REF per OMG ReqIF 1.2 XSD
				Attributes: map[string]any{
					"df_source_endpoint_kind":     "spec_object",
					"df_target_endpoint_kind":     "arch_node",
					"df_target_arch_node_id":      "node-lh-fcc",
					"df_anchored_target_rev":      int64(2),
					"df_anchored_target_comp_id":  "comp-1",
					"df_anchored_target_comp_rev": int64(4),
				},
			},
		},
		Specifications: []reqif.MappedSpecification{
			{
				ID:           "spec-func-srs",
				LongName:     "Functional Safety Requirements",
				TypeID:       "st_func_srs",
				SpecTypeName: "Functional Requirements Spec", // must NOT be misclassified as ViewKind="functional"
				Children:     []reqif.MappedHierarchyNode{{ID: "h-a", ObjectID: "obj-a"}},
			},
			{
				ID:           "spec-custom-pbs",
				LongName:     "整车物理BOM视图",
				TypeID:       "st_custom_bom",
				SpecTypeName: "整车物理BOM视图",
				ViewKind:     "physical", // custom name must survive via <DF-SPEC-VIEW-MAP>
				Children:     []reqif.MappedHierarchyNode{{ID: "node-lh-fcc", ObjectID: "comp-1", InstanceKey: "LH-FCC"}},
			},
		},
		RelationGroups: []reqif.MappedRelationGroup{
			{ID: "rg-1", LongName: "Alloc", TypeID: "rgt_alloc", SourceSpecID: "spec-func-srs", TargetSpecID: "spec-custom-pbs", RelationIDs: []string{"rel-node-1"}},
			{ID: "rg-2", LongName: "Alloc2", TypeID: "rgt_alloc", SourceSpecID: "spec-func-srs", TargetSpecID: "spec-custom-pbs"},
		},
		ToolExtensions: []reqif.RawXMLFragment{{InnerXML: unknownExt}},
	}

	built, _, buildWarnings, err := reqif.BuildDocument(input, profile, reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatalf("BuildDocument: %v", err)
	}
	if valWarnings := built.Validate(); len(valWarnings) != 0 {
		t.Fatalf("built document failed OMG Validate(): %+v", valWarnings)
	}
	hasWidenedWarn := false
	for _, w := range buildWarnings {
		if w.Code == "attribute_type_widened_to_string" {
			hasWidenedWarn = true
		}
	}
	if !hasWidenedWarn {
		t.Fatalf("expected attribute_type_widened_to_string warning for conflicting 'mixed' types, got %+v", buildWarnings)
	}

	rawXML, err := reqif.EncodeXML(built, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML: %v", err)
	}
	// OMG ReqIF 1.2 XSD requires EMBEDDED-VALUE/@KEY to be xsd:integer; multi-valued string enum
	// options must NOT emit non-integer KEY="..." attributes.
	if strings.Contains(string(rawXML), `EMBEDDED-VALUE`) {
		t.Fatalf("string-labeled enum options must not emit non-integer EMBEDDED-VALUE KEY: %s", rawXML)
	}
	decoded, err := reqif.DecodeXML(rawXML, reqif.DecodeOptions{})
	if err != nil {
		t.Fatalf("DecodeXML: %v", err)
	}
	mapped, err := reqif.MapDocument(decoded, profile, nil)
	if err != nil {
		t.Fatalf("MapDocument: %v", err)
	}

	// Both unknown vendor extension AND READONLY-ATTRIBUTES must coexist (not mutually exclusive).
	if len(mapped.ReadonlyAttrRefs) == 0 {
		t.Fatalf("READONLY-ATTRIBUTES was dropped when unknown vendor extension was preserved")
	}
	foundVendor := false
	for _, ext := range mapped.ToolExtensions {
		if strings.Contains(ext.InnerXML, "VENDOR-META") {
			foundVendor = true
		}
	}
	if !foundVendor {
		t.Fatalf("unknown vendor extension lost")
	}

	byID := map[string]reqif.MappedObject{}
	for _, o := range mapped.Objects {
		byID[o.ID] = o
	}
	objA := byID["obj-a"]
	objB := byID["obj-b"]
	if objA.ModifiedBy != "bob" || objA.ModifiedOn != "2026-02-10T04:30:00Z" {
		t.Fatalf("ModifiedBy/ModifiedOn lost: %+v", objA)
	}
	if objA.Attributes["voltage"] != float64(12) || objB.Attributes["voltage"] != float64(12.5) {
		t.Fatalf("mixed int/float voltage values lost or mismatched: A=%#v B=%#v", objA.Attributes["voltage"], objB.Attributes["voltage"])
	}
	if objA.Attributes["mixed"] != "42" || objB.Attributes["mixed"] != "N/A" {
		t.Fatalf("widened mixed attribute values lost: A=%#v B=%#v", objA.Attributes["mixed"], objB.Attributes["mixed"])
	}
	tagsA, ok := objA.Attributes["tags"].([]string)
	if !ok || len(tagsA) != 2 || tagsA[0] != "High" || tagsA[1] != "Safety" {
		t.Fatalf("multi-valued enum slice corrupted: %#v", objA.Attributes["tags"])
	}
	if objA.Attributes["安全等级"] != "ASIL-D" || objA.Attributes["验证方式"] != "HIL" ||
		objB.Attributes["安全等级"] != "ASIL-B" || objB.Attributes["验证方式"] != "MIL" {
		t.Fatalf("non-ASCII attribute IDs collided: A=%+v B=%+v", objA.Attributes, objB.Attributes)
	}

	// Exact ViewKind: ordinary spec with "Functional" in name must NOT be misclassified; custom Chinese PBS must round-trip.
	specByID := map[string]reqif.MappedSpecification{}
	for _, s := range mapped.Specifications {
		specByID[s.ID] = s
	}
	if specByID["spec-func-srs"].ViewKind != "" {
		t.Fatalf("ordinary spec 'Functional Requirements Spec' misclassified as ViewKind=%q", specByID["spec-func-srs"].ViewKind)
	}
	if specByID["spec-custom-pbs"].ViewKind != "physical" {
		t.Fatalf("custom Chinese PBS ViewKind lost: got %q, want 'physical'", specByID["spec-custom-pbs"].ViewKind)
	}

	// Arch-node level relation metadata must round-trip cleanly alongside valid SPEC-OBJECT-REF.
	if len(mapped.Relations) != 1 ||
		mapped.Relations[0].Attributes["df_target_endpoint_kind"] != "arch_node" ||
		mapped.Relations[0].Attributes["df_target_arch_node_id"] != "node-lh-fcc" ||
		mapped.Relations[0].Attributes["df_anchored_target_comp_rev"] != int64(4) {
		t.Fatalf("arch_node relation metadata lost: %+v", mapped.Relations)
	}

	// Demoting all specs to ordinary specifications (empty ViewKind) must strip stale DF-SPEC-VIEW-MAP.
	demoted := *mapped
	demoted.Specifications = append([]reqif.MappedSpecification(nil), mapped.Specifications...)
	for i := range demoted.Specifications {
		demoted.Specifications[i].ViewKind = ""
	}
	demotedDoc, _, _, err := reqif.BuildDocument(demoted, profile, reqif.KDocToXHTMLOptions{})
	if err != nil {
		t.Fatalf("BuildDocument demoted: %v", err)
	}
	demotedXML, err := reqif.EncodeXML(demotedDoc, reqif.EncodeOptions{})
	if err != nil {
		t.Fatalf("EncodeXML demoted: %v", err)
	}
	if strings.Contains(string(demotedXML), "DF-SPEC-VIEW-MAP") {
		t.Fatalf("stale DF-SPEC-VIEW-MAP was not stripped when no specification carries ViewKind: %s", demotedXML)
	}
}
