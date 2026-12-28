package docx

import (
	"bytes"
	"encoding/xml"
	"fmt"
	"io"
	"math"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/transfer"
)

const (
	maxXMLTreeDepth = 256
	xmlNodeSlabSize = 256
	xmlAttrArenaCap = 256
)

type xmlAttr struct {
	space string
	local string
	value string
}

// xmlNode is a lightweight namespace-aware DOM node for OOXML parts.
type xmlNode struct {
	Space    string
	Local    string
	attrs    []xmlAttr
	Text     string
	Children []*xmlNode
}

type xmlParseFrame struct {
	node       *xmlNode
	textBuf    []byte
	hasTextBuf bool
}

func (f *xmlParseFrame) flushText() {
	if f.hasTextBuf {
		f.node.Text = string(f.textBuf)
		if cap(f.textBuf) > 4096 {
			f.textBuf = nil
		} else {
			f.textBuf = f.textBuf[:0]
		}
		f.hasTextBuf = false
	}
}

func parseXMLTree(data []byte) (*xmlNode, error) {
	dec := xml.NewDecoder(bytes.NewReader(data))
	var stack []xmlParseFrame
	var depth int
	var root *xmlNode
	var slab []xmlNode
	var slabPos int
	var attrArena []xmlAttr

	for {
		tok, err := dec.Token()
		if err != nil {
			if err == io.EOF {
				break
			}
			return nil, err
		}
		switch t := tok.(type) {
		case xml.StartElement:
			if depth >= maxXMLTreeDepth {
				return nil, io.ErrShortBuffer
			}
			if slabPos >= len(slab) {
				slab = make([]xmlNode, xmlNodeSlabSize)
				slabPos = 0
			}
			node := &slab[slabPos]
			slabPos++
			node.Space = t.Name.Space
			node.Local = t.Name.Local
			if len(t.Attr) > 0 {
				if len(attrArena)+len(t.Attr) > cap(attrArena) {
					allocCap := xmlAttrArenaCap
					if len(t.Attr) > allocCap {
						allocCap = len(t.Attr)
					}
					attrArena = make([]xmlAttr, 0, allocCap)
				}
				start := len(attrArena)
				for _, a := range t.Attr {
					attrArena = append(attrArena, xmlAttr{
						space: a.Name.Space,
						local: a.Name.Local,
						value: a.Value,
					})
				}
				end := len(attrArena)
				node.attrs = attrArena[start:end:end]
			}
			if depth > 0 {
				parent := stack[depth-1].node
				parent.Children = append(parent.Children, node)
			} else {
				root = node
			}
			if depth == len(stack) {
				stack = append(stack, xmlParseFrame{})
			}
			// Preserve stack[depth].textBuf so multi-chunk CharData buffers are reused.
			stack[depth].node = node
			stack[depth].hasTextBuf = false
			depth++

		case xml.EndElement:
			if depth > 0 {
				depth--
				top := &stack[depth]
				top.flushText()
				top.node = nil
			}

		case xml.CharData:
			if depth > 0 && len(t) > 0 {
				top := &stack[depth-1]
				if top.hasTextBuf {
					top.textBuf = append(top.textBuf, t...)
				} else if top.node.Text == "" {
					top.node.Text = string(t)
				} else {
					top.hasTextBuf = true
					top.textBuf = append(top.textBuf[:0], top.node.Text...)
					top.textBuf = append(top.textBuf, t...)
					top.node.Text = ""
				}
			}
		}
	}
	for i := 0; i < depth; i++ {
		stack[i].flushText()
	}
	return root, nil
}

func (n *xmlNode) attr(local string) string {
	if n == nil || len(n.attrs) == 0 {
		return ""
	}
	for i := range n.attrs {
		if n.attrs[i].local == local {
			return n.attrs[i].value
		}
	}
	return ""
}

func (n *xmlNode) attrNS(local string, spaces ...string) string {
	if n == nil || len(n.attrs) == 0 {
		return ""
	}
	for _, sp := range spaces {
		if sp == "" {
			continue
		}
		for i := len(n.attrs) - 1; i >= 0; i-- {
			if n.attrs[i].space == sp && n.attrs[i].local == local {
				if n.attrs[i].value != "" {
					return n.attrs[i].value
				}
				break
			}
		}
	}
	return n.attr(local)
}

