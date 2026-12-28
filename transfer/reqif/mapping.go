package reqif

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/xml"
	"fmt"
	"io"
	"sort"
	"strings"
)

// DocFabricReqIFNamespace is the vendor-neutral extension namespace for DocFabric metadata
// (e.g., architecture view kinds when exporting FBS/LBS/PBS specifications).
const DocFabricReqIFNamespace = "https://docfabric.dev/reqif/xmlns/1.0"

// PresetKind identifies a built-in or custom ReqIF mapping preset.
type PresetKind string

const (
	PresetOMGStandard         PresetKind = "omg_standard"
	PresetPolarionDoorsCompat PresetKind = "polarion_doors_compat"
	PresetCustom              PresetKind = "custom"
)

// RoleKind classifies a SPEC-OBJECT-TYPE semantically without hardcoding host IDs.
// Covers all 10 Specification object roles plus RoleComponent for FBS/LBS/PBS architecture views.
type RoleKind string

const (
	RoleHeading       RoleKind = "heading"
	RoleRequirement   RoleKind = "requirement"
	RoleInterfaceReq  RoleKind = "interface_req"
	RoleDesignItem    RoleKind = "design_item"
	RoleInformation   RoleKind = "information"
	RoleTestCase      RoleKind = "testcase"
	RoleRisk          RoleKind = "risk"
	RoleIssue         RoleKind = "issue"
	RoleChangeRequest RoleKind = "change_request"
	RoleTask          RoleKind = "task"
	RoleComponent     RoleKind = "component"
)

// DefaultCountsInCoverage reports the default SpecType.countsInCoverage policy for role.
func DefaultCountsInCoverage(role RoleKind) bool {
	return role == RoleRequirement || role == RoleInterfaceReq
}

// AttributeMapping maps one ReqIF attribute definition LONG-NAME/ID to a host field name.
type AttributeMapping struct {
	TargetField string `json:"targetField"`
	ReadOnly    bool   `json:"readOnly,omitempty"`
}

// MappingProfile defines configurable type, attribute, enum, and extension handling rules.
type MappingProfile struct {
	ProfileID                     string                                 `json:"profileId"`
	Preset                        PresetKind                             `json:"preset"`
	ObjectTypeMap                 map[string]string                      `json:"objectTypeMap"`
	ObjectTypeRoles               map[string]RoleKind                    `json:"objectTypeRoles,omitempty"`
	DefaultCountsInCoverageByRole map[RoleKind]bool                      `json:"defaultCountsInCoverageByRole,omitempty"`
	RelationTypeMap               map[string]string                      `json:"relationTypeMap"`
	AttributeMapByType            map[string]map[string]AttributeMapping `json:"attributeMapByType"`
	EnumMatchMode                 string                                 `json:"enumMatchMode"`       // "identifier_or_key" | "long_name"
	MissingSchemaPolicy           string                                 `json:"missingSchemaPolicy"` // "ignore_with_warning" | "create_in_preview" | "block"
	MissingObjectPolicy           string                                 `json:"missingObjectPolicy"` // "ignore" | "detach_hierarchy" | "mark_deprecated"
	PreserveUnknownToolExtensions bool                                   `json:"preserveUnknownToolExtensions"`
	EmitReadonlyHints             bool                                   `json:"emitReadonlyHints"`
}

// OMGStandardProfile returns the default OMG ReqIF 1.2 profile where Requirement
// titles map to ReqIF.Name and Heading titles map to ReqIF.ChapterName.
func OMGStandardProfile() MappingProfile {
	return MappingProfile{
		ProfileID: "omg_standard",
		Preset:    PresetOMGStandard,
		ObjectTypeMap: map[string]string{
			"Heading":               "heading",
			"Requirement":           "requirement",
			"System Requirement":    "requirement",
			"Software Requirement":  "requirement",
			"Interface Requirement": "interface_req",
			"Design Item":           "design_item",
			"Information":           "information",
			"Test Case":             "testcase",
			"System Test Case":      "testcase",
			"Risk":                  "risk",
			"Hazard":                "risk",
			"Issue":                 "issue",
			"Defect":                "issue",
			"Change Request":        "change_request",
			"Task":                  "task",
			"Component":             "component",
			"Architecture Element":  "component",
		},
		ObjectTypeRoles: map[string]RoleKind{
			"Heading":               RoleHeading,
			"Requirement":           RoleRequirement,
			"System Requirement":    RoleRequirement,
			"Software Requirement":  RoleRequirement,
			"Interface Requirement": RoleInterfaceReq,
			"Design Item":           RoleDesignItem,
			"Information":           RoleInformation,
			"Test Case":             RoleTestCase,
			"System Test Case":      RoleTestCase,
			"Risk":                  RoleRisk,
			"Hazard":                RoleRisk,
			"Issue":                 RoleIssue,
			"Defect":                RoleIssue,
			"Change Request":        RoleChangeRequest,
			"Task":                  RoleTask,
			"Component":             RoleComponent,
			"Architecture Element":  RoleComponent,
		},
		DefaultCountsInCoverageByRole: map[RoleKind]bool{
			RoleRequirement:   true,
			RoleInterfaceReq:  true,
			RoleHeading:       false,
			RoleDesignItem:    false,
			RoleInformation:   false,
			RoleTestCase:      false,
			RoleRisk:          false,
			RoleIssue:         false,
			RoleChangeRequest: false,
			RoleTask:          false,
			RoleComponent:     false,
		},
		RelationTypeMap: map[string]string{
			"allocated_to": "allocated_to",
			"exposes":      "exposes",
			"consumes":     "consumes",
			"derives_from": "derives_from",
			"has_hazard":   "has_hazard",
			"mitigates":    "mitigates",
			"realized_by":  "realized_by",
			"verifies":     "verifies",
			"triggered_by": "triggered_by",
			"affects":      "affects",
			"refines":      "refines",
			"satisfies":    "satisfies",
		},
		AttributeMapByType: map[string]map[string]AttributeMapping{
			"heading": {
				"ReqIF.ChapterName":      {TargetField: "title"},
				"ReqIF.ForeignID":        {TargetField: "foreignKey"},
				"ReqIF.Text":             {TargetField: "bodyKdoc"},
				"ReqIF.ForeignCreatedBy": {TargetField: "createdBy", ReadOnly: true},
				"ReqIF.ForeignCreatedOn": {TargetField: "createdOn", ReadOnly: true},
			},
			"*": {
				"ReqIF.Name":              {TargetField: "title"},
				"ReqIF.ChapterName":       {TargetField: "title"},
				"ReqIF.Text":              {TargetField: "bodyKdoc"},
				"ReqIF.ForeignID":         {TargetField: "foreignKey"},
				"ReqIF.ForeignCreatedBy":  {TargetField: "createdBy", ReadOnly: true},
				"ReqIF.ForeignCreatedOn":  {TargetField: "createdOn", ReadOnly: true},
				"ReqIF.ForeignModifiedBy": {TargetField: "modifiedBy", ReadOnly: true},
				"ReqIF.ForeignModifiedOn": {TargetField: "modifiedOn", ReadOnly: true},
			},
		},
		EnumMatchMode:                 "identifier_or_key",
		MissingSchemaPolicy:           "ignore_with_warning",
		MissingObjectPolicy:           "ignore",
		PreserveUnknownToolExtensions: true,
		EmitReadonlyHints:             false,
	}
}

