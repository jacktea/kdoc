package docx

import (
	"bytes"
	"encoding/xml"
	"fmt"
	"math"
	"sort"
	"strconv"
	"strings"
)

const (
	nsWordprocessingML = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
	nsRelationships    = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
	nsDrawingML        = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
	nsDrawingMain      = "http://schemas.openxmlformats.org/drawingml/2006/main"
	nsPicture          = "http://schemas.openxmlformats.org/drawingml/2006/picture"
	nsMath             = "http://schemas.openxmlformats.org/officeDocument/2006/math"
	nsPackageRels      = "http://schemas.openxmlformats.org/package/2006/relationships"
	nsContentTypes     = "http://schemas.openxmlformats.org/package/2006/content-types"
	nsCoreProps        = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
	nsDC               = "http://purl.org/dc/elements/1.1/"
	nsDCTerms          = "http://purl.org/dc/terms/"
	nsXSI              = "http://www.w3.org/2001/XMLSchema-instance"
	nsCustomProps      = "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties"
	nsVTypes           = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"

	relTypeDocument    = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
	relTypeStyles      = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles"
	relTypeNumbering   = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering"
	relTypeSettings    = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings"
	relTypeImage       = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"
	relTypeHyperlink   = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink"
	relTypeCoreProps   = "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties"
	relTypeCustomProps = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties"

	contentTypeCoreProps   = "application/vnd.openxmlformats-package.core-properties+xml"
	contentTypeCustomProps = "application/vnd.openxmlformats-officedocument.custom-properties+xml"
	customPropsFmtID       = "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"

	// DFHeadingNumStyleXML marks exported auto-numbered heading prefixes for reversible stripping.
	DFHeadingNumStyleXML = `<w:style w:type="character" w:styleId="DFHeadingNum"><w:name w:val="DFHeadingNum"/><w:basedOn w:val="DefaultParagraphFont"/></w:style>`

	// A4 printable text width: 8.27in - 2in margins = 6.27in ≈ 9028 twips / 5734000 EMU.
	maxContentWidthTwips = 9028
	maxContentWidthEMU   = 5734000
	emusPerPixel         = 9525 // 914400 / 96 DPI
)

var defaultMediaContentTypes = map[string]string{
	"png":  "image/png",
	"jpg":  "image/jpeg",
	"jpeg": "image/jpeg",
	"gif":  "image/gif",
	"webp": "image/webp",
}

func buildContentTypesXML(mediaExts map[string]bool) []byte {
	return buildContentTypesXMLWithSettings(mediaExts, false)
}

func buildContentTypesXMLWithSettings(mediaExts map[string]bool, includeSettings bool) []byte {
	return buildContentTypesXMLWithOptions(mediaExts, includeSettings, false, false)
}

func buildContentTypesXMLWithOptions(mediaExts map[string]bool, includeSettings, includeCoreProps, includeCustomProps bool) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<Types xmlns="` + nsContentTypes + `">`)
	b.WriteString(`<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>`)
	b.WriteString(`<Default Extension="xml" ContentType="application/xml"/>`)

	exts := make([]string, 0, len(mediaExts))
	for ext := range mediaExts {
		if _, ok := defaultMediaContentTypes[ext]; ok {
			exts = append(exts, ext)
		}
	}
	sort.Strings(exts)
	for _, ext := range exts {
		fmt.Fprintf(&b, `<Default Extension="%s" ContentType="%s"/>`, xmlEscapeAttr(ext), defaultMediaContentTypes[ext])
	}

	b.WriteString(`<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>`)
	b.WriteString(`<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>`)
	b.WriteString(`<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>`)
	if includeSettings {
		b.WriteString(`<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>`)
	}
	if includeCoreProps {
		b.WriteString(`<Override PartName="/docProps/core.xml" ContentType="` + contentTypeCoreProps + `"/>`)
	}
	if includeCustomProps {
		b.WriteString(`<Override PartName="/docProps/custom.xml" ContentType="` + contentTypeCustomProps + `"/>`)
	}
	b.WriteString(`</Types>`)
	return []byte(b.String())
}

func buildSettingsXML(updateFields bool) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<w:settings xmlns:w="` + nsWordprocessingML + `">`)
	if updateFields {
		b.WriteString(`<w:updateFields w:val="true"/>`)
	}
	b.WriteString(`</w:settings>`)
	return []byte(b.String())
}

func buildRootRelsXML() []byte {
	return buildRootRelsXMLWithDocProps(false, false)
}