func (n *xmlNode) child(local string) *xmlNode {
	if n == nil {
		return nil
	}
	for _, c := range n.Children {
		if c.Local == local {
			return c
		}
	}
	return nil
}

func (n *xmlNode) children(local string) []*xmlNode {
	if n == nil {
		return nil
	}
	var out []*xmlNode
	for _, c := range n.Children {
		if c.Local == local {
			out = append(out, c)
		}
	}
	return out
}

// --- Relationships (word/_rels/document.xml.rels) ---

type RelTarget struct {
	ID         string
	Type       string
	Target     string
	TargetMode string
}

type RelsMap map[string]RelTarget

func ParseRelsXML(data []byte) (RelsMap, error) {
	out := make(RelsMap)
	if len(bytes.TrimSpace(data)) == 0 {
		return out, nil
	}
	root, err := parseXMLTree(data)
	if err != nil {
		return nil, err
	}
	for _, rel := range root.children("Relationship") {
		id := rel.attr("Id")
		if id == "" {
			continue
		}
		out[id] = RelTarget{
			ID:         id,
			Type:       rel.attr("Type"),
			Target:     rel.attr("Target"),
			TargetMode: rel.attr("TargetMode"),
		}
	}
	return out, nil
}

// --- Numbering (word/numbering.xml) ---

type NumLevelDef struct {
	NumFmt  string
	LvlText string
	Start   int
	// IsLegal mirrors w:isLgl: every placeholder renders as decimal regardless
	// of the referenced level's own numFmt.
	IsLegal bool
}

type NumInstanceDef struct {
	AbstractNumID  string
	StartOverrides map[int]int
}

type NumberingCatalog struct {
	AbstractNums map[string]map[int]NumLevelDef
	Nums         map[string]NumInstanceDef
	// counters tracks the current value of each level per numbering instance
	// so automatic heading numbers ("1.", "2.1.", "第一章") can be materialized.
	counters map[string]map[int]int
}

func ParseNumberingXML(data []byte) (*NumberingCatalog, error) {
	cat := &NumberingCatalog{
		AbstractNums: make(map[string]map[int]NumLevelDef),
		Nums:         make(map[string]NumInstanceDef),
		counters:     make(map[string]map[int]int),
	}
	if len(bytes.TrimSpace(data)) == 0 {
		return cat, nil
	}
	root, err := parseXMLTree(data)
	if err != nil {
		return nil, err
	}
	for _, abs := range root.children("abstractNum") {
		absID := abs.attr("abstractNumId")
		if absID == "" {
			continue
		}
		levels := make(map[int]NumLevelDef)
		for _, lvl := range abs.children("lvl") {
			ilvl, err := strconv.Atoi(lvl.attr("ilvl"))
			if err != nil {
				continue
			}
			numFmt := ""
			if nf := lvl.child("numFmt"); nf != nil {
				numFmt = nf.attr("val")
			}
			lvlText := ""
			if lt := lvl.child("lvlText"); lt != nil {
				lvlText = lt.attr("val")
			}
			start := 1
			if st := lvl.child("start"); st != nil {
				if v, err := strconv.Atoi(st.attr("val")); err == nil && v > 0 {
					start = v
				}
			}
			levels[ilvl] = NumLevelDef{
				NumFmt:  numFmt,
				LvlText: lvlText,
				Start:   start,
				IsLegal: lvl.child("isLgl") != nil,
			}
		}
		cat.AbstractNums[absID] = levels
	}
	for _, num := range root.children("num") {
		numID := num.attr("numId")
		if numID == "" {
			continue
		}
		absRef := ""
		if ar := num.child("abstractNumId"); ar != nil {
			absRef = ar.attr("val")
		}
		overrides := make(map[int]int)
		for _, ov := range num.children("lvlOverride") {
			ilvl, err := strconv.Atoi(ov.attr("ilvl"))
			if err != nil {
				continue
			}
			if so := ov.child("startOverride"); so != nil {
				if v, err := strconv.Atoi(so.attr("val")); err == nil && v > 0 {
					overrides[ilvl] = v
				}
			}
		}
		cat.Nums[numID] = NumInstanceDef{
			AbstractNumID:  absRef,
			StartOverrides: overrides,
		}
	}
	return cat, nil
}

