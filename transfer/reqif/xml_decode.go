package reqif

import (
	"bytes"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"strconv"
	"strings"
)

const (
	// DefaultMaxXMLBytes limits decoded ReqIF XML payload size (32 MiB).
	DefaultMaxXMLBytes int64 = 32 << 20
	// DefaultMaxXMLDepth limits XML element nesting depth.
	DefaultMaxXMLDepth = 128
	// DefaultMaxXMLTokens limits total XML tokens parsed per document.
	DefaultMaxXMLTokens = 2_000_000
)

var (
	// ErrInvalidReqIF indicates malformed or structurally invalid ReqIF XML.
	ErrInvalidReqIF = errors.New("transfer/reqif: invalid ReqIF document")
	// ErrUnsafeXML indicates rejected XML security constructs (DOCTYPE, ENTITY, excessive depth/tokens).
	ErrUnsafeXML = errors.New("transfer/reqif: unsafe XML rejected")
)

// DecodeOptions configures strict ReqIF XML decoding limits.
type DecodeOptions struct {
	MaxXMLBytes  int64
	MaxXMLDepth  int
	MaxXMLTokens int
}

func (o DecodeOptions) withDefaults() DecodeOptions {
	if o.MaxXMLBytes <= 0 {
		o.MaxXMLBytes = DefaultMaxXMLBytes
	}
	if o.MaxXMLDepth <= 0 {
		o.MaxXMLDepth = DefaultMaxXMLDepth
	}
	if o.MaxXMLTokens <= 0 {
		o.MaxXMLTokens = DefaultMaxXMLTokens
	}
	return o
}

type xmlElem struct {
	local    string
	space    string
	attrs    map[string]string
	text     strings.Builder
	children []*xmlElem
	rawInner string
}

func (e *xmlElem) attr(name string) string {
	if e == nil || e.attrs == nil {
		return ""
	}
	return e.attrs[name]
}

func (e *xmlElem) child(local string) *xmlElem {
	if e == nil {
		return nil
	}
	for _, c := range e.children {
		if c.local == local {
			return c
		}
	}
	return nil
}

func (e *xmlElem) childText(local string) string {
	c := e.child(local)
	if c == nil {
		return ""
	}
	return strings.TrimSpace(c.text.String())
}

// isUnsafeDirective detects DOCTYPE / ENTITY directives regardless of spacing or case.
func isUnsafeDirective(dir xml.Directive) bool {
	compact := stripControlAndSpaceLower(string(dir))
	return strings.HasPrefix(compact, "doctype") ||
		strings.HasPrefix(compact, "entity") ||
		strings.Contains(compact, "<!doctype") ||
		strings.Contains(compact, "<!entity")
}

func stripControlAndSpaceLower(s string) string {
	var b strings.Builder
	b.Grow(len(s))
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c <= 0x20 || c == 0x7f {
			continue
		}
		if c >= 'A' && c <= 'Z' {
			c += 'a' - 'A'
		}
		b.WriteByte(c)
	}
	return b.String()
}

// DecodeXML strictly parses an OMG ReqIF 1.2 XML document with XXE/entity-expansion
// protections while preserving unknown REQ-IF-TOOL-EXTENSION and XHTML THE-VALUE
// fragments verbatim.
func DecodeXML(data []byte, opts DecodeOptions) (*Document, error) {
	opts = opts.withDefaults()
	body := bytes.TrimPrefix(data, []byte("\xef\xbb\xbf"))
	if int64(len(body)) > opts.MaxXMLBytes {
		return nil, fmt.Errorf("%w: size %d exceeds limit %d", ErrUnsafeXML, len(body), opts.MaxXMLBytes)
	}
	if len(bytes.TrimSpace(body)) == 0 {
		return nil, fmt.Errorf("%w: empty XML payload", ErrInvalidReqIF)
	}

	root, err := parseStrictReqIFTree(body, opts)
	if err != nil {
		return nil, err
	}
	if root == nil || root.local != "REQ-IF" {
		got := ""
		if root != nil {
			got = root.local
		}
		return nil, fmt.Errorf("%w: expected root element REQ-IF, got %q", ErrInvalidReqIF, got)
	}

	doc := &Document{}
	if hdrWrap := root.child("THE-HEADER"); hdrWrap != nil {
		if hdr := hdrWrap.child("REQ-IF-HEADER"); hdr != nil {
			doc.Header = Header{
				Identifier:   hdr.attr("IDENTIFIER"),
				Comment:      hdr.childText("COMMENT"),
				CreationTime: hdr.childText("CREATION-TIME"),
				RepositoryID: hdr.childText("REPOSITORY-ID"),
				ReqIFToolID:  hdr.childText("REQ-IF-TOOL-ID"),
				ReqIFVersion: hdr.childText("REQ-IF-VERSION"),
				SourceToolID: hdr.childText("SOURCE-TOOL-ID"),
				Title:        hdr.childText("TITLE"),
			}
		}
	}

	if coreWrap := root.child("CORE-CONTENT"); coreWrap != nil {
		if core := coreWrap.child("REQ-IF-CONTENT"); core != nil {
			if err := decodeContent(core, &doc.Content); err != nil {
				return nil, err
			}
		}
	}

	if extWrap := root.child("TOOL-EXTENSIONS"); extWrap != nil {
		for _, ch := range extWrap.children {
			if ch.local == "REQ-IF-TOOL-EXTENSION" {
				doc.ToolExtensions = append(doc.ToolExtensions, RawXMLFragment{InnerXML: ch.rawInner})
			}
		}
	}

	return doc, nil
}

