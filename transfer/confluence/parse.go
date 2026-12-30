// Package confluence implements a pure-Go Confluence Storage Format (XHTML + ac:/ri: macros)
// importer that emits strictly validated KDoc V1 documents.
package confluence

import (
	"bytes"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"regexp"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
)

const (
	// DefaultMaxInputBytes caps Confluence Storage Format payload size (16 MiB).
	DefaultMaxInputBytes = 16 << 20
	// DefaultMaxXMLDepth caps nested element depth to defend against XML bomb inputs.
	DefaultMaxXMLDepth = 128
	// DefaultMaxTokens caps total XML tokens parsed per document.
	DefaultMaxTokens = 250000
)

var (
	// ErrInvalidInput indicates malformed, unsafe, or oversized Confluence input.
	ErrInvalidInput = errors.New("transfer/confluence: invalid input")

	doctypeOrEntityRe = regexp.MustCompile(`(?is)<!\s*(?:doctype|entity)\b`)
	hexColorRe        = regexp.MustCompile(`(?i)^#([0-9a-f]{3}|[0-9a-f]{6})$`)
	rgbColorRe        = regexp.MustCompile(`(?i)^rgb\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})\s*\)$`)
	fontSizePxRe      = regexp.MustCompile(`(?i)^(\d+(?:\.\d+)?)\s*px$`)
	marginLeftPxRe    = regexp.MustCompile(`(?i)^(\d+(?:\.\d+)?)\s*px$`)
)

// ResolvedAttachment carries host-supplied attachment resolution metadata.
type ResolvedAttachment struct {
	AssetID   string
	Data      []byte
	MediaType string
	AltText   string
}

// ParseOptions configures Confluence Storage Format parsing and safety bounds.
type ParseOptions struct {
	FileName          string
	EntryPath         string
	MaxInputBytes     int
	MaxXMLDepth       int
	MaxTokens         int
	ResolveAttachment func(filename string) (ResolvedAttachment, bool)
	ResolvePageLink   func(spaceKey, title string) (docID, blockID string, ok bool)
	PreviousBody      kdoc.Document
}

func (o ParseOptions) withDefaults() ParseOptions {
	if o.MaxInputBytes <= 0 {
		o.MaxInputBytes = DefaultMaxInputBytes
	}
	if o.MaxXMLDepth <= 0 {
		o.MaxXMLDepth = DefaultMaxXMLDepth
	}
	if o.MaxTokens <= 0 {
		o.MaxTokens = DefaultMaxTokens
	}
	return o
}

// ParsedDocument holds the converted KDoc V1 body and import metadata.
type ParsedDocument struct {
	SuggestedTitle string
	ExplicitTitle  string
	Body           map[string]any
	Images         []transfer.ImportImageRef
	ImageBytes     map[string][]byte
	Warnings       []transfer.ImportWarning
	LinkStats      transfer.ImportLinkStats
	SourceSHA256   string
	ByteSize       int
}

type xmlNode struct {
	name     string // normalized lowercase prefix:local or local
	attrs    map[string]string
	children []*xmlNode
	text     string
	isText   bool
}

func (n *xmlNode) attr(key string) string {
	if n == nil || n.attrs == nil {
		return ""
	}
	return n.attrs[strings.ToLower(key)]
}

func (n *xmlNode) findChild(name string) *xmlNode {
	for _, c := range n.children {
		if !c.isText && c.name == name {
			return c
		}
	}
	return nil
}

func (n *xmlNode) findChildren(name string) []*xmlNode {
	var out []*xmlNode
	for _, c := range n.children {
		if !c.isText && c.name == name {
			out = append(out, c)
		}
	}
	return out
}

func (n *xmlNode) plainText() string {
	if n == nil {
		return ""
	}
	if n.isText {
		return n.text
	}
	var b strings.Builder
	for _, c := range n.children {
		b.WriteString(c.plainText())
	}
	return b.String()
}

// Parse converts Confluence Storage Format bytes into a validated KDoc V1 document.
func Parse(raw []byte, opts ParseOptions) (*ParsedDocument, error) {
	opts = opts.withDefaults()
	if len(raw) > opts.MaxInputBytes {
		return nil, fmt.Errorf("%w: input exceeds %d bytes", ErrInvalidInput, opts.MaxInputBytes)
	}
	if !utf8.Valid(raw) {
		return nil, fmt.Errorf("%w: input is not valid UTF-8", ErrInvalidInput)
	}
	if doctypeOrEntityRe.Match(raw) {
		return nil, fmt.Errorf("%w: DOCTYPE and ENTITY declarations are forbidden", ErrInvalidInput)
	}

	root, err := parseFragmentXML(raw, opts.MaxXMLDepth, opts.MaxTokens)
	if err != nil {
		return nil, err
	}

	res := &ParsedDocument{
		ImageBytes:   make(map[string][]byte),
		SourceSHA256: transfer.SHA256Hex(raw),
		ByteSize:     len(raw),
	}
	conv := &converter{
		opts: opts,
		res:  res,
		ids:  transfer.NewBlockIDAllocator(),
		seen: make(map[string]int),
	}

	blocks := conv.convertBlocks(root.children)
	if len(blocks) == 0 {
		blocks = []any{conv.emptyParagraph()}
	}

	body := map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": blocks,
	}

	stats := transfer.NormalizeKDocNesting(body, conv.ids)
	if stats.FlattenedNestedTables > 0 || stats.FlattenedNestedTabs > 0 || stats.FlattenedNestedColumns > 0 || stats.FlattenedColumnsInTable > 0 || stats.FlattenedOverDepth > 0 {
		conv.addWarning(transfer.ImportWarningTableMergedCellsFlattened, "nested containers flattened to satisfy KDoc nesting rules")
	}
	transfer.NormalizeKDocArrays(body)

	if opts.PreviousBody != nil {
		transfer.InheritBlockIDs(opts.PreviousBody, body)
	}
	if err := transfer.ValidateKDocBody(body); err != nil {
		return nil, fmt.Errorf("%w: generated invalid KDoc: %v", ErrInvalidInput, err)
	}

	explicitTitle := extractLeadingH1(body)
	res.ExplicitTitle = explicitTitle
	if explicitTitle != "" {
		res.SuggestedTitle = transfer.ClampTitle(explicitTitle, "Untitled Document")
	} else {
		res.SuggestedTitle = transfer.TitleFromFilename(opts.FileName)
	}
	res.Body = body
	return res, nil
}

