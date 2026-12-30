// Package notion implements a pure-Go Notion Export (Markdown single-page and ZIP archive)
// importer that emits strictly validated KDoc V1 documents.
package notion

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"regexp"
	"strings"
	"unicode/utf8"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/markdown"
)

var (
	// Matches Notion's trailing 32-hex UUID suffix (optionally preceded by whitespace).
	notionIDSuffixRe = regexp.MustCompile(`(?i)\s+([0-9a-f]{32})$`)
	notionBareIDRe   = regexp.MustCompile(`(?i)^([0-9a-f]{32})$`)
	asideBlockRe     = regexp.MustCompile(`(?is)<aside\b[^>]*>(.*?)</aside>`)
	detailsBlockRe   = regexp.MustCompile(`(?is)<details\b[^>]*>\s*<summary\b[^>]*>(.*?)</summary>(.*?)</details>`)
	subTagRe         = regexp.MustCompile(`(?is)<sub\b[^>]*>(.*?)</sub>`)
	supTagRe         = regexp.MustCompile(`(?is)<sup\b[^>]*>(.*?)</sup>`)
	underlineTagRe   = regexp.MustCompile(`(?is)<u\b[^>]*>(.*?)</u>`)
	markTagRe        = regexp.MustCompile(`(?is)<mark\b[^>]*>(.*?)</mark>`)
	propertyLineRe   = regexp.MustCompile(`^([A-Za-z0-9_\p{Han}][^:\n]{0,40}):\s+(.+)$`)
)

// ParseOptions configures single-page Notion Markdown import.
type ParseOptions struct {
	FileName          string
	EntryPath         string
	PreviousBody      kdoc.Document
	ResolveLocalImage func(rawDest string) (resolvedSourceRef string, data []byte, mediaType string, ok bool)
	DeferLinks        bool
}

// ParsedDocument holds the converted KDoc V1 document and Notion metadata.
type ParsedDocument struct {
	SuggestedTitle     string
	ExplicitTitle      string
	NotionPageID       string
	Properties         map[string]string
	Body               map[string]any
	Images             []transfer.ImportImageRef
	ImageBytes         map[string][]byte
	Warnings           []transfer.ImportWarning
	LinkStats          transfer.ImportLinkStats
	HeadingSlugToBlock map[string]string
	SourceSHA256       string
	ByteSize           int
}

type markSpanReplacement struct {
	token string
	text  string
	mark  string
}

// StripNotionID splits a Notion filename/title stem into its clean title and optional 32-hex ID.
func StripNotionID(raw string) (clean string, pageID string) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return "", ""
	}
	if m := notionIDSuffixRe.FindStringSubmatch(trimmed); len(m) == 2 {
		base := strings.TrimSpace(trimmed[:len(trimmed)-len(m[0])])
		if base != "" {
			return base, strings.ToLower(m[1])
		}
		return strings.ToLower(m[1]), strings.ToLower(m[1])
	}
	if notionBareIDRe.MatchString(trimmed) {
		return strings.ToLower(trimmed), strings.ToLower(trimmed)
	}
	return trimmed, ""
}

