// Package reqif implements a pure-Go (CGO_ENABLED=0) OMG ReqIF 1.2 data model,
// strict XML encoder/decoder, safe .reqif/.reqifz archive reader/writer,
// bidirectional KDoc V1 <-> ReqIF XHTML 1.1 converter, and configurable
// mapping profiles (omg_standard / polarion_doors_compat).
package reqif

import (
	"fmt"
	"math"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	// ReqIFNamespace is the official OMG ReqIF 1.2 XML namespace.
	ReqIFNamespace = "http://www.omg.org/spec/ReqIF/20110401/reqif.xsd"
	// XHTMLNamespace is the XHTML 1.1 namespace used inside ReqIF XHTML values.
	XHTMLNamespace = "http://www.w3.org/1999/xhtml"
	// DoorsReqIFNamespace is the IBM DOORS extension namespace used by DOORS/Polarion exports.
	DoorsReqIFNamespace = "http://www.ibm.com/rdm/doors/REQIF/xmlns/1.0"
	// PolarionReqIFNamespace is the Siemens Polarion ReqIF extension namespace.
	PolarionReqIFNamespace = "http://www.siemens.com/polarion/REQIF/xmlns/1.0"
)

// DatatypeKind enumerates all seven OMG ReqIF 1.2 DATATYPE-DEFINITION kinds.
type DatatypeKind string

const (
	DatatypeString      DatatypeKind = "STRING"
	DatatypeInteger     DatatypeKind = "INTEGER"
	DatatypeReal        DatatypeKind = "REAL"
	DatatypeBoolean     DatatypeKind = "BOOLEAN"
	DatatypeDate        DatatypeKind = "DATE"
	DatatypeEnumeration DatatypeKind = "ENUMERATION"
	DatatypeXHTML       DatatypeKind = "XHTML"
)

// SpecTypeKind enumerates all four OMG ReqIF 1.2 SPEC-TYPES kinds.
type SpecTypeKind string

const (
	SpecTypeObject        SpecTypeKind = "SPEC-OBJECT-TYPE"
	SpecTypeSpecification SpecTypeKind = "SPECIFICATION-TYPE"
	SpecTypeRelation      SpecTypeKind = "SPEC-RELATION-TYPE"
	SpecTypeRelationGroup SpecTypeKind = "RELATION-GROUP-TYPE"
)

// Document represents a complete OMG ReqIF 1.2 interchange document.
type Document struct {
	Header         Header
	Content        Content
	ToolExtensions []RawXMLFragment
}

// Header represents REQ-IF-HEADER metadata.
type Header struct {
	Identifier   string
	Comment      string
	CreationTime string
	RepositoryID string
	ReqIFToolID  string
	ReqIFVersion string
	SourceToolID string
	Title        string
}

// Content represents the six top-level collections inside REQ-IF-CONTENT.
type Content struct {
	Datatypes          []DatatypeDefinition
	SpecTypes          []SpecType
	SpecObjects        []SpecObject
	SpecRelations      []SpecRelation
	Specifications     []Specification
	SpecRelationGroups []RelationGroup
}

// DatatypeDefinition models any of the 7 DATATYPE-DEFINITION-* elements.
type DatatypeDefinition struct {
	Kind       DatatypeKind
	Identifier string
	LongName   string
	Desc       string
	LastChange string

	// STRING constraint
	MaxLength *int64
	// INTEGER constraints
	IntMin *int64
	IntMax *int64
	// REAL constraints
	Accuracy *int
	RealMin  *float64
	RealMax  *float64
	// ENUMERATION values
	SpecifiedValues []EnumValue
}

// EnumValue models an ENUM-VALUE entry inside DATATYPE-DEFINITION-ENUMERATION.
type EnumValue struct {
	Identifier   string
	LongName     string
	Desc         string
	LastChange   string
	Key          string
	OtherContent string
}

// SpecType models any of the 4 SPEC-TYPES definitions.
type SpecType struct {
	Kind           SpecTypeKind
	Identifier     string
	LongName       string
	Desc           string
	LastChange     string
	SpecAttributes []AttributeDefinition
}