// Resolve returns whether (numID, ilvl) is ordered and its starting number.
func (c *NumberingCatalog) Resolve(numID string, ilvl int) (ordered bool, start int, ok bool) {
	inst, levels, effIlvl, lvl, found := c.lookupLevel(numID, ilvl)
	if !found {
		return false, 1, false
	}
	start = levelStart(inst, levels, effIlvl)
	switch strings.ToLower(lvl.NumFmt) {
	case "bullet", "none", "":
		return false, 1, true
	default:
		return true, start, true
	}
}

// NextLabel consumes the next automatic number at (numID, ilvl) and renders the
// level label, e.g. "1." or "第二章". Bullet and unknown levels consume nothing
// and return ok=false.
func (c *NumberingCatalog) NextLabel(numID string, ilvl int) (label string, ok bool) {
	inst, levels, effIlvl, lvl, found := c.lookupLevel(numID, ilvl)
	if !found {
		return "", false
	}
	switch strings.ToLower(lvl.NumFmt) {
	case "bullet", "none", "":
		return "", false
	}
	if c.counters == nil {
		c.counters = make(map[string]map[int]int)
	}
	counters := c.counters[numID]
	if counters == nil {
		counters = make(map[int]int)
		c.counters[numID] = counters
	}
	for deeper := effIlvl + 1; deeper <= 9; deeper++ {
		delete(counters, deeper)
	}
	start := levelStart(inst, levels, effIlvl)
	current := counters[effIlvl]
	if current < start-1 {
		current = start - 1
	}
	current++
	counters[effIlvl] = current
	return renderNumLabel(lvl.LvlText, effIlvl, counters, levels, inst), true
}

func (c *NumberingCatalog) lookupLevel(numID string, ilvl int) (NumInstanceDef, map[int]NumLevelDef, int, NumLevelDef, bool) {
	if c == nil || numID == "" || numID == "0" {
		return NumInstanceDef{}, nil, 0, NumLevelDef{}, false
	}
	inst, found := c.Nums[numID]
	if !found {
		return NumInstanceDef{}, nil, 0, NumLevelDef{}, false
	}
	levels, found := c.AbstractNums[inst.AbstractNumID]
	if !found {
		return NumInstanceDef{}, nil, 0, NumLevelDef{}, false
	}
	if lvl, ok := levels[ilvl]; ok {
		return inst, levels, ilvl, lvl, true
	}
	if lvl, ok := levels[0]; ok {
		return inst, levels, 0, lvl, true
	}
	return NumInstanceDef{}, nil, 0, NumLevelDef{}, false
}

func levelStart(inst NumInstanceDef, levels map[int]NumLevelDef, ilvl int) int {
	start := 1
	if lvl, ok := levels[ilvl]; ok && lvl.Start > 0 {
		start = lvl.Start
	}
	if ov, hasOv := inst.StartOverrides[ilvl]; hasOv && ov > 0 {
		start = ov
	}
	return start
}

func renderNumLabel(lvlText string, lvl int, counters map[int]int, levels map[int]NumLevelDef, inst NumInstanceDef) string {
	if lvlText == "" {
		lvlText = "%" + strconv.Itoa(lvl+1) + "."
	}
	legal := false
	if def, ok := levels[lvl]; ok && def.IsLegal {
		legal = true
	}
	var b strings.Builder
	for i := 0; i < len(lvlText); i++ {
		ch := lvlText[i]
		if ch == '%' && i+1 < len(lvlText) && lvlText[i+1] >= '1' && lvlText[i+1] <= '9' {
			ref := int(lvlText[i+1]-'0') - 1
			value := counters[ref]
			numFmt := ""
			if def, ok := levels[ref]; ok {
				numFmt = def.NumFmt
				if value <= 0 {
					value = levelStart(inst, levels, ref)
				}
			} else if value <= 0 {
				value = 1
			}
			if legal {
				numFmt = "decimal"
			}
			b.WriteString(formatNumValue(value, numFmt))
			i++
			continue
		}
		b.WriteByte(ch)
	}
	return b.String()
}