// PolarionDoorsCompatProfile returns the compatibility profile for Siemens Polarion ALM
// and IBM DOORS Classic exports where Requirement titles map to ReqIF.ChapterName,
// ReqIF.ForeignID is explicitly preserved, and vendor TOOL-EXTENSIONS are passed through.
func PolarionDoorsCompatProfile() MappingProfile {
	p := OMGStandardProfile()
	p.ProfileID = "polarion_doors_compat"
	p.Preset = PresetPolarionDoorsCompat
	p.EmitReadonlyHints = true
	p.PreserveUnknownToolExtensions = true
	p.ObjectTypeMap["Polarion Live Document"] = "specification"
	p.ObjectTypeMap["Software Test Case"] = "testcase"
	p.ObjectTypeRoles["Software Test Case"] = RoleTestCase
	p.AttributeMapByType["*"] = map[string]AttributeMapping{
		"ReqIF.ChapterName":       {TargetField: "title"},
		"ReqIF.Name":              {TargetField: "title"},
		"ReqIF.Text":              {TargetField: "bodyKdoc"},
		"ReqIF.ForeignID":         {TargetField: "foreignKey"},
		"ReqIF.ForeignCreatedBy":  {TargetField: "createdBy", ReadOnly: true},
		"ReqIF.ForeignCreatedOn":  {TargetField: "createdOn", ReadOnly: true},
		"ReqIF.ForeignModifiedBy": {TargetField: "modifiedBy", ReadOnly: true},
		"ReqIF.ForeignModifiedOn": {TargetField: "modifiedOn", ReadOnly: true},
	}
	return p
}

// DetectPreset inspects document headers, datatype IDs, extensions, and spec types
// to recommend omg_standard vs polarion_doors_compat.
func DetectPreset(doc *Document) PresetKind {
	if doc == nil {
		return PresetOMGStandard
	}
	toolLower := strings.ToLower(doc.Header.SourceToolID + " " + doc.Header.ReqIFToolID)
	if strings.Contains(toolLower, "polarion") || strings.Contains(toolLower, "doors") {
		return PresetPolarionDoorsCompat
	}
	for _, dt := range doc.Content.Datatypes {
		if strings.HasPrefix(strings.ToLower(dt.Identifier), "polarion_") {
			return PresetPolarionDoorsCompat
		}
	}
	for _, ext := range doc.ToolExtensions {
		if strings.Contains(ext.InnerXML, "DOORS-RIF-DEFINITION") ||
			strings.Contains(ext.InnerXML, "POLARION-REQIF-DEFINITION") ||
			strings.Contains(ext.InnerXML, "READONLY-ATTRIBUTES") {
			return PresetPolarionDoorsCompat
		}
	}
	for _, st := range doc.Content.SpecTypes {
		if st.Kind != SpecTypeObject {
			continue
		}
		if strings.EqualFold(st.LongName, "Heading") {
			continue
		}
		hasChapter := false
		hasName := false
		for _, ad := range st.SpecAttributes {
			if ad.LongName == "ReqIF.ChapterName" {
				hasChapter = true
			}
			if ad.LongName == "ReqIF.Name" {
				hasName = true
			}
		}
		if hasChapter && !hasName {
			return PresetPolarionDoorsCompat
		}
	}
	return PresetOMGStandard
}

const maxExtensionTokens = 100_000

// ExtractReadonlyAttributeRefs extracts all attribute definition identifiers listed
// inside <READONLY-ATTRIBUTES> elements in ToolExtensions.
func ExtractReadonlyAttributeRefs(doc *Document) map[string]bool {
	out := make(map[string]bool)
	if doc == nil {
		return out
	}
	for _, ext := range doc.ToolExtensions {
		if !strings.Contains(ext.InnerXML, "READONLY-ATTRIBUTES") {
			continue
		}
		dec := xml.NewDecoder(strings.NewReader(`<__ext>` + ext.InnerXML + `</__ext>`))
		dec.Entity = map[string]string{}
		inRO := 0
		var refText strings.Builder
		captureRef := false
		tokens := 0
		for {
			tok, err := dec.Token()
			if err == io.EOF || err != nil {
				break
			}
			tokens++
			if tokens > maxExtensionTokens {
				break
			}
			switch t := tok.(type) {
			case xml.StartElement:
				if t.Name.Local == "READONLY-ATTRIBUTES" {
					inRO++
				} else if inRO > 0 && strings.HasPrefix(t.Name.Local, "ATTRIBUTE-DEFINITION-") && strings.HasSuffix(t.Name.Local, "-REF") {
					captureRef = true
					refText.Reset()
				}
			case xml.EndElement:
				if t.Name.Local == "READONLY-ATTRIBUTES" && inRO > 0 {
					inRO--
				} else if captureRef && strings.HasPrefix(t.Name.Local, "ATTRIBUTE-DEFINITION-") && strings.HasSuffix(t.Name.Local, "-REF") {
					if ref := strings.TrimSpace(refText.String()); ref != "" {
						out[ref] = true
					}
					captureRef = false
				}
			case xml.CharData:
				if captureRef {
					refText.Write(t)
				}
			}
		}
	}
	return out
}

// ExtractSpecViewKinds parses DocFabric <DF-SPEC-VIEW-MAP> tool extensions to restore
// specification architecture view kinds ("functional" | "logical" | "physical") unambiguously.
func ExtractSpecViewKinds(doc *Document) map[string]string {
	out := make(map[string]string)
	if doc == nil {
		return out
	}
	for _, ext := range doc.ToolExtensions {
		if !strings.Contains(ext.InnerXML, "DF-SPEC-VIEW-MAP") {
			continue
		}
		dec := xml.NewDecoder(strings.NewReader(`<__ext>` + ext.InnerXML + `</__ext>`))
		dec.Entity = map[string]string{}
		inMap := 0
		tokens := 0
		for {
			tok, err := dec.Token()
			if err == io.EOF || err != nil {
				break
			}
			tokens++
			if tokens > maxExtensionTokens {
				break
			}
			switch t := tok.(type) {
			case xml.StartElement:
				if t.Name.Local == "DF-SPEC-VIEW-MAP" {
					inMap++
				} else if inMap > 0 && t.Name.Local == "SPEC-VIEW" {
					var specRef, viewKind string
					for _, a := range t.Attr {
						switch a.Name.Local {
						case "SPECIFICATION-REF":
							specRef = strings.TrimSpace(a.Value)
						case "VIEW-KIND":
							viewKind = strings.ToLower(strings.TrimSpace(a.Value))
						}
					}
					if specRef != "" && (viewKind == "functional" || viewKind == "logical" || viewKind == "physical") {
						out[specRef] = viewKind
					}
				}
			case xml.EndElement:
				if t.Name.Local == "DF-SPEC-VIEW-MAP" && inMap > 0 {
					inMap--
				}
			}
		}
	}
	return out
}

// BuildSpecViewMapExtension builds a vendor-neutral <DF-SPEC-VIEW-MAP> extension fragment.
func BuildSpecViewMapExtension(viewKinds map[string]string) RawXMLFragment {
	keys := make([]string, 0, len(viewKinds))
	for k, v := range viewKinds {
		if k != "" && v != "" {
			keys = append(keys, k)
		}
	}
	sort.Strings(keys)
	var b strings.Builder
	fmt.Fprintf(&b, `<DF-SPEC-VIEW-MAP xmlns="%s">`, DocFabricReqIFNamespace)
	for _, specID := range keys {
		fmt.Fprintf(&b, `<SPEC-VIEW SPECIFICATION-REF="%s" VIEW-KIND="%s"/>`,
			xmlEscapeText(specID), xmlEscapeText(viewKinds[specID]))
	}
	b.WriteString(`</DF-SPEC-VIEW-MAP>`)
	return RawXMLFragment{InnerXML: b.String()}
}