func parseStrictReqIFTree(body []byte, opts DecodeOptions) (*xmlElem, error) {
	dec := xml.NewDecoder(bytes.NewReader(body))
	// Disable any custom entity expansion; only standard XML predefined entities are allowed.
	dec.Entity = map[string]string{}
	dec.Strict = true

	var stack []*xmlElem
	var root *xmlElem
	tokenCount := 0

	// Raw capture state captures exact byte ranges inside <REQ-IF-TOOL-EXTENSION>
	// and <ATTRIBUTE-VALUE-XHTML>/<THE-VALUE> while still validating tokens, depth,
	// directives, and entities.
	type rawCapture struct {
		elem         *xmlElem
		contentStart int64
		depthAtStart int
	}
	var capture *rawCapture

	for {
		offsetBefore := dec.InputOffset()
		tok, err := dec.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("%w: %v", ErrInvalidReqIF, err)
		}
		offsetAfter := dec.InputOffset()

		tokenCount++
		if tokenCount > opts.MaxXMLTokens {
			return nil, fmt.Errorf("%w: token count exceeds limit %d", ErrUnsafeXML, opts.MaxXMLTokens)
		}

		switch t := tok.(type) {
		case xml.Directive:
			if isUnsafeDirective(t) {
				return nil, fmt.Errorf("%w: DOCTYPE or ENTITY declaration forbidden", ErrUnsafeXML)
			}
		case xml.StartElement:
			if len(stack)+1 > opts.MaxXMLDepth {
				return nil, fmt.Errorf("%w: nesting depth exceeds limit %d", ErrUnsafeXML, opts.MaxXMLDepth)
			}
			elem := &xmlElem{
				local: t.Name.Local,
				space: t.Name.Space,
			}
			if capture == nil && len(t.Attr) > 0 {
				elem.attrs = make(map[string]string, len(t.Attr))
				for _, a := range t.Attr {
					elem.attrs[a.Name.Local] = a.Value
				}
			}
			if len(stack) == 0 {
				if root != nil {
					return nil, fmt.Errorf("%w: multiple root elements", ErrInvalidReqIF)
				}
				root = elem
			} else if capture == nil {
				parent := stack[len(stack)-1]
				parent.children = append(parent.children, elem)
			}
			stack = append(stack, elem)

			if capture == nil && shouldCaptureRaw(stack) {
				capture = &rawCapture{
					elem:         elem,
					contentStart: offsetAfter,
					depthAtStart: len(stack),
				}
			}
		case xml.EndElement:
			if len(stack) == 0 {
				return nil, fmt.Errorf("%w: unexpected closing tag %q", ErrInvalidReqIF, t.Name.Local)
			}
			if capture != nil && len(stack) == capture.depthAtStart {
				start := capture.contentStart
				end := offsetBefore
				if start >= 0 && end >= start && end <= int64(len(body)) {
					capture.elem.rawInner = string(body[start:end])
				}
				capture = nil
			}
			stack = stack[:len(stack)-1]
		case xml.CharData:
			if capture == nil && len(stack) > 0 {
				stack[len(stack)-1].text.Write(t)
			}
		}
	}

	if len(stack) != 0 {
		return nil, fmt.Errorf("%w: unclosed XML elements", ErrInvalidReqIF)
	}
	return root, nil
}