func formatNumValue(value int, numFmt string) string {
	if value <= 0 {
		value = 1
	}
	switch strings.ToLower(numFmt) {
	case "upperroman":
		return strings.ToUpper(romanNumValue(value))
	case "lowerroman":
		return strings.ToLower(romanNumValue(value))
	case "upperletter":
		return letterNumValue(value, true)
	case "lowerletter":
		return letterNumValue(value, false)
	case "decimalzero":
		return fmt.Sprintf("%02d", value)
	case "fullwidth":
		return strings.Map(func(r rune) rune {
			if r >= '0' && r <= '9' {
				return r - '0' + '０'
			}
			return r
		}, strconv.Itoa(value))
	case "chinesecounting", "chinesecountingthousand", "ideographdigital", "taiwanesecounting", "japanesecounting":
		return chineseNumValue(value)
	case "decimalenclosedcircle", "decimalenclosedcirclechinese":
		if value <= 20 {
			return string(rune(0x2460 + value - 1))
		}
		return strconv.Itoa(value)
	case "ideographtraditional":
		// 甲乙丙丁... used by some CJK templates; fall back to readable digits.
		if value <= 10 {
			return string([]rune("甲乙丙丁戊己庚辛壬癸")[value-1])
		}
		return strconv.Itoa(value)
	default:
		return strconv.Itoa(value)
	}
}

func romanNumValue(n int) string {
	if n <= 0 || n > 3999 {
		return strconv.Itoa(n)
	}
	values := []int{1000, 900, 500, 400, 100, 90, 50, 40, 10, 9, 5, 4, 1}
	symbols := []string{"M", "CM", "D", "CD", "C", "XC", "L", "XL", "X", "IX", "V", "IV", "I"}
	var b strings.Builder
	for i, v := range values {
		for n >= v {
			b.WriteString(symbols[i])
			n -= v
		}
	}
	return b.String()
}

func letterNumValue(n int, upper bool) string {
	if n <= 0 {
		return strconv.Itoa(n)
	}
	var out []rune
	for n > 0 {
		n--
		out = append([]rune{rune('a' + n%26)}, out...)
		n /= 26
	}
	s := string(out)
	if upper {
		return strings.ToUpper(s)
	}
	return s
}

func chineseNumValue(n int) string {
	if n <= 0 || n >= 10000 {
		return strconv.Itoa(n)
	}
	digits := []rune("零一二三四五六七八九")
	units := []string{"", "十", "百", "千"}
	var b strings.Builder
	started := false
	zeroPending := false
	divisors := []int{1000, 100, 10, 1}
	for i, div := range divisors {
		d := n / div % 10
		pos := 3 - i
		if d == 0 {
			if started {
				zeroPending = true
			}
			continue
		}
		if zeroPending {
			b.WriteRune('零')
			zeroPending = false
		}
		b.WriteRune(digits[d])
		b.WriteString(units[pos])
		started = true
	}
	s := b.String()
	if strings.HasPrefix(s, "一十") {
		s = "十" + strings.TrimPrefix(s, "一十")
	}
	return s
}

// --- Styles (word/styles.xml) ---

type RunProps struct {
	Bold            *bool
	Italic          *bool
	Underline       *bool
	Strike          *bool
	Code            *bool
	ColorHex        string
	FontSizeHalfPts int
	HighlightHex    string
}

type ParaProps struct {
	Align         string
	IndentTwips   int
	HangingTwips  int
	HasLeftBorder bool
	OutlineLvl    *int
	NumID         string
	NumILvl       *int
}

type StyleDef struct {
	ID      string
	Type    string
	Name    string
	BasedOn string
	Para    ParaProps
	Run     RunProps
}

type StyleSheet struct {
	DefaultPara              ParaProps
	DefaultRun               RunProps
	Styles                   map[string]*StyleDef
	DefaultParaID            string
	DefaultCharID            string
	DefaultFontHP            int
	DefaultColorHex          string
	EffectiveDefaultFontHP   int
	EffectiveDefaultColorHex string
}

type ResolvedParaStyle struct {
	StyleID      string
	StyleName    string
	HeadingLevel int
	IsCaption    bool
	IsReqTitle   bool
	Para         ParaProps
	Run          RunProps
}