// ParseMarkdown converts a single Notion-exported Markdown page into a validated KDoc V1 document.
func ParseMarkdown(raw []byte, opts ParseOptions) (*ParsedDocument, error) {
	if !utf8.Valid(raw) {
		return nil, fmt.Errorf("transfer/notion: input is not valid UTF-8")
	}

	src := strings.ReplaceAll(strings.ReplaceAll(string(raw), "\r\n", "\n"), "\r", "\n")
	src = strings.TrimPrefix(src, "\uFEFF")

	// Extract Notion page properties immediately beneath a leading H1 title.
	src, props, headingPageID := extractNotionHeaderAndProperties(src)

	// Convert Notion HTML blocks into reversible token placeholders so goldmark
	// preserves formatting and emits valid KDoc structures without raw HTML leakage.
	// Protect fenced code blocks before rewriting Notion HTML tags so literal tags inside
	// code examples are preserved verbatim and never emit leftover placeholder tokens.
	src, fencedBlocks := maskFencedCodeBlocks(src)

	detailsBlocks := make(map[string]struct {
		summary string
		body    string
	})
	detailSeq := 0
	src = detailsBlockRe.ReplaceAllStringFunc(src, func(match string) string {
		m := detailsBlockRe.FindStringSubmatch(match)
		if len(m) != 3 {
			return match
		}
		detailSeq++
		tok := fmt.Sprintf("NOTIONDETAILSBLOCK%dTOKEN", detailSeq)
		detailsBlocks[tok] = struct {
			summary string
			body    string
		}{
			summary: strings.TrimSpace(stripSimpleTags(m[1])),
			body:    strings.TrimSpace(m[2]),
		}
		return "\n\n" + tok + "\n\n"
	})

	// Map <aside> callout blocks to GFM alerts so markdown.Parse produces callout nodes.
	src = asideBlockRe.ReplaceAllStringFunc(src, func(match string) string {
		m := asideBlockRe.FindStringSubmatch(match)
		if len(m) != 2 {
			return match
		}
		kind, inner := classifyAside(m[1])
		lines := strings.Split(strings.TrimSpace(inner), "\n")
		var out strings.Builder
		fmt.Fprintf(&out, "\n\n> [!%s]\n", kind)
		for _, line := range lines {
			out.WriteString("> ")
			out.WriteString(line)
			out.WriteByte('\n')
		}
		out.WriteByte('\n')
		return out.String()
	})

	// Protect inline code spans across inline HTML mark rewriting.
	src, inlineCodes := maskInlineCodeSpans(src)

	// Protect inline HTML marks (<sub>, <sup>, <u>, <mark>) across markdown parsing.
	var markReplacements []markSpanReplacement
	markSeq := 0
	replaceInlineTag := func(re *regexp.Regexp, markType string) {
		src = re.ReplaceAllStringFunc(src, func(match string) string {
			m := re.FindStringSubmatch(match)
			if len(m) != 2 {
				return match
			}
			inner := m[1]
			if strings.TrimSpace(inner) == "" {
				return ""
			}
			markSeq++
			tok := fmt.Sprintf("NOTIONMARK%dTOKEN", markSeq)
			markReplacements = append(markReplacements, markSpanReplacement{
				token: tok,
				text:  inner,
				mark:  markType,
			})
			return tok
		})
	}
	replaceInlineTag(subTagRe, "sub")
	replaceInlineTag(supTagRe, "sup")
	replaceInlineTag(underlineTagRe, "underline")
	replaceInlineTag(markTagRe, "highlight")

	src = restoreMaskedTokens(src, inlineCodes)
	src = restoreMaskedTokens(src, fencedBlocks)
	for tok, spec := range detailsBlocks {
		spec.body = restoreMaskedTokens(spec.body, fencedBlocks)
		detailsBlocks[tok] = spec
	}

	mdParsed, err := markdown.Parse([]byte(src), markdown.ParseOptions{
		FileName:          opts.FileName,
		EntryPath:         opts.EntryPath,
		ResolveLocalImage: opts.ResolveLocalImage,
		DeferLinks:        opts.DeferLinks,
	})
	if err != nil {
		return nil, err
	}

	ids := transfer.NewBlockIDAllocatorWithUsed(collectUsedBlockIDs(mdParsed.Body))
	// Expand protected <details> blocks and inline mark tokens back into native KDoc nodes/marks.
	expandDetailsInBody(mdParsed.Body, detailsBlocks, ids)
	if len(markReplacements) > 0 {
		expandInlineMarksInBody(mdParsed.Body, markReplacements)
	}

	transfer.NormalizeKDocNesting(mdParsed.Body, ids)
	transfer.NormalizeKDocArrays(mdParsed.Body)
	if opts.PreviousBody != nil {
		transfer.InheritBlockIDs(opts.PreviousBody, mdParsed.Body)
	}
	// When DeferLinks is true, __pendingLink marks are resolved in Phase 2 before final validation.
	if !opts.DeferLinks {
		if err := transfer.ValidateKDocBody(mdParsed.Body); err != nil {
			return nil, fmt.Errorf("transfer/notion: generated invalid KDoc: %w", err)
		}
	}

	// Derive Notion page ID & clean suggested title from filename if heading lacked one.
	fileStem := opts.FileName
	if idx := strings.LastIndexAny(fileStem, "/\\"); idx >= 0 {
		fileStem = fileStem[idx+1:]
	}
	if dot := strings.LastIndex(fileStem, "."); dot > 0 {
		fileStem = fileStem[:dot]
	}
	cleanFileStem, filePageID := StripNotionID(fileStem)
	pageID := headingPageID
	if pageID == "" {
		pageID = filePageID
	}
	suggested := mdParsed.SuggestedTitle
	if mdParsed.ExplicitTitle == "" && cleanFileStem != "" {
		suggested = transfer.ClampTitle(cleanFileStem, "Untitled Document")
	} else if mdParsed.ExplicitTitle != "" {
		cleanExplicit, expID := StripNotionID(mdParsed.ExplicitTitle)
		if expID != "" && pageID == "" {
			pageID = expID
		}
		suggested = transfer.ClampTitle(cleanExplicit, suggested)
	}

	allWarnings := append([]transfer.ImportWarning(nil), mdParsed.Warnings...)
	sum := sha256.Sum256(raw)

	return &ParsedDocument{
		SuggestedTitle:     suggested,
		ExplicitTitle:      mdParsed.ExplicitTitle,
		NotionPageID:       pageID,
		Properties:         props,
		Body:               mdParsed.Body,
		Images:             mdParsed.Images,
		ImageBytes:         mdParsed.ImageBytes,
		Warnings:           allWarnings,
		LinkStats:          mdParsed.LinkStats,
		HeadingSlugToBlock: mdParsed.HeadingSlugToBlock,
		SourceSHA256:       hex.EncodeToString(sum[:]),
		ByteSize:           len(raw),
	}, nil
}