func shouldCaptureRaw(stack []*xmlElem) bool {
	n := len(stack)
	if n == 0 {
		return false
	}
	cur := stack[n-1]
	if cur.local == "REQ-IF-TOOL-EXTENSION" && n >= 2 && stack[n-2].local == "TOOL-EXTENSIONS" {
		return true
	}
	if cur.local == "THE-VALUE" && n >= 2 && stack[n-2].local == "ATTRIBUTE-VALUE-XHTML" {
		return true
	}
	return false
}

func decodeContent(core *xmlElem, out *Content) error {
	if dtWrap := core.child("DATATYPES"); dtWrap != nil {
		for _, ch := range dtWrap.children {
			dt, ok, err := decodeDatatype(ch)
			if err != nil {
				return err
			}
			if ok {
				out.Datatypes = append(out.Datatypes, dt)
			}
		}
	}
	if stWrap := core.child("SPEC-TYPES"); stWrap != nil {
		for _, ch := range stWrap.children {
			st, ok, err := decodeSpecType(ch)
			if err != nil {
				return err
			}
			if ok {
				out.SpecTypes = append(out.SpecTypes, st)
			}
		}
	}
	if objWrap := core.child("SPEC-OBJECTS"); objWrap != nil {
		for _, ch := range objWrap.children {
			if ch.local != "SPEC-OBJECT" {
				continue
			}
			obj, err := decodeSpecObject(ch)
			if err != nil {
				return err
			}
			out.SpecObjects = append(out.SpecObjects, obj)
		}
	}
	if relWrap := core.child("SPEC-RELATIONS"); relWrap != nil {
		for _, ch := range relWrap.children {
			if ch.local != "SPEC-RELATION" {
				continue
			}
			rel, err := decodeSpecRelation(ch)
			if err != nil {
				return err
			}
			out.SpecRelations = append(out.SpecRelations, rel)
		}
	}
	if specWrap := core.child("SPECIFICATIONS"); specWrap != nil {
		for _, ch := range specWrap.children {
			if ch.local != "SPECIFICATION" {
				continue
			}
			spec, err := decodeSpecification(ch)
			if err != nil {
				return err
			}
			out.Specifications = append(out.Specifications, spec)
		}
	}
	if rgWrap := core.child("SPEC-RELATION-GROUPS"); rgWrap != nil {
		for _, ch := range rgWrap.children {
			if ch.local != "RELATION-GROUP" {
				continue
			}
			rg := decodeRelationGroup(ch)
			out.SpecRelationGroups = append(out.SpecRelationGroups, rg)
		}
	}
	return nil
}