func buildRootRelsXMLWithDocProps(includeCoreProps, includeCustomProps bool) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<Relationships xmlns="` + nsPackageRels + `">`)
	b.WriteString(`<Relationship Id="rId1" Type="` + relTypeDocument + `" Target="word/document.xml"/>`)
	nextID := 2
	if includeCoreProps {
		fmt.Fprintf(&b, `<Relationship Id="rId%d" Type="%s" Target="docProps/core.xml"/>`, nextID, relTypeCoreProps)
		nextID++
	}
	if includeCustomProps {
		fmt.Fprintf(&b, `<Relationship Id="rId%d" Type="%s" Target="docProps/custom.xml"/>`, nextID, relTypeCustomProps)
	}
	b.WriteString(`</Relationships>`)
	return []byte(b.String())
}

func buildCorePropsXML(core *CoreProperties) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<cp:coreProperties xmlns:cp="` + nsCoreProps + `" xmlns:dc="` + nsDC + `" xmlns:dcterms="` + nsDCTerms + `" xmlns:xsi="` + nsXSI + `">`)
	if core != nil {
		if core.Title != "" {
			fmt.Fprintf(&b, `<dc:title>%s</dc:title>`, xmlEscapeText(core.Title))
		}
		if core.Creator != "" {
			fmt.Fprintf(&b, `<dc:creator>%s</dc:creator>`, xmlEscapeText(core.Creator))
		}
		if core.Description != "" {
			fmt.Fprintf(&b, `<dc:description>%s</dc:description>`, xmlEscapeText(core.Description))
		}
		if core.Created != "" {
			fmt.Fprintf(&b, `<dcterms:created xsi:type="dcterms:W3CDTF">%s</dcterms:created>`, xmlEscapeText(core.Created))
		}
		if core.Modified != "" {
			fmt.Fprintf(&b, `<dcterms:modified xsi:type="dcterms:W3CDTF">%s</dcterms:modified>`, xmlEscapeText(core.Modified))
		}
	}
	b.WriteString(`</cp:coreProperties>`)
	return []byte(b.String())
}

func buildCustomPropsXML(props []CustomProperty) []byte {
	sorted := append([]CustomProperty(nil), props...)
	sort.SliceStable(sorted, func(i, j int) bool {
		return sorted[i].Name < sorted[j].Name
	})
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<Properties xmlns="` + nsCustomProps + `" xmlns:vt="` + nsVTypes + `">`)
	pid := 2
	for _, prop := range sorted {
		if strings.TrimSpace(prop.Name) == "" {
			continue
		}
		fmt.Fprintf(&b, `<property fmtid="%s" pid="%d" name="%s"><vt:lpwstr>%s</vt:lpwstr></property>`,
			customPropsFmtID, pid, xmlEscapeAttr(prop.Name), xmlEscapeText(prop.Value))
		pid++
	}
	b.WriteString(`</Properties>`)
	return []byte(b.String())
}

type docRelationship struct {
	ID         string
	Type       string
	Target     string
	TargetMode string
}

func buildDocumentRelsXML(rels []docRelationship) []byte {
	return buildDocumentRelsXMLWithSettings(rels, false)
}

func buildDocumentRelsXMLWithSettings(rels []docRelationship, includeSettings bool) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<Relationships xmlns="` + nsPackageRels + `">`)
	b.WriteString(`<Relationship Id="rIdStyles" Type="` + relTypeStyles + `" Target="styles.xml"/>`)
	b.WriteString(`<Relationship Id="rIdNumbering" Type="` + relTypeNumbering + `" Target="numbering.xml"/>`)
	if includeSettings {
		b.WriteString(`<Relationship Id="rIdSettings" Type="` + relTypeSettings + `" Target="settings.xml"/>`)
	}
	for _, r := range rels {
		if r.TargetMode != "" {
			fmt.Fprintf(&b, `<Relationship Id="%s" Type="%s" Target="%s" TargetMode="%s"/>`,
				xmlEscapeAttr(r.ID), xmlEscapeAttr(r.Type), xmlEscapeAttr(r.Target), xmlEscapeAttr(r.TargetMode))
		} else {
			fmt.Fprintf(&b, `<Relationship Id="%s" Type="%s" Target="%s"/>`,
				xmlEscapeAttr(r.ID), xmlEscapeAttr(r.Type), xmlEscapeAttr(r.Target))
		}
	}
	b.WriteString(`</Relationships>`)
	return []byte(b.String())
}

func buildStylesXML() []byte {
	return buildStylesXMLWithExtra("")
}