func parseFragmentXML(raw []byte, maxDepth, maxTokens int) (*xmlNode, error) {
	trimmed := bytes.TrimPrefix(raw, []byte{0xEF, 0xBB, 0xBF})
	wrapped := `<root xmlns:ac="http://atlassian.com/content" xmlns:ri="http://atlassian.com/resource/identifier">` + string(trimmed) + `</root>`
	dec := xml.NewDecoder(strings.NewReader(wrapped))
	dec.Strict = false
	// Omit <link> from HTMLAutoClose so <ac:link>...</ac:link> parses as a container element.
	autoClose := make([]string, 0, len(xml.HTMLAutoClose))
	for _, tag := range xml.HTMLAutoClose {
		if tag != "link" {
			autoClose = append(autoClose, tag)
		}
	}
	dec.AutoClose = autoClose
	dec.Entity = xml.HTMLEntity

	stack := []*xmlNode{{name: "root"}}
	tokens := 0
	for {
		tok, err := dec.Token()
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, fmt.Errorf("%w: XML parse error: %v", ErrInvalidInput, err)
		}
		tokens++
		if tokens > maxTokens {
			return nil, fmt.Errorf("%w: XML token count exceeded %d", ErrInvalidInput, maxTokens)
		}
		switch t := tok.(type) {
		case xml.StartElement:
			if len(stack) >= maxDepth+1 {
				return nil, fmt.Errorf("%w: XML nesting depth exceeded %d", ErrInvalidInput, maxDepth)
			}
			attrs := make(map[string]string, len(t.Attr))
			for _, a := range t.Attr {
				key := normalizeXMLName(a.Name)
				attrs[key] = a.Value
			}
			el := &xmlNode{
				name:  normalizeXMLName(t.Name),
				attrs: attrs,
			}
			// Skip pushing the synthetic <root> wrapper onto itself.
			if len(stack) == 1 && el.name == "root" && len(stack[0].children) == 0 {
				continue
			}
			parent := stack[len(stack)-1]
			parent.children = append(parent.children, el)
			stack = append(stack, el)
		case xml.EndElement:
			endName := normalizeXMLName(t.Name)
			if len(stack) > 1 {
				// Unwind to the matching open element so HTML auto-close quirks stay safe.
				matchIdx := -1
				for i := len(stack) - 1; i >= 1; i-- {
					if stack[i].name == endName {
						matchIdx = i
						break
					}
				}
				if matchIdx >= 1 {
					stack = stack[:matchIdx]
				}
			}
		case xml.CharData:
			if len(t) > 0 {
				parent := stack[len(stack)-1]
				parent.children = append(parent.children, &xmlNode{
					isText: true,
					text:   string(t),
				})
			}
		case xml.Directive:
			if doctypeOrEntityRe.Match(t) {
				return nil, fmt.Errorf("%w: DOCTYPE and ENTITY declarations are forbidden", ErrInvalidInput)
			}
		}
	}
	return stack[0], nil
}

func normalizeXMLName(name xml.Name) string {
	local := strings.ToLower(name.Local)
	space := strings.ToLower(name.Space)
	switch space {
	case "http://atlassian.com/content", "ac":
		return "ac:" + local
	case "http://atlassian.com/resource/identifier", "ri":
		return "ri:" + local
	case "":
		return local
	default:
		return space + ":" + local
	}
}

type markState struct {
	bold      bool
	italic    bool
	underline bool
	strike    bool
	code      bool
	sub       bool
	sup       bool
	color     string
	fontSize  int
	highlight string
	linkHref  string
	docLink   *docLinkMeta
}

type docLinkMeta struct {
	occurrenceId string
	documentId   string
	blockId      string
}

func (m markState) toMarks() []any {
	var out []any
	if m.bold {
		out = append(out, map[string]any{"type": "bold"})
	}
	if m.italic {
		out = append(out, map[string]any{"type": "italic"})
	}
	if m.underline {
		out = append(out, map[string]any{"type": "underline"})
	}
	if m.strike {
		out = append(out, map[string]any{"type": "strike"})
	}
	if m.code {
		out = append(out, map[string]any{"type": "code"})
	}
	if m.sub {
		out = append(out, map[string]any{"type": "sub"})
	}
	if m.sup {
		out = append(out, map[string]any{"type": "sup"})
	}
	if m.highlight != "" {
		out = append(out, map[string]any{"type": "highlight", "attrs": map[string]any{"color": m.highlight}})
	}
	if m.color != "" || m.fontSize >= 10 {
		attrs := map[string]any{}
		if m.color != "" {
			attrs["color"] = m.color
		}
		if m.fontSize >= 10 && m.fontSize <= 72 {
			attrs["fontSize"] = float64(m.fontSize)
		}
		if len(attrs) > 0 {
			out = append(out, map[string]any{"type": "textStyle", "attrs": attrs})
		}
	}
	if m.docLink != nil {
		attrs := map[string]any{
			"occurrenceId": m.docLink.occurrenceId,
			"documentId":   m.docLink.documentId,
		}
		if m.docLink.blockId != "" {
			attrs["blockId"] = m.docLink.blockId
		}
		out = append(out, map[string]any{"type": "documentLink", "attrs": attrs})
	} else if m.linkHref != "" {
		out = append(out, map[string]any{"type": "link", "attrs": map[string]any{"href": m.linkHref}})
	}
	return out
}