func extractNotionHeaderAndProperties(src string) (string, map[string]string, string) {
	lines := strings.Split(src, "\n")
	if len(lines) == 0 {
		return src, map[string]string{}, ""
	}
	props := map[string]string{}
	first := strings.TrimSpace(lines[0])
	if !strings.HasPrefix(first, "# ") {
		return src, props, ""
	}
	cleanTitle, pageID := StripNotionID(strings.TrimPrefix(first, "# "))
	lines[0] = "# " + cleanTitle

	idx := 1
	for idx < len(lines) && strings.TrimSpace(lines[idx]) == "" {
		idx++
	}
	propEnd := idx
	for propEnd < len(lines) {
		line := strings.TrimSpace(lines[propEnd])
		if line == "" {
			break
		}
		m := propertyLineRe.FindStringSubmatch(line)
		if len(m) != 3 {
			break
		}
		key := strings.TrimSpace(m[1])
		val := strings.TrimSpace(m[2])
		if strings.HasPrefix(key, "http") || strings.Contains(key, "[") || strings.Contains(key, "`") {
			break
		}
		props[key] = val
		propEnd++
	}
	if len(props) > 0 {
		rebuilt := append([]string{lines[0], ""}, lines[propEnd:]...)
		return strings.Join(rebuilt, "\n"), props, pageID
	}
	return strings.Join(lines, "\n"), props, pageID
}

func classifyAside(inner string) (string, string) {
	trimmed := strings.TrimSpace(inner)
	switch {
	case strings.HasPrefix(trimmed, "💡"):
		return "TIP", strings.TrimSpace(strings.TrimPrefix(trimmed, "💡"))
	case strings.HasPrefix(trimmed, "⚠"):
		rest := strings.TrimPrefix(trimmed, "⚠️")
		rest = strings.TrimPrefix(rest, "⚠")
		return "WARNING", strings.TrimSpace(rest)
	case strings.HasPrefix(trimmed, "🚨"), strings.HasPrefix(trimmed, "❗"), strings.HasPrefix(trimmed, "🛑"):
		for _, p := range []string{"🚨", "❗", "🛑"} {
			trimmed = strings.TrimPrefix(trimmed, p)
		}
		return "CAUTION", strings.TrimSpace(trimmed)
	case strings.HasPrefix(trimmed, "ℹ"):
		rest := strings.TrimPrefix(trimmed, "ℹ️")
		rest = strings.TrimPrefix(rest, "ℹ")
		return "NOTE", strings.TrimSpace(rest)
	default:
		return "NOTE", trimmed
	}
}

func stripSimpleTags(s string) string {
	var b strings.Builder
	inTag := false
	for _, r := range s {
		switch r {
		case '<':
			inTag = true
		case '>':
			inTag = false
		default:
			if !inTag {
				b.WriteRune(r)
			}
		}
	}
	return b.String()
}