// BuildReadonlyAttributesExtension builds a DOORS-compatible READONLY-ATTRIBUTES fragment.
func BuildReadonlyAttributesExtension(defs []AttributeDefinition) RawXMLFragment {
	sorted := append([]AttributeDefinition(nil), defs...)
	sort.SliceStable(sorted, func(i, j int) bool {
		return sorted[i].Identifier < sorted[j].Identifier
	})
	var b strings.Builder
	fmt.Fprintf(&b, `<READONLY-ATTRIBUTES xmlns="%s">`, DoorsReqIFNamespace)
	for _, ad := range sorted {
		refTag := attrDefRefTag(ad.Kind)
		if refTag == "" || ad.Identifier == "" {
			continue
		}
		fmt.Fprintf(&b, `<%s xmlns="%s">%s</%s>`, refTag, ReqIFNamespace, xmlEscapeText(ad.Identifier), refTag)
	}
	b.WriteString(`</READONLY-ATTRIBUTES>`)
	return RawXMLFragment{InnerXML: b.String()}
}

func attrDefRefTag(kind DatatypeKind) string {
	switch kind {
	case DatatypeString:
		return "ATTRIBUTE-DEFINITION-STRING-REF"
	case DatatypeInteger:
		return "ATTRIBUTE-DEFINITION-INTEGER-REF"
	case DatatypeReal:
		return "ATTRIBUTE-DEFINITION-REAL-REF"
	case DatatypeBoolean:
		return "ATTRIBUTE-DEFINITION-BOOLEAN-REF"
	case DatatypeDate:
		return "ATTRIBUTE-DEFINITION-DATE-REF"
	case DatatypeEnumeration:
		return "ATTRIBUTE-DEFINITION-ENUMERATION-REF"
	case DatatypeXHTML:
		return "ATTRIBUTE-DEFINITION-XHTML-REF"
	default:
		return ""
	}
}

// AttributeMeta captures datatype precision and editability for diffing.
type AttributeMeta struct {
	Kind        DatatypeKind
	Accuracy    *int
	IsEditable  bool
	MultiValued bool
}

// MapOptions configures MapDocumentWithOptions including asset fingerprint restoration.
type MapOptions struct {
	PackageFiles      map[string][]byte
	KnownFingerprints map[string]AssetFingerprint
	BaseReqIFPath     string
}

// MappedDocument is the host-agnostic view produced by applying a MappingProfile to a ReqIF Document.
type MappedDocument struct {
	Header            Header
	Preset            PresetKind
	Objects           []MappedObject
	Relations         []MappedRelation
	Specifications    []MappedSpecification
	RelationGroups    []MappedRelationGroup
	ReadonlyAttrRefs  map[string]bool
	AttrMetaByType    map[string]map[string]AttributeMeta
	ToolExtensions    []RawXMLFragment
	MediaFiles        map[string][]byte
	AssetFingerprints map[string]AssetFingerprint
	Warnings          []ConversionWarning
}

// MappedObject represents a mapped ReqIF SPEC-OBJECT.
type MappedObject struct {
	ID         string
	TypeID     string
	TypeName   string
	RoleKind   RoleKind
	ForeignKey string
	Title      string
	BodyKDoc   map[string]any
	RawXHTML   string
	CreatedBy  string
	CreatedOn  string
	ModifiedBy string
	ModifiedOn string
	LastChange string
	Attributes map[string]any
}

// MappedSpecification represents a mapped SPECIFICATION with its SpecHierarchy tree.
type MappedSpecification struct {
	ID           string
	LongName     string
	TypeID       string
	SpecTypeName string
	// ViewKind identifies architecture-view specifications ("functional" | "logical" | "physical");
	// empty for ordinary requirements specifications.
	ViewKind string
	Children []MappedHierarchyNode
}

// MappedHierarchyNode represents a tree node inside MappedSpecification.
type MappedHierarchyNode struct {
	ID          string
	ObjectID    string
	InstanceKey string
	IsEditable  *bool
	Children    []MappedHierarchyNode
}

// MappedRelation represents a directed SPEC-RELATION edge.
type MappedRelation struct {
	ID         string
	TypeID     string
	TypeName   string
	SourceID   string
	TargetID   string
	Attributes map[string]any
}

// MappedRelationGroup represents a RELATION-GROUP.
type MappedRelationGroup struct {
	ID           string
	LongName     string
	TypeID       string
	SourceSpecID string
	TargetSpecID string
	RelationIDs  []string
}

// MapDocument applies profile to doc and decodes XHTML values into validated KDoc V1 documents.
func MapDocument(doc *Document, profile MappingProfile, pkgFiles map[string][]byte) (*MappedDocument, error) {
	return MapDocumentWithOptions(doc, profile, MapOptions{PackageFiles: pkgFiles})
}