func buildStylesXMLWithExtra(extraStylesXML string) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<w:styles xmlns:w="` + nsWordprocessingML + `">`)
	b.WriteString(`<w:docDefaults><w:rPrDefault><w:rPr>`)
	b.WriteString(`<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Noto Sans CJK SC" w:cs="Calibri"/>`)
	b.WriteString(`<w:sz w:val="22"/><w:szCs w:val="22"/><w:color w:val="1F2937"/>`)
	b.WriteString(`</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>`)

	// Normal style
	b.WriteString(`<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>`)
	// Image / figure caption style
	b.WriteString(`<w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="40" w:after="140"/></w:pPr><w:rPr><w:color w:val="64748B"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr></w:style>`)

	// Heading1 .. Heading6 with native outlineLvl 0..5
	type headingSpec struct {
		level  int
		sz     int
		before int
		after  int
		color  string
	}
	headings := []headingSpec{
		{1, 44, 320, 140, "111827"},
		{2, 36, 260, 120, "111827"},
		{3, 30, 220, 100, "1F2937"},
		{4, 26, 180, 80, "1F2937"},
		{5, 24, 140, 60, "374151"},
		{6, 22, 120, 60, "4B5563"},
	}
	for _, h := range headings {
		fmt.Fprintf(&b, `<w:style w:type="paragraph" w:styleId="Heading%d">`, h.level)
		fmt.Fprintf(&b, `<w:name w:val="heading %d"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/>`, h.level)
		fmt.Fprintf(&b, `<w:pPr><w:keepNext/><w:spacing w:before="%d" w:after="%d"/><w:outlineLvl w:val="%d"/></w:pPr>`, h.before, h.after, h.level-1)
		fmt.Fprintf(&b, `<w:rPr><w:b/><w:color w:val="%s"/><w:sz w:val="%d"/><w:szCs w:val="%d"/></w:rPr>`, h.color, h.sz, h.sz)
		b.WriteString(`</w:style>`)
	}

	// Hyperlink character style
	b.WriteString(`<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:color w:val="2563EB"/><w:u w:val="single"/></w:rPr></w:style>`)
	b.WriteString(`<w:style w:type="character" w:styleId="DefaultParagraphFont" w:default="1"><w:name w:val="Default Paragraph Font"/></w:style>`)
	// Cover and TOC styles used by single-document Space exports
	b.WriteString(`<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="240" w:after="160"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="52"/><w:szCs w:val="52"/></w:rPr></w:style>`)
	b.WriteString(`<w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="0" w:after="120"/></w:pPr><w:rPr><w:color w:val="475569"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:style>`)
	b.WriteString(`<w:style w:type="paragraph" w:styleId="TOCHeading"><w:name w:val="TOC Heading"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="120" w:after="160"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="34"/><w:szCs w:val="34"/></w:rPr></w:style>`)
	// Default table styles: keep default borders/margins/first-row header shading in style definitions
	// so unmodified tables round-trip without materializing explicit border/background attributes.
	b.WriteString(`<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>`)
	b.WriteString(`<w:style w:type="table" w:styleId="DocFabricTable"><w:name w:val="DocFabric Table"/><w:basedOn w:val="TableNormal"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:left w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:right w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/></w:tblBorders><w:tblCellMar><w:top w:w="100" w:type="dxa"/><w:left w:w="140" w:type="dxa"/><w:bottom w:w="100" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/></w:tcPr></w:tblStylePr></w:style>`)
	if extraStylesXML != "" {
		b.WriteString(extraStylesXML)
	}
	b.WriteString(`</w:styles>`)
	return []byte(b.String())
}

type orderedListInstance struct {
	NumID int
	Start int
	Level int
}