var wordHighlightMap = map[string]string{
	"yellow":      "#FEF08A",
	"green":       "#BBF7D0",
	"cyan":        "#A5F3FC",
	"magenta":     "#F5D0FE",
	"blue":        "#BFDBFE",
	"red":         "#FECACA",
	"darkblue":    "#93C5FD",
	"darkcyan":    "#67E8F9",
	"darkgreen":   "#86EFAC",
	"darkmagenta": "#E879F9",
	"darkred":     "#FCA5A5",
	"darkyellow":  "#FDE047",
	"darkgray":    "#D1D5DB",
	"lightgray":   "#E5E7EB",
	"black":       "#CBD5E1",
}

var monospaceFontNames = []string{
	"consolas",
	"courier",
	"menlo",
	"monaco",
	"dejavu sans mono",
	"noto sans mono",
	"jetbrains mono",
	"fira code",
	"source code pro",
	"sf mono",
	"ubuntu mono",
	"monospace",
}

func ParseStylesXML(data []byte) (*StyleSheet, error) {
	ss := &StyleSheet{
		Styles:        make(map[string]*StyleDef),
		DefaultFontHP: 22,
	}
	if len(bytes.TrimSpace(data)) == 0 {
		return ss, nil
	}
	root, err := parseXMLTree(data)
	if err != nil {
		return nil, err
	}

	if dd := root.child("docDefaults"); dd != nil {
		if rPrDef := dd.child("rPrDefault"); rPrDef != nil {
			if rPr := rPrDef.child("rPr"); rPr != nil {
				ss.DefaultRun = parseRunPropsNode(rPr)
				if ss.DefaultRun.FontSizeHalfPts > 0 {
					ss.DefaultFontHP = ss.DefaultRun.FontSizeHalfPts
				}
				if ss.DefaultRun.ColorHex != "" {
					ss.DefaultColorHex = ss.DefaultRun.ColorHex
				}
			}
		}
		if pPrDef := dd.child("pPrDefault"); pPrDef != nil {
			if pPr := pPrDef.child("pPr"); pPr != nil {
				ss.DefaultPara = parseParaPropsNode(pPr)
			}
		}
	}

	for _, st := range root.children("style") {
		id := st.attr("styleId")
		if id == "" {
			continue
		}
		def := &StyleDef{
			ID:   id,
			Type: st.attr("type"),
		}
		if nm := st.child("name"); nm != nil {
			def.Name = nm.attr("val")
		}
		if bo := st.child("basedOn"); bo != nil {
			def.BasedOn = bo.attr("val")
		}
		if pPr := st.child("pPr"); pPr != nil {
			def.Para = parseParaPropsNode(pPr)
		}
		if rPr := st.child("rPr"); rPr != nil {
			def.Run = parseRunPropsNode(rPr)
		}
		isDefault := st.attr("default") == "1" || strings.EqualFold(st.attr("default"), "true")
		if isDefault && def.Type == "paragraph" && ss.DefaultParaID == "" {
			ss.DefaultParaID = id
		}
		if isDefault && def.Type == "character" && ss.DefaultCharID == "" {
			ss.DefaultCharID = id
		}
		ss.Styles[id] = def
	}

	if ss.DefaultParaID != "" {
		resolvedNormal := ss.ResolveParagraphStyle(ss.DefaultParaID)
		if resolvedNormal.Run.FontSizeHalfPts > 0 {
			ss.EffectiveDefaultFontHP = resolvedNormal.Run.FontSizeHalfPts
		}
		if resolvedNormal.Run.ColorHex != "" {
			ss.EffectiveDefaultColorHex = resolvedNormal.Run.ColorHex
		}
	}

	return ss, nil
}