// MapDocumentWithOptions applies profile to doc with optional asset fingerprint restoration
// and relative baseReqIFPath resolution for <xhtml:object> media inside .reqifz bundles.
func MapDocumentWithOptions(doc *Document, profile MappingProfile, opts MapOptions) (*MappedDocument, error) {
	if doc == nil {
		return nil, fmt.Errorf("%w: nil document", ErrInvalidReqIF)
	}
	res := &MappedDocument{
		Header:            doc.Header,
		Preset:            profile.Preset,
		ReadonlyAttrRefs:  ExtractReadonlyAttributeRefs(doc),
		AttrMetaByType:    make(map[string]map[string]AttributeMeta),
		MediaFiles:        opts.PackageFiles,
		AssetFingerprints: make(map[string]AssetFingerprint),
	}
	if profile.PreserveUnknownToolExtensions && len(doc.ToolExtensions) > 0 {
		res.ToolExtensions = append([]RawXMLFragment(nil), doc.ToolExtensions...)
	}

	datatypes := make(map[string]*DatatypeDefinition, len(doc.Content.Datatypes))
	for i := range doc.Content.Datatypes {
		dt := &doc.Content.Datatypes[i]
		datatypes[dt.Identifier] = dt
	}
	specTypes := make(map[string]*SpecType, len(doc.Content.SpecTypes))
	attrDefs := make(map[string]*AttributeDefinition)
	for i := range doc.Content.SpecTypes {
		st := &doc.Content.SpecTypes[i]
		specTypes[st.Identifier] = st
		typeMeta := make(map[string]AttributeMeta, len(st.SpecAttributes))
		for j := range st.SpecAttributes {
			ad := &st.SpecAttributes[j]
			attrDefs[ad.Identifier] = ad
			editable := true
			if ad.IsEditable != nil {
				editable = *ad.IsEditable
			}
			isPolarionContentOverride := profile.Preset == PresetPolarionDoorsCompat &&
				ad.IsEditable != nil && *ad.IsEditable &&
				(ad.LongName == "ReqIF.Text" || ad.LongName == "ReqIF.Name" || ad.LongName == "ReqIF.ChapterName")
			if res.ReadonlyAttrRefs[ad.Identifier] && !isPolarionContentOverride {
				editable = false
			}
			var acc *int
			if dt := datatypes[ad.DatatypeRef]; dt != nil && dt.Accuracy != nil {
				v := *dt.Accuracy
				acc = &v
			}
			multi := ad.MultiValued != nil && *ad.MultiValued
			typeMeta[ad.LongName] = AttributeMeta{
				Kind:        ad.Kind,
				Accuracy:    acc,
				IsEditable:  editable,
				MultiValued: multi,
			}
		}
		res.AttrMetaByType[st.Identifier] = typeMeta
		if st.LongName != "" {
			res.AttrMetaByType[st.LongName] = typeMeta
		}
	}

	for _, obj := range doc.Content.SpecObjects {
		st := specTypes[obj.TypeRef]
		typeName := ""
		if st != nil {
			typeName = st.LongName
		}
		mappedType := lookupType(profile.ObjectTypeMap, obj.TypeRef, typeName)
		role := lookupRole(profile.ObjectTypeRoles, obj.TypeRef, typeName, mappedType)
		mo := MappedObject{
			ID:         obj.Identifier,
			TypeID:     mappedType,
			TypeName:   typeName,
			RoleKind:   role,
			LastChange: obj.LastChange,
			Attributes: make(map[string]any),
		}
		if mo.TypeID == "" {
			mo.TypeID = obj.TypeRef
			res.Warnings = append(res.Warnings, ConversionWarning{
				Code:    "unmapped_spec_object_type",
				Message: fmt.Sprintf("SPEC-OBJECT-TYPE %q (%s) not mapped in profile %q", typeName, obj.TypeRef, profile.ProfileID),
				BlockID: obj.Identifier,
			})
		}

		// Record title candidates so preset precedence (Name vs ChapterName) is respected.
		var nameTitle, chapterTitle string
		for _, v := range obj.Values {
			ad := attrDefs[v.DefinitionRef]
			attrName := v.DefinitionRef
			var dt *DatatypeDefinition
			if ad != nil {
				attrName = ad.LongName
				dt = datatypes[ad.DatatypeRef]
			}
			val, err := decodeMappedValue(v, dt, ad, profile.EnumMatchMode)
			if err != nil {
				return nil, err
			}
			if ad != nil {
				switch ad.LongName {
				case "ReqIF.Name":
					if s, ok := val.(string); ok {
						nameTitle = s
					}
				case "ReqIF.ChapterName":
					if s, ok := val.(string); ok {
						chapterTitle = s
					}
				}
			}
			if v.Kind == DatatypeXHTML && (attrName == "ReqIF.Text" || targetFieldForAttr(profile, mo.TypeID, attrName) == "bodyKdoc") {
				mo.RawXHTML = v.XHTMLValue
				conv, err := XHTMLToKDoc(v.XHTMLValue, XHTMLToKDocOptions{
					BaseReqIFPath:     opts.BaseReqIFPath,
					PackageFiles:      opts.PackageFiles,
					KnownFingerprints: opts.KnownFingerprints,
				})
				if err != nil {
					return nil, err
				}
				mo.BodyKDoc = conv.Body
				for _, m := range conv.Media {
					res.AssetFingerprints[m.AssetID] = m.Fingerprint
				}
				res.Warnings = append(res.Warnings, conv.Warnings...)
				continue
			}

			field := targetFieldForAttr(profile, mo.TypeID, attrName)
			switch field {
			case "foreignKey":
				if s, ok := val.(string); ok {
					mo.ForeignKey = s
				}
			case "title":
				if s, ok := val.(string); ok && mo.Title == "" {
					mo.Title = s
				}
			case "createdBy":
				if s, ok := val.(string); ok {
					mo.CreatedBy = s
				}
			case "createdOn":
				if s, ok := val.(string); ok {
					mo.CreatedOn = s
				}
			case "modifiedBy":
				if s, ok := val.(string); ok {
					mo.ModifiedBy = s
				}
			case "modifiedOn":
				if s, ok := val.(string); ok {
					mo.ModifiedOn = s
				}
			default:
				mo.Attributes[attrName] = val
			}
		}

		// Apply preset-specific title precedence.
		if role == RoleHeading {
			if chapterTitle != "" {
				mo.Title = chapterTitle
			} else if nameTitle != "" {
				mo.Title = nameTitle
			}
		} else if profile.Preset == PresetPolarionDoorsCompat {
			if chapterTitle != "" {
				mo.Title = chapterTitle
			} else if nameTitle != "" {
				mo.Title = nameTitle
			}
		} else {
			if nameTitle != "" {
				mo.Title = nameTitle
			} else if chapterTitle != "" {
				mo.Title = chapterTitle
			}
		}
		res.Objects = append(res.Objects, mo)
	}

	for _, rel := range doc.Content.SpecRelations {
		st := specTypes[rel.TypeRef]
		typeName := ""
		if st != nil {
			typeName = st.LongName
		}
		mappedRelType := lookupType(profile.RelationTypeMap, rel.TypeRef, typeName)
		if mappedRelType == "" {
			mappedRelType = rel.TypeRef
		}
		attrs := make(map[string]any)
		for _, v := range rel.Values {
			ad := attrDefs[v.DefinitionRef]
			name := v.DefinitionRef
			var dt *DatatypeDefinition
			if ad != nil {
				name = ad.LongName
				dt = datatypes[ad.DatatypeRef]
			}
			val, err := decodeMappedValue(v, dt, ad, profile.EnumMatchMode)
			if err != nil {
				return nil, err
			}
			attrs[name] = val
		}
		res.Relations = append(res.Relations, MappedRelation{
			ID:         rel.Identifier,
			TypeID:     mappedRelType,
			TypeName:   typeName,
			SourceID:   rel.SourceRef,
			TargetID:   rel.TargetRef,
			Attributes: attrs,
		})
	}

	specViewKinds := ExtractSpecViewKinds(doc)
	for _, spec := range doc.Content.Specifications {
		specTypeName := ""
		if st := specTypes[spec.TypeRef]; st != nil {
			specTypeName = st.LongName
		}
		vk := specViewKinds[spec.Identifier]
		if vk == "" {
			vk = inferArchitectureViewKindExact(spec.TypeRef, specTypeName)
		}
		res.Specifications = append(res.Specifications, MappedSpecification{
			ID:           spec.Identifier,
			LongName:     spec.LongName,
			TypeID:       spec.TypeRef,
			SpecTypeName: specTypeName,
			ViewKind:     vk,
			Children:     mapHierarchies(spec.Children),
		})
	}

	for _, rg := range doc.Content.SpecRelationGroups {
		res.RelationGroups = append(res.RelationGroups, MappedRelationGroup{
			ID:           rg.Identifier,
			LongName:     rg.LongName,
			TypeID:       rg.TypeRef,
			SourceSpecID: rg.SourceSpecificationRef,
			TargetSpecID: rg.TargetSpecificationRef,
			RelationIDs:  append([]string(nil), rg.SpecRelationRefs...),
		})
	}

	return res, nil
}

