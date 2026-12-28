package docx

import (
	"archive/zip"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"math"
	"os"
	"path"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/transfer"
)

const (
	DefaultMaxDocxBytes             int64 = 20 * 1024 * 1024
	DefaultMaxDocxUncompressedBytes int64 = 100 * 1024 * 1024
	DefaultMaxDocxEntries           int   = 1000
	DefaultMaxDocxExpansionRatio    int   = 20
)

var (
	ErrInvalidDOCX = errors.New("transfer/docx: invalid or corrupt .docx package")
)

// RoundTripParseOptions enables opt-in parsing hooks for Word round-trip workflows.
// Leaving ParseOptions.RoundTrip nil keeps existing import parsing unchanged.
type RoundTripParseOptions struct {
	StripHeadingNumbers       bool
	RelaxedCodeBlockDetection bool
	PreferEditedImageCaption  bool
}

// ParseOptions configures OOXML .docx import parsing.
type ParseOptions struct {
	FileName             string
	EntryPath            string
	MaxCompressedBytes   int64
	MaxUncompressedBytes int64
	MaxEntries           int
	MaxExpansionRatio    int
	RoundTrip            *RoundTripParseOptions
}

func (o ParseOptions) withDefaults() ParseOptions {
	if o.MaxCompressedBytes <= 0 {
		o.MaxCompressedBytes = DefaultMaxDocxBytes
	}
	if o.MaxUncompressedBytes <= 0 {
		o.MaxUncompressedBytes = DefaultMaxDocxUncompressedBytes
	}
	if o.MaxEntries <= 0 {
		o.MaxEntries = DefaultMaxDocxEntries
	}
	if o.MaxExpansionRatio <= 0 {
		o.MaxExpansionRatio = DefaultMaxDocxExpansionRatio
	}
	return o
}

// RoundTripBookmarkSpan records the final top-level block index range spanned
// by an OOXML bookmark in round-trip parsing mode.
type RoundTripBookmarkSpan struct {
	ID          string
	Name        string
	StartBlock  int
	EndBlock    int
	AnchorBlock int
	Empty       bool
	Unclosed    bool
}

// RoundTripComment records a parsed Word comment and its anchored top-level block span.
type RoundTripComment struct {
	ID         string
	Author     string
	Initials   string
	Date       string
	Text       string
	StartBlock int
	EndBlock   int
	Anchored   bool
}

// RoundTripBlockMeta stores style and indentation metadata for one top-level parsed block.
type RoundTripBlockMeta struct {
	BlockIndex      int
	BlockID         string
	BlockType       string
	StyleID         string
	StyleName       string
	IndentTwips     int
	IsReqTitleStyle bool
}

// RoundTripTrackedChange summarizes a tracked insertion/deletion/move discovered in round-trip mode.
type RoundTripTrackedChange struct {
	Kind       string // "ins" | "del" | "moveTo" | "moveFrom"
	Author     string
	Date       string
	Text       string
	BlockIndex int
}

// RoundTripParseData carries opt-in XML stream metadata populated only when
// ParseOptions.RoundTrip is non-nil.
type RoundTripParseData struct {
	CustomProperties map[string]string
	CoreDescription  string
	Bookmarks        []RoundTripBookmarkSpan
	Comments         []RoundTripComment
	BlockMeta        []RoundTripBlockMeta
	TrackedChanges   []RoundTripTrackedChange
}

// ParsedDocument holds the parsed KDoc V1 body, embedded media references,
// and structured degradation warnings from a .docx package.
type ParsedDocument struct {
	SuggestedTitle string
	Body           map[string]any
	Images         []transfer.ImportImageRef
	ImageBytes     map[string][]byte // placeholderAssetId -> raw image bytes
	Warnings       []transfer.ImportWarning
	SourceSHA256   string
	ByteSize       int
	RoundTrip      *RoundTripParseData
}

// Parse reads an OOXML .docx package using standard library archive/zip and
// encoding/xml, converting supported blocks/styles/lists/tables/images/OMML
// into a validated KDoc V1 document with structured ImportWarnings for any
// unsupported Word features.
func Parse(docxBytes []byte, opts ParseOptions) (*ParsedDocument, error) {
	opts = opts.withDefaults()
	if int64(len(docxBytes)) > opts.MaxCompressedBytes {
		return nil, fmt.Errorf("%w: compressed size %d exceeds limit %d", ErrInvalidDOCX, len(docxBytes), opts.MaxCompressedBytes)
	}

	zr, err := zip.NewReader(bytes.NewReader(docxBytes), int64(len(docxBytes)))
	if err != nil {
		return nil, fmt.Errorf("%w: %v", ErrInvalidDOCX, err)
	}
	if len(zr.File) > opts.MaxEntries {
		return nil, fmt.Errorf("%w: entry count %d exceeds limit %d", ErrInvalidDOCX, len(zr.File), opts.MaxEntries)
	}

	entries := make(map[string][]byte, len(zr.File))
	var totalUncompressed int64
	for _, f := range zr.File {
		if f.Mode()&os.ModeSymlink != 0 {
			return nil, fmt.Errorf("%w: symlink entry %q forbidden", ErrInvalidDOCX, f.Name)
		}
		clean := strings.TrimPrefix(strings.ReplaceAll(f.Name, "\\", "/"), "/")
		if clean == "" || strings.HasPrefix(f.Name, "/") || strings.Contains(clean, "..") {
			return nil, fmt.Errorf("%w: unsafe entry path %q", ErrInvalidDOCX, f.Name)
		}
		if f.FileInfo().IsDir() || strings.HasSuffix(clean, "/") {
			continue
		}
		remaining := opts.MaxUncompressedBytes - totalUncompressed
		if remaining < 0 {
			remaining = 0
		}
		data, err := transfer.ReadZipEntryBounded(f, remaining, opts.MaxExpansionRatio, transfer.ZipBombRatioThreshold)
		if err != nil {
			switch {
			case errors.Is(err, transfer.ErrZipEntryTooLarge):
				return nil, fmt.Errorf("%w: uncompressed size exceeds limit %d", ErrInvalidDOCX, opts.MaxUncompressedBytes)
			case errors.Is(err, transfer.ErrZipExpansionTooLarge):
				return nil, fmt.Errorf("%w: entry %q exceeds max expansion ratio %d:1", ErrInvalidDOCX, clean, opts.MaxExpansionRatio)
			default:
				return nil, fmt.Errorf("%w: read %q: %v", ErrInvalidDOCX, clean, err)
			}
		}
		totalUncompressed += int64(len(data))
		entries[clean] = data
	}

	docXMLBytes, ok := lookupZipEntry(entries, "word/document.xml")
	if !ok {
		return nil, fmt.Errorf("%w: missing word/document.xml", ErrInvalidDOCX)
	}
	docRoot, err := parseXMLTree(docXMLBytes)
	if err != nil {
		return nil, fmt.Errorf("%w: invalid word/document.xml: %v", ErrInvalidDOCX, err)
	}

	stylesBytes, _ := lookupZipEntry(entries, "word/styles.xml")
	styles, err := ParseStylesXML(stylesBytes)
	if err != nil {
		return nil, fmt.Errorf("%w: invalid word/styles.xml: %v", ErrInvalidDOCX, err)
	}
	numberingBytes, _ := lookupZipEntry(entries, "word/numbering.xml")
	numbering, err := ParseNumberingXML(numberingBytes)
	if err != nil {
		return nil, fmt.Errorf("%w: invalid word/numbering.xml: %v", ErrInvalidDOCX, err)
	}
	relsBytes, _ := lookupZipEntry(entries, "word/_rels/document.xml.rels")
	rels, err := ParseRelsXML(relsBytes)
	if err != nil {
		return nil, fmt.Errorf("%w: invalid word/_rels/document.xml.rels: %v", ErrInvalidDOCX, err)
	}

	res := &ParsedDocument{
		ImageBytes:   make(map[string][]byte),
		SourceSHA256: transfer.SHA256Hex(docxBytes),
		ByteSize:     len(docxBytes),
	}

	p := &docxParser{
		entries:      entries,
		styles:       styles,
		numbering:    numbering,
		rels:         rels,
		doc:          res,
		ids:          transfer.NewBlockIDAllocator(),
		seenImgByKey: make(map[string]int),
		warnedCodes:  make(map[string]bool),
		entryPath:    opts.EntryPath,
		rtOpts:       opts.RoundTrip,
	}
	if opts.RoundTrip != nil && opts.RoundTrip.StripHeadingNumbers {
		// Reserved for strip-heading-numbers mode.
	}

	var rtData *RoundTripParseData
	var rawComments []RoundTripComment
	if opts.RoundTrip != nil {
		coreXMLBytes, _ := lookupZipEntry(entries, "docProps/core.xml")
		customXMLBytes, _ := lookupZipEntry(entries, "docProps/custom.xml")
		commentsXMLBytes, _ := lookupZipEntry(entries, "word/comments.xml")
		rawComments = parseCommentsXML(commentsXMLBytes)
		rtData = &RoundTripParseData{
			CustomProperties: parseCustomPropsXML(customXMLBytes),
			CoreDescription:  extractDocxCoreDescription(coreXMLBytes),
		}
		res.RoundTrip = rtData
	}

	p.detectPackageUnsupportedParts()

	bodyNode := docRoot.child("body")
	if bodyNode == nil {
		return nil, fmt.Errorf("%w: word/document.xml missing w:body", ErrInvalidDOCX)
	}

	var blocks []any
	if opts.RoundTrip != nil {
		items, trailingEvents, trailingTracked := p.parseContainerNodesWithEvents(bodyNode.Children, true)
		var tracker *rtSpanTracker
		blocks, tracker = p.assembleBlocksWithTracker(items, trailingEvents, trailingTracked)
		if tracker != nil {
			rtData.Bookmarks = tracker.bookmarks
			rtData.BlockMeta = tracker.blockMeta
			rtData.TrackedChanges = tracker.trackedChanges
			rtData.Comments = mergeRoundTripComments(rawComments, tracker.commentSpans, tracker.commentRefs)
		}
	} else {
		blocks = p.parseContainerNodes(bodyNode.Children)
	}
	res.Body = map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": blocks,
	}
	normStats := transfer.NormalizeKDocNesting(res.Body, p.ids)
	if normStats.FlattenedNestedTables > 0 {
		p.warnOnce(transfer.ImportWarningTableMergedCellsFlattened, "nested Word table was flattened into enclosing cell content", "word/document.xml")
	}
	if normStats.FlattenedNestedTabs > 0 || normStats.FlattenedNestedColumns > 0 || normStats.FlattenedColumnsInTable > 0 || normStats.FlattenedOverDepth > 0 {
		p.warnOnce(transfer.ImportWarningStyleIgnored, "overly deep nested containers were flattened to satisfy KDoc nesting limits", "word/document.xml")
	}
	if opts.RoundTrip != nil {
		reindexRoundTripData(res.RoundTrip, res.Body["content"].([]any))
	}
	// An empty Word heading/paragraph carries no inline runs: keep the JSON
	// form an array (`content: []`) instead of `null`.
	transfer.NormalizeKDocArrays(res.Body)

	if err := transfer.ValidateKDocBody(res.Body); err != nil {
		return nil, err
	}

	coreXMLBytes, _ := lookupZipEntry(entries, "docProps/core.xml")
	title := extractDocxCoreTitle(coreXMLBytes)
	if title == "" {
		title = p.firstHeadingTitle
	}
	if title == "" && opts.FileName != "" {
		title = transfer.TitleFromFilename(opts.FileName)
	}
	res.SuggestedTitle = transfer.ClampTitle(title, "Untitled Document")

	return res, nil
}

func extractDocxCoreTitle(coreXML []byte) string {
	if len(bytes.TrimSpace(coreXML)) == 0 {
		return ""
	}
	root, err := parseXMLTree(coreXML)
	if err != nil || root == nil {
		return ""
	}
	if t := root.child("title"); t != nil {
		return strings.TrimSpace(t.Text)
	}
	return ""
}

func extractDocxCoreDescription(coreXML []byte) string {
	if len(bytes.TrimSpace(coreXML)) == 0 {
		return ""
	}
	root, err := parseXMLTree(coreXML)
	if err != nil || root == nil {
		return ""
	}
	if d := root.child("description"); d != nil {
		return strings.TrimSpace(d.Text)
	}
	return ""
}

func parseCustomPropsXML(customXML []byte) map[string]string {
	if len(bytes.TrimSpace(customXML)) == 0 {
		return nil
	}
	root, err := parseXMLTree(customXML)
	if err != nil || root == nil {
		return nil
	}
	out := make(map[string]string)
	for _, prop := range root.children("property") {
		name := strings.TrimSpace(prop.attr("name"))
		if name == "" {
			continue
		}
		if len(prop.Children) > 0 {
			out[name] = prop.Children[0].Text
		} else {
			out[name] = prop.Text
		}
	}
	if len(out) == 0 {
		return nil
	}
	return out
}

func parseCommentsXML(commentsXML []byte) []RoundTripComment {
	if len(bytes.TrimSpace(commentsXML)) == 0 {
		return nil
	}
	root, err := parseXMLTree(commentsXML)
	if err != nil || root == nil {
		return nil
	}
	var out []RoundTripComment
	for _, cm := range root.children("comment") {
		id := strings.TrimSpace(cm.attr("id"))
		if id == "" {
			continue
		}
		var paras []string
		for _, pNode := range cm.children("p") {
			paras = append(paras, extractPlainTextFromXMLNode(pNode))
		}
		text := strings.Join(paras, "\n")
		if len(paras) == 0 {
			text = extractPlainTextFromXMLNode(cm)
		}
		out = append(out, RoundTripComment{
			ID:         id,
			Author:     cm.attr("author"),
			Initials:   cm.attr("initials"),
			Date:       cm.attr("date"),
			Text:       strings.TrimSpace(text),
			StartBlock: -1,
			EndBlock:   -1,
		})
	}
	return out
}

func extractPlainTextFromXMLNode(n *xmlNode) string {
	if n == nil {
		return ""
	}
	var b strings.Builder
	var walk func(cur *xmlNode)
	walk = func(cur *xmlNode) {
		switch cur.Local {
		case "t", "delText":
			b.WriteString(cur.Text)
		case "tab":
			b.WriteByte('\t')
		case "br":
			b.WriteByte('\n')
		case "delInstrText", "instrText", "pPr", "rPr":
			return
		default:
			for _, ch := range cur.Children {
				walk(ch)
			}
		}
	}
	walk(n)
	return b.String()
}

type docxParser struct {
	entries           map[string][]byte
	styles            *StyleSheet
	numbering         *NumberingCatalog
	rels              RelsMap
	doc               *ParsedDocument
	ids               *transfer.BlockIDAllocator
	seenImgByKey      map[string]int
	warnedCodes       map[string]bool
	entryPath         string
	firstHeadingTitle string
	rtOpts            *RoundTripParseOptions
	expectedH1        int
	headingCounters   [6]int
}