func (ss *StyleSheet) ResolveParagraphStyle(styleID string) ResolvedParaStyle {
	out := ResolvedParaStyle{StyleID: styleID}
	if ss == nil {
		out.StyleName = NormalizeLocalizedStyleName(styleID, "")
		out.IsReqTitle = strings.EqualFold(strings.TrimSpace(styleID), "dfreqtitle")
		return out
	}
	out.Para = ss.DefaultPara
	if styleID == "" {
		styleID = ss.DefaultParaID
	}
	out.StyleID = styleID
	chain := ss.collectChain(styleID)
	rawName := ""
	for _, st := range chain {
		if st.Name != "" {
			rawName = st.Name
		}
		if lvl := headingLevelFromStyle(st); lvl > 0 {
			out.HeadingLevel = lvl
		}
		if st.Para.OutlineLvl != nil && *st.Para.OutlineLvl >= 0 && *st.Para.OutlineLvl <= 5 {
			out.HeadingLevel = *st.Para.OutlineLvl + 1
		}
		if isCaptionStyle(st) {
			out.IsCaption = true
		}
		if strings.EqualFold(strings.TrimSpace(st.ID), "dfreqtitle") || strings.EqualFold(strings.TrimSpace(st.Name), "dfreqtitle") {
			out.IsReqTitle = true
		}
		mergeParaProps(&out.Para, st.Para)
		mergeRunProps(&out.Run, st.Run)
	}
	out.StyleName = NormalizeLocalizedStyleName(styleID, rawName)
	if strings.EqualFold(strings.TrimSpace(styleID), "dfreqtitle") || strings.EqualFold(strings.TrimSpace(rawName), "dfreqtitle") {
		out.IsReqTitle = true
	}
	return out
}

func isCaptionStyle(st *StyleDef) bool {
	for _, cand := range []string{st.ID, st.Name} {
		clean := strings.ToLower(strings.TrimSpace(cand))
		switch clean {
		case "caption", "题注", "图注", "圖注", "titulek", "beschriftung",
			"légende", "legende", "didascalia", "podpis", "название", "図表番号", "캡션":
			return true
		}
	}
	return false
}

func isHyperlinkCharacterStyle(st *StyleDef) bool {
	if st == nil {
		return false
	}
	for _, cand := range []string{st.ID, st.Name} {
		clean := strings.ToLower(strings.ReplaceAll(strings.TrimSpace(cand), " ", ""))
		if clean == "hyperlink" || clean == "followedhyperlink" {
			return true
		}
	}
	return false
}

func (ss *StyleSheet) ResolveRunProps(charStyleID string, paraRun RunProps, rPrNode *xmlNode, inHyperlink bool) RunProps {
	var out RunProps
	// Only inherit formatting marks from paragraph style (not heading font size/color).
	out.Bold = paraRun.Bold
	out.Italic = paraRun.Italic
	out.Underline = paraRun.Underline
	out.Strike = paraRun.Strike
	out.Code = paraRun.Code

	if ss != nil && charStyleID != "" {
		chain := ss.collectChain(charStyleID)
		for _, st := range chain {
			if inHyperlink && isHyperlinkCharacterStyle(st) {
				// Do not convert Word/WPS Hyperlink or FollowedHyperlink character styles into explicit color+underline marks.
				continue
			}
			mergeRunProps(&out, st.Run)
		}
	}
	if rPrNode != nil {
		direct := parseRunPropsNode(rPrNode)
		mergeRunProps(&out, direct)
	}
	return out
}

func (ss *StyleSheet) collectChain(styleID string) []*StyleDef {
	if ss == nil || styleID == "" {
		return nil
	}
	seen := make(map[string]bool)
	var rev []*StyleDef
	cur := styleID
	for cur != "" && !seen[cur] && len(rev) < 16 {
		seen[cur] = true
		st, ok := ss.Styles[cur]
		if !ok {
			break
		}
		rev = append(rev, st)
		cur = st.BasedOn
	}
	chain := make([]*StyleDef, len(rev))
	for i := range rev {
		chain[i] = rev[len(rev)-1-i]
	}
	return chain
}

var localizedHeadingPrefixes = []string{
	"heading",
	"标题",
	"標題",
	"nadpis",
	"überschrift",
	"uberschrift",
	"titre",
	"título",
	"titulo",
	"titolo",
	"nagłówek",
	"naglowek",
	"заголовок",
	"見出し",
	"제목",
	"kop",
	"rubrik",
	"overskrift",
}