type converter struct {
	opts ParseOptions
	res  *ParsedDocument
	ids  *transfer.BlockIDAllocator
	seen map[string]int
}

func (c *converter) addWarning(code transfer.ImportWarningCode, msg string) {
	if len(c.res.Warnings) >= transfer.MaxImportWarnings {
		return
	}
	c.res.Warnings = append(c.res.Warnings, transfer.NewImportWarning(code, msg, c.opts.EntryPath))
}

func (c *converter) emptyParagraph() map[string]any {
	return map[string]any{
		"type":    "paragraph",
		"id":      c.ids.NextBlockID(),
		"content": []any{},
	}
}

func (c *converter) paragraphWithInlines(inlines []any, attrs map[string]any) map[string]any {
	blk := map[string]any{
		"type":    "paragraph",
		"id":      c.ids.NextBlockID(),
		"content": inlines,
	}
	if len(attrs) > 0 {
		blk["attrs"] = attrs
	}
	return blk
}

func (c *converter) checkUnsafeAttrs(el *xmlNode) {
	for k := range el.attrs {
		if strings.HasPrefix(k, "on") {
			c.addWarning(transfer.ImportWarningHTMLStripped, fmt.Sprintf("stripped event handler attribute %q", k))
		}
	}
}

func (c *converter) convertBlocks(nodes []*xmlNode) []any {
	var out []any
	var inlineBuf []any
	flushInline := func() {
		trimmed := trimInlineWhitespace(inlineBuf)
		inlineBuf = nil
		if len(trimmed) > 0 {
			out = append(out, c.paragraphWithInlines(trimmed, nil))
		}
	}

	for _, n := range nodes {
		if n.isText {
			if strings.TrimSpace(n.text) == "" && len(inlineBuf) == 0 {
				continue
			}
			inlineBuf = append(inlineBuf, c.collectInlines(n, markState{})...)
			continue
		}
		c.checkUnsafeAttrs(n)
		switch n.name {
		case "script", "style", "iframe", "object", "embed":
			c.addWarning(transfer.ImportWarningHTMLStripped, fmt.Sprintf("stripped unsafe element <%s>", n.name))
			continue
		case "h1", "h2", "h3", "h4", "h5", "h6":
			flushInline()
			lvl, _ := strconv.Atoi(n.name[1:])
			if lvl < 1 || lvl > 6 {
				lvl = 2
			}
			attrs := map[string]any{"level": float64(lvl)}
			if align, indent := parseAlignAndIndent(n.attr("style")); align != "" || indent > 0 {
				if align != "" {
					attrs["align"] = align
				}
				if indent > 0 {
					attrs["indent"] = float64(indent)
				}
			}
			inlines := c.collectChildrenInlines(n.children, markState{})
			out = append(out, map[string]any{
				"type":    "heading",
				"id":      c.ids.NextBlockID(),
				"attrs":   attrs,
				"content": inlines,
			})
		case "p":
			flushInline()
			var attrs map[string]any
			if align, indent := parseAlignAndIndent(n.attr("style")); align != "" || indent > 0 {
				attrs = map[string]any{}
				if align != "" {
					attrs["align"] = align
				}
				if indent > 0 {
					attrs["indent"] = float64(indent)
				}
			}
			// If paragraph contains standalone block macros or images, emit them as separate blocks.
			out = append(out, c.convertMixedParagraph(n.children, attrs)...)
		case "div", "section", "article", "main", "body", "html":
			flushInline()
			out = append(out, c.convertBlocks(n.children)...)
		case "blockquote":
			flushInline()
			inner := c.convertBlocks(n.children)
			if len(inner) == 0 {
				inner = []any{c.emptyParagraph()}
			}
			out = append(out, map[string]any{
				"type":    "blockquote",
				"id":      c.ids.NextBlockID(),
				"content": inner,
			})
		case "hr":
			flushInline()
			out = append(out, map[string]any{
				"type": "divider",
				"id":   c.ids.NextBlockID(),
			})
		case "pre":
			flushInline()
			code := strings.TrimRight(strings.ReplaceAll(n.plainText(), "\r\n", "\n"), "\n")
			content := []any{}
			if code != "" {
				content = append(content, map[string]any{"type": "text", "text": code})
			}
			out = append(out, map[string]any{
				"type":    "codeBlock",
				"id":      c.ids.NextBlockID(),
				"attrs":   map[string]any{},
				"content": content,
			})
		case "ul":
			flushInline()
			if lst := c.convertList(n, false); lst != nil {
				out = append(out, lst)
			}
		case "ol":
			flushInline()
			if lst := c.convertList(n, true); lst != nil {
				out = append(out, lst)
			}
		case "ac:task-list":
			flushInline()
			if tl := c.convertTaskList(n); tl != nil {
				out = append(out, tl)
			}
		case "table":
			flushInline()
			if tbl := c.convertTable(n); tbl != nil {
				out = append(out, tbl)
			}
		case "ac:structured-macro":
			flushInline()
			out = append(out, c.convertMacro(n)...)
		case "ac:layout":
			flushInline()
			out = append(out, c.convertLayout(n)...)
		case "ac:image":
			flushInline()
			if img := c.convertImage(n); img != nil {
				out = append(out, img)
			}
		case "img":
			flushInline()
			if img := c.convertHTMLImg(n); img != nil {
				out = append(out, img)
			}
		default:
			inlineBuf = append(inlineBuf, c.collectInlines(n, markState{})...)
		}
	}
	flushInline()
	return out
}