func (p *docxParser) warnOnce(code transfer.ImportWarningCode, message, partPath string) {
	key := string(code) + "|" + partPath
	if p.warnedCodes[key] {
		return
	}
	p.warnedCodes[key] = true
	if len(p.doc.Warnings) >= transfer.MaxImportWarnings {
		return
	}
	if partPath == "" {
		partPath = p.entryPath
	}
	p.doc.Warnings = append(p.doc.Warnings, transfer.NewImportWarning(code, message, partPath))
}

func (p *docxParser) detectPackageUnsupportedParts() {
	hasHeaderFooter := false
	hasMacro := false
	hasComments := false
	for name := range p.entries {
		lower := strings.ToLower(name)
		switch {
		case lower == "word/comments.xml" || strings.HasPrefix(lower, "word/comments"):
			hasComments = true
		case lower == "word/vbaproject.bin" || lower == "word/vbadata.xml" || strings.HasSuffix(lower, ".bin"):
			hasMacro = true
		case strings.HasPrefix(lower, "word/header") || strings.HasPrefix(lower, "word/footer"):
			hasHeaderFooter = true
		case strings.HasPrefix(lower, "word/charts/") || strings.HasPrefix(lower, "word/diagrams/"):
			p.warnOnce(transfer.ImportWarningStyleIgnored, "embedded Word chart or diagram is not supported in KDoc and was skipped", name)
		}
	}
	if hasComments && p.rtOpts == nil {
		p.warnOnce(transfer.ImportWarningCommentRemoved, "Word comments were removed during import", "word/comments.xml")
	}
	if hasMacro {
		p.warnOnce(transfer.ImportWarningMacroIgnored, "Word VBA macros were ignored for security", "word/vbaProject.bin")
	}
	if hasHeaderFooter {
		p.warnOnce(transfer.ImportWarningHeaderFooterIgnored, "Word page headers and footers were ignored during import", "word/header1.xml")
	}
}

// --- Block Container Parsing (lists, task lists, blockquotes, tables, paragraphs) ---

type rtStreamEventKind string

const (
	rtEvBookmarkStart rtStreamEventKind = "bmStart"
	rtEvBookmarkEnd   rtStreamEventKind = "bmEnd"
	rtEvCommentStart  rtStreamEventKind = "cmStart"
	rtEvCommentEnd    rtStreamEventKind = "cmEnd"
	rtEvCommentRef    rtStreamEventKind = "cmRef"
)

type rtStreamEvent struct {
	kind rtStreamEventKind
	id   string
	name string
}

func hasListBoundaryEvent(events []rtStreamEvent) bool {
	for _, ev := range events {
		if ev.kind == rtEvBookmarkStart || ev.kind == rtEvBookmarkEnd || ev.kind == rtEvCommentStart || ev.kind == rtEvCommentEnd {
			return true
		}
	}
	return false
}

func rtBoundaryEvent(node *xmlNode) (rtStreamEvent, bool) {
	if node == nil {
		return rtStreamEvent{}, false
	}
	switch node.Local {
	case "bookmarkStart":
		return rtStreamEvent{kind: rtEvBookmarkStart, id: strings.TrimSpace(node.attr("id")), name: node.attr("name")}, true
	case "bookmarkEnd":
		return rtStreamEvent{kind: rtEvBookmarkEnd, id: strings.TrimSpace(node.attr("id"))}, true
	case "commentRangeStart":
		return rtStreamEvent{kind: rtEvCommentStart, id: strings.TrimSpace(node.attr("id"))}, true
	case "commentRangeEnd":
		return rtStreamEvent{kind: rtEvCommentEnd, id: strings.TrimSpace(node.attr("id"))}, true
	case "commentReference":
		return rtStreamEvent{kind: rtEvCommentRef, id: strings.TrimSpace(node.attr("id"))}, true
	default:
		return rtStreamEvent{}, false
	}
}

func collectRTEventsRecursive(node *xmlNode) []rtStreamEvent {
	var out []rtStreamEvent
	var walk func(n *xmlNode)
	walk = func(n *xmlNode) {
		if n == nil {
			return
		}
		if ev, ok := rtBoundaryEvent(n); ok {
			out = append(out, ev)
		}
		for _, ch := range n.Children {
			walk(ch)
		}
	}
	walk(node)
	return out
}

func collectTableRTEventsSplit(tbl *xmlNode) (pre, mid, post []rtStreamEvent) {
	if tbl == nil {
		return nil, nil, nil
	}
	sawRow := false
	lastRowIdx := -1
	for idx, ch := range tbl.Children {
		if ch.Local == "tr" {
			lastRowIdx = idx
		}
	}
	for idx, ch := range tbl.Children {
		if ev, ok := rtBoundaryEvent(ch); ok {
			switch {
			case !sawRow:
				pre = append(pre, ev)
			case lastRowIdx >= 0 && idx > lastRowIdx:
				post = append(post, ev)
			default:
				mid = append(mid, ev)
			}
			continue
		}
		if ch.Local == "tr" {
			sawRow = true
			mid = append(mid, collectRTEventsRecursive(ch)...)
			continue
		}
		if ch.Local != "tblPr" && ch.Local != "tblGrid" {
			evs := collectRTEventsRecursive(ch)
			switch {
			case !sawRow:
				pre = append(pre, evs...)
			case lastRowIdx >= 0 && idx > lastRowIdx:
				post = append(post, evs...)
			default:
				mid = append(mid, evs...)
			}
		}
	}
	return pre, mid, post
}

type rtOpenSpan struct {
	id         string
	name       string
	startBlock int
	endBlock   int
	anchorHint int
	hasBlock   bool
}

type rtSpanTracker struct {
	openBookmarks  map[string]*rtOpenSpan
	openBookmarkQ  []string
	openComments   map[string]*rtOpenSpan
	openCommentQ   []string
	bookmarks      []RoundTripBookmarkSpan
	commentSpans   map[string]RoundTripBookmarkSpan
	commentRefs    map[string]int
	blockMeta      []RoundTripBlockMeta
	trackedChanges []RoundTripTrackedChange
	lastBlockIdx   int
}

func newRTSpanTracker() *rtSpanTracker {
	return &rtSpanTracker{
		openBookmarks: make(map[string]*rtOpenSpan),
		openComments:  make(map[string]*rtOpenSpan),
		commentSpans:  make(map[string]RoundTripBookmarkSpan),
		commentRefs:   make(map[string]int),
		lastBlockIdx:  -1,
	}
}

func (t *rtSpanTracker) flush(events []rtStreamEvent) {
	t.flushAt(events, -1)
}

func (t *rtSpanTracker) flushAt(events []rtStreamEvent, activeBlockIdx int) {
	if t == nil {
		return
	}
	for _, ev := range events {
		switch ev.kind {
		case rtEvBookmarkStart:
			if ev.id == "" {
				continue
			}
			if _, exists := t.openBookmarks[ev.id]; !exists {
				t.openBookmarkQ = append(t.openBookmarkQ, ev.id)
			}
			sp := &rtOpenSpan{
				id:         ev.id,
				name:       ev.name,
				startBlock: -1,
				endBlock:   -1,
				anchorHint: max(0, t.lastBlockIdx+1),
			}
			if activeBlockIdx >= 0 {
				sp.startBlock = activeBlockIdx
				sp.endBlock = activeBlockIdx
				sp.anchorHint = activeBlockIdx
				sp.hasBlock = true
			}
			t.openBookmarks[ev.id] = sp
		case rtEvBookmarkEnd:
			if ev.id == "" {
				continue
			}
			sp, ok := t.openBookmarks[ev.id]
			if !ok {
				continue
			}
			delete(t.openBookmarks, ev.id)
			t.bookmarks = append(t.bookmarks, finalizeOpenSpan(sp, false))
		case rtEvCommentStart:
			if ev.id == "" {
				continue
			}
			if _, exists := t.openComments[ev.id]; !exists {
				t.openCommentQ = append(t.openCommentQ, ev.id)
			}
			sp := &rtOpenSpan{
				id:         ev.id,
				startBlock: -1,
				endBlock:   -1,
				anchorHint: max(0, t.lastBlockIdx+1),
			}
			if activeBlockIdx >= 0 {
				sp.startBlock = activeBlockIdx
				sp.endBlock = activeBlockIdx
				sp.anchorHint = activeBlockIdx
				sp.hasBlock = true
			}
			t.openComments[ev.id] = sp
		case rtEvCommentEnd:
			if ev.id == "" {
				continue
			}
			sp, ok := t.openComments[ev.id]
			if !ok {
				continue
			}
			delete(t.openComments, ev.id)
			t.commentSpans[ev.id] = finalizeOpenSpan(sp, false)
		case rtEvCommentRef:
			if ev.id == "" {
				continue
			}
			if _, exists := t.commentRefs[ev.id]; !exists {
				idx := activeBlockIdx
				if idx < 0 {
					idx = t.lastBlockIdx
				}
				if idx < 0 {
					idx = 0
				}
				t.commentRefs[ev.id] = idx
			}
		}
	}
}

func (t *rtSpanTracker) coverBlock(idx int) {
	if t == nil || idx < 0 {
		return
	}
	if idx > t.lastBlockIdx {
		t.lastBlockIdx = idx
	}
	for _, sp := range t.openBookmarks {
		if !sp.hasBlock {
			sp.startBlock = idx
			sp.endBlock = idx
			sp.hasBlock = true
		} else {
			if idx < sp.startBlock {
				sp.startBlock = idx
			}
			if idx > sp.endBlock {
				sp.endBlock = idx
			}
		}
	}
	for _, sp := range t.openComments {
		if !sp.hasBlock {
			sp.startBlock = idx
			sp.endBlock = idx
			sp.hasBlock = true
		} else {
			if idx < sp.startBlock {
				sp.startBlock = idx
			}
			if idx > sp.endBlock {
				sp.endBlock = idx
			}
		}
	}
}

func (t *rtSpanTracker) recordBlockMeta(idx int, blk any, styleID, styleName string, indentTwips int, isReqTitle bool) {
	if t == nil {
		return
	}
	m, ok := blk.(map[string]any)
	if !ok {
		return
	}
	id, _ := m["id"].(string)
	typ, _ := m["type"].(string)
	t.blockMeta = append(t.blockMeta, RoundTripBlockMeta{
		BlockIndex:      idx,
		BlockID:         id,
		BlockType:       typ,
		StyleID:         styleID,
		StyleName:       styleName,
		IndentTwips:     indentTwips,
		IsReqTitleStyle: isReqTitle,
	})
}

func (t *rtSpanTracker) recordTracked(changes []RoundTripTrackedChange, blockIdx int) {
	if t == nil || len(changes) == 0 {
		return
	}
	if blockIdx < 0 {
		blockIdx = max(0, t.lastBlockIdx)
	}
	for _, ch := range changes {
		ch.BlockIndex = blockIdx
		t.trackedChanges = append(t.trackedChanges, ch)
	}
}

func (t *rtSpanTracker) finish() {
	if t == nil {
		return
	}
	for _, id := range t.openBookmarkQ {
		if sp, ok := t.openBookmarks[id]; ok {
			t.bookmarks = append(t.bookmarks, finalizeOpenSpan(sp, true))
			delete(t.openBookmarks, id)
		}
	}
	for _, id := range t.openCommentQ {
		if sp, ok := t.openComments[id]; ok {
			t.commentSpans[id] = finalizeOpenSpan(sp, true)
			delete(t.openComments, id)
		}
	}
}

func finalizeOpenSpan(sp *rtOpenSpan, unclosed bool) RoundTripBookmarkSpan {
	if !sp.hasBlock {
		return RoundTripBookmarkSpan{
			ID:          sp.id,
			Name:        sp.name,
			StartBlock:  -1,
			EndBlock:    -1,
			AnchorBlock: sp.anchorHint,
			Empty:       true,
			Unclosed:    unclosed,
		}
	}
	return RoundTripBookmarkSpan{
		ID:          sp.id,
		Name:        sp.name,
		StartBlock:  sp.startBlock,
		EndBlock:    sp.endBlock,
		AnchorBlock: sp.startBlock,
		Empty:       false,
		Unclosed:    unclosed,
	}
}

func mergeRoundTripComments(defs []RoundTripComment, spans map[string]RoundTripBookmarkSpan, refs map[string]int) []RoundTripComment {
	if len(defs) == 0 {
		return nil
	}
	out := make([]RoundTripComment, 0, len(defs))
	for _, cm := range defs {
		if sp, ok := spans[cm.ID]; ok {
			if !sp.Empty {
				cm.StartBlock = sp.StartBlock
				cm.EndBlock = sp.EndBlock
				cm.Anchored = true
			} else {
				cm.StartBlock = sp.AnchorBlock
				cm.EndBlock = sp.AnchorBlock
				cm.Anchored = true
			}
		} else if refIdx, ok := refs[cm.ID]; ok {
			cm.StartBlock = refIdx
			cm.EndBlock = refIdx
			cm.Anchored = true
		} else {
			cm.StartBlock = -1
			cm.EndBlock = -1
			cm.Anchored = false
		}
		out = append(out, cm)
	}
	return out
}

func reindexRoundTripData(rt *RoundTripParseData, finalBlocks []any) {
	if rt == nil {
		return
	}
	idToNew := make(map[string]int, len(finalBlocks))
	for i, raw := range finalBlocks {
		if m, ok := raw.(map[string]any); ok {
			if id, _ := m["id"].(string); id != "" {
				idToNew[id] = i
			}
		}
	}
	oldToNew := make(map[int]int, len(rt.BlockMeta))
	var updatedMeta []RoundTripBlockMeta
	for _, bm := range rt.BlockMeta {
		if newIdx, ok := idToNew[bm.BlockID]; ok {
			oldToNew[bm.BlockIndex] = newIdx
			bm.BlockIndex = newIdx
			updatedMeta = append(updatedMeta, bm)
		}
	}
	sort.SliceStable(updatedMeta, func(i, j int) bool {
		return updatedMeta[i].BlockIndex < updatedMeta[j].BlockIndex
	})
	rt.BlockMeta = updatedMeta

	remapIdx := func(oldIdx int) int {
		if oldIdx < 0 || len(finalBlocks) == 0 {
			return oldIdx
		}
		if ni, ok := oldToNew[oldIdx]; ok {
			return ni
		}
		if oldIdx >= len(finalBlocks) {
			return len(finalBlocks) - 1
		}
		return oldIdx
	}
	for i := range rt.Bookmarks {
		bm := &rt.Bookmarks[i]
		if bm.Empty {
			if len(finalBlocks) == 0 {
				bm.AnchorBlock = 0
			} else if bm.AnchorBlock >= len(finalBlocks) {
				bm.AnchorBlock = len(finalBlocks) - 1
			}
			continue
		}
		bm.StartBlock = remapIdx(bm.StartBlock)
		bm.EndBlock = remapIdx(bm.EndBlock)
		if bm.EndBlock < bm.StartBlock {
			bm.StartBlock, bm.EndBlock = bm.EndBlock, bm.StartBlock
		}
		bm.AnchorBlock = bm.StartBlock
	}
	for i := range rt.Comments {
		cm := &rt.Comments[i]
		if !cm.Anchored {
			continue
		}
		cm.StartBlock = remapIdx(cm.StartBlock)
		cm.EndBlock = remapIdx(cm.EndBlock)
		if cm.EndBlock < cm.StartBlock {
			cm.StartBlock, cm.EndBlock = cm.EndBlock, cm.StartBlock
		}
	}
	for i := range rt.TrackedChanges {
		rt.TrackedChanges[i].BlockIndex = remapIdx(rt.TrackedChanges[i].BlockIndex)
	}
}