func collectUsedBlockIDs(body map[string]any) map[string]bool {
	used := make(map[string]bool)
	var walk func(node any)
	walk = func(node any) {
		switch typed := node.(type) {
		case map[string]any:
			if id, ok := typed["id"].(string); ok && id != "" {
				used[id] = true
			}
			for _, v := range typed {
				walk(v)
			}
		case []any:
			for _, v := range typed {
				walk(v)
			}
		}
	}
	walk(body)
	return used
}

func maskFencedCodeBlocks(src string) (string, map[string]string) {
	saved := make(map[string]string)
	lines := strings.Split(src, "\n")
	var out []string
	var buf []string
	fenceChar := byte(0)
	fenceLen := 0
	seq := 0

	for _, line := range lines {
		trimmed := strings.TrimLeft(line, " \t")
		if fenceChar == 0 {
			if len(trimmed) >= 3 && (trimmed[0] == '`' || trimmed[0] == '~') {
				ch := trimmed[0]
				count := 0
				for count < len(trimmed) && trimmed[count] == ch {
					count++
				}
				if count >= 3 {
					fenceChar = ch
					fenceLen = count
					buf = []string{line}
					continue
				}
			}
			out = append(out, line)
		} else {
			buf = append(buf, line)
			if len(trimmed) >= fenceLen && trimmed[0] == fenceChar {
				count := 0
				for count < len(trimmed) && trimmed[count] == fenceChar {
					count++
				}
				if count >= fenceLen && strings.TrimSpace(trimmed[count:]) == "" {
					seq++
					tok := fmt.Sprintf("\x00NOTIONFENCE%d\x00", seq)
					saved[tok] = strings.Join(buf, "\n")
					out = append(out, tok)
					buf = nil
					fenceChar = 0
					fenceLen = 0
				}
			}
		}
	}
	if len(buf) > 0 {
		seq++
		tok := fmt.Sprintf("\x00NOTIONFENCE%d\x00", seq)
		saved[tok] = strings.Join(buf, "\n")
		out = append(out, tok)
	}
	return strings.Join(out, "\n"), saved
}

func maskInlineCodeSpans(src string) (string, map[string]string) {
	saved := make(map[string]string)
	if !strings.ContainsRune(src, '`') {
		return src, saved
	}
	var out strings.Builder
	seq := 0
	i := 0
	for i < len(src) {
		if src[i] != '`' {
			out.WriteByte(src[i])
			i++
			continue
		}
		tickEnd := i
		for tickEnd < len(src) && src[tickEnd] == '`' {
			tickEnd++
		}
		ticks := src[i:tickEnd]
		closeIdx := -1
		for j := tickEnd; j < len(src); {
			if src[j] != '`' {
				j++
				continue
			}
			end := j
			for end < len(src) && src[end] == '`' {
				end++
			}
			if end-j == len(ticks) {
				closeIdx = end
				break
			}
			j = end
		}
		if closeIdx == -1 {
			out.WriteString(ticks)
			i = tickEnd
			continue
		}
		seq++
		tok := fmt.Sprintf("\x00NOTIONCODE%d\x00", seq)
		saved[tok] = src[i:closeIdx]
		out.WriteString(tok)
		i = closeIdx
	}
	return out.String(), saved
}

func restoreMaskedTokens(src string, saved map[string]string) string {
	for tok, orig := range saved {
		src = strings.ReplaceAll(src, tok, orig)
	}
	return src
}

func expandDetailsInBody(body map[string]any, details map[string]struct {
	summary string
	body    string
}, ids *transfer.BlockIDAllocator) {
	if len(details) == 0 || body == nil {
		return
	}
	if body["type"] == "codeBlock" {
		return
	}
	content, ok := body["content"].([]any)
	if !ok {
		return
	}
	out := make([]any, 0, len(content))
	for _, item := range content {
		blk, ok := item.(map[string]any)
		if !ok {
			out = append(out, item)
			continue
		}
		if blk["type"] == "paragraph" {
			if txt := extractPlainParagraphText(blk); txt != "" {
				if spec, found := details[strings.TrimSpace(txt)]; found {
					summary := spec.summary
					if summary == "" {
						summary = "Details"
					}
					var inner []any
					if spec.body != "" {
						if sub, err := markdown.Parse([]byte(spec.body), markdown.ParseOptions{}); err == nil {
							if sc, ok := sub.Body["content"].([]any); ok {
								inner = sc
							}
						}
					}
					if len(inner) == 0 {
						inner = []any{map[string]any{"type": "paragraph", "id": ids.NextBlockID(), "content": []any{}}}
					}
					rekeyBlockIDs(inner, ids)
					out = append(out, map[string]any{
						"type":    "details",
						"id":      ids.NextBlockID(),
						"attrs":   map[string]any{"summary": summary},
						"content": inner,
					})
					continue
				}
			}
		}
		expandDetailsInBody(blk, details, ids)
		out = append(out, blk)
	}
	body["content"] = out
}