func (c *converter) convertMixedParagraph(children []*xmlNode, attrs map[string]any) []any {
	var out []any
	var inlineBuf []any
	flush := func() {
		if len(inlineBuf) == 0 {
			return
		}
		trimmed := trimInlineWhitespace(inlineBuf)
		inlineBuf = nil
		if len(trimmed) > 0 {
			out = append(out, c.paragraphWithInlines(trimmed, attrs))
		}
	}
	for _, ch := range children {
		if !ch.isText && (ch.name == "ac:image" || ch.name == "img" || ch.name == "ac:structured-macro" || ch.name == "table") {
			if ch.name == "ac:structured-macro" && strings.EqualFold(ch.attr("ac:name"), "status") {
				inlineBuf = append(inlineBuf, c.convertStatusMacroInline(ch)...)
				continue
			}
			flush()
			out = append(out, c.convertBlocks([]*xmlNode{ch})...)
			continue
		}
		inlineBuf = append(inlineBuf, c.collectInlines(ch, markState{})...)
	}
	flush()
	if len(out) == 0 {
		out = append(out, c.paragraphWithInlines([]any{}, attrs))
	}
	return out
}

func (c *converter) convertList(n *xmlNode, ordered bool) map[string]any {
	var items []any
	for _, li := range n.findChildren("li") {
		inner := c.convertBlocks(li.children)
		if len(inner) == 0 {
			inner = []any{c.emptyParagraph()}
		}
		items = append(items, map[string]any{
			"type":    "listItem",
			"id":      c.ids.NextBlockID(),
			"content": inner,
		})
	}
	if len(items) == 0 {
		return nil
	}
	if ordered {
		start := 1
		if s, err := strconv.Atoi(strings.TrimSpace(n.attr("start"))); err == nil && s >= 1 {
			start = s
		}
		return map[string]any{
			"type":    "orderedList",
			"id":      c.ids.NextBlockID(),
			"attrs":   map[string]any{"start": float64(start)},
			"content": items,
		}
	}
	return map[string]any{
		"type":    "bulletList",
		"id":      c.ids.NextBlockID(),
		"content": items,
	}
}

func (c *converter) convertTaskList(n *xmlNode) map[string]any {
	var items []any
	for _, task := range n.findChildren("ac:task") {
		checked := false
		if status := task.findChild("ac:task-status"); status != nil {
			checked = strings.EqualFold(strings.TrimSpace(status.plainText()), "complete")
		}
		var inner []any
		if body := task.findChild("ac:task-body"); body != nil {
			inlines := c.collectChildrenInlines(body.children, markState{})
			inner = []any{c.paragraphWithInlines(inlines, nil)}
		} else {
			inner = []any{c.emptyParagraph()}
		}
		items = append(items, map[string]any{
			"type":    "taskItem",
			"id":      c.ids.NextBlockID(),
			"attrs":   map[string]any{"checked": checked},
			"content": inner,
		})
	}
	if len(items) == 0 {
		return nil
	}
	return map[string]any{
		"type":    "taskList",
		"id":      c.ids.NextBlockID(),
		"content": items,
	}
}

func (c *converter) convertTable(tbl *xmlNode) map[string]any {
	var trNodes []*xmlNode
	var collectRows func(n *xmlNode)
	collectRows = func(n *xmlNode) {
		for _, ch := range n.children {
			if ch.isText {
				continue
			}
			switch ch.name {
			case "tr":
				trNodes = append(trNodes, ch)
			case "thead", "tbody", "tfoot":
				collectRows(ch)
			}
		}
	}
	collectRows(tbl)

	var rows []any
	for _, tr := range trNodes {
		var cells []any
		for _, ch := range tr.children {
			if ch.isText || (ch.name != "th" && ch.name != "td") {
				continue
			}
			cellType := "tableCell"
			if ch.name == "th" {
				cellType = "tableHeader"
			}
			attrs := map[string]any{}
			if cs, err := strconv.Atoi(strings.TrimSpace(ch.attr("colspan"))); err == nil && cs >= 2 && cs <= 1000 {
				attrs["colspan"] = float64(cs)
			}
			if rs, err := strconv.Atoi(strings.TrimSpace(ch.attr("rowspan"))); err == nil && rs >= 2 && rs <= 1000 {
				attrs["rowspan"] = float64(rs)
			}
			if align, bg := parseCellStyle(ch.attr("style")); align != "" || bg != "" {
				if align != "" {
					attrs["align"] = align
				}
				if bg != "" {
					attrs["backgroundColor"] = bg
				}
			}
			if _, hasAlign := attrs["align"]; !hasAlign {
				if rawAlign := strings.ToLower(strings.TrimSpace(ch.attr("align"))); rawAlign == "left" || rawAlign == "center" || rawAlign == "right" {
					attrs["align"] = rawAlign
				}
			}
			if bgAttr := normalizeHexColor(ch.attr("data-highlight-colour")); bgAttr != "" {
				attrs["backgroundColor"] = bgAttr
			}

			inner := c.convertBlocks(ch.children)
			if len(inner) == 0 {
				inner = []any{c.emptyParagraph()}
			}
			cellObj := map[string]any{
				"type":    cellType,
				"id":      c.ids.NextBlockID(),
				"content": inner,
			}
			if len(attrs) > 0 {
				cellObj["attrs"] = attrs
			}
			cells = append(cells, cellObj)
		}
		if len(cells) > 0 {
			rows = append(rows, map[string]any{
				"type":    "tableRow",
				"id":      c.ids.NextBlockID(),
				"content": cells,
			})
		}
	}
	if len(rows) == 0 {
		return nil
	}
	return map[string]any{
		"type":    "table",
		"id":      c.ids.NextBlockID(),
		"content": rows,
	}
}