func decodeDatatype(el *xmlElem) (DatatypeDefinition, bool, error) {
	dt := DatatypeDefinition{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
	}
	switch el.local {
	case "DATATYPE-DEFINITION-STRING":
		dt.Kind = DatatypeString
		if raw := el.attr("MAX-LENGTH"); raw != "" {
			v, err := strconv.ParseInt(raw, 10, 64)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid MAX-LENGTH %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.MaxLength = &v
		}
	case "DATATYPE-DEFINITION-INTEGER":
		dt.Kind = DatatypeInteger
		if raw := el.attr("MIN"); raw != "" {
			v, err := strconv.ParseInt(raw, 10, 64)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid integer MIN %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.IntMin = &v
		}
		if raw := el.attr("MAX"); raw != "" {
			v, err := strconv.ParseInt(raw, 10, 64)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid integer MAX %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.IntMax = &v
		}
	case "DATATYPE-DEFINITION-REAL":
		dt.Kind = DatatypeReal
		if raw := el.attr("ACCURACY"); raw != "" {
			v, err := strconv.Atoi(raw)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid ACCURACY %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.Accuracy = &v
		}
		if raw := el.attr("MIN"); raw != "" {
			v, err := strconv.ParseFloat(raw, 64)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid real MIN %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.RealMin = &v
		}
		if raw := el.attr("MAX"); raw != "" {
			v, err := strconv.ParseFloat(raw, 64)
			if err != nil {
				return dt, false, fmt.Errorf("%w: invalid real MAX %q on %q", ErrInvalidReqIF, raw, dt.Identifier)
			}
			dt.RealMax = &v
		}
	case "DATATYPE-DEFINITION-BOOLEAN":
		dt.Kind = DatatypeBoolean
	case "DATATYPE-DEFINITION-DATE":
		dt.Kind = DatatypeDate
	case "DATATYPE-DEFINITION-ENUMERATION":
		dt.Kind = DatatypeEnumeration
		if sv := el.child("SPECIFIED-VALUES"); sv != nil {
			for _, evEl := range sv.children {
				if evEl.local != "ENUM-VALUE" {
					continue
				}
				ev := EnumValue{
					Identifier: evEl.attr("IDENTIFIER"),
					LongName:   evEl.attr("LONG-NAME"),
					Desc:       evEl.attr("DESC"),
					LastChange: evEl.attr("LAST-CHANGE"),
				}
				if props := evEl.child("PROPERTIES"); props != nil {
					if emb := props.child("EMBEDDED-VALUE"); emb != nil {
						ev.Key = emb.attr("KEY")
						ev.OtherContent = emb.attr("OTHER-CONTENT")
					}
				}
				dt.SpecifiedValues = append(dt.SpecifiedValues, ev)
			}
		}
	case "DATATYPE-DEFINITION-XHTML":
		dt.Kind = DatatypeXHTML
	default:
		return dt, false, nil
	}
	return dt, true, nil
}

func decodeSpecType(el *xmlElem) (SpecType, bool, error) {
	st := SpecType{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
	}
	switch el.local {
	case string(SpecTypeObject):
		st.Kind = SpecTypeObject
	case string(SpecTypeSpecification):
		st.Kind = SpecTypeSpecification
	case string(SpecTypeRelation):
		st.Kind = SpecTypeRelation
	case string(SpecTypeRelationGroup):
		st.Kind = SpecTypeRelationGroup
	default:
		return st, false, nil
	}
	if attrsWrap := el.child("SPEC-ATTRIBUTES"); attrsWrap != nil {
		for _, ch := range attrsWrap.children {
			ad, ok, err := decodeAttributeDef(ch)
			if err != nil {
				return st, false, err
			}
			if ok {
				st.SpecAttributes = append(st.SpecAttributes, ad)
			}
		}
	}
	return st, true, nil
}

func decodeAttributeDef(el *xmlElem) (AttributeDefinition, bool, error) {
	ad := AttributeDefinition{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
	}
	if raw := el.attr("IS-EDITABLE"); raw != "" {
		if b, err := strconv.ParseBool(raw); err == nil {
			ad.IsEditable = &b
		}
	}
	var refName string
	switch el.local {
	case "ATTRIBUTE-DEFINITION-STRING":
		ad.Kind = DatatypeString
		refName = "DATATYPE-DEFINITION-STRING-REF"
	case "ATTRIBUTE-DEFINITION-INTEGER":
		ad.Kind = DatatypeInteger
		refName = "DATATYPE-DEFINITION-INTEGER-REF"
	case "ATTRIBUTE-DEFINITION-REAL":
		ad.Kind = DatatypeReal
		refName = "DATATYPE-DEFINITION-REAL-REF"
	case "ATTRIBUTE-DEFINITION-BOOLEAN":
		ad.Kind = DatatypeBoolean
		refName = "DATATYPE-DEFINITION-BOOLEAN-REF"
	case "ATTRIBUTE-DEFINITION-DATE":
		ad.Kind = DatatypeDate
		refName = "DATATYPE-DEFINITION-DATE-REF"
	case "ATTRIBUTE-DEFINITION-ENUMERATION":
		ad.Kind = DatatypeEnumeration
		refName = "DATATYPE-DEFINITION-ENUMERATION-REF"
		if raw := el.attr("MULTI-VALUED"); raw != "" {
			if b, err := strconv.ParseBool(raw); err == nil {
				ad.MultiValued = &b
			}
		}
	case "ATTRIBUTE-DEFINITION-XHTML":
		ad.Kind = DatatypeXHTML
		refName = "DATATYPE-DEFINITION-XHTML-REF"
	default:
		return ad, false, nil
	}
	if t := el.child("TYPE"); t != nil {
		ad.DatatypeRef = t.childText(refName)
	}
	if defWrap := el.child("DEFAULT-VALUE"); defWrap != nil && len(defWrap.children) > 0 {
		val, ok, err := decodeAttributeValue(defWrap.children[0])
		if err != nil {
			return ad, false, err
		}
		if ok {
			ad.DefaultValue = &val
		}
	}
	return ad, true, nil
}