func localizedHeadingLevel(raw string) int {
	clean := strings.ToLower(strings.TrimSpace(raw))
	clean = strings.ReplaceAll(clean, " ", "")
	clean = strings.ReplaceAll(clean, "-", "")
	clean = strings.ReplaceAll(clean, "_", "")
	for _, pfx := range localizedHeadingPrefixes {
		if !strings.HasPrefix(clean, pfx) {
			continue
		}
		rest := strings.TrimPrefix(clean, pfx)
		if len(rest) == 1 && rest[0] >= '1' && rest[0] <= '6' {
			return int(rest[0] - '0')
		}
	}
	return 0
}

// NormalizeLocalizedStyleName maps localized Word/WPS/LibreOffice heading style names
// (e.g., Czech "Nadpis1", Chinese "标题 1", German "Überschrift 2") to canonical "heading N"
// while preserving non-heading style names unchanged.
func NormalizeLocalizedStyleName(styleID, styleName string) string {
	for _, cand := range []string{styleName, styleID} {
		if lvl := localizedHeadingLevel(cand); lvl > 0 {
			return "heading " + strconv.Itoa(lvl)
		}
	}
	if s := strings.TrimSpace(styleName); s != "" {
		return s
	}
	return strings.TrimSpace(styleID)
}

func headingLevelFromStyle(st *StyleDef) int {
	for _, cand := range []string{st.Name, st.ID} {
		if lvl := localizedHeadingLevel(cand); lvl > 0 {
			return lvl
		}
	}
	return 0
}

func parseParaPropsNode(pPr *xmlNode) ParaProps {
	var pp ParaProps
	if pPr == nil {
		return pp
	}
	if jc := pPr.child("jc"); jc != nil {
		pp.Align = ooxmlToKDocAlign(jc.attr("val"))
	}
	if ind := pPr.child("ind"); ind != nil {
		if leftStr := ind.attr("left"); leftStr != "" {
			if v, err := strconv.Atoi(leftStr); err == nil && v > 0 {
				pp.IndentTwips = v
			}
		}
		if hangStr := ind.attr("hanging"); hangStr != "" {
			if v, err := strconv.Atoi(hangStr); err == nil && v > 0 {
				pp.HangingTwips = v
			}
		}
	}
	if np := pPr.child("numPr"); np != nil {
		if nid := np.child("numId"); nid != nil {
			pp.NumID = strings.TrimSpace(nid.attr("val"))
		}
		if il := np.child("ilvl"); il != nil {
			if v, err := strconv.Atoi(il.attr("val")); err == nil && v >= 0 {
				pp.NumILvl = &v
			}
		}
	}
	if pBdr := pPr.child("pBdr"); pBdr != nil {
		if left := pBdr.child("left"); left != nil && left.attr("val") != "none" && left.attr("val") != "nil" {
			pp.HasLeftBorder = true
		}
	}
	if ol := pPr.child("outlineLvl"); ol != nil {
		if v, err := strconv.Atoi(ol.attr("val")); err == nil && v >= 0 && v <= 9 {
			pp.OutlineLvl = &v
		}
	}
	return pp
}

func parseRunPropsNode(rPr *xmlNode) RunProps {
	var rp RunProps
	if rPr == nil {
		return rp
	}
	if b := rPr.child("b"); b != nil {
		v := parseOOXMLBool(b)
		rp.Bold = &v
	}
	if i := rPr.child("i"); i != nil {
		v := parseOOXMLBool(i)
		rp.Italic = &v
	}
	if u := rPr.child("u"); u != nil {
		val := strings.ToLower(u.attr("val"))
		v := val != "none" && val != "0" && val != "false"
		rp.Underline = &v
	}
	if st := rPr.child("strike"); st != nil {
		v := parseOOXMLBool(st)
		rp.Strike = &v
	} else if dst := rPr.child("dstrike"); dst != nil {
		v := parseOOXMLBool(dst)
		rp.Strike = &v
	}
	if rf := rPr.child("rFonts"); rf != nil {
		for _, attr := range []string{"ascii", "hAnsi", "cs"} {
			if isMonospaceFont(rf.attr(attr)) {
				v := true
				rp.Code = &v
				break
			}
		}
	}
	if c := rPr.child("color"); c != nil {
		if hex := normalizeHexColor(c.attr("val")); hex != "" {
			rp.ColorHex = hex
		}
	}
	if sz := rPr.child("sz"); sz != nil {
		if v, err := strconv.Atoi(sz.attr("val")); err == nil && v > 0 {
			rp.FontSizeHalfPts = v
		}
	}
	if hi := rPr.child("highlight"); hi != nil {
		if mapped, ok := wordHighlightMap[strings.ToLower(hi.attr("val"))]; ok {
			rp.HighlightHex = mapped
		}
	}
	if rp.HighlightHex == "" {
		if shd := rPr.child("shd"); shd != nil {
			fill := normalizeHexColor(shd.attr("fill"))
			// Note: writer.go writes F3F4F6 shading on inline code runs; don't promote that to highlight when Code==true.
			if fill != "" && fill != "#FFFFFF" {
				rp.HighlightHex = fill
			}
		}
	}
	return rp
}

