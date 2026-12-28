package reqif

import (
	"bytes"
	"encoding/xml"
	"fmt"
	"sort"
	"strconv"
	"strings"
)

// EncodeOptions controls deterministic ordering during ReqIF XML encoding.
type EncodeOptions struct {
	// PreserveOrder keeps caller-provided order for DATATYPES, SPEC-TYPES,
	// SPEC-OBJECTS, SPEC-RELATIONS, SPEC-RELATION-GROUPS, and VALUES.
	// By default (false), those collections are stably sorted by identifier
	// for deterministic diffs while SPECIFICATIONS, SPEC-HIERARCHY CHILDREN,
	// SPECIFIED-VALUES, and TOOL-EXTENSIONS always keep their original order.
	PreserveOrder bool
}

// EncodeXML serializes a Document into canonical OMG ReqIF 1.2 XML.
func EncodeXML(doc *Document, opts EncodeOptions) ([]byte, error) {
	if doc == nil {
		return nil, fmt.Errorf("%w: nil document", ErrInvalidReqIF)
	}
	var b strings.Builder
	b.WriteString(`<?xml version="1.0" encoding="UTF-8"?>` + "\n")
	fmt.Fprintf(&b, `<REQ-IF xmlns="%s" xmlns:xhtml="%s">`+"\n", ReqIFNamespace, XHTMLNamespace)

	encodeHeader(&b, doc.Header)

	b.WriteString("  <CORE-CONTENT>\n")
	b.WriteString("    <REQ-IF-CONTENT>\n")

	datatypes := append([]DatatypeDefinition(nil), doc.Content.Datatypes...)
	if !opts.PreserveOrder {
		sort.SliceStable(datatypes, func(i, j int) bool {
			return datatypes[i].Identifier < datatypes[j].Identifier
		})
	}
	if len(datatypes) > 0 {
		b.WriteString("      <DATATYPES>\n")
		for _, dt := range datatypes {
			if err := encodeDatatype(&b, dt); err != nil {
				return nil, err
			}
		}
		b.WriteString("      </DATATYPES>\n")
	}

	specTypes := append([]SpecType(nil), doc.Content.SpecTypes...)
	if !opts.PreserveOrder {
		sort.SliceStable(specTypes, func(i, j int) bool {
			if specTypes[i].Kind != specTypes[j].Kind {
				return specTypes[i].Kind < specTypes[j].Kind
			}
			return specTypes[i].Identifier < specTypes[j].Identifier
		})
	}
	if len(specTypes) > 0 {
		b.WriteString("      <SPEC-TYPES>\n")
		for _, st := range specTypes {
			encodeSpecType(&b, st, opts)
		}
		b.WriteString("      </SPEC-TYPES>\n")
	}

	specObjects := append([]SpecObject(nil), doc.Content.SpecObjects...)
	if !opts.PreserveOrder {
		sort.SliceStable(specObjects, func(i, j int) bool {
			return specObjects[i].Identifier < specObjects[j].Identifier
		})
	}
	if len(specObjects) > 0 {
		b.WriteString("      <SPEC-OBJECTS>\n")
		for _, obj := range specObjects {
			encodeSpecObject(&b, obj, opts)
		}
		b.WriteString("      </SPEC-OBJECTS>\n")
	}

	specRelations := append([]SpecRelation(nil), doc.Content.SpecRelations...)
	if !opts.PreserveOrder {
		sort.SliceStable(specRelations, func(i, j int) bool {
			return specRelations[i].Identifier < specRelations[j].Identifier
		})
	}
	if len(specRelations) > 0 {
		b.WriteString("      <SPEC-RELATIONS>\n")
		for _, rel := range specRelations {
			encodeSpecRelation(&b, rel, opts)
		}
		b.WriteString("      </SPEC-RELATIONS>\n")
	}

	attrKindByID := make(map[string]DatatypeKind)
	for _, st := range doc.Content.SpecTypes {
		for _, ad := range st.SpecAttributes {
			if ad.Identifier != "" {
				attrKindByID[ad.Identifier] = ad.Kind
			}
		}
	}

	if len(doc.Content.Specifications) > 0 {
		b.WriteString("      <SPECIFICATIONS>\n")
		for _, spec := range doc.Content.Specifications {
			encodeSpecification(&b, spec, opts, attrKindByID)
		}
		b.WriteString("      </SPECIFICATIONS>\n")
	}

	relGroups := append([]RelationGroup(nil), doc.Content.SpecRelationGroups...)
	if !opts.PreserveOrder {
		sort.SliceStable(relGroups, func(i, j int) bool {
			return relGroups[i].Identifier < relGroups[j].Identifier
		})
	}
	if len(relGroups) > 0 {
		b.WriteString("      <SPEC-RELATION-GROUPS>\n")
		for _, rg := range relGroups {
			encodeRelationGroup(&b, rg, opts)
		}
		b.WriteString("      </SPEC-RELATION-GROUPS>\n")
	}

	b.WriteString("    </REQ-IF-CONTENT>\n")
	b.WriteString("  </CORE-CONTENT>\n")

	if len(doc.ToolExtensions) > 0 {
		b.WriteString("  <TOOL-EXTENSIONS>\n")
		for _, ext := range doc.ToolExtensions {
			if ext.InnerXML == "" {
				b.WriteString("    <REQ-IF-TOOL-EXTENSION/>\n")
			} else {
				b.WriteString("    <REQ-IF-TOOL-EXTENSION>")
				b.WriteString(ext.InnerXML)
				b.WriteString("</REQ-IF-TOOL-EXTENSION>\n")
			}
		}
		b.WriteString("  </TOOL-EXTENSIONS>\n")
	}

	b.WriteString("</REQ-IF>\n")
	return []byte(b.String()), nil
}