func macroParams(macro *xmlNode) map[string]string {
	params := make(map[string]string)
	for _, p := range macro.findChildren("ac:parameter") {
		key := strings.ToLower(strings.TrimSpace(p.attr("ac:name")))
		if key != "" {
			params[key] = strings.TrimSpace(p.plainText())
		}
	}
	return params
}

func (c *converter) convertMacro(macro *xmlNode) []any {
	name := strings.ToLower(strings.TrimSpace(macro.attr("ac:name")))
	params := macroParams(macro)
	richBody := macro.findChild("ac:rich-text-body")
	plainBody := macro.findChild("ac:plain-text-body")

	switch name {
	case "code":
		code := ""
		if plainBody != nil {
			code = strings.ReplaceAll(plainBody.plainText(), "\r\n", "\n")
		} else if richBody != nil {
			code = strings.ReplaceAll(richBody.plainText(), "\r\n", "\n")
		}
		attrs := map[string]any{}
		if lang := strings.TrimSpace(params["language"]); lang != "" && transfer.IsValidKDocCodeLanguage(lang) {
			attrs["language"] = lang
		}
		if title := strings.TrimSpace(params["title"]); title != "" {
			if len([]rune(title)) > 200 {
				title = string([]rune(title)[:200])
			}
			attrs["title"] = title
		}
		if strings.EqualFold(params["collapse"], "true") {
			attrs["collapsed"] = true
		}
		if strings.EqualFold(params["linenumbers"], "true") {
			attrs["showLineNumbers"] = true
		}
		content := []any{}
		if code != "" {
			content = append(content, map[string]any{"type": "text", "text": code})
		}
		return []any{map[string]any{
			"type":    "codeBlock",
			"id":      c.ids.NextBlockID(),
			"attrs":   attrs,
			"content": content,
		}}

	case "info", "note", "tip", "warning", "panel":
		kind := "info"
		switch name {
		case "note", "warning":
			kind = "warning"
		case "tip":
			kind = "tip"
		}
		var inner []any
		if title := params["title"]; title != "" {
			inner = append(inner, c.paragraphWithInlines([]any{
				map[string]any{"type": "text", "text": title, "marks": []any{map[string]any{"type": "bold"}}},
			}, nil))
		}
		if richBody != nil {
			inner = append(inner, c.convertBlocks(richBody.children)...)
		}
		if len(inner) == 0 {
			inner = []any{c.emptyParagraph()}
		}
		return []any{map[string]any{
			"type":    "callout",
			"id":      c.ids.NextBlockID(),
			"attrs":   map[string]any{"kind": kind},
			"content": inner,
		}}

	case "expand":
		summary := params["title"]
		if summary == "" {
			summary = "Details"
		}
		var inner []any
		if richBody != nil {
			inner = c.convertBlocks(richBody.children)
		}
		if len(inner) == 0 {
			inner = []any{c.emptyParagraph()}
		}
		return []any{map[string]any{
			"type":    "details",
			"id":      c.ids.NextBlockID(),
			"attrs":   map[string]any{"summary": summary},
			"content": inner,
		}}

	case "status":
		return []any{c.paragraphWithInlines(c.convertStatusMacroInline(macro), nil)}

	case "toc":
		c.addWarning(transfer.ImportWarningMacroIgnored, "Confluence toc macro ignored during import")
		return nil

	default:
		c.addWarning(transfer.ImportWarningMacroIgnored, fmt.Sprintf("Confluence macro %q degraded during import", name))
		if richBody != nil {
			return c.convertBlocks(richBody.children)
		}
		if plainBody != nil {
			text := strings.TrimSpace(plainBody.plainText())
			if text != "" {
				return []any{c.paragraphWithInlines([]any{map[string]any{"type": "text", "text": text}}, nil)}
			}
		}
		return nil
	}
}