type parsedParaItem struct {
	isPara             bool
	isSpacerPara       bool
	isCaption          bool
	isList             bool
	listOrdered        bool
	listStart          int
	listLevel          int
	isTask             bool
	taskChecked        bool
	isQuote            bool
	isDivider          bool
	isMathBlock        bool
	mathLatex          string
	mathAlign          string
	headingLevel       int
	headingNumbering   bool
	headingNumberStart int
	align              string
	indent             int
	inlines            []any
	trailingImgs       []any
	rawTextForHdr      string
	block              map[string]any // non-paragraph block (e.g. table, callout, codeBlock)
	extraBlocks        []any          // e.g. flattened textbox blocks
	styleID            string
	styleName          string
	indentTwips        int
	isReqTitleStyle    bool
	preEvents          []rtStreamEvent
	midEvents          []rtStreamEvent
	postEvents         []rtStreamEvent
	trackedChanges     []RoundTripTrackedChange
}

func (p *docxParser) parseContainerNodes(children []*xmlNode) []any {
	items, _, _ := p.parseContainerNodesWithEvents(children, false)
	return p.assembleBlocks(items)
}

func (p *docxParser) parseContainerNodesWithEvents(children []*xmlNode, captureRT bool) ([]parsedParaItem, []rtStreamEvent, []RoundTripTrackedChange) {
	var items []parsedParaItem
	var pendingPre []rtStreamEvent
	var pendingTracked []RoundTripTrackedChange

	attachPending := func(it *parsedParaItem) {
		if len(pendingPre) > 0 {
			it.preEvents = append(append([]rtStreamEvent(nil), pendingPre...), it.preEvents...)
			pendingPre = nil
		}
		if len(pendingTracked) > 0 {
			it.trackedChanges = append(append([]RoundTripTrackedChange(nil), pendingTracked...), it.trackedChanges...)
			pendingTracked = nil
		}
	}

	for _, ch := range children {
		switch ch.Local {
		case "p":
			it := p.parseParagraphNode(ch)
			if captureRT {
				attachPending(&it)
			}
			items = append(items, it)
		case "tbl":
			var tblPre, tblMid, tblPost []rtStreamEvent
			if captureRT {
				tblPre, tblMid, tblPost = collectTableRTEventsSplit(ch)
			}
			blk := p.parseTableNode(ch)
			if blk != nil {
				it := parsedParaItem{
					block:      blk,
					preEvents:  tblPre,
					midEvents:  tblMid,
					postEvents: tblPost,
				}
				if captureRT {
					attachPending(&it)
				}
				items = append(items, it)
			} else if captureRT {
				pendingPre = append(pendingPre, tblPre...)
				pendingPre = append(pendingPre, tblMid...)
				pendingPre = append(pendingPre, tblPost...)
			}
		case "sdt":
			if sdtContent := ch.child("sdtContent"); sdtContent != nil {
				if captureRT {
					subItems, subTrail, subTracked := p.parseContainerNodesWithEvents(sdtContent.Children, true)
					for idx := range subItems {
						if idx == 0 {
							attachPending(&subItems[idx])
						}
						items = append(items, subItems[idx])
					}
					pendingPre = append(pendingPre, subTrail...)
					pendingTracked = append(pendingTracked, subTracked...)
				} else {
					sub := p.parseContainerNodes(sdtContent.Children)
					for _, b := range sub {
						if m, ok := b.(map[string]any); ok {
							items = append(items, parsedParaItem{block: m})
						}
					}
				}
			}
		case "sectPr":
			continue
		case "bookmarkStart", "bookmarkEnd", "commentRangeStart", "commentRangeEnd", "commentReference":
			if captureRT {
				if ev, ok := rtBoundaryEvent(ch); ok {
					pendingPre = append(pendingPre, ev)
				}
			}
			continue
		case "ins", "moveTo":
			p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word tracked changes (insertions/moves) were flattened to accepted text", "word/document.xml")
			if captureRT {
				pendingTracked = append(pendingTracked, RoundTripTrackedChange{
					Kind:   ch.Local,
					Author: ch.attr("author"),
					Date:   ch.attr("date"),
					Text:   strings.TrimSpace(extractPlainTextFromXMLNode(ch)),
				})
				subItems, subTrail, subTracked := p.parseContainerNodesWithEvents(ch.Children, true)
				for idx := range subItems {
					if idx == 0 {
						attachPending(&subItems[idx])
					}
					items = append(items, subItems[idx])
				}
				pendingPre = append(pendingPre, subTrail...)
				pendingTracked = append(pendingTracked, subTracked...)
			} else {
				sub := p.parseContainerNodes(ch.Children)
				for _, b := range sub {
					if m, ok := b.(map[string]any); ok {
						items = append(items, parsedParaItem{block: m})
					}
				}
			}
		case "del", "moveFrom":
			p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word tracked deletions were removed during flattening", "word/document.xml")
			if captureRT {
				pendingPre = append(pendingPre, collectRTEventsRecursive(ch)...)
				pendingTracked = append(pendingTracked, RoundTripTrackedChange{
					Kind:   ch.Local,
					Author: ch.attr("author"),
					Date:   ch.attr("date"),
					Text:   strings.TrimSpace(extractPlainTextFromXMLNode(ch)),
				})
			}
		}
	}
	return items, pendingPre, pendingTracked
}

func (p *docxParser) assembleBlocks(items []parsedParaItem) []any {
	blocks, _ := p.assembleBlocksCore(items, nil, nil, false)
	return blocks
}

func (p *docxParser) assembleBlocksWithTracker(items []parsedParaItem, trailingEvents []rtStreamEvent, trailingTracked []RoundTripTrackedChange) ([]any, *rtSpanTracker) {
	return p.assembleBlocksCore(items, trailingEvents, trailingTracked, true)
}

func (p *docxParser) assembleBlocksCore(items []parsedParaItem, trailingEvents []rtStreamEvent, trailingTracked []RoundTripTrackedChange, trackRT bool) ([]any, *rtSpanTracker) {
	var tracker *rtSpanTracker
	if trackRT {
		tracker = newRTSpanTracker()
	}
	blocks := make([]any, 0, len(items))
	emitBlock := func(blk any, styleID, styleName string, indentTwips int, isReqTitle bool) int {
		idx := len(blocks)
		blocks = append(blocks, blk)
		if tracker != nil {
			tracker.coverBlock(idx)
			tracker.recordBlockMeta(idx, blk, styleID, styleName, indentTwips, isReqTitle)
		}
		return idx
	}
	emitExtras := func(extras []any) {
		for _, ex := range extras {
			emitBlock(ex, "", "", 0, false)
		}
	}

	i := 0
	for i < len(items) {
		it := items[i]
		if it.block != nil {
			tracker.flush(it.preEvents)
			idx := emitBlock(it.block, it.styleID, it.styleName, it.indentTwips, it.isReqTitleStyle)
			tracker.recordTracked(it.trackedChanges, idx)
			tracker.flushAt(it.midEvents, idx)
			tracker.coverBlock(idx)
			tracker.flush(it.postEvents)
			i++
			continue
		}
		if it.isDivider {
			tracker.flush(it.preEvents)
			idx := emitBlock(map[string]any{
				"type": "divider",
				"id":   p.ids.NextBlockID(),
			}, it.styleID, it.styleName, it.indentTwips, false)
			tracker.recordTracked(it.trackedChanges, idx)
			tracker.flush(it.midEvents)
			emitExtras(it.extraBlocks)
			tracker.flush(it.postEvents)
			i++
			continue
		}
		if it.isMathBlock {
			tracker.flush(it.preEvents)
			attrs := map[string]any{"latex": it.mathLatex}
			if it.mathAlign == "left" || it.mathAlign == "center" || it.mathAlign == "right" {
				attrs["align"] = it.mathAlign
			}
			idx := emitBlock(map[string]any{
				"type":  "mathBlock",
				"id":    p.ids.NextBlockID(),
				"attrs": attrs,
			}, it.styleID, it.styleName, it.indentTwips, false)
			tracker.recordTracked(it.trackedChanges, idx)
			tracker.flush(it.midEvents)
			emitExtras(it.extraBlocks)
			tracker.flush(it.postEvents)
			i++
			continue
		}
		if it.isList {
			j := i
			for j < len(items) && items[j].isList {
				j++
			}
			// Split consecutive lists whenever a top-level item starts a different
			// list kind or crosses a bookmark/comment boundary so bookmarks never
			// bleed from the end of one section's list into the next section's list.
			groupStart := i
			for groupStart < j {
				rootOrdered := items[groupStart].listOrdered
				groupEnd := groupStart + 1
				for groupEnd < j {
					prev := items[groupEnd-1]
					cur := items[groupEnd]
					hasBoundary := hasListBoundaryEvent(prev.postEvents) || hasListBoundaryEvent(cur.preEvents)
					sameTopLevel := cur.listLevel > 0 || cur.listOrdered == rootOrdered
					if (hasBoundary && cur.listLevel == 0) || (!sameTopLevel && cur.listLevel == 0) {
						break
					}
					groupEnd++
				}
				tracker.flush(items[groupStart].preEvents)
				emitted := p.buildListBlocks(items[groupStart:groupEnd])
				lastIdx := -1
				for _, lb := range emitted {
					lastIdx = emitBlock(lb, "", "", 0, false)
				}
				tracker.recordTracked(items[groupStart].trackedChanges, lastIdx)
				tracker.flushAt(items[groupStart].midEvents, lastIdx)
				tracker.flush(items[groupStart].postEvents)
				for m := groupStart + 1; m < groupEnd; m++ {
					tracker.flush(items[m].preEvents)
					if lastIdx >= 0 {
						tracker.coverBlock(lastIdx)
					}
					tracker.recordTracked(items[m].trackedChanges, lastIdx)
					tracker.flushAt(items[m].midEvents, lastIdx)
					tracker.flush(items[m].postEvents)
				}
				groupStart = groupEnd
			}
			i = j
			continue
		}
		if it.isTask {
			j := i
			for j < len(items) && items[j].isTask {
				j++
			}
			tracker.flush(items[i].preEvents)
			idx := emitBlock(p.buildTaskList(items[i:j]), "", "", 0, false)
			tracker.recordTracked(items[i].trackedChanges, idx)
			tracker.flushAt(items[i].midEvents, idx)
			tracker.flush(items[i].postEvents)
			for m := i + 1; m < j; m++ {
				tracker.flush(items[m].preEvents)
				tracker.coverBlock(idx)
				tracker.recordTracked(items[m].trackedChanges, idx)
				tracker.flushAt(items[m].midEvents, idx)
				tracker.flush(items[m].postEvents)
			}
			i = j
			continue
		}
		if it.isQuote {
			j := i
			var quoteContent []any
			for j < len(items) && items[j].isQuote {
				quoteContent = append(quoteContent, map[string]any{
					"type":    "paragraph",
					"id":      p.ids.NextBlockID(),
					"content": items[j].inlines,
				})
				quoteContent = append(quoteContent, items[j].trailingImgs...)
				quoteContent = append(quoteContent, items[j].extraBlocks...)
				j++
			}
			tracker.flush(items[i].preEvents)
			idx := -1
			if len(quoteContent) > 0 {
				idx = emitBlock(map[string]any{
					"type":    "blockquote",
					"id":      p.ids.NextBlockID(),
					"content": quoteContent,
				}, "", "", 0, false)
			}
			tracker.recordTracked(items[i].trackedChanges, idx)
			tracker.flushAt(items[i].midEvents, idx)
			tracker.flush(items[i].postEvents)
			for m := i + 1; m < j; m++ {
				tracker.flush(items[m].preEvents)
				if idx >= 0 {
					tracker.coverBlock(idx)
				}
				tracker.recordTracked(items[m].trackedChanges, idx)
				tracker.flushAt(items[m].midEvents, idx)
				tracker.flush(items[m].postEvents)
			}
			i = j
			continue
		}
		if it.headingLevel > 0 {
			if p.firstHeadingTitle == "" && strings.TrimSpace(it.rawTextForHdr) != "" {
				p.firstHeadingTitle = strings.TrimSpace(it.rawTextForHdr)
			}
			attrs := map[string]any{"level": float64(it.headingLevel)}
			if it.headingNumbering {
				attrs["numbering"] = true
				if it.headingNumberStart >= 1 {
					attrs["numberingStart"] = float64(it.headingNumberStart)
				}
			}
			if it.align != "" {
				attrs["align"] = it.align
			}
			if it.indent >= 1 && it.indent <= 6 {
				attrs["indent"] = float64(it.indent)
			}
			tracker.flush(it.preEvents)
			idx := emitBlock(map[string]any{
				"type":    "heading",
				"id":      p.ids.NextBlockID(),
				"attrs":   attrs,
				"content": it.inlines,
			}, it.styleID, it.styleName, it.indentTwips, false)
			tracker.recordTracked(it.trackedChanges, idx)
			tracker.flush(it.midEvents)
			emitExtras(it.trailingImgs)
			emitExtras(it.extraBlocks)
			tracker.flush(it.postEvents)
			i++
			continue
		}

		// Standard paragraph (if it has inlines, or has no trailing images/extraBlocks at all, emit paragraph).
		if it.isCaption && len(it.trailingImgs) == 0 && len(it.extraBlocks) == 0 && len(blocks) > 0 {
			if prev, ok := blocks[len(blocks)-1].(map[string]any); ok && prev["type"] == "image" {
				if p.foldImageCaption(prev, it.inlines) {
					// Flush boundary events carried by the folded caption so enclosing
					// bookmarks/comments close cleanly at the image block index.
					tracker.flush(it.preEvents)
					tracker.recordTracked(it.trackedChanges, len(blocks)-1)
					tracker.flush(it.midEvents)
					tracker.flush(it.postEvents)
					i++
					continue
				}
			}
		}
		emittedAny := false
		firstIdx := -1
		if len(it.inlines) > 0 || (len(it.trailingImgs) == 0 && len(it.extraBlocks) == 0) {
			// Skip trailing/spacer empty paragraphs generated by writer.go after
			// tables/callouts/code blocks or at the end of a container.
			if len(it.inlines) > 0 {
				tracker.flush(it.preEvents)
				para := map[string]any{
					"type":    "paragraph",
					"id":      p.ids.NextBlockID(),
					"content": it.inlines,
				}
				attrs := map[string]any{}
				if it.align != "" {
					attrs["align"] = it.align
				}
				if it.indent >= 1 && it.indent <= 6 {
					attrs["indent"] = float64(it.indent)
				}
				if len(attrs) > 0 {
					para["attrs"] = attrs
				}
				firstIdx = emitBlock(para, it.styleID, it.styleName, it.indentTwips, it.isReqTitleStyle)
				emittedAny = true
			} else if !it.isSpacerPara && i > 0 && i < len(items)-1 {
				prev := items[i-1]
				if prev.block == nil && !prev.isDivider && !prev.isMathBlock && len(prev.inlines) > 0 {
					tracker.flush(it.preEvents)
					para := map[string]any{
						"type":    "paragraph",
						"id":      p.ids.NextBlockID(),
						"content": []any{},
					}
					firstIdx = emitBlock(para, it.styleID, it.styleName, it.indentTwips, it.isReqTitleStyle)
					emittedAny = true
				}
			}
		}
		if !emittedAny {
			// Either spacer paragraph or image/extra-only paragraph.
			tracker.flush(it.preEvents)
		}
		if len(it.trailingImgs) > 0 || len(it.extraBlocks) > 0 {
			tracker.flush(it.midEvents)
			emitExtras(it.trailingImgs)
			emitExtras(it.extraBlocks)
			if firstIdx < 0 && len(blocks) > 0 {
				firstIdx = len(blocks) - 1
			}
			tracker.recordTracked(it.trackedChanges, firstIdx)
			tracker.flush(it.postEvents)
		} else {
			tracker.recordTracked(it.trackedChanges, firstIdx)
			tracker.flushAt(it.midEvents, firstIdx)
			tracker.flush(it.postEvents)
		}
		i++
	}
	if tracker != nil {
		tracker.recordTracked(trailingTracked, tracker.lastBlockIdx)
		tracker.flush(trailingEvents)
		tracker.finish()
	}
	return blocks, tracker
}