func encodeHeader(b *strings.Builder, h Header) {
	b.WriteString("  <THE-HEADER>\n")
	fmt.Fprintf(b, `    <REQ-IF-HEADER IDENTIFIER="%s">`+"\n", xmlEscapeAttr(h.Identifier))
	writeOptTextElem(b, "      ", "COMMENT", h.Comment)
	writeOptTextElem(b, "      ", "CREATION-TIME", h.CreationTime)
	writeOptTextElem(b, "      ", "REPOSITORY-ID", h.RepositoryID)
	writeOptTextElem(b, "      ", "REQ-IF-TOOL-ID", h.ReqIFToolID)
	ver := strings.TrimSpace(h.ReqIFVersion)
	if ver == "" {
		ver = "1.0"
	}
	writeOptTextElem(b, "      ", "REQ-IF-VERSION", ver)
	writeOptTextElem(b, "      ", "SOURCE-TOOL-ID", h.SourceToolID)
	writeOptTextElem(b, "      ", "TITLE", h.Title)
	b.WriteString("    </REQ-IF-HEADER>\n")
	b.WriteString("  </THE-HEADER>\n")
}

func encodeDatatype(b *strings.Builder, dt DatatypeDefinition) error {
	var tag string
	switch dt.Kind {
	case DatatypeString:
		tag = "DATATYPE-DEFINITION-STRING"
	case DatatypeInteger:
		tag = "DATATYPE-DEFINITION-INTEGER"
	case DatatypeReal:
		tag = "DATATYPE-DEFINITION-REAL"
	case DatatypeBoolean:
		tag = "DATATYPE-DEFINITION-BOOLEAN"
	case DatatypeDate:
		tag = "DATATYPE-DEFINITION-DATE"
	case DatatypeEnumeration:
		tag = "DATATYPE-DEFINITION-ENUMERATION"
	case DatatypeXHTML:
		tag = "DATATYPE-DEFINITION-XHTML"
	default:
		return fmt.Errorf("%w: unsupported datatype kind %q", ErrInvalidReqIF, dt.Kind)
	}
	fmt.Fprintf(b, "        <%s", tag)
	if dt.Kind == DatatypeReal && dt.Accuracy != nil {
		fmt.Fprintf(b, ` ACCURACY="%d"`, *dt.Accuracy)
	}
	writeCommonAttrs(b, dt.Desc, dt.Identifier, dt.LastChange, dt.LongName)
	switch dt.Kind {
	case DatatypeString:
		if dt.MaxLength != nil {
			fmt.Fprintf(b, ` MAX-LENGTH="%d"`, *dt.MaxLength)
		}
		b.WriteString("/>\n")
	case DatatypeInteger:
		if dt.IntMax != nil {
			fmt.Fprintf(b, ` MAX="%d"`, *dt.IntMax)
		}
		if dt.IntMin != nil {
			fmt.Fprintf(b, ` MIN="%d"`, *dt.IntMin)
		}
		b.WriteString("/>\n")
	case DatatypeReal:
		if dt.RealMax != nil {
			fmt.Fprintf(b, ` MAX="%s"`, formatFloat(*dt.RealMax))
		}
		if dt.RealMin != nil {
			fmt.Fprintf(b, ` MIN="%s"`, formatFloat(*dt.RealMin))
		}
		b.WriteString("/>\n")
	case DatatypeBoolean, DatatypeDate, DatatypeXHTML:
		b.WriteString("/>\n")
	case DatatypeEnumeration:
		if len(dt.SpecifiedValues) == 0 {
			b.WriteString("/>\n")
			return nil
		}
		b.WriteString(">\n")
		b.WriteString("          <SPECIFIED-VALUES>\n")
		for _, ev := range dt.SpecifiedValues {
			b.WriteString("            <ENUM-VALUE")
			writeCommonAttrs(b, ev.Desc, ev.Identifier, ev.LastChange, ev.LongName)
			b.WriteString(">\n")
			if ev.Key != "" || ev.OtherContent != "" {
				b.WriteString("              <PROPERTIES>\n")
				fmt.Fprintf(b, `                <EMBEDDED-VALUE KEY="%s" OTHER-CONTENT="%s"/>`+"\n",
					xmlEscapeAttr(ev.Key), xmlEscapeAttr(ev.OtherContent))
				b.WriteString("              </PROPERTIES>\n")
			}
			b.WriteString("            </ENUM-VALUE>\n")
		}
		b.WriteString("          </SPECIFIED-VALUES>\n")
		fmt.Fprintf(b, "        </%s>\n", tag)
	}
	return nil
}