func mergeParaProps(dst *ParaProps, src ParaProps) {
	if src.Align != "" {
		dst.Align = src.Align
	}
	if src.IndentTwips > 0 {
		dst.IndentTwips = src.IndentTwips
	}
	if src.HangingTwips > 0 {
		dst.HangingTwips = src.HangingTwips
	}
	if src.HasLeftBorder {
		dst.HasLeftBorder = true
	}
	if src.OutlineLvl != nil {
		dst.OutlineLvl = src.OutlineLvl
	}
	if src.NumID != "" {
		dst.NumID = src.NumID
		dst.NumILvl = src.NumILvl
	}
}

func mergeRunProps(dst *RunProps, src RunProps) {
	if src.Bold != nil {
		dst.Bold = src.Bold
	}
	if src.Italic != nil {
		dst.Italic = src.Italic
	}
	if src.Underline != nil {
		dst.Underline = src.Underline
	}
	if src.Strike != nil {
		dst.Strike = src.Strike
	}
	if src.Code != nil {
		dst.Code = src.Code
	}
	if src.ColorHex != "" {
		dst.ColorHex = src.ColorHex
	}
	if src.FontSizeHalfPts > 0 {
		dst.FontSizeHalfPts = src.FontSizeHalfPts
	}
	if src.HighlightHex != "" {
		dst.HighlightHex = src.HighlightHex
	}
}

func parseOOXMLBool(n *xmlNode) bool {
	val := strings.ToLower(strings.TrimSpace(n.attr("val")))
	return val != "0" && val != "false" && val != "off"
}

func isMonospaceFont(name string) bool {
	lower := strings.ToLower(strings.TrimSpace(name))
	if lower == "" {
		return false
	}
	for _, mono := range monospaceFontNames {
		if strings.Contains(lower, mono) {
			return true
		}
	}
	return false
}

func normalizeHexColor(raw string) string {
	clean := strings.TrimPrefix(strings.TrimSpace(raw), "#")
	if len(clean) != 6 || strings.EqualFold(clean, "auto") {
		return ""
	}
	cand := "#" + strings.ToUpper(clean)
	if transfer.IsValidKDocHex6(cand) {
		return cand
	}
	return ""
}

func ooxmlToKDocAlign(jc string) string {
	switch strings.ToLower(strings.TrimSpace(jc)) {
	case "left", "start":
		return "left"
	case "center":
		return "center"
	case "right", "end":
		return "right"
	case "both", "distribute", "justify":
		return "justify"
	default:
		return ""
	}
}

func halfPointsToPx(hp int) int {
	if hp <= 0 {
		return 0
	}
	return int(math.Round(float64(hp) / 1.5))
}

func borderStyleFromOOXML(val string) string {
	switch strings.ToLower(strings.TrimSpace(val)) {
	case "none", "nil":
		return "none"
	case "dashed", "dashsmallgap", "dotdash", "dotdotdash":
		return "dashed"
	case "dotted":
		return "dotted"
	case "":
		return ""
	default:
		return "solid"
	}
}

func borderEighthPointsToPx(szStr string) int {
	sz, err := strconv.Atoi(szStr)
	if err != nil || sz <= 0 {
		return 0
	}
	px := int(math.Round(float64(sz) / 6.0))
	if px < 1 {
		px = 1
	}
	if px > 8 {
		px = 8
	}
	return px
}