// AttributeDefinition models an ATTRIBUTE-DEFINITION-* inside SPEC-ATTRIBUTES.
type AttributeDefinition struct {
	Kind         DatatypeKind
	Identifier   string
	LongName     string
	Desc         string
	LastChange   string
	IsEditable   *bool
	DatatypeRef  string
	MultiValued  *bool
	DefaultValue *AttributeValue
}

// AttributeValue models an ATTRIBUTE-VALUE-* entry.
type AttributeValue struct {
	Kind            DatatypeKind
	DefinitionRef   string
	StringValue     string
	IntegerValue    *int64
	RealValue       *float64
	BooleanValue    *bool
	DateValue       string
	EnumValueRefs   []string
	XHTMLValue      string
	IsSimplified    bool
	SimplifiedValue string
}

// SpecObject models a flat SPEC-OBJECT entry.
type SpecObject struct {
	Identifier string
	LongName   string
	Desc       string
	LastChange string
	TypeRef    string
	Values     []AttributeValue
}

// SpecRelation models a directed SPEC-RELATION edge between two SpecObjects.
type SpecRelation struct {
	Identifier string
	LongName   string
	Desc       string
	LastChange string
	TypeRef    string
	SourceRef  string
	TargetRef  string
	Values     []AttributeValue
}

// Specification models a document/module holding a hierarchical SpecHierarchy tree.
type Specification struct {
	Identifier string
	LongName   string
	Desc       string
	LastChange string
	TypeRef    string
	Values     []AttributeValue
	Children   []SpecHierarchy
}

// SpecHierarchy models a tree node referencing a SpecObject.
type SpecHierarchy struct {
	Identifier      string
	LongName        string
	Desc            string
	LastChange      string
	IsEditable      *bool
	IsTableInternal *bool
	ObjectRef       string
	EditableAtts    []string
	Children        []SpecHierarchy
}

// RelationGroup models a RELATION-GROUP grouping directed links between two Specifications.
type RelationGroup struct {
	Identifier             string
	LongName               string
	Desc                   string
	LastChange             string
	TypeRef                string
	SourceSpecificationRef string
	TargetSpecificationRef string
	SpecRelationRefs       []string
}

// RawXMLFragment holds opaque XML content captured verbatim (e.g., REQ-IF-TOOL-EXTENSION).
type RawXMLFragment struct {
	InnerXML string
}

// ValidationWarning reports non-destructive constraint violations discovered in a Document.
type ValidationWarning struct {
	Code          string
	Message       string
	ElementID     string
	AttributeName string
}

// ConversionWarning reports deterministic degradations or skipped features during conversion.
type ConversionWarning struct {
	Code    string
	Message string
	BlockID string
	Path    string
}

// AssetFingerprint stores pure-Go media identity data for round-trip asset deduplication.
type AssetFingerprint struct {
	SHA256   string `json:"sha256"`
	MimeType string `json:"mimeType"`
	Width    int    `json:"width,omitempty"`
	Height   int    `json:"height,omitempty"`
	DHash    string `json:"dHash,omitempty"`
}

// DatatypeByID looks up a DatatypeDefinition by identifier.
func (d *Document) DatatypeByID(id string) (*DatatypeDefinition, bool) {
	if d == nil || id == "" {
		return nil, false
	}
	for i := range d.Content.Datatypes {
		if d.Content.Datatypes[i].Identifier == id {
			return &d.Content.Datatypes[i], true
		}
	}
	return nil, false
}

// SpecTypeByID looks up a SpecType by identifier.
func (d *Document) SpecTypeByID(id string) (*SpecType, bool) {
	if d == nil || id == "" {
		return nil, false
	}
	for i := range d.Content.SpecTypes {
		if d.Content.SpecTypes[i].Identifier == id {
			return &d.Content.SpecTypes[i], true
		}
	}
	return nil, false
}