func (p *docxParser) buildListBlocks(items []parsedParaItem) []any {
	type listFrame struct {
		ordered  bool
		start    int
		level    int
		items    []any
		lastItem map[string]any
	}
	var stack []*listFrame
	var topLists []any

	finishFrame := func(f *listFrame) map[string]any {
		if f.ordered {
			start := f.start
			if start < 1 {
				start = 1
			}
			return map[string]any{
				"type":    "orderedList",
				"id":      p.ids.NextBlockID(),
				"attrs":   map[string]any{"start": float64(start)},
				"content": f.items,
			}
		}
		return map[string]any{
			"type":    "bulletList",
			"id":      p.ids.NextBlockID(),
			"content": f.items,
		}
	}

	popOne := func() {
		top := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		listNode := finishFrame(top)
		if len(stack) == 0 {
			topLists = append(topLists, listNode)
			return
		}
		parent := stack[len(stack)-1]
		if parent.lastItem == nil {
			parent.lastItem = map[string]any{
				"type":    "listItem",
				"id":      p.ids.NextBlockID(),
				"content": []any{listNode},
			}
			parent.items = append(parent.items, parent.lastItem)
		} else {
			content := parent.lastItem["content"].([]any)
			parent.lastItem["content"] = append(content, listNode)
		}
	}

	for _, it := range items {
		// Pop deeper levels or same-level different list kind.
		for len(stack) > 0 {
			top := stack[len(stack)-1]
			if top.level > it.listLevel || (top.level == it.listLevel && top.ordered != it.listOrdered) {
				popOne()
				continue
			}
			break
		}
		if len(stack) == 0 || stack[len(stack)-1].level < it.listLevel {
			stack = append(stack, &listFrame{
				ordered: it.listOrdered,
				start:   it.listStart,
				level:   it.listLevel,
			})
		}

		paraContent := it.inlines
		itemContent := []any{
			map[string]any{
				"type":    "paragraph",
				"id":      p.ids.NextBlockID(),
				"content": paraContent,
			},
		}
		itemContent = append(itemContent, it.trailingImgs...)
		itemContent = append(itemContent, it.extraBlocks...)

		li := map[string]any{
			"type":    "listItem",
			"id":      p.ids.NextBlockID(),
			"content": itemContent,
		}
		cur := stack[len(stack)-1]
		cur.items = append(cur.items, li)
		cur.lastItem = li
	}

	for len(stack) > 0 {
		popOne()
	}
	return topLists
}

func (p *docxParser) buildTaskList(items []parsedParaItem) map[string]any {
	taskItems := make([]any, 0, len(items))
	for _, it := range items {
		content := []any{
			map[string]any{
				"type":    "paragraph",
				"id":      p.ids.NextBlockID(),
				"content": it.inlines,
			},
		}
		content = append(content, it.trailingImgs...)
		content = append(content, it.extraBlocks...)
		taskItems = append(taskItems, map[string]any{
			"type":    "taskItem",
			"id":      p.ids.NextBlockID(),
			"attrs":   map[string]any{"checked": it.taskChecked},
			"content": content,
		})
	}
	return map[string]any{
		"type":    "taskList",
		"id":      p.ids.NextBlockID(),
		"content": taskItems,
	}
}

func (p *docxParser) parseParagraphNode(para *xmlNode) parsedParaItem {
	var pStyleID string
	var directPP ParaProps
	var hasBottomBorder bool
	var isSpacerMarker bool

	if pPr := para.child("pPr"); pPr != nil {
		if ps := pPr.child("pStyle"); ps != nil {
			pStyleID = ps.attr("val")
		}
		directPP = parseParaPropsNode(pPr)
		if pPr.child("pPrChange") != nil {
			p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word paragraph property tracked changes were flattened", "word/document.xml")
		}
		if pBdr := pPr.child("pBdr"); pBdr != nil {
			if bot := pBdr.child("bottom"); bot != nil && bot.attr("val") != "none" && bot.attr("val") != "nil" {
				hasBottomBorder = true
			}
		}
		if sp := pPr.child("spacing"); sp != nil {
			afterVal := sp.attr("after")
			lineVal := sp.attr("line")
			lineRule := sp.attr("lineRule")
			if afterVal == "80" || afterVal == "60" || (lineVal == "20" && lineRule == "exact") {
				isSpacerMarker = true
			}
		}
	}

	resolvedStyle := p.styles.ResolveParagraphStyle(pStyleID)
	align := resolvedStyle.Para.Align
	if directPP.Align != "" {
		align = directPP.Align
	}
	indentTwips := resolvedStyle.Para.IndentTwips
	if directPP.IndentTwips > 0 {
		indentTwips = directPP.IndentTwips
	}
	hangingTwips := resolvedStyle.Para.HangingTwips
	if directPP.HangingTwips > 0 {
		hangingTwips = directPP.HangingTwips
	}
	hasLeftBorder := resolvedStyle.Para.HasLeftBorder || directPP.HasLeftBorder

	// Effective auto-numbering: a paragraph-level numPr overrides the style chain.
	numberingID := directPP.NumID
	numberingLevel := 0
	if directPP.NumILvl != nil {
		numberingLevel = *directPP.NumILvl
	}
	if numberingID == "" && resolvedStyle.Para.NumID != "" {
		numberingID = resolvedStyle.Para.NumID
		numberingLevel = 0
		if resolvedStyle.Para.NumILvl != nil {
			numberingLevel = *resolvedStyle.Para.NumILvl
		}
	}

	// Do not inherit style-level default bold from Heading1..6 paragraph styles;
	// direct run-level <w:b/> or bold character styles still emit bold marks.
	paraRun := resolvedStyle.Run
	if resolvedStyle.HeadingLevel > 0 {
		paraRun.Bold = nil
	}

	inlineChildren := para.Children
	var markedNumLabel string
	if p.rtOpts != nil && p.rtOpts.StripHeadingNumbers && resolvedStyle.HeadingLevel > 0 {
		inlineChildren, markedNumLabel = stripLeadingDFHeadingNumRun(para.Children)
	}

	flow := p.parseParagraphInlineChildren(inlineChildren, paraRun, false)
	flow.inlines = coalesceTextInlines(flow.inlines)
	if align == "center" || align == "right" {
		for _, img := range flow.trailingImgs {
			if imgMap, ok := img.(map[string]any); ok && imgMap["type"] == "image" {
				attrs, _ := imgMap["attrs"].(map[string]any)
				if attrs == nil {
					attrs = map[string]any{}
					imgMap["attrs"] = attrs
				}
				if cur, _ := attrs["align"].(string); cur == "" {
					attrs["align"] = align
				}
			}
		}
	}

	// Check if paragraph is purely a display math block (<m:oMathPara> or sole <m:oMath>).
	if len(flow.inlines) == 1 && len(flow.trailingImgs) == 0 {
		if first, ok := flow.inlines[0].(map[string]any); ok && first["type"] == "inlineMath" && flow.hadMathPara {
			attrs, _ := first["attrs"].(map[string]any)
			latex, _ := attrs["latex"].(string)
			mathAlign := align
			if flow.mathParaAlign != "" {
				mathAlign = flow.mathParaAlign
			}
			if mathAlign == "justify" {
				mathAlign = "center"
			}
			return parsedParaItem{
				isMathBlock:    true,
				mathLatex:      latex,
				mathAlign:      mathAlign,
				extraBlocks:    flow.extraBlocks,
				styleID:        resolvedStyle.StyleID,
				styleName:      resolvedStyle.StyleName,
				indentTwips:    indentTwips,
				preEvents:      flow.preEvents,
				midEvents:      flow.midEvents,
				postEvents:     flow.postEvents,
				trackedChanges: flow.tracked,
			}
		}
	}

	// Check divider (empty paragraph with bottom border).
	if hasBottomBorder && len(flow.inlines) == 0 && len(flow.trailingImgs) == 0 {
		return parsedParaItem{
			isDivider:      true,
			extraBlocks:    flow.extraBlocks,
			styleID:        resolvedStyle.StyleID,
			styleName:      resolvedStyle.StyleName,
			indentTwips:    indentTwips,
			preEvents:      flow.preEvents,
			midEvents:      flow.midEvents,
			postEvents:     flow.postEvents,
			trackedChanges: flow.tracked,
		}
	}

	// Check task list item prefix ("☑ " / "☐ ") written by writer.go.
	if directPP.NumID == "" {
		if checked, stripped, isTask := stripTaskPrefix(flow.inlines); isTask {
			return parsedParaItem{
				isTask:         true,
				taskChecked:    checked,
				inlines:        coalesceTextInlines(stripped),
				trailingImgs:   flow.trailingImgs,
				extraBlocks:    flow.extraBlocks,
				styleID:        resolvedStyle.StyleID,
				styleName:      resolvedStyle.StyleName,
				indentTwips:    indentTwips,
				preEvents:      flow.preEvents,
				midEvents:      flow.midEvents,
				postEvents:     flow.postEvents,
				trackedChanges: flow.tracked,
			}
		}
	}

	// Advance automatic numbering once per numbered paragraph so heading labels
	// stay in sequence even when list items share the same numId.
	ordered, start, isNumbered := p.numbering.Resolve(numberingID, numberingLevel)
	numberLabel := ""
	if isNumbered {
		if lbl, ok := p.numbering.NextLabel(numberingID, numberingLevel); ok && resolvedStyle.HeadingLevel > 0 {
			numberLabel = strings.TrimSpace(lbl)
		}
	}

	// Heading style wins over numbering: Word headings that carry automatic
	// multilevel numbers must stay headings, with the number materialized into
	// the heading text so the rendered label survives import.
	if resolvedStyle.HeadingLevel > 0 {
		inlines := flow.inlines
		headingNumbering := false
		headingNumberStart := 0
		if p.rtOpts != nil && p.rtOpts.StripHeadingNumbers {
			switch {
			case markedNumLabel != "":
				headingNumbering = true
				headingNumberStart = p.recordAndDetectHeadingStart(resolvedStyle.HeadingLevel, markedNumLabel)
			case isNumbered:
				headingNumbering = true
				if numberLabel != "" {
					headingNumberStart = p.recordAndDetectHeadingStart(resolvedStyle.HeadingLevel, numberLabel)
				}
			default:
				plain := plainTextFromKDocInlines(inlines)
				if pfx, _, ok := StripHeadingNumberPrefix(plain, resolvedStyle.HeadingLevel, p.expectedH1+1); ok {
					inlines = trimLeadingRunesFromInlines(inlines, len([]rune(pfx)))
					headingNumbering = true
					headingNumberStart = p.recordAndDetectHeadingStart(resolvedStyle.HeadingLevel, strings.TrimSpace(pfx))
				}
			}
		} else if numberLabel != "" && len(inlines) > 0 {
			inlines = coalesceTextInlines(append([]any{map[string]any{"type": "text", "text": numberLabel + " "}}, inlines...))
		}
		headingIndentTwips := indentTwips
		if isNumbered {
			// The left indent of a numbered heading only positions the label
			// (hanging indent); it is not visual paragraph indentation.
			headingIndentTwips = indentTwips - hangingTwips
		}
		return parsedParaItem{
			isPara:             true,
			headingLevel:       resolvedStyle.HeadingLevel,
			headingNumbering:   headingNumbering,
			headingNumberStart: headingNumberStart,
			align:              align,
			indent:             indentLevelFromTwips(headingIndentTwips),
			inlines:            inlines,
			trailingImgs:       flow.trailingImgs,
			extraBlocks:        flow.extraBlocks,
			rawTextForHdr:      plainTextFromKDocInlines(inlines),
			styleID:            resolvedStyle.StyleID,
			styleName:          resolvedStyle.StyleName,
			indentTwips:        headingIndentTwips,
			preEvents:          flow.preEvents,
			midEvents:          flow.midEvents,
			postEvents:         flow.postEvents,
			trackedChanges:     flow.tracked,
		}
	}

	// Check numbering list item.
	if isNumbered {
		return parsedParaItem{
			isList:         true,
			listOrdered:    ordered,
			listStart:      start,
			listLevel:      numberingLevel,
			inlines:        flow.inlines,
			trailingImgs:   flow.trailingImgs,
			extraBlocks:    flow.extraBlocks,
			styleID:        resolvedStyle.StyleID,
			styleName:      resolvedStyle.StyleName,
			indentTwips:    indentTwips,
			preEvents:      flow.preEvents,
			midEvents:      flow.midEvents,
			postEvents:     flow.postEvents,
			trackedChanges: flow.tracked,
		}
	}

	// Check blockquote (left border paragraph).
	if hasLeftBorder && resolvedStyle.HeadingLevel == 0 {
		return parsedParaItem{
			isQuote:        true,
			inlines:        flow.inlines,
			trailingImgs:   flow.trailingImgs,
			extraBlocks:    flow.extraBlocks,
			styleID:        resolvedStyle.StyleID,
			styleName:      resolvedStyle.StyleName,
			indentTwips:    indentTwips,
			preEvents:      flow.preEvents,
			midEvents:      flow.midEvents,
			postEvents:     flow.postEvents,
			trackedChanges: flow.tracked,
		}
	}

	return parsedParaItem{
		isPara:          true,
		isSpacerPara:    isSpacerMarker && len(flow.inlines) == 0 && len(flow.trailingImgs) == 0 && len(flow.extraBlocks) == 0,
		isCaption:       resolvedStyle.IsCaption,
		align:           align,
		indent:          indentLevelFromTwips(indentTwips),
		inlines:         flow.inlines,
		trailingImgs:    flow.trailingImgs,
		extraBlocks:     flow.extraBlocks,
		rawTextForHdr:   plainTextFromKDocInlines(flow.inlines),
		styleID:         resolvedStyle.StyleID,
		styleName:       resolvedStyle.StyleName,
		indentTwips:     indentTwips,
		isReqTitleStyle: resolvedStyle.IsReqTitle,
		preEvents:       flow.preEvents,
		midEvents:       flow.midEvents,
		postEvents:      flow.postEvents,
		trackedChanges:  flow.tracked,
	}
}