func encodeSpecType(b *strings.Builder, st SpecType, opts EncodeOptions) {
	tag := string(st.Kind)
	fmt.Fprintf(b, "        <%s", tag)
	writeCommonAttrs(b, st.Desc, st.Identifier, st.LastChange, st.LongName)
	if len(st.SpecAttributes) == 0 {
		b.WriteString("/>\n")
		return
	}
	b.WriteString(">\n")
	b.WriteString("          <SPEC-ATTRIBUTES>\n")
	attrs := append([]AttributeDefinition(nil), st.SpecAttributes...)
	if !opts.PreserveOrder {
		sort.SliceStable(attrs, func(i, j int) bool {
			return attrs[i].Identifier < attrs[j].Identifier
		})
	}
	for _, ad := range attrs {
		encodeAttributeDef(b, ad)
	}
	b.WriteString("          </SPEC-ATTRIBUTES>\n")
	fmt.Fprintf(b, "        </%s>\n", tag)
}

func encodeAttributeDef(b *strings.Builder, ad AttributeDefinition) {
	var tag, refTag string
	switch ad.Kind {
	case DatatypeString:
		tag, refTag = "ATTRIBUTE-DEFINITION-STRING", "DATATYPE-DEFINITION-STRING-REF"
	case DatatypeInteger:
		tag, refTag = "ATTRIBUTE-DEFINITION-INTEGER", "DATATYPE-DEFINITION-INTEGER-REF"
	case DatatypeReal:
		tag, refTag = "ATTRIBUTE-DEFINITION-REAL", "DATATYPE-DEFINITION-REAL-REF"
	case DatatypeBoolean:
		tag, refTag = "ATTRIBUTE-DEFINITION-BOOLEAN", "DATATYPE-DEFINITION-BOOLEAN-REF"
	case DatatypeDate:
		tag, refTag = "ATTRIBUTE-DEFINITION-DATE", "DATATYPE-DEFINITION-DATE-REF"
	case DatatypeEnumeration:
		tag, refTag = "ATTRIBUTE-DEFINITION-ENUMERATION", "DATATYPE-DEFINITION-ENUMERATION-REF"
	case DatatypeXHTML:
		tag, refTag = "ATTRIBUTE-DEFINITION-XHTML", "DATATYPE-DEFINITION-XHTML-REF"
	default:
		return
	}
	fmt.Fprintf(b, "            <%s", tag)
	writeCommonAttrs(b, ad.Desc, ad.Identifier, ad.LastChange, ad.LongName)
	if ad.IsEditable != nil {
		fmt.Fprintf(b, ` IS-EDITABLE="%t"`, *ad.IsEditable)
	}
	if ad.Kind == DatatypeEnumeration && ad.MultiValued != nil {
		fmt.Fprintf(b, ` MULTI-VALUED="%t"`, *ad.MultiValued)
	}
	b.WriteString(">\n")
	if ad.DefaultValue != nil {
		b.WriteString("              <DEFAULT-VALUE>\n")
		encodeAttributeValue(b, *ad.DefaultValue, "                ")
		b.WriteString("              </DEFAULT-VALUE>\n")
	}
	fmt.Fprintf(b, "              <TYPE>\n                <%s>%s</%s>\n              </TYPE>\n",
		refTag, xmlEscapeText(ad.DatatypeRef), refTag)
	fmt.Fprintf(b, "            </%s>\n", tag)
}