// AttributeDefByID looks up an AttributeDefinition and its owning SpecType by identifier.
func (d *Document) AttributeDefByID(id string) (*AttributeDefinition, *SpecType, bool) {
	if d == nil || id == "" {
		return nil, nil, false
	}
	for i := range d.Content.SpecTypes {
		st := &d.Content.SpecTypes[i]
		for j := range st.SpecAttributes {
			if st.SpecAttributes[j].Identifier == id {
				return &st.SpecAttributes[j], st, true
			}
		}
	}
	return nil, nil, false
}

// SpecObjectByID looks up a SpecObject by identifier.
func (d *Document) SpecObjectByID(id string) (*SpecObject, bool) {
	if d == nil || id == "" {
		return nil, false
	}
	for i := range d.Content.SpecObjects {
		if d.Content.SpecObjects[i].Identifier == id {
			return &d.Content.SpecObjects[i], true
		}
	}
	return nil, false
}

var dateParseLayouts = []string{
	time.RFC3339Nano,
	time.RFC3339,
	"2006-01-02T15:04:05.999999999-0700",
	"2006-01-02T15:04:05-0700",
	"2006-01-02T15:04:05.999999999",
	"2006-01-02T15:04:05",
	"2006-01-02",
}

// NormalizeDateUTC parses an ISO 8601 / RFC 3339 timestamp and normalizes it to UTC RFC3339Nano.
func NormalizeDateUTC(raw string) (string, error) {
	s := strings.TrimSpace(raw)
	if s == "" {
		return "", fmt.Errorf("reqif: empty date value")
	}
	for _, layout := range dateParseLayouts {
		if t, err := time.Parse(layout, s); err == nil {
			return t.UTC().Format(time.RFC3339Nano), nil
		}
	}
	return "", fmt.Errorf("reqif: invalid date %q", raw)
}