func indentLevelFromTwips(indentTwips int) int {
	if indentTwips < 180 {
		return 0
	}
	level := (indentTwips + 180) / 360
	if level < 1 {
		level = 1
	}
	if level > 6 {
		level = 6
	}
	return level
}

func (p *docxParser) foldImageCaption(imgBlock map[string]any, inlines []any) bool {
	capText := strings.TrimSpace(plainTextFromKDocInlines(inlines))
	if capText == "" {
		return false
	}
	attrs, _ := imgBlock["attrs"].(map[string]any)
	if attrs == nil {
		return false
	}
	prevAlt, _ := attrs["altText"].(string)
	if strings.TrimSpace(prevAlt) != "" && strings.TrimSpace(prevAlt) != capText {
		if p.rtOpts == nil || !p.rtOpts.PreferEditedImageCaption {
			return false
		}
		attrs["altText"] = capText
		if assetID, _ := attrs["assetId"].(string); assetID != "" {
			if idx, ok := p.seenImgByKey[assetID]; ok && idx >= 0 && idx < len(p.doc.Images) {
				p.doc.Images[idx].AltText = capText
			}
		}
		return true
	}
	if strings.TrimSpace(prevAlt) == "" {
		attrs["altText"] = capText
		if assetID, _ := attrs["assetId"].(string); assetID != "" {
			if idx, ok := p.seenImgByKey[assetID]; ok && idx >= 0 && idx < len(p.doc.Images) {
				p.doc.Images[idx].AltText = capText
			}
		}
	}
	return true
}

func stripTaskPrefix(inlines []any) (checked bool, out []any, ok bool) {
	if len(inlines) == 0 {
		return false, nil, false
	}
	first, isMap := inlines[0].(map[string]any)
	if !isMap || first["type"] != "text" {
		return false, nil, false
	}
	txt, _ := first["text"].(string)
	var rest string
	switch {
	case strings.HasPrefix(txt, "☑ "):
		checked = true
		rest = strings.TrimPrefix(txt, "☑ ")
	case strings.HasPrefix(txt, "☐ "):
		checked = false
		rest = strings.TrimPrefix(txt, "☐ ")
	default:
		return false, nil, false
	}
	out = make([]any, 0, len(inlines))
	if rest != "" {
		cloned := make(map[string]any, len(first))
		for k, v := range first {
			cloned[k] = v
		}
		cloned["text"] = rest
		out = append(out, cloned)
	}
	out = append(out, inlines[1:]...)
	return checked, out, true
}

const (
	wmlNamespace       = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
	strictWmlNamespace = "http://purl.oclc.org/ooxml/wordprocessingml/main"
	relNamespace       = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
	strictRelNamespace = "http://purl.oclc.org/ooxml/officeDocument/relationships"
)

func lookupZipEntry(entries map[string][]byte, target string) ([]byte, bool) {
	if data, ok := entries[target]; ok {
		return data, true
	}
	var bestKey string
	for k := range entries {
		if strings.EqualFold(k, target) && (bestKey == "" || k < bestKey) {
			bestKey = k
		}
	}
	if bestKey != "" {
		return entries[bestKey], true
	}
	return nil, false
}

type inlineFlowResult struct {
	inlines       []any
	trailingImgs  []any
	extraBlocks   []any
	hadMathPara   bool
	mathParaAlign string
	hasContent    bool
	preEvents     []rtStreamEvent
	midEvents     []rtStreamEvent
	postEvents    []rtStreamEvent
	tracked       []RoundTripTrackedChange
}

func (r *inlineFlowResult) pushEvents(evs ...rtStreamEvent) {
	if len(evs) == 0 {
		return
	}
	if !r.hasContent {
		r.preEvents = append(r.preEvents, evs...)
	} else {
		r.postEvents = append(r.postEvents, evs...)
	}
}

func (r *inlineFlowResult) markContent() {
	if len(r.postEvents) > 0 {
		r.midEvents = append(r.midEvents, r.postEvents...)
		r.postEvents = nil
	}
	r.hasContent = true
}

func (r *inlineFlowResult) merge(sub inlineFlowResult) {
	subHasContent := sub.hasContent || len(sub.inlines) > 0 || len(sub.trailingImgs) > 0 || len(sub.extraBlocks) > 0
	if len(sub.preEvents) > 0 {
		r.pushEvents(sub.preEvents...)
	}
	if subHasContent {
		r.markContent()
	}
	if len(sub.midEvents) > 0 {
		r.midEvents = append(r.midEvents, sub.midEvents...)
	}
	if len(sub.postEvents) > 0 {
		r.pushEvents(sub.postEvents...)
	}
	r.inlines = append(r.inlines, sub.inlines...)
	r.trailingImgs = append(r.trailingImgs, sub.trailingImgs...)
	r.extraBlocks = append(r.extraBlocks, sub.extraBlocks...)
	r.tracked = append(r.tracked, sub.tracked...)
}

type fieldPhase int

const (
	fieldPhaseInstr fieldPhase = iota
	fieldPhaseResult
)

type fieldFrame struct {
	phase      fieldPhase
	instr      strings.Builder
	validHref  string
	hasLinkCtx bool
}

type paragraphFieldState struct {
	stack []*fieldFrame
}

func (fs *paragraphFieldState) depth() int {
	if fs == nil {
		return 0
	}
	return len(fs.stack)
}

func (fs *paragraphFieldState) inInstrPhase() bool {
	if fs == nil || len(fs.stack) == 0 {
		return false
	}
	return fs.stack[len(fs.stack)-1].phase == fieldPhaseInstr
}

func (fs *paragraphFieldState) begin() {
	if fs == nil {
		return
	}
	fs.stack = append(fs.stack, &fieldFrame{phase: fieldPhaseInstr})
}

func (fs *paragraphFieldState) appendInstr(s string) {
	if fs == nil || len(fs.stack) == 0 || s == "" {
		return
	}
	top := fs.stack[len(fs.stack)-1]
	if top.phase == fieldPhaseInstr {
		top.instr.WriteString(s)
	}
}

func (fs *paragraphFieldState) separate(p *docxParser) {
	if fs == nil || len(fs.stack) == 0 {
		return
	}
	top := fs.stack[len(fs.stack)-1]
	if top.phase != fieldPhaseInstr {
		return
	}
	top.phase = fieldPhaseResult
	instr := top.instr.String()
	if isHyperlinkFieldInstr(instr) {
		top.hasLinkCtx = true
		top.validHref = p.resolveFieldHyperlinkHref(instr)
	}
}

func (fs *paragraphFieldState) end() {
	if fs == nil || len(fs.stack) == 0 {
		return
	}
	fs.stack = fs.stack[:len(fs.stack)-1]
}

func (fs *paragraphFieldState) effectiveLink(baseInHyperlink bool, baseLinkHref string, baseDepth int) (bool, string) {
	if fs != nil {
		if baseDepth < 0 {
			baseDepth = 0
		}
		for i := len(fs.stack) - 1; i >= baseDepth; i-- {
			f := fs.stack[i]
			if f.phase == fieldPhaseResult && f.hasLinkCtx {
				return true, f.validHref
			}
		}
	}
	return baseInHyperlink, baseLinkHref
}

func (p *docxParser) parseParagraphInlineChildren(nodes []*xmlNode, paraRun RunProps, inHyperlink bool) inlineFlowResult {
	return p.parseParagraphInlineChildrenWithFields(nodes, paraRun, inHyperlink, "", &paragraphFieldState{}, 0)
}

func (p *docxParser) parseParagraphInlineChildrenWithFields(nodes []*xmlNode, paraRun RunProps, inHyperlink bool, activeLinkHref string, fields *paragraphFieldState, fieldBaseDepth int) inlineFlowResult {
	var res inlineFlowResult
	for _, ch := range nodes {
		switch ch.Local {
		case "pPr":
			continue
		case "bookmarkStart", "bookmarkEnd":
			if p.rtOpts != nil {
				if ev, ok := rtBoundaryEvent(ch); ok {
					res.pushEvents(ev)
				}
			}
			continue
		case "commentRangeStart", "commentRangeEnd", "commentReference":
			if p.rtOpts != nil {
				if ev, ok := rtBoundaryEvent(ch); ok {
					res.pushEvents(ev)
				}
			} else {
				p.warnOnce(transfer.ImportWarningCommentRemoved, "Word comments were removed during import", "word/document.xml")
			}
		case "r":
			res.merge(p.parseRunNodeWithFields(ch, paraRun, inHyperlink, activeLinkHref, fields, fieldBaseDepth))
		case "hyperlink":
			rID := ch.attrNS("id", relNamespace, strictRelNamespace)
			anchor := ch.attrNS("anchor", wmlNamespace, strictWmlNamespace)
			var urlTarget string
			missingRel := false
			if rID != "" {
				if rel, ok := p.rels[rID]; ok && rel.Target != "" {
					urlTarget = rel.Target
				} else {
					missingRel = true
				}
			}
			rawHref := combineHyperlinkTarget(urlTarget, anchor)
			validHref := p.validateAndNormalizeHyperlink(rawHref, rID, missingRel)
			subRes := p.parseParagraphInlineChildrenWithFields(ch.Children, paraRun, true, validHref, fields, fields.depth())
			res.merge(subRes)
		case "fldSimple":
			instr := ch.attrNS("instr", wmlNamespace, strictWmlNamespace)
			nextInHyperlink := inHyperlink
			nextHref := activeLinkHref
			nextBaseDepth := fieldBaseDepth
			if isHyperlinkFieldInstr(instr) {
				nextInHyperlink = true
				nextHref = p.resolveFieldHyperlinkHref(instr)
				nextBaseDepth = fields.depth()
			}
			subRes := p.parseParagraphInlineChildrenWithFields(ch.Children, paraRun, nextInHyperlink, nextHref, fields, nextBaseDepth)
			res.merge(subRes)
		case "oMathPara":
			res.hadMathPara = true
			for _, sub := range ch.Children {
				switch sub.Local {
				case "oMathParaPr":
					if jc := sub.child("jc"); jc != nil {
						switch strings.ToLower(strings.TrimSpace(jc.attr("val"))) {
						case "left":
							res.mathParaAlign = "left"
						case "right":
							res.mathParaAlign = "right"
						case "center", "centergroup":
							res.mathParaAlign = "center"
						}
					}
				case "oMath":
					if latex := p.extractOMML(sub); latex != "" {
						res.markContent()
						res.inlines = append(res.inlines, map[string]any{
							"type":  "inlineMath",
							"attrs": map[string]any{"latex": latex},
						})
					}
				}
			}
		case "oMath":
			if latex := p.extractOMML(ch); latex != "" {
				res.markContent()
				res.inlines = append(res.inlines, map[string]any{
					"type":  "inlineMath",
					"attrs": map[string]any{"latex": latex},
				})
			}
		case "ins", "moveTo":
			p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word tracked changes were flattened to accepted content", "word/document.xml")
			if p.rtOpts != nil {
				res.tracked = append(res.tracked, RoundTripTrackedChange{
					Kind:   ch.Local,
					Author: ch.attr("author"),
					Date:   ch.attr("date"),
					Text:   strings.TrimSpace(extractPlainTextFromXMLNode(ch)),
				})
			}
			res.merge(p.parseParagraphInlineChildrenWithFields(ch.Children, paraRun, inHyperlink, activeLinkHref, fields, fieldBaseDepth))
		case "del", "moveFrom":
			p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word tracked deletions were removed during flattening", "word/document.xml")
			if p.rtOpts != nil {
				res.pushEvents(collectRTEventsRecursive(ch)...)
				res.tracked = append(res.tracked, RoundTripTrackedChange{
					Kind:   ch.Local,
					Author: ch.attr("author"),
					Date:   ch.attr("date"),
					Text:   strings.TrimSpace(extractPlainTextFromXMLNode(ch)),
				})
			}
		case "smartTag", "customXml":
			res.merge(p.parseParagraphInlineChildrenWithFields(ch.Children, paraRun, inHyperlink, activeLinkHref, fields, fieldBaseDepth))
		case "sdt":
			if sdtContent := ch.child("sdtContent"); sdtContent != nil {
				res.merge(p.parseParagraphInlineChildrenWithFields(sdtContent.Children, paraRun, inHyperlink, activeLinkHref, fields, fieldBaseDepth))
			}
		case "drawing":
			imgBlocks, boxBlocks := p.parseDrawingNode(ch)
			if len(imgBlocks) > 0 || len(boxBlocks) > 0 {
				res.markContent()
			}
			res.trailingImgs = append(res.trailingImgs, imgBlocks...)
			res.extraBlocks = append(res.extraBlocks, boxBlocks...)
		case "pict":
			if hasDescendant(ch, "textpath") {
				p.warnOnce(transfer.ImportWarningTextBoxFlattened, "WordArt / decorative text shape was flattened or skipped", "word/document.xml")
			}
			if txbx := findDescendant(ch, "txbxContent"); txbx != nil {
				p.warnOnce(transfer.ImportWarningTextBoxFlattened, "Word text box content was flattened into main document flow", "word/document.xml")
				extra := p.parseContainerNodes(txbx.Children)
				if len(extra) > 0 {
					res.markContent()
				}
				res.extraBlocks = append(res.extraBlocks, extra...)
			} else {
				p.warnOnce(transfer.ImportWarningStyleIgnored, "legacy VML drawing/shape was ignored", "word/document.xml")
			}
		case "AlternateContent":
			// Prefer mc:Choice over mc:Fallback so shapes/textboxes are not duplicated.
			branch := ch.child("Choice")
			if branch == nil {
				branch = ch.child("Fallback")
			}
			if branch != nil {
				res.merge(p.parseParagraphInlineChildrenWithFields(branch.Children, paraRun, inHyperlink, activeLinkHref, fields, fieldBaseDepth))
			}
		}
	}
	return res
}

func (p *docxParser) parseRunNode(run *xmlNode, paraRun RunProps, inHyperlink bool, linkHref string) inlineFlowResult {
	return p.parseRunNodeWithFields(run, paraRun, inHyperlink, linkHref, nil, 0)
}