func (c *converter) convertStatusMacroInline(macro *xmlNode) []any {
	params := macroParams(macro)
	title := params["title"]
	if title == "" {
		return nil
	}
	marks := []any{map[string]any{"type": "bold"}}
	switch strings.ToLower(params["colour"]) {
	case "green":
		marks = append(marks, map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#D1FAE5"}})
	case "yellow":
		marks = append(marks, map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#FEF3C7"}})
	case "red":
		marks = append(marks, map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#FEE2E2"}})
	case "blue":
		marks = append(marks, map[string]any{"type": "highlight", "attrs": map[string]any{"color": "#DBEAFE"}})
	}
	return []any{map[string]any{"type": "text", "text": title, "marks": marks}}
}

func (c *converter) convertLayout(layout *xmlNode) []any {
	var out []any
	for _, sec := range layout.findChildren("ac:layout-section") {
		cells := sec.findChildren("ac:layout-cell")
		if len(cells) == 0 {
			continue
		}
		if len(cells) < 2 {
			out = append(out, c.convertBlocks(cells[0].children)...)
			continue
		}
		if len(cells) > 6 {
			// Flatten excess layout sections sequentially to satisfy KDoc max 6 columns.
			for _, cell := range cells {
				out = append(out, c.convertBlocks(cell.children)...)
			}
			c.addWarning(transfer.ImportWarningTableMergedCellsFlattened, "Confluence layout with >6 columns flattened")
			continue
		}
		var cols []any
		for _, cell := range cells {
			inner := c.convertBlocks(cell.children)
			if len(inner) == 0 {
				inner = []any{c.emptyParagraph()}
			}
			cols = append(cols, map[string]any{
				"type":    "column",
				"id":      c.ids.NextBlockID(),
				"content": inner,
			})
		}
		out = append(out, map[string]any{
			"type":    "columns",
			"id":      c.ids.NextBlockID(),
			"content": cols,
		})
	}
	return out
}

func (c *converter) recordImage(kind transfer.ImportImageKind, ref, alt, mediaType string, data []byte, explicitAssetID string) string {
	key := string(kind) + ":" + ref
	if idx, exists := c.seen[key]; exists {
		return c.res.Images[idx].PlaceholderAssetID
	}
	assetID := explicitAssetID
	if assetID == "" || !transfer.IsValidKDocID(assetID) {
		assetID = transfer.DeterministicPlaceholderAssetID(kind, ref)
	}
	var byteSize *int
	if len(data) > 0 {
		sz := len(data)
		byteSize = &sz
		c.res.ImageBytes[assetID] = data
	}
	c.seen[key] = len(c.res.Images)
	c.res.Images = append(c.res.Images, transfer.ImportImageRef{
		Kind:               kind,
		SourceRef:          ref,
		PlaceholderAssetID: assetID,
		AltText:            alt,
		MediaType:          mediaType,
		ByteSize:           byteSize,
	})
	return assetID
}

func (c *converter) convertImage(img *xmlNode) map[string]any {
	alt := strings.TrimSpace(img.attr("ac:alt"))
	attrs := map[string]any{}
	if alt != "" {
		attrs["altText"] = alt
	}
	if w, err := strconv.Atoi(strings.TrimSpace(img.attr("ac:width"))); err == nil && w >= 1 && w <= 2000 {
		attrs["width"] = float64(w)
	}
	if h, err := strconv.Atoi(strings.TrimSpace(img.attr("ac:height"))); err == nil && h >= 1 && h <= 2000 {
		attrs["height"] = float64(h)
	}
	if align := strings.ToLower(strings.TrimSpace(img.attr("ac:align"))); align == "left" || align == "center" || align == "right" {
		attrs["align"] = align
	}

	if att := img.findChild("ri:attachment"); att != nil {
		filename := strings.TrimSpace(att.attr("ri:filename"))
		if filename == "" {
			return nil
		}
		if c.opts.ResolveAttachment != nil {
			if resolved, ok := c.opts.ResolveAttachment(filename); ok {
				if resolved.AltText != "" && attrs["altText"] == nil {
					attrs["altText"] = resolved.AltText
				}
				assetID := c.recordImage(transfer.ImportImageKindLocal, filename, alt, resolved.MediaType, resolved.Data, resolved.AssetID)
				attrs["assetId"] = assetID
				return map[string]any{"type": "image", "id": c.ids.NextBlockID(), "attrs": attrs}
			}
		}
		assetID := c.recordImage(transfer.ImportImageKindLocal, filename, alt, "", nil, "")
		c.addWarning(transfer.ImportWarningImageUnavailable, fmt.Sprintf("Confluence attachment image %q unresolved", filename))
		attrs["assetId"] = assetID
		return map[string]any{"type": "image", "id": c.ids.NextBlockID(), "attrs": attrs}
	}

	if urlNode := img.findChild("ri:url"); urlNode != nil {
		rawURL := strings.TrimSpace(urlNode.attr("ri:value"))
		if !isSafeExternalURL(rawURL) {
			c.addWarning(transfer.ImportWarningHTMLStripped, fmt.Sprintf("stripped unsafe image URL %q", rawURL))
			return nil
		}
		assetID := c.recordImage(transfer.ImportImageKindExternal, rawURL, alt, "", nil, "")
		c.addWarning(transfer.ImportWarningExternalImageSkipped, fmt.Sprintf("external Confluence image recorded as placeholder: %s", rawURL))
		attrs["assetId"] = assetID
		return map[string]any{"type": "image", "id": c.ids.NextBlockID(), "attrs": attrs}
	}
	return nil
}

func (c *converter) convertHTMLImg(img *xmlNode) map[string]any {
	src := strings.TrimSpace(img.attr("src"))
	if !isSafeExternalURL(src) {
		c.addWarning(transfer.ImportWarningHTMLStripped, "stripped unsafe <img> src")
		return nil
	}
	alt := strings.TrimSpace(img.attr("alt"))
	assetID := c.recordImage(transfer.ImportImageKindExternal, src, alt, "", nil, "")
	c.addWarning(transfer.ImportWarningExternalImageSkipped, fmt.Sprintf("external image recorded as placeholder: %s", src))
	attrs := map[string]any{"assetId": assetID}
	if alt != "" {
		attrs["altText"] = alt
	}
	return map[string]any{"type": "image", "id": c.ids.NextBlockID(), "attrs": attrs}
}

func (c *converter) collectChildrenInlines(children []*xmlNode, state markState) []any {
	var out []any
	for _, ch := range children {
		out = append(out, c.collectInlines(ch, state)...)
	}
	return out
}

func (c *converter) collectInlines(n *xmlNode, state markState) []any {
	if n.isText {
		text := n.text
		if text == "" {
			return nil
		}
		node := map[string]any{"type": "text", "text": text}
		if marks := state.toMarks(); len(marks) > 0 {
			node["marks"] = marks
		}
		return []any{node}
	}
	c.checkUnsafeAttrs(n)
	switch n.name {
	case "script", "style", "iframe", "object", "embed":
		c.addWarning(transfer.ImportWarningHTMLStripped, fmt.Sprintf("stripped unsafe element <%s>", n.name))
		return nil
	case "br":
		return []any{map[string]any{"type": "hardBreak"}}
	case "strong", "b":
		next := state
		next.bold = true
		return c.collectChildrenInlines(n.children, next)
	case "em", "i":
		next := state
		next.italic = true
		return c.collectChildrenInlines(n.children, next)
	case "u", "ins":
		next := state
		next.underline = true
		return c.collectChildrenInlines(n.children, next)
	case "s", "del", "strike":
		next := state
		next.strike = true
		return c.collectChildrenInlines(n.children, next)
	case "code":
		next := state
		next.code = true
		return c.collectChildrenInlines(n.children, next)
	case "sub":
		next := state
		next.sub = true
		return c.collectChildrenInlines(n.children, next)
	case "sup":
		next := state
		next.sup = true
		return c.collectChildrenInlines(n.children, next)
	case "span":
		next := state
		applySpanStyle(n.attr("style"), &next)
		return c.collectChildrenInlines(n.children, next)
	case "a":
		next := state
		href := strings.TrimSpace(n.attr("href"))
		if transfer.IsSafeKDocLinkHref(href) {
			next.linkHref = href
			c.res.LinkStats.External++
		} else if href != "" {
			c.addWarning(transfer.ImportWarningHTMLStripped, fmt.Sprintf("stripped unsafe link href %q", href))
		}
		return c.collectChildrenInlines(n.children, next)
	case "ac:structured-macro":
		if strings.EqualFold(n.attr("ac:name"), "status") {
			return c.convertStatusMacroInline(n)
		}
		c.addWarning(transfer.ImportWarningMacroIgnored, fmt.Sprintf("inline Confluence macro %q degraded", n.attr("ac:name")))
		return nil
	case "ac:link":
		return c.convertAcLink(n, state)
	default:
		return c.collectChildrenInlines(n.children, state)
	}
}

func (c *converter) convertAcLink(linkNode *xmlNode, state markState) []any {
	if user := linkNode.findChild("ri:user"); user != nil {
		uid := user.attr("ri:account-id")
		if uid == "" {
			uid = user.attr("ri:userkey")
		}
		if uid == "" {
			uid = user.attr("ri:username")
		}
		if transfer.IsValidKDocID(uid) {
			return []any{map[string]any{"type": "mention", "attrs": map[string]any{"userId": uid}}}
		}
		c.addWarning(transfer.ImportWarningUnresolvedMention, "Confluence user mention could not be mapped to KDoc ID")
		return []any{map[string]any{"type": "text", "text": "@user"}}
	}

	label := ""
	if body := linkNode.findChild("ac:plain-text-link-body"); body != nil {
		label = strings.TrimSpace(body.plainText())
	} else if body := linkNode.findChild("ac:link-body"); body != nil {
		label = strings.TrimSpace(body.plainText())
	}
	if page := linkNode.findChild("ri:page"); page != nil {
		title := strings.TrimSpace(page.attr("ri:content-title"))
		spaceKey := strings.TrimSpace(page.attr("ri:space-key"))
		if label == "" {
			label = title
		}
		if label == "" {
			return nil
		}
		c.res.LinkStats.RelativeTotal++
		if c.opts.ResolvePageLink != nil {
			if docID, blockID, ok := c.opts.ResolvePageLink(spaceKey, title); ok && transfer.IsValidKDocID(docID) {
				next := state
				next.docLink = &docLinkMeta{
					occurrenceId: c.ids.NextOccurrenceID(),
					documentId:   docID,
					blockId:      blockID,
				}
				c.res.LinkStats.Resolved++
				node := map[string]any{"type": "text", "text": label}
				if marks := next.toMarks(); len(marks) > 0 {
					node["marks"] = marks
				}
				return []any{node}
			}
		}
		c.res.LinkStats.Unresolved++
		c.addWarning(transfer.ImportWarningLinkTargetUnresolved, fmt.Sprintf("Confluence page link %q unresolved", title))
		node := map[string]any{"type": "text", "text": label}
		if marks := state.toMarks(); len(marks) > 0 {
			node["marks"] = marks
		}
		return []any{node}
	}
	if label != "" {
		node := map[string]any{"type": "text", "text": label}
		if marks := state.toMarks(); len(marks) > 0 {
			node["marks"] = marks
		}
		return []any{node}
	}
	return c.collectChildrenInlines(linkNode.children, state)
}

func isSafeExternalURL(raw string) bool {
	lower := strings.ToLower(strings.TrimSpace(raw))
	return (strings.HasPrefix(lower, "https://") || strings.HasPrefix(lower, "http://")) && transfer.IsSafeKDocLinkHref(strings.TrimSpace(raw))
}

func parseAlignAndIndent(style string) (string, int) {
	var align string
	var indent int
	for _, decl := range strings.Split(style, ";") {
		parts := strings.SplitN(decl, ":", 2)
		if len(parts) != 2 {
			continue
		}
		prop := strings.ToLower(strings.TrimSpace(parts[0]))
		val := strings.TrimSpace(parts[1])
		switch prop {
		case "text-align":
			lv := strings.ToLower(val)
			if lv == "left" || lv == "center" || lv == "right" || lv == "justify" {
				align = lv
			}
		case "margin-left", "padding-left":
			if m := marginLeftPxRe.FindStringSubmatch(val); len(m) == 2 {
				if px, err := strconv.ParseFloat(m[1], 64); err == nil && px >= 20 {
					level := int(px/30 + 0.5)
					if level < 1 {
						level = 1
					}
					if level > 6 {
						level = 6
					}
					indent = level
				}
			}
		}
	}
	return align, indent
}

func parseCellStyle(style string) (string, string) {
	var align, bg string
	for _, decl := range strings.Split(style, ";") {
		parts := strings.SplitN(decl, ":", 2)
		if len(parts) != 2 {
			continue
		}
		prop := strings.ToLower(strings.TrimSpace(parts[0]))
		val := strings.TrimSpace(parts[1])
		switch prop {
		case "text-align":
			lv := strings.ToLower(val)
			if lv == "left" || lv == "center" || lv == "right" {
				align = lv
			}
		case "background-color", "background":
			if hex := normalizeHexColor(val); hex != "" {
				bg = hex
			}
		}
	}
	return align, bg
}

func applySpanStyle(style string, state *markState) {
	for _, decl := range strings.Split(style, ";") {
		parts := strings.SplitN(decl, ":", 2)
		if len(parts) != 2 {
			continue
		}
		prop := strings.ToLower(strings.TrimSpace(parts[0]))
		val := strings.TrimSpace(parts[1])
		switch prop {
		case "color":
			if hex := normalizeHexColor(val); hex != "" {
				state.color = hex
			}
		case "background-color":
			if hex := normalizeHexColor(val); hex != "" {
				state.highlight = hex
			}
		case "font-size":
			if m := fontSizePxRe.FindStringSubmatch(val); len(m) == 2 {
				if px, err := strconv.ParseFloat(m[1], 64); err == nil {
					rounded := int(px + 0.5)
					if rounded >= 10 && rounded <= 72 {
						state.fontSize = rounded
					}
				}
			}
		case "text-decoration":
			lv := strings.ToLower(val)
			if strings.Contains(lv, "underline") {
				state.underline = true
			}
			if strings.Contains(lv, "line-through") {
				state.strike = true
			}
		}
	}
}

func normalizeHexColor(raw string) string {
	v := strings.TrimSpace(raw)
	if v == "" {
		return ""
	}
	if m := hexColorRe.FindStringSubmatch(v); len(m) == 2 {
		hex := strings.ToLower(m[1])
		if len(hex) == 3 {
			return fmt.Sprintf("#%c%c%c%c%c%c", hex[0], hex[0], hex[1], hex[1], hex[2], hex[2])
		}
		return "#" + hex
	}
	if m := rgbColorRe.FindStringSubmatch(v); len(m) == 4 {
		r, _ := strconv.Atoi(m[1])
		g, _ := strconv.Atoi(m[2])
		b, _ := strconv.Atoi(m[3])
		if r <= 255 && g <= 255 && b <= 255 {
			return fmt.Sprintf("#%02x%02x%02x", r, g, b)
		}
	}
	return ""
}

func trimInlineWhitespace(inlines []any) []any {
	if len(inlines) == 0 {
		return nil
	}
	out := make([]any, 0, len(inlines))
	for _, item := range inlines {
		m, ok := item.(map[string]any)
		if !ok {
			continue
		}
		if m["type"] == "text" {
			t, _ := m["text"].(string)
			if t == "" {
				continue
			}
		}
		out = append(out, m)
	}
	for len(out) > 0 {
		first := out[0].(map[string]any)
		if first["type"] != "text" {
			break
		}
		t := strings.TrimLeft(first["text"].(string), " \t\n\r")
		if t == "" {
			out = out[1:]
		} else {
			first["text"] = t
			break
		}
	}
	for len(out) > 0 {
		last := out[len(out)-1].(map[string]any)
		if last["type"] != "text" {
			break
		}
		t := strings.TrimRight(last["text"].(string), " \t\n\r")
		if t == "" {
			out = out[:len(out)-1]
		} else {
			last["text"] = t
			break
		}
	}
	return out
}

func extractLeadingH1(body map[string]any) string {
	content, _ := body["content"].([]any)
	if len(content) == 0 {
		return ""
	}
	first, _ := content[0].(map[string]any)
	if first["type"] != "heading" {
		return ""
	}
	attrs, _ := first["attrs"].(map[string]any)
	if lvl, _ := attrs["level"].(float64); lvl != 1 {
		return ""
	}
	inlines, _ := first["content"].([]any)
	var b strings.Builder
	for _, inl := range inlines {
		if m, ok := inl.(map[string]any); ok && m["type"] == "text" {
			if t, ok := m["text"].(string); ok {
				b.WriteString(t)
			}
		}
	}
	return strings.TrimSpace(b.String())
}