// BuildDocument serializes a MappedDocument back into an OMG ReqIF 1.2 Document
// using profile preset rules (e.g. ReqIF.Name for omg_standard vs ReqIF.ChapterName
// for polarion_doors_compat).
func BuildDocument(input MappedDocument, profile MappingProfile, xhtmlOpts KDocToXHTMLOptions) (*Document, map[string][]byte, []ConversionWarning, error) {
	doc := &Document{
		Header: input.Header,
	}
	if doc.Header.Identifier == "" {
		doc.Header.Identifier = "reqif_header_1"
	}
	if doc.Header.ReqIFVersion == "" {
		doc.Header.ReqIFVersion = "1.0"
	}
	mediaFiles := make(map[string][]byte)
	var warnings []ConversionWarning

	const (
		dtStrID   = "dt_string"
		dtIntID   = "dt_integer"
		dtRealID  = "dt_real"
		dtBoolID  = "dt_boolean"
		dtXHTMLID = "dt_xhtml"
		dtDateID  = "dt_date"
		specTypID = "st_specification"
	)
	doc.Content.Datatypes = []DatatypeDefinition{
		{Kind: DatatypeString, Identifier: dtStrID, LongName: "String", MaxLength: int64Ptr(999999999)},
		{Kind: DatatypeInteger, Identifier: dtIntID, LongName: "Integer"},
		{Kind: DatatypeReal, Identifier: dtRealID, LongName: "Real"},
		{Kind: DatatypeBoolean, Identifier: dtBoolID, LongName: "Boolean"},
		{Kind: DatatypeXHTML, Identifier: dtXHTMLID, LongName: "XHTML"},
		{Kind: DatatypeDate, Identifier: dtDateID, LongName: "Date"},
	}

	typeIdx := make(map[string]int)
	addSpecType := func(st SpecType) int {
		if idx, ok := typeIdx[st.Identifier]; ok {
			return idx
		}
		idx := len(doc.Content.SpecTypes)
		doc.Content.SpecTypes = append(doc.Content.SpecTypes, st)
		typeIdx[st.Identifier] = idx
		return idx
	}
	addSpecType(SpecType{
		Kind:       SpecTypeSpecification,
		Identifier: specTypID,
		LongName:   "Specification",
	})

	var readonlyDefs []AttributeDefinition
	usedAttrIDsByType := make(map[int]map[string]bool)
	allocAttrID := func(stIdx int, attrName string) string {
		stID := doc.Content.SpecTypes[stIdx].Identifier
		if usedAttrIDsByType[stIdx] == nil {
			usedAttrIDsByType[stIdx] = make(map[string]bool)
			for _, existing := range doc.Content.SpecTypes[stIdx].SpecAttributes {
				usedAttrIDsByType[stIdx][existing.Identifier] = true
			}
		}
		base := stID + "_attr_" + sanitizeAttrIDWithHash(attrName)
		cand := base
		for suffix := 2; usedAttrIDsByType[stIdx][cand]; suffix++ {
			cand = fmt.Sprintf("%s_%d", base, suffix)
		}
		usedAttrIDsByType[stIdx][cand] = true
		return cand
	}

	type customAttrPlan struct {
		def       AttributeDefinition
		enumValue map[string]string // option label -> ENUM-VALUE.Identifier
	}
	customPlansByType := make(map[int]map[string]customAttrPlan)

	registerCustomAttrsForType := func(stIdx int, attrMaps []map[string]any, skipBuiltins bool) {
		if len(attrMaps) == 0 {
			return
		}
		stID := doc.Content.SpecTypes[stIdx].Identifier
		// Collect all distinct non-nil values per attribute name.
		type agg struct {
			hasStr, hasInt, hasFloat, hasBool, hasSlice, hasOther bool
			enumOptions                                           map[string]bool
		}
		byName := make(map[string]*agg)
		for _, m := range attrMaps {
			for k, v := range m {
				if v == nil || (skipBuiltins && isBuiltinReqIFAttrName(k)) {
					continue
				}
				a := byName[k]
				if a == nil {
					a = &agg{enumOptions: make(map[string]bool)}
					byName[k] = a
				}
				switch tv := v.(type) {
				case string:
					a.hasStr = true
				case int, int64, int32, uint, uint64, uint32:
					a.hasInt = true
				case float64, float32:
					a.hasFloat = true
				case bool:
					a.hasBool = true
				case []string:
					a.hasSlice = true
					for _, opt := range tv {
						a.enumOptions[opt] = true
					}
				case []any:
					allStr := true
					for _, elem := range tv {
						if s, ok := elem.(string); ok {
							a.enumOptions[s] = true
						} else {
							allStr = false
						}
					}
					if allStr {
						a.hasSlice = true
					} else {
						a.hasOther = true
					}
				default:
					a.hasOther = true
				}
			}
		}
		if len(byName) == 0 {
			return
		}
		if customPlansByType[stIdx] == nil {
			customPlansByType[stIdx] = make(map[string]customAttrPlan)
		}
		names := make([]string, 0, len(byName))
		for k := range byName {
			names = append(names, k)
		}
		sort.Strings(names)
		for _, name := range names {
			a := byName[name]
			if _, exists := customPlansByType[stIdx][name]; exists {
				continue
			}
			// Check if SpecType already defines an attribute with this LongName.
			alreadyDefined := false
			for _, existing := range doc.Content.SpecTypes[stIdx].SpecAttributes {
				if existing.LongName == name {
					customPlansByType[stIdx][name] = customAttrPlan{def: existing}
					alreadyDefined = true
					break
				}
			}
			if alreadyDefined {
				continue
			}

			kindCount := 0
			if a.hasStr {
				kindCount++
			}
			if a.hasInt || a.hasFloat {
				kindCount++
			}
			if a.hasBool {
				kindCount++
			}
			if a.hasSlice {
				kindCount++
			}
			if a.hasOther {
				kindCount++
			}

			adID := allocAttrID(stIdx, name)
			var ad AttributeDefinition
			var enumMap map[string]string
			switch {
			case kindCount > 1 || a.hasOther:
				ad = AttributeDefinition{
					Kind: DatatypeString, Identifier: adID, LongName: name,
					DatatypeRef: dtStrID, IsEditable: boolPtr(true),
				}
				if kindCount > 1 {
					warnings = append(warnings, ConversionWarning{
						Code:    "attribute_type_widened_to_string",
						Message: fmt.Sprintf("custom attribute %q on type %q had conflicting value types; widened to STRING to prevent data loss", name, stID),
						BlockID: stID,
					})
				}
			case a.hasSlice:
				dtEnumID := "dt_enum_" + sanitizeAttrIDWithHash(stID+"::"+name)
				opts := make([]string, 0, len(a.enumOptions))
				for opt := range a.enumOptions {
					opts = append(opts, opt)
				}
				sort.Strings(opts)
				enumMap = make(map[string]string, len(opts))
				specVals := make([]EnumValue, 0, len(opts))
				for idx, opt := range opts {
					evID := fmt.Sprintf("%s_ev_%d_%s", dtEnumID, idx+1, sanitizeAttrIDWithHash(opt))
					enumMap[opt] = evID
					specVals = append(specVals, EnumValue{
						Identifier: evID,
						LongName:   opt,
						// Leave Key empty so xml_encode omits <EMBEDDED-VALUE>; OMG ReqIF 1.2 XSD
						// requires EMBEDDED-VALUE/@KEY to be xsd:integer, never a string label.
					})
				}
				doc.Content.Datatypes = append(doc.Content.Datatypes, DatatypeDefinition{
					Kind:            DatatypeEnumeration,
					Identifier:      dtEnumID,
					LongName:        name,
					SpecifiedValues: specVals,
				})
				ad = AttributeDefinition{
					Kind: DatatypeEnumeration, Identifier: adID, LongName: name,
					DatatypeRef: dtEnumID, IsEditable: boolPtr(true), MultiValued: boolPtr(true),
				}
			case a.hasBool:
				ad = AttributeDefinition{
					Kind: DatatypeBoolean, Identifier: adID, LongName: name,
					DatatypeRef: dtBoolID, IsEditable: boolPtr(true),
				}
			case a.hasFloat:
				ad = AttributeDefinition{
					Kind: DatatypeReal, Identifier: adID, LongName: name,
					DatatypeRef: dtRealID, IsEditable: boolPtr(true),
				}
			case a.hasInt:
				ad = AttributeDefinition{
					Kind: DatatypeInteger, Identifier: adID, LongName: name,
					DatatypeRef: dtIntID, IsEditable: boolPtr(true),
				}
			default:
				ad = AttributeDefinition{
					Kind: DatatypeString, Identifier: adID, LongName: name,
					DatatypeRef: dtStrID, IsEditable: boolPtr(true),
				}
			}
			doc.Content.SpecTypes[stIdx].SpecAttributes = append(doc.Content.SpecTypes[stIdx].SpecAttributes, ad)
			customPlansByType[stIdx][name] = customAttrPlan{def: ad, enumValue: enumMap}
		}
	}

	ensureObjectType := func(role RoleKind, typeID, typeName string) int {
		id := typeID
		if id == "" {
			id = "sot_" + string(role)
		}
		if idx, ok := typeIdx[id]; ok {
			return idx
		}
		name := typeName
		if name == "" {
			name = defaultTypeNameForRole(role)
		}
		titleAttrName := "ReqIF.Name"
		if role == RoleHeading || profile.Preset == PresetPolarionDoorsCompat {
			titleAttrName = "ReqIF.ChapterName"
		}
		attrs := []AttributeDefinition{
			{Kind: DatatypeString, Identifier: id + "_title", LongName: titleAttrName, DatatypeRef: dtStrID, IsEditable: boolPtr(true)},
			{Kind: DatatypeString, Identifier: id + "_foreign_id", LongName: "ReqIF.ForeignID", DatatypeRef: dtStrID, IsEditable: boolPtr(false)},
			{Kind: DatatypeXHTML, Identifier: id + "_text", LongName: "ReqIF.Text", DatatypeRef: dtXHTMLID, IsEditable: boolPtr(true)},
			{Kind: DatatypeString, Identifier: id + "_created_by", LongName: "ReqIF.ForeignCreatedBy", DatatypeRef: dtStrID, IsEditable: boolPtr(false)},
			{Kind: DatatypeDate, Identifier: id + "_created_on", LongName: "ReqIF.ForeignCreatedOn", DatatypeRef: dtDateID, IsEditable: boolPtr(false)},
			{Kind: DatatypeString, Identifier: id + "_modified_by", LongName: "ReqIF.ForeignModifiedBy", DatatypeRef: dtStrID, IsEditable: boolPtr(false)},
			{Kind: DatatypeDate, Identifier: id + "_modified_on", LongName: "ReqIF.ForeignModifiedOn", DatatypeRef: dtDateID, IsEditable: boolPtr(false)},
		}
		st := SpecType{
			Kind:           SpecTypeObject,
			Identifier:     id,
			LongName:       name,
			SpecAttributes: attrs,
		}
		idx := addSpecType(st)
		for _, ad := range attrs {
			if ad.IsEditable != nil && !*ad.IsEditable {
				readonlyDefs = append(readonlyDefs, ad)
			}
		}
		return idx
	}

	// Pre-register object types and unify custom attribute datatypes per SpecType
	// so mixed int/float or multi-valued enum slices never drop values silently.
	objTypeIndices := make([]int, len(input.Objects))
	objAttrMapsByType := make(map[int][]map[string]any)
	for i, obj := range input.Objects {
		stIdx := ensureObjectType(obj.RoleKind, obj.TypeID, obj.TypeName)
		objTypeIndices[i] = stIdx
		if len(obj.Attributes) > 0 {
			objAttrMapsByType[stIdx] = append(objAttrMapsByType[stIdx], obj.Attributes)
		}
	}
	objTypeKeys := make([]int, 0, len(objAttrMapsByType))
	for k := range objAttrMapsByType {
		objTypeKeys = append(objTypeKeys, k)
	}
	sort.Ints(objTypeKeys)
	for _, stIdx := range objTypeKeys {
		registerCustomAttrsForType(stIdx, objAttrMapsByType[stIdx], true)
	}

	// Share one UsedMediaPaths map across all objects so distinct objects never
	// emit colliding files/*.png entries inside the same .reqifz package.
	sharedUsedMediaPaths := make(map[string]bool)
	xhtmlOpts.UsedMediaPaths = sharedUsedMediaPaths

	for i, obj := range input.Objects {
		stIdx := objTypeIndices[i]
		stID := doc.Content.SpecTypes[stIdx].Identifier
		so := SpecObject{
			Identifier: obj.ID,
			LastChange: obj.LastChange,
			TypeRef:    stID,
		}
		if obj.Title != "" {
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeString,
				DefinitionRef: stID + "_title",
				StringValue:   obj.Title,
			})
		}
		if obj.ForeignKey != "" {
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeString,
				DefinitionRef: stID + "_foreign_id",
				StringValue:   obj.ForeignKey,
			})
		}
		if obj.CreatedBy != "" {
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeString,
				DefinitionRef: stID + "_created_by",
				StringValue:   obj.CreatedBy,
			})
		}
		if obj.CreatedOn != "" {
			norm := obj.CreatedOn
			if u, err := NormalizeDateUTC(obj.CreatedOn); err == nil {
				norm = u
			}
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeDate,
				DefinitionRef: stID + "_created_on",
				DateValue:     norm,
			})
		}
		if obj.ModifiedBy != "" {
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeString,
				DefinitionRef: stID + "_modified_by",
				StringValue:   obj.ModifiedBy,
			})
		}
		if obj.ModifiedOn != "" {
			norm := obj.ModifiedOn
			if u, err := NormalizeDateUTC(obj.ModifiedOn); err == nil {
				norm = u
			}
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeDate,
				DefinitionRef: stID + "_modified_on",
				DateValue:     norm,
			})
		}
		if obj.BodyKDoc != nil {
			conv, err := KDocToXHTML(obj.BodyKDoc, xhtmlOpts)
			if err != nil {
				return nil, nil, nil, err
			}
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeXHTML,
				DefinitionRef: stID + "_text",
				XHTMLValue:    conv.XHTML,
			})
			for k, v := range conv.MediaFiles {
				mediaFiles[k] = v
			}
			warnings = append(warnings, conv.Warnings...)
		} else if strings.TrimSpace(obj.RawXHTML) != "" {
			so.Values = append(so.Values, AttributeValue{
				Kind:          DatatypeXHTML,
				DefinitionRef: stID + "_text",
				XHTMLValue:    obj.RawXHTML,
			})
		}
		if len(obj.Attributes) > 0 {
			attrNames := make([]string, 0, len(obj.Attributes))
			for k := range obj.Attributes {
				attrNames = append(attrNames, k)
			}
			sort.Strings(attrNames)
			for _, name := range attrNames {
				val := obj.Attributes[name]
				if val == nil || isBuiltinReqIFAttrName(name) {
					continue
				}
				plan, ok := customPlansByType[stIdx][name]
				if !ok {
					continue
				}
				if av, ok := encodePlannedCustomAttrValue(plan.def, plan.enumValue, val); ok {
					so.Values = append(so.Values, av)
				}
			}
		}
		doc.Content.SpecObjects = append(doc.Content.SpecObjects, so)
	}

	// Pre-register relation types and unify custom attribute datatypes per RelationType.
	relTypeIndices := make([]int, len(input.Relations))
	relAttrMapsByType := make(map[int][]map[string]any)
	for i, rel := range input.Relations {
		rtID := rel.TypeID
		if rtID == "" {
			rtID = "rt_related"
		}
		name := rel.TypeName
		if name == "" {
			name = rtID
		}
		rtIdx := addSpecType(SpecType{
			Kind:       SpecTypeRelation,
			Identifier: rtID,
			LongName:   name,
		})
		relTypeIndices[i] = rtIdx
		if len(rel.Attributes) > 0 {
			relAttrMapsByType[rtIdx] = append(relAttrMapsByType[rtIdx], rel.Attributes)
		}
	}
	relTypeKeys := make([]int, 0, len(relAttrMapsByType))
	for k := range relAttrMapsByType {
		relTypeKeys = append(relTypeKeys, k)
	}
	sort.Ints(relTypeKeys)
	for _, rtIdx := range relTypeKeys {
		registerCustomAttrsForType(rtIdx, relAttrMapsByType[rtIdx], false)
	}

	for i, rel := range input.Relations {
		rtIdx := relTypeIndices[i]
		rtID := doc.Content.SpecTypes[rtIdx].Identifier
		sr := SpecRelation{
			Identifier: rel.ID,
			TypeRef:    rtID,
			SourceRef:  rel.SourceID,
			TargetRef:  rel.TargetID,
		}
		if len(rel.Attributes) > 0 {
			attrNames := make([]string, 0, len(rel.Attributes))
			for k := range rel.Attributes {
				attrNames = append(attrNames, k)
			}
			sort.Strings(attrNames)
			for _, attrName := range attrNames {
				val := rel.Attributes[attrName]
				if val == nil {
					continue
				}
				plan, ok := customPlansByType[rtIdx][attrName]
				if !ok {
					continue
				}
				if av, ok := encodePlannedCustomAttrValue(plan.def, plan.enumValue, val); ok {
					sr.Values = append(sr.Values, av)
				}
			}
		}
		doc.Content.SpecRelations = append(doc.Content.SpecRelations, sr)
	}

	specViewMap := make(map[string]string)
	for _, spec := range input.Specifications {
		stRef := spec.TypeID
		stName := spec.SpecTypeName
		vk := strings.ToLower(strings.TrimSpace(spec.ViewKind))
		if vk == "functional" || vk == "logical" || vk == "physical" {
			specViewMap[spec.ID] = vk
		}
		if stRef == "" {
			if vk != "" {
				stRef = "st_arch_" + vk
			} else {
				stRef = specTypID
			}
		}
		if stName == "" {
			stName = defaultSpecTypeNameForView(vk)
		}
		addSpecType(SpecType{
			Kind:       SpecTypeSpecification,
			Identifier: stRef,
			LongName:   stName,
		})
		doc.Content.Specifications = append(doc.Content.Specifications, Specification{
			Identifier: spec.ID,
			LongName:   spec.LongName,
			TypeRef:    stRef,
			Children:   unmapHierarchies(spec.Children),
		})
	}

	for _, rg := range input.RelationGroups {
		rgtID := rg.TypeID
		if rgtID == "" {
			rgtID = "rgt_default"
		}
		addSpecType(SpecType{
			Kind:       SpecTypeRelationGroup,
			Identifier: rgtID,
			LongName:   "Relation Group",
		})
		doc.Content.SpecRelationGroups = append(doc.Content.SpecRelationGroups, RelationGroup{
			Identifier:             rg.ID,
			LongName:               rg.LongName,
			TypeRef:                rgtID,
			SourceSpecificationRef: rg.SourceSpecID,
			TargetSpecificationRef: rg.TargetSpecID,
			SpecRelationRefs:       append([]string(nil), rg.RelationIDs...),
		})
	}

	hasReadonlyExt := false
	if profile.PreserveUnknownToolExtensions && len(input.ToolExtensions) > 0 {
		for _, ext := range input.ToolExtensions {
			if strings.Contains(ext.InnerXML, "READONLY-ATTRIBUTES") {
				hasReadonlyExt = true
			}
			// Always drop stale DF-SPEC-VIEW-MAP so specifications demoted from architecture
			// views never retain phantom viewKind entries on round-trip.
			if strings.Contains(ext.InnerXML, "DF-SPEC-VIEW-MAP") {
				continue
			}
			doc.ToolExtensions = append(doc.ToolExtensions, ext)
		}
	}
	if profile.EmitReadonlyHints && len(readonlyDefs) > 0 && !hasReadonlyExt {
		doc.ToolExtensions = append(doc.ToolExtensions, BuildReadonlyAttributesExtension(readonlyDefs))
	}
	if len(specViewMap) > 0 {
		doc.ToolExtensions = append(doc.ToolExtensions, BuildSpecViewMapExtension(specViewMap))
	}

	return doc, mediaFiles, warnings, nil
}