func (p *docxParser) parseRunNodeWithFields(run *xmlNode, paraRun RunProps, inHyperlink bool, linkHref string, fields *paragraphFieldState, fieldBaseDepth int) inlineFlowResult {
	var res inlineFlowResult
	rPr := run.child("rPr")
	if rPr != nil && rPr.child("rPrChange") != nil {
		p.warnOnce(transfer.ImportWarningTrackedChangesFlattened, "Word run formatting tracked changes were flattened", "word/document.xml")
	}
	charStyleID := ""
	if rPr != nil {
		if rs := rPr.child("rStyle"); rs != nil {
			charStyleID = rs.attr("val")
		}
	}

	var marksCached bool
	var cachedInHyperlink bool
	var cachedLinkHref string
	var cachedMarks []any
	resolveMarks := func() []any {
		effInHyperlink, effLinkHref := inHyperlink, linkHref
		if fields != nil {
			effInHyperlink, effLinkHref = fields.effectiveLink(inHyperlink, linkHref, fieldBaseDepth)
		}
		if !marksCached || effInHyperlink != cachedInHyperlink || effLinkHref != cachedLinkHref {
			rp := p.styles.ResolveRunProps(charStyleID, paraRun, rPr, effInHyperlink)
			cachedMarks = p.buildMarksFromRunProps(rp, effLinkHref)
			cachedInHyperlink = effInHyperlink
			cachedLinkHref = effLinkHref
			marksCached = true
		}
		return cachedMarks
	}

	for _, ch := range run.Children {
		switch ch.Local {
		case "rPr", "delInstrText":
			continue
		case "fldChar":
			if fields == nil {
				continue
			}
			fldType := strings.ToLower(strings.TrimSpace(ch.attrNS("fldCharType", wmlNamespace, strictWmlNamespace)))
			switch fldType {
			case "begin":
				fields.begin()
			case "separate":
				fields.separate(p)
			case "end":
				fields.end()
			}
		case "instrText":
			if fields != nil {
				fields.appendInstr(ch.Text)
			}
		case "commentReference":
			if p.rtOpts != nil {
				if ev, ok := rtBoundaryEvent(ch); ok {
					res.pushEvents(ev)
				}
			} else {
				p.warnOnce(transfer.ImportWarningCommentRemoved, "Word comments were removed during import", "word/document.xml")
			}
		case "t":
			if fields != nil && fields.inInstrPhase() {
				continue
			}
			if ch.Text != "" {
				res.markContent()
				res.inlines = append(res.inlines, makeKDocText(ch.Text, resolveMarks()))
			}
		case "tab":
			if fields != nil && fields.inInstrPhase() {
				continue
			}
			res.markContent()
			res.inlines = append(res.inlines, makeKDocText("\t", resolveMarks()))
		case "br":
			// Page breaks or soft line breaks -> hardBreak (if not column/page? Treating <w:br/> as hardBreak).
			if ch.attr("type") != "page" {
				res.markContent()
				res.inlines = append(res.inlines, map[string]any{"type": "hardBreak"})
			}
		case "drawing":
			imgBlocks, boxBlocks := p.parseDrawingNode(ch)
			if len(imgBlocks) > 0 || len(boxBlocks) > 0 {
				res.markContent()
			}
			res.trailingImgs = append(res.trailingImgs, imgBlocks...)
			res.extraBlocks = append(res.extraBlocks, boxBlocks...)
		case "pict":
			// Check for WordArt (<v:textpath>) or VML textbox (<v:textbox>).
			if hasDescendant(ch, "textpath") {
				p.warnOnce(transfer.ImportWarningTextBoxFlattened, "WordArt / decorative text shape was flattened or skipped", "word/document.xml")
			}
			if txbx := findDescendant(ch, "txbxContent"); txbx != nil {
				p.warnOnce(transfer.ImportWarningTextBoxFlattened, "Word text box content was flattened into main document flow", "word/document.xml")
				extra := p.parseContainerNodes(txbx.Children)
				if len(extra) > 0 {
					res.markContent()
				}
				res.extraBlocks = append(res.extraBlocks, extra...)
			} else {
				p.warnOnce(transfer.ImportWarningStyleIgnored, "legacy VML drawing/shape was ignored", "word/document.xml")
			}
		case "AlternateContent":
			branch := ch.child("Choice")
			if branch == nil {
				branch = ch.child("Fallback")
			}
			if branch != nil {
				res.merge(p.parseParagraphInlineChildrenWithFields(branch.Children, paraRun, inHyperlink, linkHref, fields, fieldBaseDepth))
			}
		}
	}
	return res
}

func (p *docxParser) resolveFieldHyperlinkHref(instr string) string {
	rawHref, ok := parseHyperlinkFieldInstr(instr)
	if !ok {
		p.warnOnce(transfer.ImportWarningLinkTargetUnresolved, "unresolved HYPERLINK field instruction degraded to plain text", "word/document.xml")
		return ""
	}
	return p.validateAndNormalizeHyperlink(rawHref, "", false)
}

func (p *docxParser) validateAndNormalizeHyperlink(rawHref, missingRelID string, missingRel bool) string {
	href := normalizeImportedLinkHref(rawHref)
	if transfer.IsSafeKDocLinkHref(href) {
		return href
	}
	if href != "" {
		p.warnOnce(transfer.ImportWarningLinkTargetUnresolved, fmt.Sprintf("unsupported hyperlink target %q degraded to plain text", href), "word/document.xml")
	} else if missingRel {
		p.warnOnce(transfer.ImportWarningLinkTargetUnresolved, fmt.Sprintf("missing hyperlink relationship %q degraded to plain text", missingRelID), "word/_rels/document.xml.rels")
	}
	return ""
}

type fieldInstrToken struct {
	val    string
	quoted bool
}

func tokenizeFieldInstr(instr string) []fieldInstrToken {
	var tokens []fieldInstrToken
	i := 0
	n := len(instr)
	for i < n {
		for i < n && (instr[i] == ' ' || instr[i] == '\t' || instr[i] == '\n' || instr[i] == '\r') {
			i++
		}
		if i >= n {
			break
		}
		if instr[i] == '"' {
			i++
			var b strings.Builder
			for i < n {
				ch := instr[i]
				if ch == '"' {
					i++
					break
				}
				if ch == '\\' && i+1 < n {
					next := instr[i+1]
					if next == '"' || next == '\\' {
						b.WriteByte(next)
						i += 2
						continue
					}
				}
				b.WriteByte(ch)
				i++
			}
			tokens = append(tokens, fieldInstrToken{val: b.String(), quoted: true})
			continue
		}
		if instr[i] == '\\' && i+1 < n {
			if i+2 >= n || instr[i+2] == ' ' || instr[i+2] == '\t' || instr[i+2] == '\n' || instr[i+2] == '\r' || instr[i+2] == '"' {
				tokens = append(tokens, fieldInstrToken{val: instr[i : i+2]})
				i += 2
				continue
			}
		}
		start := i
		for i < n && instr[i] != ' ' && instr[i] != '\t' && instr[i] != '\n' && instr[i] != '\r' && instr[i] != '"' {
			i++
		}
		tokens = append(tokens, fieldInstrToken{val: instr[start:i]})
	}
	return tokens
}

func isHyperlinkFieldInstr(instr string) bool {
	tokens := tokenizeFieldInstr(instr)
	return len(tokens) > 0 && !tokens[0].quoted && strings.EqualFold(tokens[0].val, "HYPERLINK")
}

func parseHyperlinkFieldInstr(instr string) (href string, ok bool) {
	tokens := tokenizeFieldInstr(instr)
	if len(tokens) == 0 || tokens[0].quoted || !strings.EqualFold(tokens[0].val, "HYPERLINK") {
		return "", false
	}
	var urlTarget string
	var anchorTarget string
	for i := 1; i < len(tokens); i++ {
		tok := tokens[i]
		if !tok.quoted && strings.HasPrefix(tok.val, "\\") {
			switch strings.ToLower(tok.val) {
			case "\\l":
				if i+1 < len(tokens) {
					i++
					if anchorTarget == "" {
						anchorTarget = tokens[i].val
					}
				}
			case "\\o", "\\t", "\\*", "\\#", "\\@":
				if i+1 < len(tokens) {
					i++
				}
			case "\\m", "\\n", "\\h":
				// Flag switches take no argument.
			}
			continue
		}
		if urlTarget == "" {
			urlTarget = tok.val
		}
	}
	href = combineHyperlinkTarget(urlTarget, anchorTarget)
	if href == "" {
		return "", false
	}
	return href, true
}

func combineHyperlinkTarget(urlTarget, anchorTarget string) string {
	urlTarget = strings.TrimSpace(urlTarget)
	anchorTarget = strings.TrimSpace(anchorTarget)
	if urlTarget != "" && anchorTarget != "" {
		cleanAnchor := strings.TrimPrefix(anchorTarget, "#")
		if cleanAnchor == "" {
			return urlTarget
		}
		if strings.HasSuffix(urlTarget, "#") {
			return urlTarget + cleanAnchor
		}
		if !strings.Contains(urlTarget, "#") {
			return urlTarget + "#" + cleanAnchor
		}
		return urlTarget
	}
	if urlTarget != "" {
		return urlTarget
	}
	if anchorTarget != "" {
		cleanAnchor := strings.TrimPrefix(anchorTarget, "#")
		if cleanAnchor == "" {
			return "#"
		}
		return "#" + cleanAnchor
	}
	return ""
}

func normalizeImportedLinkHref(raw string) string {
	s := strings.TrimSpace(raw)
	if s == "" {
		return ""
	}
	lower := strings.ToLower(s)
	switch {
	case strings.HasPrefix(lower, "https://"):
		s = "https://" + s[len("https://"):]
	case strings.HasPrefix(lower, "http://"):
		s = "http://" + s[len("http://"):]
	case strings.HasPrefix(lower, "mailto:"):
		s = "mailto:" + s[len("mailto:"):]
	case strings.HasPrefix(lower, "www."):
		s = "https://www." + s[len("www."):]
	}
	if strings.HasPrefix(s, "http://") || strings.HasPrefix(s, "https://") {
		schemeEnd := strings.Index(s, "://") + 3
		rest := s[schemeEnd:]
		if sep := strings.IndexAny(rest, "/?#"); sep >= 0 {
			host := rest[:sep]
			tail := strings.ReplaceAll(rest[sep:], " ", "%20")
			s = s[:schemeEnd] + host + tail
		}
	}
	return s
}

func (p *docxParser) buildMarksFromRunProps(rp RunProps, linkHref string) []any {
	var marks []any
	isCode := rp.Code != nil && *rp.Code
	if isCode {
		marks = append(marks, map[string]any{"type": "code"})
	}
	if rp.Bold != nil && *rp.Bold {
		marks = append(marks, map[string]any{"type": "bold"})
	}
	if rp.Italic != nil && *rp.Italic {
		marks = append(marks, map[string]any{"type": "italic"})
	}
	if rp.Underline != nil && *rp.Underline {
		marks = append(marks, map[string]any{"type": "underline"})
	}
	if rp.Strike != nil && *rp.Strike {
		marks = append(marks, map[string]any{"type": "strike"})
	}
	if rp.HighlightHex != "" && !(isCode && strings.EqualFold(rp.HighlightHex, "#F3F4F6")) {
		marks = append(marks, map[string]any{
			"type":  "highlight",
			"attrs": map[string]any{"color": rp.HighlightHex},
		})
	}
	tsAttrs := map[string]any{}
	if rp.ColorHex != "" && !isCode {
		isDefaultColor := (p.styles.DefaultColorHex != "" && strings.EqualFold(rp.ColorHex, p.styles.DefaultColorHex)) ||
			(p.styles.EffectiveDefaultColorHex != "" && strings.EqualFold(rp.ColorHex, p.styles.EffectiveDefaultColorHex))
		if !isDefaultColor {
			tsAttrs["color"] = rp.ColorHex
		}
	}
	if rp.FontSizeHalfPts > 0 && !isCode {
		isDefaultSize := rp.FontSizeHalfPts == p.styles.DefaultFontHP ||
			(p.styles.EffectiveDefaultFontHP > 0 && rp.FontSizeHalfPts == p.styles.EffectiveDefaultFontHP)
		if !isDefaultSize {
			px := halfPointsToPx(rp.FontSizeHalfPts)
			if px >= 10 && px <= 72 {
				tsAttrs["fontSize"] = float64(px)
			}
		}
	}
	if len(tsAttrs) > 0 {
		marks = append(marks, map[string]any{
			"type":  "textStyle",
			"attrs": tsAttrs,
		})
	}
	if linkHref != "" {
		marks = append(marks, map[string]any{
			"type":  "link",
			"attrs": map[string]any{"href": linkHref},
		})
	}
	return marks
}

// --- Drawings, Textboxes & Embedded Media ---

func (p *docxParser) parseDrawingNode(drawing *xmlNode) (imgBlocks []any, boxBlocks []any) {
	// Check for embedded text box (<w:txbxContent>).
	if txbx := findDescendant(drawing, "txbxContent"); txbx != nil {
		p.warnOnce(transfer.ImportWarningTextBoxFlattened, "Word text box content was flattened into document flow", "word/document.xml")
		boxBlocks = append(boxBlocks, p.parseContainerNodes(txbx.Children)...)
	}

	if hasDescendant(drawing, "textpath") {
		p.warnOnce(transfer.ImportWarningTextBoxFlattened, "WordArt decorative text was flattened or ignored", "word/document.xml")
	}

	blip := findDescendant(drawing, "blip")
	if blip == nil {
		return imgBlocks, boxBlocks
	}

	alt := ""
	if docPr := findDescendant(drawing, "docPr"); docPr != nil {
		alt = strings.TrimSpace(docPr.attr("descr"))
	}

	var widthPx, heightPx int
	if ext := findDescendant(drawing, "extent"); ext != nil {
		if cx, err := strconv.ParseInt(ext.attr("cx"), 10, 64); err == nil && cx > 0 {
			w := int(cx / emusPerPixel)
			if w >= 1 && w <= 2000 {
				widthPx = w
			}
		}
		if cy, err := strconv.ParseInt(ext.attr("cy"), 10, 64); err == nil && cy > 0 {
			h := int(cy / emusPerPixel)
			if h >= 1 && h <= 2000 {
				heightPx = h
			}
		}
	}

	rEmbed := blip.attr("embed")
	if rEmbed == "" {
		p.warnOnce(transfer.ImportWarningImageUnavailable, "linked external Word drawing image without embedded bytes is unavailable", "word/document.xml")
		imgBlocks = append(imgBlocks, p.unavailableImageParagraph(alt))
		return imgBlocks, boxBlocks
	}

	rel, ok := p.rels[rEmbed]
	if !ok || rel.Target == "" {
		p.warnOnce(transfer.ImportWarningImageUnavailable, fmt.Sprintf("missing relationship %q for embedded image", rEmbed), "word/_rels/document.xml.rels")
		imgBlocks = append(imgBlocks, p.unavailableImageParagraph(alt))
		return imgBlocks, boxBlocks
	}

	mediaPath := resolveWordRelPath(rel.Target)
	rawBytes, ok := lookupZipEntry(p.entries, mediaPath)
	if !ok || len(rawBytes) == 0 {
		p.warnOnce(transfer.ImportWarningImageUnavailable, fmt.Sprintf("missing embedded media %q", mediaPath), mediaPath)
		imgBlocks = append(imgBlocks, p.unavailableImageParagraph(alt))
		return imgBlocks, boxBlocks
	}

	mediaType, supported := transfer.SniffImportImageMediaType(rawBytes, mediaPath)
	if !supported {
		p.warnOnce(transfer.ImportWarningImageUnavailable, fmt.Sprintf("unsupported embedded media format in %q", mediaPath), mediaPath)
		imgBlocks = append(imgBlocks, p.unavailableImageParagraph(alt))
		return imgBlocks, boxBlocks
	}

	placeholderID := p.recordEmbeddedImage(mediaPath, alt, mediaType, rawBytes)
	attrs := map[string]any{"assetId": placeholderID}
	if alt != "" {
		attrs["altText"] = alt
	}
	// Restore adaptive / proportional image sizing instead of always materializing both width and height.
	emitW, emitH := widthPx, heightPx
	if emitW > 0 && emitH > 0 {
		if cfg, _, err := image.DecodeConfig(bytes.NewReader(rawBytes)); err == nil && cfg.Width > 0 && cfg.Height > 0 {
			const maxImgWidthPx = int(maxContentWidthEMU / emusPerPixel)
			clampedW, clampedH := cfg.Width, cfg.Height
			if clampedW > maxImgWidthPx {
				clampedH = max(1, cfg.Height*maxImgWidthPx/cfg.Width)
				clampedW = maxImgWidthPx
			}
			if absInt(emitW-clampedW) <= 2 && absInt(emitH-clampedH) <= 2 {
				emitW, emitH = 0, 0
			} else {
				expectedH := int(math.Round(float64(emitW) * float64(cfg.Height) / float64(cfg.Width)))
				if absInt(emitH-expectedH) <= 2 {
					emitH = 0
				}
			}
		}
	}
	if emitW > 0 {
		attrs["width"] = float64(emitW)
	}
	if emitH > 0 {
		attrs["height"] = float64(emitH)
	}
	imgBlocks = append(imgBlocks, map[string]any{
		"type":  "image",
		"id":    p.ids.NextBlockID(),
		"attrs": attrs,
	})
	return imgBlocks, boxBlocks
}