func encodeAttributeValues(b *strings.Builder, vals []AttributeValue, indent string, opts EncodeOptions) {
	if len(vals) == 0 {
		return
	}
	list := append([]AttributeValue(nil), vals...)
	if !opts.PreserveOrder {
		sort.SliceStable(list, func(i, j int) bool {
			return list[i].DefinitionRef < list[j].DefinitionRef
		})
	}
	fmt.Fprintf(b, "%s<VALUES>\n", indent)
	for _, v := range list {
		encodeAttributeValue(b, v, indent+"  ")
	}
	fmt.Fprintf(b, "%s</VALUES>\n", indent)
}

func encodeAttributeValue(b *strings.Builder, v AttributeValue, indent string) {
	switch v.Kind {
	case DatatypeString:
		fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-STRING THE-VALUE="%s">`+"\n", indent, xmlEscapeAttr(v.StringValue))
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-STRING-REF>%s</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-STRING>\n", indent)
	case DatatypeInteger:
		val := ""
		if v.IntegerValue != nil {
			val = strconv.FormatInt(*v.IntegerValue, 10)
		}
		fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-INTEGER THE-VALUE="%s">`+"\n", indent, xmlEscapeAttr(val))
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-INTEGER-REF>%s</ATTRIBUTE-DEFINITION-INTEGER-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-INTEGER>\n", indent)
	case DatatypeReal:
		val := ""
		if v.RealValue != nil {
			val = formatFloat(*v.RealValue)
		}
		fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-REAL THE-VALUE="%s">`+"\n", indent, xmlEscapeAttr(val))
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-REAL-REF>%s</ATTRIBUTE-DEFINITION-REAL-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-REAL>\n", indent)
	case DatatypeBoolean:
		val := "false"
		if v.BooleanValue != nil && *v.BooleanValue {
			val = "true"
		}
		fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-BOOLEAN THE-VALUE="%s">`+"\n", indent, val)
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-BOOLEAN-REF>%s</ATTRIBUTE-DEFINITION-BOOLEAN-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-BOOLEAN>\n", indent)
	case DatatypeDate:
		fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-DATE THE-VALUE="%s">`+"\n", indent, xmlEscapeAttr(v.DateValue))
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-DATE-REF>%s</ATTRIBUTE-DEFINITION-DATE-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-DATE>\n", indent)
	case DatatypeEnumeration:
		fmt.Fprintf(b, "%s<ATTRIBUTE-VALUE-ENUMERATION>\n", indent)
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-ENUMERATION-REF>%s</ATTRIBUTE-DEFINITION-ENUMERATION-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		if len(v.EnumValueRefs) > 0 {
			fmt.Fprintf(b, "%s  <VALUES>\n", indent)
			for _, ref := range v.EnumValueRefs {
				fmt.Fprintf(b, "%s    <ENUM-VALUE-REF>%s</ENUM-VALUE-REF>\n", indent, xmlEscapeText(ref))
			}
			fmt.Fprintf(b, "%s  </VALUES>\n", indent)
		}
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-ENUMERATION>\n", indent)
	case DatatypeXHTML:
		if v.IsSimplified {
			fmt.Fprintf(b, `%s<ATTRIBUTE-VALUE-XHTML IS-SIMPLIFIED="true">`+"\n", indent)
		} else {
			fmt.Fprintf(b, "%s<ATTRIBUTE-VALUE-XHTML>\n", indent)
		}
		fmt.Fprintf(b, `%s  <DEFINITION><ATTRIBUTE-DEFINITION-XHTML-REF>%s</ATTRIBUTE-DEFINITION-XHTML-REF></DEFINITION>`+"\n", indent, xmlEscapeText(v.DefinitionRef))
		fmt.Fprintf(b, "%s  <THE-VALUE>%s</THE-VALUE>\n", indent, v.XHTMLValue)
		if v.SimplifiedValue != "" {
			fmt.Fprintf(b, "%s  <THE-ORIGINAL-VALUE>%s</THE-ORIGINAL-VALUE>\n", indent, xmlEscapeText(v.SimplifiedValue))
		}
		fmt.Fprintf(b, "%s</ATTRIBUTE-VALUE-XHTML>\n", indent)
	}
}

func encodeSpecObject(b *strings.Builder, obj SpecObject, opts EncodeOptions) {
	b.WriteString("        <SPEC-OBJECT")
	writeCommonAttrs(b, obj.Desc, obj.Identifier, obj.LastChange, obj.LongName)
	b.WriteString(">\n")
	encodeAttributeValues(b, obj.Values, "          ", opts)
	fmt.Fprintf(b, "          <TYPE>\n            <SPEC-OBJECT-TYPE-REF>%s</SPEC-OBJECT-TYPE-REF>\n          </TYPE>\n",
		xmlEscapeText(obj.TypeRef))
	b.WriteString("        </SPEC-OBJECT>\n")
}

func encodeSpecRelation(b *strings.Builder, rel SpecRelation, opts EncodeOptions) {
	b.WriteString("        <SPEC-RELATION")
	writeCommonAttrs(b, rel.Desc, rel.Identifier, rel.LastChange, rel.LongName)
	b.WriteString(">\n")
	encodeAttributeValues(b, rel.Values, "          ", opts)
	fmt.Fprintf(b, "          <TARGET>\n            <SPEC-OBJECT-REF>%s</SPEC-OBJECT-REF>\n          </TARGET>\n",
		xmlEscapeText(rel.TargetRef))
	fmt.Fprintf(b, "          <SOURCE>\n            <SPEC-OBJECT-REF>%s</SPEC-OBJECT-REF>\n          </SOURCE>\n",
		xmlEscapeText(rel.SourceRef))
	fmt.Fprintf(b, "          <TYPE>\n            <SPEC-RELATION-TYPE-REF>%s</SPEC-RELATION-TYPE-REF>\n          </TYPE>\n",
		xmlEscapeText(rel.TypeRef))
	b.WriteString("        </SPEC-RELATION>\n")
}

func encodeSpecification(b *strings.Builder, spec Specification, opts EncodeOptions, attrKindByID map[string]DatatypeKind) {
	b.WriteString("        <SPECIFICATION")
	writeCommonAttrs(b, spec.Desc, spec.Identifier, spec.LastChange, spec.LongName)
	b.WriteString(">\n")
	encodeAttributeValues(b, spec.Values, "          ", opts)
	fmt.Fprintf(b, "          <TYPE>\n            <SPECIFICATION-TYPE-REF>%s</SPECIFICATION-TYPE-REF>\n          </TYPE>\n",
		xmlEscapeText(spec.TypeRef))
	if len(spec.Children) > 0 {
		b.WriteString("          <CHILDREN>\n")
		for _, ch := range spec.Children {
			encodeHierarchy(b, ch, "            ", attrKindByID)
		}
		b.WriteString("          </CHILDREN>\n")
	}
	b.WriteString("        </SPECIFICATION>\n")
}

func encodeHierarchy(b *strings.Builder, h SpecHierarchy, indent string, attrKindByID map[string]DatatypeKind) {
	fmt.Fprintf(b, "%s<SPEC-HIERARCHY", indent)
	writeCommonAttrs(b, h.Desc, h.Identifier, h.LastChange, h.LongName)
	if h.IsEditable != nil {
		fmt.Fprintf(b, ` IS-EDITABLE="%t"`, *h.IsEditable)
	}
	if h.IsTableInternal != nil {
		fmt.Fprintf(b, ` IS-TABLE-INTERNAL="%t"`, *h.IsTableInternal)
	}
	b.WriteString(">\n")
	if len(h.EditableAtts) > 0 {
		fmt.Fprintf(b, "%s  <EDITABLE-ATTS>\n", indent)
		for _, ref := range h.EditableAtts {
			refTag := "ATTRIBUTE-DEFINITION-STRING-REF"
			if kind, ok := attrKindByID[ref]; ok {
				if mapped := attrDefRefTag(kind); mapped != "" {
					refTag = mapped
				}
			}
			fmt.Fprintf(b, "%s    <%s>%s</%s>\n", indent, refTag, xmlEscapeText(ref), refTag)
		}
		fmt.Fprintf(b, "%s  </EDITABLE-ATTS>\n", indent)
	}
	fmt.Fprintf(b, "%s  <OBJECT>\n%s    <SPEC-OBJECT-REF>%s</SPEC-OBJECT-REF>\n%s  </OBJECT>\n",
		indent, indent, xmlEscapeText(h.ObjectRef), indent)
	if len(h.Children) > 0 {
		fmt.Fprintf(b, "%s  <CHILDREN>\n", indent)
		for _, ch := range h.Children {
			encodeHierarchy(b, ch, indent+"    ", attrKindByID)
		}
		fmt.Fprintf(b, "%s  </CHILDREN>\n", indent)
	}
	fmt.Fprintf(b, "%s</SPEC-HIERARCHY>\n", indent)
}

func encodeRelationGroup(b *strings.Builder, rg RelationGroup, opts EncodeOptions) {
	b.WriteString("        <RELATION-GROUP")
	writeCommonAttrs(b, rg.Desc, rg.Identifier, rg.LastChange, rg.LongName)
	b.WriteString(">\n")
	if len(rg.SpecRelationRefs) > 0 {
		refs := append([]string(nil), rg.SpecRelationRefs...)
		if !opts.PreserveOrder {
			sort.Strings(refs)
		}
		b.WriteString("          <SPEC-RELATIONS>\n")
		for _, ref := range refs {
			fmt.Fprintf(b, "            <SPEC-RELATION-REF>%s</SPEC-RELATION-REF>\n", xmlEscapeText(ref))
		}
		b.WriteString("          </SPEC-RELATIONS>\n")
	}
	fmt.Fprintf(b, "          <TYPE>\n            <RELATION-GROUP-TYPE-REF>%s</RELATION-GROUP-TYPE-REF>\n          </TYPE>\n",
		xmlEscapeText(rg.TypeRef))
	if rg.SourceSpecificationRef != "" {
		fmt.Fprintf(b, "          <SOURCE-SPECIFICATION>\n            <SPECIFICATION-REF>%s</SPECIFICATION-REF>\n          </SOURCE-SPECIFICATION>\n",
			xmlEscapeText(rg.SourceSpecificationRef))
	}
	if rg.TargetSpecificationRef != "" {
		fmt.Fprintf(b, "          <TARGET-SPECIFICATION>\n            <SPECIFICATION-REF>%s</SPECIFICATION-REF>\n          </TARGET-SPECIFICATION>\n",
			xmlEscapeText(rg.TargetSpecificationRef))
	}
	b.WriteString("        </RELATION-GROUP>\n")
}

func writeCommonAttrs(b *strings.Builder, desc, id, lastChange, longName string) {
	if desc != "" {
		fmt.Fprintf(b, ` DESC="%s"`, xmlEscapeAttr(desc))
	}
	fmt.Fprintf(b, ` IDENTIFIER="%s"`, xmlEscapeAttr(id))
	if lastChange != "" {
		fmt.Fprintf(b, ` LAST-CHANGE="%s"`, xmlEscapeAttr(lastChange))
	}
	if longName != "" {
		fmt.Fprintf(b, ` LONG-NAME="%s"`, xmlEscapeAttr(longName))
	}
}

func writeOptTextElem(b *strings.Builder, indent, tag, val string) {
	if strings.TrimSpace(val) == "" {
		return
	}
	fmt.Fprintf(b, "%s<%s>%s</%s>\n", indent, tag, xmlEscapeText(val), tag)
}

func formatFloat(v float64) string {
	return strconv.FormatFloat(v, 'G', -1, 64)
}

func xmlEscapeText(s string) string {
	var buf bytes.Buffer
	_ = xml.EscapeText(&buf, []byte(s))
	return buf.String()
}

func xmlEscapeAttr(s string) string {
	var buf bytes.Buffer
	_ = xml.EscapeText(&buf, []byte(s))
	return buf.String()
}