func decodeMappedValue(v AttributeValue, dt *DatatypeDefinition, ad *AttributeDefinition, enumMode string) (any, error) {
	switch v.Kind {
	case DatatypeString:
		return v.StringValue, nil
	case DatatypeInteger:
		if v.IntegerValue == nil {
			return nil, nil
		}
		return *v.IntegerValue, nil
	case DatatypeReal:
		if v.RealValue == nil {
			return nil, nil
		}
		return *v.RealValue, nil
	case DatatypeBoolean:
		if v.BooleanValue == nil {
			return nil, nil
		}
		return *v.BooleanValue, nil
	case DatatypeDate:
		if strings.TrimSpace(v.DateValue) == "" {
			return "", nil
		}
		if norm, err := NormalizeDateUTC(v.DateValue); err == nil {
			return norm, nil
		}
		return v.DateValue, nil
	case DatatypeEnumeration:
		multi := ad != nil && ad.MultiValued != nil && *ad.MultiValued
		labels := make([]string, 0, len(v.EnumValueRefs))
		for _, ref := range v.EnumValueRefs {
			labels = append(labels, resolveEnumLabel(dt, ref, enumMode))
		}
		if multi {
			return labels, nil
		}
		if len(labels) == 0 {
			return "", nil
		}
		return labels[0], nil
	case DatatypeXHTML:
		return v.XHTMLValue, nil
	default:
		return nil, nil
	}
}