func (p *docxParser) recordEmbeddedImage(mediaPath, alt, mediaType string, data []byte) string {
	placeholderID := transfer.DeterministicPlaceholderAssetID(transfer.ImportImageKindEmbedded, mediaPath)
	if _, exists := p.seenImgByKey[placeholderID]; exists {
		return placeholderID
	}
	if len(p.doc.Images) >= transfer.MaxImportImages {
		return placeholderID
	}
	sz := len(data)
	ref := transfer.ImportImageRef{
		Kind:               transfer.ImportImageKindEmbedded,
		SourceRef:          mediaPath,
		AltText:            strings.TrimSpace(alt),
		MediaType:          mediaType,
		ByteSize:           &sz,
		PlaceholderAssetID: placeholderID,
	}
	p.seenImgByKey[placeholderID] = len(p.doc.Images)
	p.doc.Images = append(p.doc.Images, ref)
	p.doc.ImageBytes[placeholderID] = data
	return placeholderID
}

func (p *docxParser) unavailableImageParagraph(alt string) map[string]any {
	label := strings.TrimSpace(alt)
	if label == "" {
		label = "图片不可用"
	} else {
		label = "图片不可用: " + label
	}
	return map[string]any{
		"type":    "paragraph",
		"id":      p.ids.NextBlockID(),
		"content": []any{map[string]any{"type": "text", "text": "[" + label + "]"}},
	}
}

func resolveWordRelPath(target string) string {
	clean := strings.TrimPrefix(strings.ReplaceAll(target, "\\", "/"), "/")
	if strings.HasPrefix(clean, "word/") {
		return path.Clean(clean)
	}
	return path.Clean("word/" + clean)
}

// --- Tables (including Callout/CodeBlock reconstruction & gridSpan/vMerge) ---

func (p *docxParser) parseTableNode(tbl *xmlNode) map[string]any {
	// Detect 1x1 callout or codeBlock tables written by docx/writer.go.
	if special := p.tryParseSpecialSingleCellTable(tbl); special != nil {
		return special
	}

	tblAttrs := map[string]any{}
	tblStyleID := ""
	isFixedLayout := false
	tblWTwips := 0
	if tblPr := tbl.child("tblPr"); tblPr != nil {
		if ts := tblPr.child("tblStyle"); ts != nil {
			tblStyleID = strings.TrimSpace(ts.attr("val"))
		}
		if tl := tblPr.child("tblLayout"); tl != nil && strings.EqualFold(strings.TrimSpace(tl.attr("type")), "fixed") {
			isFixedLayout = true
		}
		if tw := tblPr.child("tblW"); tw != nil {
			twType := strings.ToLower(strings.TrimSpace(tw.attr("type")))
			if twType == "" || twType == "dxa" {
				if v, err := strconv.Atoi(tw.attr("w")); err == nil && v > 0 {
					tblWTwips = v
				}
			}
		}
		if bdrs := tblPr.child("tblBorders"); bdrs != nil {
			if top := bdrs.child("top"); top != nil {
				bs := borderStyleFromOOXML(top.attr("val"))
				bw := 0
				if bsNonNone(top.attr("val")) {
					bw = borderEighthPointsToPx(top.attr("sz"))
				}
				bc := normalizeHexColor(top.attr("color"))
				isDocFabricDefaultBorder := tblStyleID == "DocFabricTable" &&
					bs == "solid" && bw == 1 && strings.EqualFold(bc, "#CBD5E1")
				if !isDocFabricDefaultBorder {
					if bs != "" {
						tblAttrs["borderStyle"] = bs
					}
					if bw > 0 {
						tblAttrs["borderWidth"] = float64(bw)
					}
					if bc != "" {
						tblAttrs["borderColor"] = bc
					}
				}
			}
		}
	}

	var gridColsPx []int
	var gridColsTwips []int
	if tblGrid := tbl.child("tblGrid"); tblGrid != nil {
		for _, gc := range tblGrid.children("gridCol") {
			px := 0
			if tw, err := strconv.Atoi(gc.attr("w")); err == nil && tw > 0 {
				gridColsTwips = append(gridColsTwips, tw)
				px = tw / 15
				if px < 1 {
					px = 1
				}
				if px > 2000 {
					px = 2000
				}
			} else {
				gridColsTwips = append(gridColsTwips, 0)
			}
			gridColsPx = append(gridColsPx, px)
		}
	}
	hasCustomColWidths := isFixedLayout
	if !hasCustomColWidths && len(gridColsTwips) > 0 {
		minTw, maxTw, totalTw := 0, 0, 0
		validAll := true
		for i, tw := range gridColsTwips {
			if tw <= 0 {
				validAll = false
				break
			}
			if i == 0 || tw < minTw {
				minTw = tw
			}
			if i == 0 || tw > maxTw {
				maxTw = tw
			}
			totalTw += tw
		}
		if validAll {
			if len(gridColsTwips) > 1 && maxTw-minTw > 30 {
				hasCustomColWidths = true
			} else if totalTw > 0 && totalTw < 8800 && tblWTwips > 0 && absInt(tblWTwips-totalTw) <= 30 {
				hasCustomColWidths = true
			}
		}
	}

	type activeVMerge struct {
		cellMap map[string]any
		rowspan int
	}
	vMerges := make(map[int]*activeVMerge)
	var outRows []any

	for _, tr := range tbl.children("tr") {
		isHeaderRow := false
		if trPr := tr.child("trPr"); trPr != nil && trPr.child("tblHeader") != nil {
			isHeaderRow = true
		}

		var outCells []any
		colIdx := 0

		for _, tc := range tr.children("tc") {
			tcPr := tc.child("tcPr")
			colspan := 1
			vMergeState := "" // "", "restart", "continue"
			var tcFill string
			var tcBorderStyle, tcBorderColor string
			var tcBorderWidth int

			if tcPr != nil {
				if gs := tcPr.child("gridSpan"); gs != nil {
					if v, err := strconv.Atoi(gs.attr("val")); err == nil && v >= 1 && v <= 1000 {
						colspan = v
					}
				}
				if vm := tcPr.child("vMerge"); vm != nil {
					val := strings.ToLower(strings.TrimSpace(vm.attr("val")))
					if val == "restart" {
						vMergeState = "restart"
					} else {
						vMergeState = "continue"
					}
				}
				if shd := tcPr.child("shd"); shd != nil {
					if fill := normalizeHexColor(shd.attr("fill")); fill != "" && fill != "#FFFFFF" {
						tcFill = fill
					}
				}
				if tcBdr := tcPr.child("tcBorders"); tcBdr != nil {
					if top := tcBdr.child("top"); top != nil {
						tcBorderStyle = borderStyleFromOOXML(top.attr("val"))
						if bsNonNone(top.attr("val")) {
							tcBorderWidth = borderEighthPointsToPx(top.attr("sz"))
						}
						tcBorderColor = normalizeHexColor(top.attr("color"))
					}
				}
			}

			if vMergeState == "continue" {
				if active, ok := vMerges[colIdx]; ok && active != nil {
					active.rowspan++
					attrs, _ := active.cellMap["attrs"].(map[string]any)
					if attrs == nil {
						attrs = map[string]any{}
						active.cellMap["attrs"] = attrs
					}
					attrs["rowspan"] = float64(active.rowspan)
				}
				colIdx += colspan
				continue
			}

			cellBlocks := p.parseContainerNodes(tc.Children)
			if len(cellBlocks) == 0 {
				cellBlocks = []any{
					map[string]any{
						"type":    "paragraph",
						"id":      p.ids.NextBlockID(),
						"content": []any{},
					},
				}
			}

			cellType := "tableCell"
			if isHeaderRow {
				cellType = "tableHeader"
			}
			cellAttrs := map[string]any{}
			if colspan > 1 {
				cellAttrs["colspan"] = float64(colspan)
			}
			isDocFabricDefaultHeaderFill := tblStyleID == "DocFabricTable" &&
				cellType == "tableHeader" && strings.EqualFold(tcFill, "#F1F5F9")
			if tcFill != "" && !isDocFabricDefaultHeaderFill {
				cellAttrs["backgroundColor"] = tcFill
			}
			if tcBorderStyle != "" {
				cellAttrs["borderStyle"] = tcBorderStyle
			}
			if tcBorderWidth > 0 {
				cellAttrs["borderWidth"] = float64(tcBorderWidth)
			}
			if tcBorderColor != "" {
				cellAttrs["borderColor"] = tcBorderColor
			}
			if hasCustomColWidths && colIdx+colspan <= len(gridColsPx) && colspan > 0 {
				widths := make([]any, 0, colspan)
				validWidths := true
				for k := 0; k < colspan; k++ {
					w := gridColsPx[colIdx+k]
					if w < 1 || w > 2000 {
						validWidths = false
						break
					}
					widths = append(widths, float64(w))
				}
				if validWidths && len(widths) == colspan {
					cellAttrs["colwidth"] = widths
				}
			}

			cellMap := map[string]any{
				"type":    cellType,
				"id":      p.ids.NextBlockID(),
				"content": cellBlocks,
			}
			if len(cellAttrs) > 0 {
				cellMap["attrs"] = cellAttrs
			}

			if vMergeState == "restart" {
				vMerges[colIdx] = &activeVMerge{cellMap: cellMap, rowspan: 1}
			} else {
				delete(vMerges, colIdx)
			}

			outCells = append(outCells, cellMap)
			colIdx += colspan
		}

		if len(outCells) == 0 {
			continue
		}
		outRows = append(outRows, map[string]any{
			"type":    "tableRow",
			"id":      p.ids.NextBlockID(),
			"content": outCells,
		})
	}

	if len(outRows) == 0 {
		return nil
	}
	tblMap := map[string]any{
		"type":    "table",
		"id":      p.ids.NextBlockID(),
		"content": outRows,
	}
	if len(tblAttrs) > 0 {
		tblMap["attrs"] = tblAttrs
	}
	return tblMap
}

func (p *docxParser) tryParseSpecialSingleCellTable(tbl *xmlNode) map[string]any {
	rows := tbl.children("tr")
	if len(rows) != 1 {
		return nil
	}
	cells := rows[0].children("tc")
	if len(cells) != 1 {
		return nil
	}
	cell := cells[0]
	tcPr := cell.child("tcPr")
	fill := ""
	if tcPr != nil {
		if shd := tcPr.child("shd"); shd != nil {
			fill = strings.ToUpper(strings.TrimSpace(shd.attr("fill")))
		}
	}

	// 1. Callout table written by writer.go
	if tblPr := tbl.child("tblPr"); tblPr != nil {
		if bdrs := tblPr.child("tblBorders"); bdrs != nil {
			left := bdrs.child("left")
			top := bdrs.child("top")
			if left != nil && top != nil && top.attr("val") == "none" {
				accent := strings.ToUpper(left.attr("color"))
				kind := ""
				switch {
				case accent == "3B82F6" || fill == "EFF6FF":
					kind = "info"
				case accent == "10B981" || fill == "ECFDF5":
					kind = "tip"
				case accent == "F59E0B" || fill == "FFFBEB":
					kind = "warning"
				case accent == "EF4444" || fill == "FEF2F2":
					kind = "danger"
				}
				if kind != "" {
					inner := p.parseContainerNodes(cell.Children)
					// Strip the leading label paragraph emitted by writer.go (including localized & legacy titles).
					if len(inner) > 1 {
						if fp, ok := inner[0].(map[string]any); ok && fp["type"] == "paragraph" {
							inls, _ := fp["content"].([]any)
							txt := strings.TrimSpace(plainTextFromKDocInlines(inls))
							if transfer.IsKnownCalloutLabel(txt) {
								inner = inner[1:]
							}
						}
					}
					if len(inner) == 0 {
						inner = []any{
							map[string]any{"type": "paragraph", "id": p.ids.NextBlockID(), "content": []any{}},
						}
					}
					return map[string]any{
						"type":    "callout",
						"id":      p.ids.NextBlockID(),
						"attrs":   map[string]any{"kind": kind},
						"content": inner,
					}
				}
			}
		}
	}

	// 2. CodeBlock single-cell table written by writer.go (fill F8FAFC, all paragraphs monospace).
	if fill == "F8FAFC" {
		paras := cell.children("p")
		isCodeTable := len(paras) > 0 && allParagraphsMonospace(paras)
		if !isCodeTable && len(paras) > 0 && p.rtOpts != nil && p.rtOpts.RelaxedCodeBlockDetection {
			isCodeTable = isRelaxedCodeBlockTable(tbl, paras)
		}
		if isCodeTable {
			var lines []string
			lang := ""
			title := ""
			for idx, para := range paras {
				txt, headerTitle, headerLang, isHeader := extractCodeTableParagraph(para)
				if idx == 0 && isHeader && len(paras) > 1 {
					if headerTitle != "" {
						title = headerTitle
					}
					if headerLang != "" && transfer.IsValidKDocCodeLanguage(headerLang) {
						lang = headerLang
					}
					if title != "" || lang != "" {
						continue
					}
				}
				lines = append(lines, txt)
			}
			joined := strings.Join(lines, "\n")
			if strings.EqualFold(lang, "mermaid") && title == "" {
				return map[string]any{
					"type": "mermaidBlock",
					"id":   p.ids.NextBlockID(),
					"attrs": map[string]any{
						"code": joined,
					},
				}
			}
			attrs := map[string]any{}
			if transfer.IsValidKDocCodeLanguage(lang) {
				attrs["language"] = lang
			}
			if title != "" {
				runes := []rune(title)
				if len(runes) > 200 {
					title = string(runes[:200])
				}
				attrs["title"] = title
			}
			content := []any{}
			if joined != "" {
				content = append(content, map[string]any{"type": "text", "text": joined})
			}
			return map[string]any{
				"type":    "codeBlock",
				"id":      p.ids.NextBlockID(),
				"attrs":   attrs,
				"content": content,
			}
		}
	}

	return nil
}