// Validate inspects datatype ranges, string max lengths, date formats, and enum references,
// returning structured warnings without silently truncating or mutating data.
func (d *Document) Validate() []ValidationWarning {
	if d == nil {
		return nil
	}
	var warnings []ValidationWarning
	datatypes := make(map[string]*DatatypeDefinition, len(d.Content.Datatypes))
	for i := range d.Content.Datatypes {
		dt := &d.Content.Datatypes[i]
		datatypes[dt.Identifier] = dt
	}
	attrDefs := make(map[string]*AttributeDefinition)
	for i := range d.Content.SpecTypes {
		st := &d.Content.SpecTypes[i]
		for j := range st.SpecAttributes {
			ad := &st.SpecAttributes[j]
			attrDefs[ad.Identifier] = ad
		}
	}

	checkValues := func(ownerID string, vals []AttributeValue) {
		for _, v := range vals {
			ad, ok := attrDefs[v.DefinitionRef]
			if !ok {
				warnings = append(warnings, ValidationWarning{
					Code:      "unknown_attribute_definition",
					Message:   fmt.Sprintf("attribute value references unknown definition %q", v.DefinitionRef),
					ElementID: ownerID,
				})
				continue
			}
			dt, hasDT := datatypes[ad.DatatypeRef]
			if !hasDT {
				warnings = append(warnings, ValidationWarning{
					Code:          "unknown_datatype_definition",
					Message:       fmt.Sprintf("attribute %q references unknown datatype %q", ad.LongName, ad.DatatypeRef),
					ElementID:     ownerID,
					AttributeName: ad.LongName,
				})
				continue
			}
			switch v.Kind {
			case DatatypeString:
				if dt.MaxLength != nil && *dt.MaxLength >= 0 && int64(utf8.RuneCountInString(v.StringValue)) > *dt.MaxLength {
					warnings = append(warnings, ValidationWarning{
						Code:          "string_max_length_exceeded",
						Message:       fmt.Sprintf("attribute %q length %d exceeds MAX-LENGTH %d", ad.LongName, utf8.RuneCountInString(v.StringValue), *dt.MaxLength),
						ElementID:     ownerID,
						AttributeName: ad.LongName,
					})
				}
			case DatatypeInteger:
				if v.IntegerValue != nil {
					if dt.IntMin != nil && *v.IntegerValue < *dt.IntMin {
						warnings = append(warnings, ValidationWarning{
							Code:          "integer_below_min",
							Message:       fmt.Sprintf("attribute %q value %d is below MIN %d", ad.LongName, *v.IntegerValue, *dt.IntMin),
							ElementID:     ownerID,
							AttributeName: ad.LongName,
						})
					}
					if dt.IntMax != nil && *v.IntegerValue > *dt.IntMax {
						warnings = append(warnings, ValidationWarning{
							Code:          "integer_above_max",
							Message:       fmt.Sprintf("attribute %q value %d exceeds MAX %d", ad.LongName, *v.IntegerValue, *dt.IntMax),
							ElementID:     ownerID,
							AttributeName: ad.LongName,
						})
					}
				}
			case DatatypeReal:
				if v.RealValue != nil {
					if math.IsNaN(*v.RealValue) || math.IsInf(*v.RealValue, 0) {
						warnings = append(warnings, ValidationWarning{
							Code:          "real_not_finite",
							Message:       fmt.Sprintf("attribute %q value is not finite", ad.LongName),
							ElementID:     ownerID,
							AttributeName: ad.LongName,
						})
					} else {
						if dt.RealMin != nil && *v.RealValue < *dt.RealMin {
							warnings = append(warnings, ValidationWarning{
								Code:          "real_below_min",
								Message:       fmt.Sprintf("attribute %q value %g is below MIN %g", ad.LongName, *v.RealValue, *dt.RealMin),
								ElementID:     ownerID,
								AttributeName: ad.LongName,
							})
						}
						if dt.RealMax != nil && *v.RealValue > *dt.RealMax {
							warnings = append(warnings, ValidationWarning{
								Code:          "real_above_max",
								Message:       fmt.Sprintf("attribute %q value %g exceeds MAX %g", ad.LongName, *v.RealValue, *dt.RealMax),
								ElementID:     ownerID,
								AttributeName: ad.LongName,
							})
						}
					}
				}
			case DatatypeDate:
				if strings.TrimSpace(v.DateValue) != "" {
					if _, err := NormalizeDateUTC(v.DateValue); err != nil {
						warnings = append(warnings, ValidationWarning{
							Code:          "invalid_date_format",
							Message:       fmt.Sprintf("attribute %q has invalid date %q", ad.LongName, v.DateValue),
							ElementID:     ownerID,
							AttributeName: ad.LongName,
						})
					}
				}
			case DatatypeEnumeration:
				multi := ad.MultiValued != nil && *ad.MultiValued
				if !multi && len(v.EnumValueRefs) > 1 {
					warnings = append(warnings, ValidationWarning{
						Code:          "enum_multi_value_violation",
						Message:       fmt.Sprintf("single-valued attribute %q has %d enum refs", ad.LongName, len(v.EnumValueRefs)),
						ElementID:     ownerID,
						AttributeName: ad.LongName,
					})
				}
				valid := make(map[string]bool, len(dt.SpecifiedValues))
				for _, ev := range dt.SpecifiedValues {
					valid[ev.Identifier] = true
				}
				for _, ref := range v.EnumValueRefs {
					if !valid[ref] {
						warnings = append(warnings, ValidationWarning{
							Code:          "unknown_enum_value_ref",
							Message:       fmt.Sprintf("attribute %q references unknown enum value %q", ad.LongName, ref),
							ElementID:     ownerID,
							AttributeName: ad.LongName,
						})
					}
				}
			}
		}
	}

	for _, obj := range d.Content.SpecObjects {
		checkValues(obj.Identifier, obj.Values)
	}
	for _, rel := range d.Content.SpecRelations {
		checkValues(rel.Identifier, rel.Values)
	}
	for _, spec := range d.Content.Specifications {
		checkValues(spec.Identifier, spec.Values)
	}
	return warnings
}

func boolPtr(v bool) *bool          { return &v }
func int64Ptr(v int64) *int64       { return &v }
func intPtr(v int) *int             { return &v }
func float64Ptr(v float64) *float64 { return &v }