func resolveEnumLabel(dt *DatatypeDefinition, ref, enumMode string) string {
	if dt == nil {
		return ref
	}
	for _, ev := range dt.SpecifiedValues {
		if ev.Identifier == ref || (ev.Key != "" && ev.Key == ref) {
			if enumMode == "long_name" && ev.LongName != "" {
				return ev.LongName
			}
			if ev.Key != "" {
				return ev.Key
			}
			if ev.LongName != "" {
				return ev.LongName
			}
			return ev.Identifier
		}
	}
	return ref
}

func lookupType(m map[string]string, id, longName string) string {
	if len(m) == 0 {
		return ""
	}
	if v, ok := m[id]; ok {
		return v
	}
	if v, ok := m[longName]; ok {
		return v
	}
	for k, v := range m {
		if strings.EqualFold(k, longName) || strings.EqualFold(k, id) {
			return v
		}
	}
	return ""
}

func lookupRole(m map[string]RoleKind, id, longName, mappedType string) RoleKind {
	for _, key := range []string{id, longName, mappedType} {
		if key == "" {
			continue
		}
		if r, ok := m[key]; ok {
			return r
		}
		for k, r := range m {
			if strings.EqualFold(k, key) {
				return r
			}
		}
	}
	lower := strings.ToLower(longName)
	switch {
	case strings.Contains(lower, "heading"):
		return RoleHeading
	case strings.Contains(lower, "interface"):
		return RoleInterfaceReq
	case strings.Contains(lower, "design"):
		return RoleDesignItem
	case strings.Contains(lower, "info"):
		return RoleInformation
	case strings.Contains(lower, "test"):
		return RoleTestCase
	case strings.Contains(lower, "risk") || strings.Contains(lower, "hazard"):
		return RoleRisk
	case strings.Contains(lower, "change"):
		return RoleChangeRequest
	case strings.Contains(lower, "task"):
		return RoleTask
	case strings.Contains(lower, "component") || strings.Contains(lower, "architecture"):
		return RoleComponent
	case strings.Contains(lower, "issue") || strings.Contains(lower, "defect"):
		return RoleIssue
	default:
		return RoleRequirement
	}
}