func decodeAttributeValues(wrap *xmlElem) ([]AttributeValue, error) {
	if wrap == nil {
		return nil, nil
	}
	var out []AttributeValue
	for _, ch := range wrap.children {
		val, ok, err := decodeAttributeValue(ch)
		if err != nil {
			return nil, err
		}
		if ok {
			out = append(out, val)
		}
	}
	return out, nil
}

func decodeAttributeValue(el *xmlElem) (AttributeValue, bool, error) {
	var v AttributeValue
	var defRefName string
	switch el.local {
	case "ATTRIBUTE-VALUE-STRING":
		v.Kind = DatatypeString
		v.StringValue = el.attr("THE-VALUE")
		defRefName = "ATTRIBUTE-DEFINITION-STRING-REF"
	case "ATTRIBUTE-VALUE-INTEGER":
		v.Kind = DatatypeInteger
		defRefName = "ATTRIBUTE-DEFINITION-INTEGER-REF"
		if raw := el.attr("THE-VALUE"); raw != "" {
			parsed, err := strconv.ParseInt(raw, 10, 64)
			if err != nil {
				return v, false, fmt.Errorf("%w: invalid integer value %q", ErrInvalidReqIF, raw)
			}
			v.IntegerValue = &parsed
		}
	case "ATTRIBUTE-VALUE-REAL":
		v.Kind = DatatypeReal
		defRefName = "ATTRIBUTE-DEFINITION-REAL-REF"
		if raw := el.attr("THE-VALUE"); raw != "" {
			parsed, err := strconv.ParseFloat(raw, 64)
			if err != nil {
				return v, false, fmt.Errorf("%w: invalid real value %q", ErrInvalidReqIF, raw)
			}
			v.RealValue = &parsed
		}
	case "ATTRIBUTE-VALUE-BOOLEAN":
		v.Kind = DatatypeBoolean
		defRefName = "ATTRIBUTE-DEFINITION-BOOLEAN-REF"
		if raw := el.attr("THE-VALUE"); raw != "" {
			parsed, err := strconv.ParseBool(raw)
			if err != nil {
				return v, false, fmt.Errorf("%w: invalid boolean value %q", ErrInvalidReqIF, raw)
			}
			v.BooleanValue = &parsed
		}
	case "ATTRIBUTE-VALUE-DATE":
		v.Kind = DatatypeDate
		v.DateValue = el.attr("THE-VALUE")
		defRefName = "ATTRIBUTE-DEFINITION-DATE-REF"
	case "ATTRIBUTE-VALUE-ENUMERATION":
		v.Kind = DatatypeEnumeration
		defRefName = "ATTRIBUTE-DEFINITION-ENUMERATION-REF"
		if valsWrap := el.child("VALUES"); valsWrap != nil {
			for _, refEl := range valsWrap.children {
				if refEl.local == "ENUM-VALUE-REF" {
					if ref := strings.TrimSpace(refEl.text.String()); ref != "" {
						v.EnumValueRefs = append(v.EnumValueRefs, ref)
					}
				}
			}
		}
	case "ATTRIBUTE-VALUE-XHTML":
		v.Kind = DatatypeXHTML
		defRefName = "ATTRIBUTE-DEFINITION-XHTML-REF"
		if raw := el.attr("IS-SIMPLIFIED"); raw != "" {
			if b, err := strconv.ParseBool(raw); err == nil {
				v.IsSimplified = b
			}
		}
		if tv := el.child("THE-VALUE"); tv != nil {
			v.XHTMLValue = strings.TrimSpace(tv.rawInner)
		}
		if orig := el.child("THE-ORIGINAL-VALUE"); orig != nil {
			v.SimplifiedValue = strings.TrimSpace(orig.text.String())
		}
	default:
		return v, false, nil
	}
	if def := el.child("DEFINITION"); def != nil {
		v.DefinitionRef = def.childText(defRefName)
	}
	return v, true, nil
}