func rekeyBlockIDs(items []any, ids *transfer.BlockIDAllocator) {
	for _, item := range items {
		m, ok := item.(map[string]any)
		if !ok {
			continue
		}
		if _, hasID := m["id"]; hasID {
			m["id"] = ids.NextBlockID()
		}
		if ch, ok := m["content"].([]any); ok {
			rekeyBlockIDs(ch, ids)
		}
	}
}

func extractPlainParagraphText(blk map[string]any) string {
	inlines, _ := blk["content"].([]any)
	var b strings.Builder
	for _, inl := range inlines {
		m, ok := inl.(map[string]any)
		if !ok || m["type"] != "text" {
			return ""
		}
		t, _ := m["text"].(string)
		b.WriteString(t)
	}
	return b.String()
}

func expandInlineMarksInBody(node any, replacements []markSpanReplacement) {
	switch typed := node.(type) {
	case map[string]any:
		if typed["type"] == "codeBlock" {
			return
		}
		if content, ok := typed["content"].([]any); ok {
			next := make([]any, 0, len(content))
			for _, child := range content {
				cm, isMap := child.(map[string]any)
				if isMap && cm["type"] == "text" {
					expanded := expandTextNode(cm, replacements)
					next = append(next, expanded...)
					continue
				}
				expandInlineMarksInBody(child, replacements)
				next = append(next, child)
			}
			typed["content"] = next
		}
	case []any:
		for _, child := range typed {
			expandInlineMarksInBody(child, replacements)
		}
	}
}

func expandTextNode(node map[string]any, replacements []markSpanReplacement) []any {
	txt, _ := node["text"].(string)
	if !strings.Contains(txt, "NOTIONMARK") {
		return []any{node}
	}
	baseMarks, _ := node["marks"].([]any)
	type segment struct {
		text  string
		marks []string
	}
	segs := []segment{{text: txt}}
	for pass := 0; pass <= len(replacements); pass++ {
		changed := false
		for _, rep := range replacements {
			var next []segment
			for _, seg := range segs {
				if !strings.Contains(seg.text, rep.token) {
					next = append(next, seg)
					continue
				}
				changed = true
				parts := strings.Split(seg.text, rep.token)
				for i, p := range parts {
					if p != "" {
						next = append(next, segment{text: p, marks: seg.marks})
					}
					if i < len(parts)-1 {
						innerMarks := make([]string, len(seg.marks), len(seg.marks)+1)
						copy(innerMarks, seg.marks)
						innerMarks = append(innerMarks, rep.mark)
						next = append(next, segment{text: rep.text, marks: innerMarks})
					}
				}
			}
			segs = next
		}
		if !changed {
			break
		}
	}
	out := make([]any, 0, len(segs))
	for _, seg := range segs {
		if seg.text == "" {
			continue
		}
		marks := make([]any, 0, len(baseMarks)+len(seg.marks))
		marks = append(marks, baseMarks...)
		seenMarks := make(map[string]bool, len(seg.marks))
		for _, bm := range baseMarks {
			if m, ok := bm.(map[string]any); ok {
				if t, ok := m["type"].(string); ok {
					seenMarks[t] = true
				}
			}
		}
		for _, mt := range seg.marks {
			if !seenMarks[mt] {
				seenMarks[mt] = true
				marks = append(marks, map[string]any{"type": mt})
			}
		}
		item := map[string]any{"type": "text", "text": seg.text}
		if len(marks) > 0 {
			item["marks"] = marks
		}
		out = append(out, item)
	}
	return out
}