func targetFieldForAttr(profile MappingProfile, typeID, attrName string) string {
	if byAttr, ok := profile.AttributeMapByType[typeID]; ok {
		if m, ok := byAttr[attrName]; ok {
			return m.TargetField
		}
	}
	if byAttr, ok := profile.AttributeMapByType["*"]; ok {
		if m, ok := byAttr[attrName]; ok {
			return m.TargetField
		}
	}
	return ""
}

func defaultTypeNameForRole(role RoleKind) string {
	switch role {
	case RoleHeading:
		return "Heading"
	case RoleInterfaceReq:
		return "Interface Requirement"
	case RoleDesignItem:
		return "Design Item"
	case RoleInformation:
		return "Information"
	case RoleTestCase:
		return "Test Case"
	case RoleRisk:
		return "Risk"
	case RoleIssue:
		return "Issue"
	case RoleChangeRequest:
		return "Change Request"
	case RoleTask:
		return "Task"
	case RoleComponent:
		return "Component"
	default:
		return "Requirement"
	}
}

func inferArchitectureViewKindExact(typeRef, typeName string) string {
	switch strings.ToLower(strings.TrimSpace(typeRef)) {
	case "st_arch_functional":
		return "functional"
	case "st_arch_logical":
		return "logical"
	case "st_arch_physical":
		return "physical"
	}
	switch strings.ToLower(strings.TrimSpace(typeName)) {
	case "fbs-view":
		return "functional"
	case "lbs-view":
		return "logical"
	case "pbs-view":
		return "physical"
	default:
		return ""
	}
}

func defaultSpecTypeNameForView(viewKind string) string {
	switch strings.ToLower(strings.TrimSpace(viewKind)) {
	case "functional":
		return "FBS-View"
	case "logical":
		return "LBS-View"
	case "physical":
		return "PBS-View"
	default:
		return "Specification"
	}
}

func isBuiltinReqIFAttrName(name string) bool {
	switch name {
	case "ReqIF.Name", "ReqIF.ChapterName", "ReqIF.Text", "ReqIF.ForeignID",
		"ReqIF.ForeignCreatedBy", "ReqIF.ForeignCreatedOn",
		"ReqIF.ForeignModifiedBy", "ReqIF.ForeignModifiedOn":
		return true
	default:
		return false
	}
}

func encodePlannedCustomAttrValue(ad AttributeDefinition, enumMap map[string]string, val any) (AttributeValue, bool) {
	if val == nil {
		return AttributeValue{}, false
	}
	switch ad.Kind {
	case DatatypeString:
		switch tv := val.(type) {
		case []string:
			return AttributeValue{Kind: DatatypeString, DefinitionRef: ad.Identifier, StringValue: strings.Join(tv, ",")}, true
		default:
			return AttributeValue{Kind: DatatypeString, DefinitionRef: ad.Identifier, StringValue: fmt.Sprint(val)}, true
		}
	case DatatypeInteger:
		var iv int64
		switch n := val.(type) {
		case int:
			iv = int64(n)
		case int64:
			iv = n
		case int32:
			iv = int64(n)
		case uint:
			iv = int64(n)
		case uint64:
			iv = int64(n)
		case uint32:
			iv = int64(n)
		default:
			return AttributeValue{}, false
		}
		return AttributeValue{Kind: DatatypeInteger, DefinitionRef: ad.Identifier, IntegerValue: &iv}, true
	case DatatypeReal:
		var fv float64
		switch n := val.(type) {
		case float64:
			fv = n
		case float32:
			fv = float64(n)
		case int:
			fv = float64(n)
		case int64:
			fv = float64(n)
		case int32:
			fv = float64(n)
		case uint:
			fv = float64(n)
		case uint64:
			fv = float64(n)
		case uint32:
			fv = float64(n)
		default:
			return AttributeValue{}, false
		}
		return AttributeValue{Kind: DatatypeReal, DefinitionRef: ad.Identifier, RealValue: &fv}, true
	case DatatypeBoolean:
		b, ok := val.(bool)
		if !ok {
			return AttributeValue{}, false
		}
		return AttributeValue{Kind: DatatypeBoolean, DefinitionRef: ad.Identifier, BooleanValue: &b}, true
	case DatatypeEnumeration:
		var rawOpts []string
		switch tv := val.(type) {
		case []string:
			rawOpts = tv
		case []any:
			for _, elem := range tv {
				if s, ok := elem.(string); ok {
					rawOpts = append(rawOpts, s)
				}
			}
		case string:
			if tv != "" {
				rawOpts = []string{tv}
			}
		default:
			return AttributeValue{}, false
		}
		refs := make([]string, 0, len(rawOpts))
		for _, opt := range rawOpts {
			if ref, ok := enumMap[opt]; ok {
				refs = append(refs, ref)
			}
		}
		return AttributeValue{Kind: DatatypeEnumeration, DefinitionRef: ad.Identifier, EnumValueRefs: refs}, true
	default:
		return AttributeValue{}, false
	}
}

func sanitizeAttrIDWithHash(name string) string {
	var prefix strings.Builder
	for _, r := range name {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') {
			if prefix.Len() < 16 {
				prefix.WriteRune(r)
			}
		} else if prefix.Len() > 0 && prefix.Len() < 16 {
			// Collapse separators without collapsing distinct Unicode names (hash differentiates).
			s := prefix.String()
			if s[len(s)-1] != '_' {
				prefix.WriteByte('_')
			}
		}
	}
	sum := sha256.Sum256([]byte(name))
	h := hex.EncodeToString(sum[:4])
	p := strings.Trim(prefix.String(), "_")
	if p == "" {
		return "k_" + h
	}
	return p + "_" + h
}

func mapHierarchies(in []SpecHierarchy) []MappedHierarchyNode {
	if len(in) == 0 {
		return nil
	}
	out := make([]MappedHierarchyNode, 0, len(in))
	for _, h := range in {
		out = append(out, MappedHierarchyNode{
			ID:          h.Identifier,
			ObjectID:    h.ObjectRef,
			InstanceKey: h.LongName,
			IsEditable:  h.IsEditable,
			Children:    mapHierarchies(h.Children),
		})
	}
	return out
}

func unmapHierarchies(in []MappedHierarchyNode) []SpecHierarchy {
	if len(in) == 0 {
		return nil
	}
	out := make([]SpecHierarchy, 0, len(in))
	for _, h := range in {
		out = append(out, SpecHierarchy{
			Identifier: h.ID,
			LongName:   h.InstanceKey,
			ObjectRef:  h.ObjectID,
			IsEditable: h.IsEditable,
			Children:   unmapHierarchies(h.Children),
		})
	}
	return out
}

// Keep unused imports guard satisfied cleanly.
var _ = bytes.Buffer{}