func decodeSpecObject(el *xmlElem) (SpecObject, error) {
	vals, err := decodeAttributeValues(el.child("VALUES"))
	if err != nil {
		return SpecObject{}, err
	}
	obj := SpecObject{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
		Values:     vals,
	}
	if t := el.child("TYPE"); t != nil {
		obj.TypeRef = t.childText("SPEC-OBJECT-TYPE-REF")
	}
	return obj, nil
}

func decodeSpecRelation(el *xmlElem) (SpecRelation, error) {
	vals, err := decodeAttributeValues(el.child("VALUES"))
	if err != nil {
		return SpecRelation{}, err
	}
	rel := SpecRelation{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
		Values:     vals,
	}
	if t := el.child("TYPE"); t != nil {
		rel.TypeRef = t.childText("SPEC-RELATION-TYPE-REF")
	}
	if s := el.child("SOURCE"); s != nil {
		rel.SourceRef = s.childText("SPEC-OBJECT-REF")
	}
	if tg := el.child("TARGET"); tg != nil {
		rel.TargetRef = tg.childText("SPEC-OBJECT-REF")
	}
	return rel, nil
}

func decodeSpecification(el *xmlElem) (Specification, error) {
	vals, err := decodeAttributeValues(el.child("VALUES"))
	if err != nil {
		return Specification{}, err
	}
	spec := Specification{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
		Values:     vals,
	}
	if t := el.child("TYPE"); t != nil {
		spec.TypeRef = t.childText("SPECIFICATION-TYPE-REF")
	}
	if chWrap := el.child("CHILDREN"); chWrap != nil {
		spec.Children = decodeHierarchies(chWrap)
	}
	return spec, nil
}

func decodeHierarchies(chWrap *xmlElem) []SpecHierarchy {
	var out []SpecHierarchy
	for _, ch := range chWrap.children {
		if ch.local != "SPEC-HIERARCHY" {
			continue
		}
		h := SpecHierarchy{
			Identifier: ch.attr("IDENTIFIER"),
			LongName:   ch.attr("LONG-NAME"),
			Desc:       ch.attr("DESC"),
			LastChange: ch.attr("LAST-CHANGE"),
		}
		if raw := ch.attr("IS-EDITABLE"); raw != "" {
			if b, err := strconv.ParseBool(raw); err == nil {
				h.IsEditable = &b
			}
		}
		if raw := ch.attr("IS-TABLE-INTERNAL"); raw != "" {
			if b, err := strconv.ParseBool(raw); err == nil {
				h.IsTableInternal = &b
			}
		}
		if objWrap := ch.child("OBJECT"); objWrap != nil {
			h.ObjectRef = objWrap.childText("SPEC-OBJECT-REF")
		}
		if edWrap := ch.child("EDITABLE-ATTS"); edWrap != nil {
			for _, refEl := range edWrap.children {
				if ref := strings.TrimSpace(refEl.text.String()); ref != "" {
					h.EditableAtts = append(h.EditableAtts, ref)
				}
			}
		}
		if subWrap := ch.child("CHILDREN"); subWrap != nil {
			h.Children = decodeHierarchies(subWrap)
		}
		out = append(out, h)
	}
	return out
}

func decodeRelationGroup(el *xmlElem) RelationGroup {
	rg := RelationGroup{
		Identifier: el.attr("IDENTIFIER"),
		LongName:   el.attr("LONG-NAME"),
		Desc:       el.attr("DESC"),
		LastChange: el.attr("LAST-CHANGE"),
	}
	if t := el.child("TYPE"); t != nil {
		rg.TypeRef = t.childText("RELATION-GROUP-TYPE-REF")
	}
	if src := el.child("SOURCE-SPECIFICATION"); src != nil {
		rg.SourceSpecificationRef = src.childText("SPECIFICATION-REF")
	}
	if dst := el.child("TARGET-SPECIFICATION"); dst != nil {
		rg.TargetSpecificationRef = dst.childText("SPECIFICATION-REF")
	}
	if relWrap := el.child("SPEC-RELATIONS"); relWrap != nil {
		for _, ch := range relWrap.children {
			if ch.local == "SPEC-RELATION-REF" {
				if ref := strings.TrimSpace(ch.text.String()); ref != "" {
					rg.SpecRelationRefs = append(rg.SpecRelationRefs, ref)
				}
			}
		}
	}
	return rg
}