func allParagraphsMonospace(paras []*xmlNode) bool {
	sawAnyRun := false
	for _, para := range paras {
		for _, r := range para.children("r") {
			sawAnyRun = true
			rPr := r.child("rPr")
			if rPr == nil {
				return false
			}
			rf := rPr.child("rFonts")
			if rf == nil || !isMonospaceFont(rf.attr("ascii")) {
				return false
			}
		}
	}
	return sawAnyRun
}

var (
	multiLevelNumPrefixRe = regexp.MustCompile(`^(\d+(?:\.\d+)+\.?)\s+(.*)$`)
	singleDottedNumPrefRe = regexp.MustCompile(`^(\d+\.)\s+(.*)$`)
	singleBareNumPrefixRe = regexp.MustCompile(`^(\d+)\s+(.*)$`)
)

// StripHeadingNumberPrefix reversibly strips an auto-generated numbering prefix
// from heading text while avoiding false positives such as "2026 Roadmap".
func StripHeadingNumberPrefix(text string, level int, expectedH1 int) (prefix, rest string, stripped bool) {
	if m := multiLevelNumPrefixRe.FindStringSubmatch(text); len(m) == 3 {
		return m[1] + " ", m[2], true
	}
	if m := singleDottedNumPrefRe.FindStringSubmatch(text); len(m) == 3 {
		numStr := strings.TrimSuffix(m[1], ".")
		if n, err := strconv.Atoi(numStr); err == nil {
			if (expectedH1 > 0 && n == expectedH1) || (level == 1 && n >= 1 && n <= 99) {
				return m[1] + " ", m[2], true
			}
		}
	}
	if expectedH1 > 0 {
		if m := singleBareNumPrefixRe.FindStringSubmatch(text); len(m) == 3 {
			if n, err := strconv.Atoi(m[1]); err == nil && n == expectedH1 {
				return m[1] + " ", m[2], true
			}
		}
	}
	return "", text, false
}

func stripLeadingDFHeadingNumRun(nodes []*xmlNode) ([]*xmlNode, string) {
	var label strings.Builder
	idx := 0
	found := false
	for idx < len(nodes) {
		ch := nodes[idx]
		if ch.Local == "pPr" || ch.Local == "bookmarkStart" || ch.Local == "bookmarkEnd" {
			idx++
			continue
		}
		if ch.Local == "r" {
			if rPr := ch.child("rPr"); rPr != nil {
				if rs := rPr.child("rStyle"); rs != nil && rs.attr("val") == "DFHeadingNum" {
					for _, t := range ch.children("t") {
						label.WriteString(t.Text)
					}
					found = true
					idx++
					continue
				}
			}
		}
		break
	}
	if !found {
		return nodes, ""
	}
	out := make([]*xmlNode, 0, len(nodes))
	for _, ch := range nodes {
		if ch.Local == "r" {
			if rPr := ch.child("rPr"); rPr != nil {
				if rs := rPr.child("rStyle"); rs != nil && rs.attr("val") == "DFHeadingNum" {
					continue
				}
			}
		}
		out = append(out, ch)
	}
	return out, strings.TrimSpace(label.String())
}

func (p *docxParser) recordAndDetectHeadingStart(level int, label string) int {
	lvl := transfer.NormalizeHeadingLevel(level)
	idx := lvl - 1
	clean := strings.TrimRight(strings.TrimSpace(label), ".")
	parts := strings.Split(clean, ".")
	lastNum, err := strconv.Atoi(parts[len(parts)-1])
	expected := p.headingCounters[idx] + 1
	start := 0
	if err == nil && lastNum >= 1 {
		if lastNum != expected {
			start = lastNum
		}
		p.headingCounters[idx] = lastNum
		if lvl == 1 {
			p.expectedH1 = lastNum
		}
	} else {
		p.headingCounters[idx] = expected
		if lvl == 1 {
			p.expectedH1 = expected
		}
	}
	for i := idx + 1; i < 6; i++ {
		p.headingCounters[i] = 0
	}
	return start
}

func trimLeadingRunesFromInlines(inlines []any, count int) []any {
	if count <= 0 || len(inlines) == 0 {
		return inlines
	}
	rem := count
	out := make([]any, 0, len(inlines))
	for _, raw := range inlines {
		if rem <= 0 {
			out = append(out, raw)
			continue
		}
		m, ok := raw.(map[string]any)
		if !ok || m["type"] != "text" {
			rem = 0
			out = append(out, raw)
			continue
		}
		txt, _ := m["text"].(string)
		runes := []rune(txt)
		if len(runes) <= rem {
			rem -= len(runes)
			continue
		}
		cloned := make(map[string]any, len(m))
		for k, v := range m {
			cloned[k] = v
		}
		cloned["text"] = string(runes[rem:])
		rem = 0
		out = append(out, cloned)
	}
	return coalesceTextInlines(out)
}

func isRunMonospaceAny(r *xmlNode) bool {
	rPr := r.child("rPr")
	if rPr == nil {
		return false
	}
	rf := rPr.child("rFonts")
	if rf == nil {
		return false
	}
	for _, attr := range []string{"ascii", "hAnsi", "eastAsia", "cs"} {
		if isMonospaceFont(rf.attr(attr)) {
			return true
		}
	}
	return false
}

func isRelaxedCodeBlockTable(tbl *xmlNode, paras []*xmlNode) bool {
	tblPr := tbl.child("tblPr")
	if tblPr != nil {
		if ts := tblPr.child("tblStyle"); ts != nil && strings.EqualFold(strings.TrimSpace(ts.attr("val")), "DocFabricTable") {
			return false
		}
		if bdrs := tblPr.child("tblBorders"); bdrs != nil {
			if left := bdrs.child("left"); left != nil && strings.EqualFold(strings.TrimSpace(left.attr("color")), "64748B") {
				return false
			}
			// Exact DocFabric codeBlock border fingerprint allows CJK/non-mono runs safely.
			if isCodeBlockBorderMatch(bdrs) {
				return true
			}
		}
	}
	for _, para := range paras {
		for _, r := range para.children("r") {
			if isRunMonospaceAny(r) {
				return true
			}
		}
	}
	return false
}

func isCodeBlockBorderMatch(bdrs *xmlNode) bool {
	for _, side := range []string{"top", "left", "bottom", "right"} {
		el := bdrs.child(side)
		if el == nil {
			return false
		}
		if !strings.EqualFold(strings.TrimSpace(el.attr("val")), "single") ||
			!strings.EqualFold(strings.TrimSpace(el.attr("color")), "E2E8F0") ||
			strings.TrimSpace(el.attr("sz")) != "4" {
			return false
		}
	}
	return true
}

func extractCodeTableParagraph(para *xmlNode) (text string, headerTitle string, headerLang string, isHeader bool) {
	var all, titleBuf, langBuf strings.Builder
	for _, r := range para.children("r") {
		var rText strings.Builder
		for _, t := range r.children("t") {
			rText.WriteString(t.Text)
		}
		seg := rText.String()
		all.WriteString(seg)
		if rPr := r.child("rPr"); rPr != nil && rPr.child("b") != nil {
			if c := rPr.child("color"); c != nil {
				if strings.EqualFold(c.attr("val"), "64748B") {
					isHeader = true
					langBuf.WriteString(seg)
				} else if strings.EqualFold(c.attr("val"), "334155") {
					isHeader = true
					titleBuf.WriteString(seg)
				}
			}
		}
	}
	return all.String(), strings.TrimSpace(titleBuf.String()), strings.TrimSpace(langBuf.String()), isHeader
}

// --- OMML (<m:oMath>) -> LaTeX/text extractor ---

func (p *docxParser) extractOMML(omath *xmlNode) string {
	degraded := false
	res := strings.TrimSpace(ommlNodeToLatex(omath, &degraded))
	if degraded {
		p.warnOnce(transfer.ImportWarningMathDegraded, "complex Word OMML formula was simplified to readable math text", "word/document.xml")
	}
	return res
}

func ommlNodeToLatex(n *xmlNode, degraded *bool) string {
	if n == nil {
		return ""
	}
	switch n.Local {
	case "oMath", "oMathPara", "e", "num", "den", "sub", "sup", "deg", "lim":
		var b strings.Builder
		for _, ch := range n.Children {
			b.WriteString(ommlNodeToLatex(ch, degraded))
		}
		return b.String()
	case "r":
		var b strings.Builder
		for _, t := range n.children("t") {
			b.WriteString(t.Text)
		}
		return b.String()
	case "f":
		num := ommlNodeToLatex(n.child("num"), degraded)
		den := ommlNodeToLatex(n.child("den"), degraded)
		return `\frac{` + num + `}{` + den + `}`
	case "rad":
		base := ommlNodeToLatex(n.child("e"), degraded)
		deg := strings.TrimSpace(ommlNodeToLatex(n.child("deg"), degraded))
		if deg != "" {
			return `\sqrt[` + deg + `]{` + base + `}`
		}
		return `\sqrt{` + base + `}`
	case "sSup":
		base := ommlNodeToLatex(n.child("e"), degraded)
		sup := ommlNodeToLatex(n.child("sup"), degraded)
		return base + `^{` + sup + `}`
	case "sSub":
		base := ommlNodeToLatex(n.child("e"), degraded)
		sub := ommlNodeToLatex(n.child("sub"), degraded)
		return base + `_{` + sub + `}`
	case "sSubSup":
		base := ommlNodeToLatex(n.child("e"), degraded)
		sub := ommlNodeToLatex(n.child("sub"), degraded)
		sup := ommlNodeToLatex(n.child("sup"), degraded)
		return base + `_{` + sub + `}^{` + sup + `}`
	case "nary":
		chr := "∑"
		if pr := n.child("naryPr"); pr != nil {
			if c := pr.child("chr"); c != nil && c.attr("val") != "" {
				chr = c.attr("val")
			}
		}
		op := chr
		switch chr {
		case "∑":
			op = `\sum`
		case "∏":
			op = `\prod`
		case "∫":
			op = `\int`
		case "∬":
			op = `\iint`
		case "∮":
			op = `\oint`
		}
		sub := strings.TrimSpace(ommlNodeToLatex(n.child("sub"), degraded))
		sup := strings.TrimSpace(ommlNodeToLatex(n.child("sup"), degraded))
		body := ommlNodeToLatex(n.child("e"), degraded)
		out := op
		if sub != "" {
			out += `_{` + sub + `}`
		}
		if sup != "" {
			out += `^{` + sup + `}`
		}
		if body != "" {
			out += " " + body
		}
		return out
	case "d":
		beg := "("
		end := ")"
		if pr := n.child("dPr"); pr != nil {
			if b := pr.child("begChr"); b != nil {
				beg = b.attr("val")
			}
			if e := pr.child("endChr"); e != nil {
				end = e.attr("val")
			}
		}
		if beg == "" {
			beg = "."
		}
		if end == "" {
			end = "."
		}
		body := ommlNodeToLatex(n.child("e"), degraded)
		return `\left` + beg + " " + body + ` \right` + end
	case "limLow":
		base := ommlNodeToLatex(n.child("e"), degraded)
		lim := ommlNodeToLatex(n.child("lim"), degraded)
		return base + `_{` + lim + `}`
	case "acc":
		base := ommlNodeToLatex(n.child("e"), degraded)
		return base
	case "m", "eqArr", "box", "func":
		// Complex structures: flatten readable text and flag math_degraded.
		*degraded = true
		var b strings.Builder
		for _, ch := range n.Children {
			part := ommlNodeToLatex(ch, degraded)
			if part != "" {
				if b.Len() > 0 {
					b.WriteByte(' ')
				}
				b.WriteString(part)
			}
		}
		return b.String()
	case "rPr", "fPr", "radPr", "sSupPr", "sSubPr", "sSubSupPr", "naryPr", "dPr", "accPr", "ctrlPr":
		return ""
	default:
		if strings.HasSuffix(n.Local, "Pr") {
			return ""
		}
		var b strings.Builder
		for _, ch := range n.Children {
			b.WriteString(ommlNodeToLatex(ch, degraded))
		}
		return b.String()
	}
}

// --- Generic Helpers ---

func makeKDocText(txt string, marks []any) map[string]any {
	node := map[string]any{
		"type": "text",
		"text": txt,
	}
	if len(marks) > 0 {
		node["marks"] = marks
	}
	return node
}

func absInt(v int) int {
	if v < 0 {
		return -v
	}
	return v
}

func canonicalMarksKey(marks []any) string {
	if len(marks) == 0 {
		return ""
	}
	parts := make([]string, 0, len(marks))
	for _, m := range marks {
		mm, ok := m.(map[string]any)
		if !ok {
			raw, _ := json.Marshal(m)
			parts = append(parts, string(raw))
			continue
		}
		typ, _ := mm["type"].(string)
		raw, _ := json.Marshal(mm)
		parts = append(parts, typ+":"+string(raw))
	}
	sort.Strings(parts)
	return strings.Join(parts, "|")
}

// coalesceTextInlines drops empty text runs and merges adjacent text runs
// carrying identical canonical marks so Word/WPS split <w:r> nodes do not
// produce noisy diffs.
func coalesceTextInlines(inlines []any) []any {
	if len(inlines) == 0 {
		return inlines
	}
	out := make([]any, 0, len(inlines))
	prevKey := ""
	prevIsText := false
	for _, item := range inlines {
		m, ok := item.(map[string]any)
		if !ok || m["type"] != "text" {
			out = append(out, item)
			prevIsText = false
			prevKey = ""
			continue
		}
		txt, _ := m["text"].(string)
		if txt == "" {
			continue
		}
		marks, _ := m["marks"].([]any)
		key := canonicalMarksKey(marks)
		if prevIsText && key == prevKey {
			prevMap := out[len(out)-1].(map[string]any)
			prevTxt, _ := prevMap["text"].(string)
			prevMap["text"] = prevTxt + txt
			continue
		}
		cloned := make(map[string]any, len(m))
		for k, v := range m {
			cloned[k] = v
		}
		out = append(out, cloned)
		prevIsText = true
		prevKey = key
	}
	return out
}

func plainTextFromKDocInlines(inlines []any) string {
	var b strings.Builder
	for _, item := range inlines {
		m, ok := item.(map[string]any)
		if !ok {
			continue
		}
		switch m["type"] {
		case "text":
			t, _ := m["text"].(string)
			b.WriteString(t)
		case "hardBreak":
			b.WriteByte(' ')
		case "inlineMath":
			if attrs, ok := m["attrs"].(map[string]any); ok {
				l, _ := attrs["latex"].(string)
				b.WriteString(l)
			}
		}
	}
	return b.String()
}

func bsNonNone(val string) bool {
	v := strings.ToLower(strings.TrimSpace(val))
	return v != "" && v != "none" && v != "nil"
}

func hasDescendant(n *xmlNode, local string) bool {
	return findDescendant(n, local) != nil
}

func findDescendant(n *xmlNode, local string) *xmlNode {
	if n == nil {
		return nil
	}
	for _, ch := range n.Children {
		if ch.Local == local {
			return ch
		}
		if found := findDescendant(ch, local); found != nil {
			return found
		}
	}
	return nil
}