func buildNumberingXML(orderedInstances []orderedListInstance) []byte {
	var b strings.Builder
	b.WriteString(xml.Header)
	b.WriteString(`<w:numbering xmlns:w="` + nsWordprocessingML + `">`)

	// AbstractNum 1: multi-level bullet list (9 levels 0..8: 3-layer cycle ● / ○ / ■).
	// Explicitly bind bullet glyphs to Arial (including eastAsia) so ○/■ do not fall back
	// to full-width CJK geometric glyphs, and size ■ to 18 half-points (9pt) for equal optical weight.
	bullets := []string{"●", "○", "■", "●", "○", "■", "●", "○", "■"}
	bulletSizes := []int{22, 22, 18, 22, 22, 18, 22, 22, 18}
	b.WriteString(`<w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="multilevel"/>`)
	for lvl := 0; lvl < 9; lvl++ {
		indent := (lvl + 1) * 360
		sz := bulletSizes[lvl]
		fmt.Fprintf(&b, `<w:lvl w:ilvl="%d"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="%s"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="%d" w:hanging="240"/></w:pPr><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="Arial" w:cs="Arial" w:hint="default"/><w:sz w:val="%d"/><w:szCs w:val="%d"/></w:rPr></w:lvl>`,
			lvl, bullets[lvl], indent, sz, sz)
	}
	b.WriteString(`</w:abstractNum>`)

	// AbstractNum 2: multi-level decimal/letter ordered list (9 levels 0..8)
	numFmts := []string{"decimal", "lowerLetter", "lowerRoman", "decimal", "lowerLetter", "lowerRoman", "decimal", "lowerLetter", "lowerRoman"}
	b.WriteString(`<w:abstractNum w:abstractNumId="2"><w:multiLevelType w:val="multilevel"/>`)
	for lvl := 0; lvl < 9; lvl++ {
		indent := (lvl + 1) * 360
		fmt.Fprintf(&b, `<w:lvl w:ilvl="%d"><w:start w:val="1"/><w:numFmt w:val="%s"/><w:lvlText w:val="%%%d."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="%d" w:hanging="240"/></w:pPr></w:lvl>`,
			lvl, numFmts[lvl], lvl+1, indent)
	}
	b.WriteString(`</w:abstractNum>`)

	// Num 1: default bullet list instance
	b.WriteString(`<w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>`)
	// Num 2: default ordered list starting at 1
	b.WriteString(`<w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>`)

	// Custom / per-list ordered list instances (numId >= 3)
	for _, inst := range orderedInstances {
		if inst.NumID <= 2 {
			continue
		}
		start := inst.Start
		if start < 1 {
			start = 1
		}
		lvl := inst.Level
		if lvl < 0 {
			lvl = 0
		}
		if lvl > 8 {
			lvl = 8
		}
		fmt.Fprintf(&b, `<w:num w:numId="%d"><w:abstractNumId w:val="2"/><w:lvlOverride w:ilvl="%d"><w:startOverride w:val="%d"/></w:lvlOverride></w:num>`,
			inst.NumID, lvl, start)
	}

	b.WriteString(`</w:numbering>`)
	return []byte(b.String())
}

// blendHexOnWhite composites a #RRGGBB color at opacityPct (1..100) over a
// white (#FFFFFF) background and returns uppercase 6-char hex without '#'.
func blendHexOnWhite(hexColor string, opacityPct int) string {
	clean := strings.TrimPrefix(strings.TrimSpace(hexColor), "#")
	if len(clean) != 6 {
		return "FFFFFF"
	}
	r, err1 := strconv.ParseInt(clean[0:2], 16, 64)
	g, err2 := strconv.ParseInt(clean[2:4], 16, 64)
	b, err3 := strconv.ParseInt(clean[4:6], 16, 64)
	if err1 != nil || err2 != nil || err3 != nil {
		return "FFFFFF"
	}
	if opacityPct <= 0 {
		opacityPct = 100
	}
	if opacityPct > 100 {
		opacityPct = 100
	}
	alpha := float64(opacityPct) / 100.0
	blend := func(ch int64) int {
		v := math.Round(float64(ch)*alpha + 255.0*(1.0-alpha))
		if v < 0 {
			return 0
		}
		if v > 255 {
			return 255
		}
		return int(v)
	}
	return fmt.Sprintf("%02X%02X%02X", blend(r), blend(g), blend(b))
}

func pxToTwips(px int) int {
	// 1 px = 0.75 pt = 15 twips at 96 DPI.
	return px * 15
}

func pxToHalfPoints(px int) int {
	// 1 px = 0.75 pt = 1.5 half-points; round to nearest int, min 16 (8pt).
	hp := int(math.Round(float64(px) * 1.5))
	if hp < 12 {
		return 12
	}
	return hp
}

func pxToBorderEighthPoints(px int) int {
	// Word border sz is in 1/8 pt. 1 CSS px = 0.75 pt = 6 eighth-points.
	if px <= 0 {
		return 4
	}
	sz := px * 6
	if sz < 4 {
		sz = 4
	}
	if sz > 96 {
		sz = 96
	}
	return sz
}

func borderStyleToOOXML(style string) string {
	switch style {
	case "none":
		return "none"
	case "dashed":
		return "dashed"
	case "dotted":
		return "dotted"
	case "solid", "":
		return "single"
	default:
		return "single"
	}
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
