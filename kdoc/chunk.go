package kdoc

import (
	"strings"
)

const defaultChunkMaxTokens = 512

// ChunkOptions configures structure-aware RAG chunking over a KDoc document.
type ChunkOptions struct {
	DocumentID    string            `json:"document_id,omitempty"`
	MaxTokens     int               `json:"max_tokens,omitempty"`
	MinTokens     int               `json:"min_tokens,omitempty"`
	OverlapBlocks int               `json:"overlap_blocks,omitempty"`
	DrawingTexts  map[string]string `json:"drawing_texts,omitempty"`
	TokenCounter  func(string) int  `json:"-"`
}

// DocumentChunk represents one structure-aware RAG chunk with full block
// provenance back to the source KDoc document.
type DocumentChunk struct {
	ChunkIndex       int      `json:"chunk_index"`
	DocumentID       string   `json:"document_id,omitempty"`
	SectionID        string   `json:"section_id,omitempty"`
	HeadingPath      []string `json:"heading_path"`
	TopLevelBlockID  string   `json:"top_level_block_id"`
	TopLevelBlockIDs []string `json:"top_level_block_ids"`
	BlockIDs         []string `json:"block_ids"`
	BlockTypes       []string `json:"block_types"`
	Text             string   `json:"text"`
	TokenCount       int      `json:"token_count"`
	Oversized        bool     `json:"oversized,omitempty"`
}

// EstimateTokens estimates token count by scanning Unicode code points:
// whitespace flushes the current non-CJK run, CJK/fullwidth code points each
// count as 1 token (after flushing), and each remaining contiguous run of
// length L contributes (L + 3) / 4 tokens.
func EstimateTokens(text string) int {
	tokens := 0
	runLen := 0
	flush := func() {
		if runLen > 0 {
			tokens += (runLen + 3) / 4
			runLen = 0
		}
	}
	for _, r := range text {
		if isChunkWhitespace(r) {
			flush()
			continue
		}
		if isCJKRune(r) {
			flush()
			tokens++
			continue
		}
		runLen++
	}
	flush()
	return tokens
}

func isChunkWhitespace(r rune) bool {
	switch r {
	case ' ', '\t', '\n', '\r', '\v', '\f', '\u00a0', '\u3000':
		return true
	default:
		return false
	}
}

func isCJKRune(r rune) bool {
	return (r >= 0x3000 && r <= 0x30FF) ||
		(r >= 0x3400 && r <= 0x4DBF) ||
		(r >= 0x4E00 && r <= 0x9FFF) ||
		(r >= 0xAC00 && r <= 0xD7AF) ||
		(r >= 0xF900 && r <= 0xFAFF) ||
		(r >= 0xFF00 && r <= 0xFFEF)
}

type atomicChunkUnit struct {
	seq             int
	isHeading       bool
	headingLevel    int
	headingText     string
	sectionID       string
	topLevelBlockID string
	blockIDs        []string
	blockTypes      []string
	text            string
	tokens          int
}

type headingFrame struct {
	level int
	text  string
}

type pendingChunk struct {
	sectionID   string
	headingPath []string
	units       []atomicChunkUnit
	tokens      int
}

// ChunkDocument splits doc into structure-aware RAG chunks aligned with
// ExtractIndexWithOptions. Chunks never cross top-level section boundaries and
// never truncate atomic structural blocks (such as tables, code blocks, math
// blocks, or nested containers).
func ChunkDocument(doc Document, opts ChunkOptions) []DocumentChunk {
	if doc == nil {
		return []DocumentChunk{}
	}
	maxTokens := opts.MaxTokens
	if maxTokens <= 0 {
		maxTokens = defaultChunkMaxTokens
	}
	minTokens := opts.MinTokens
	if minTokens < 0 {
		minTokens = 0
	}
	overlapBlocks := opts.OverlapBlocks
	if overlapBlocks < 0 {
		overlapBlocks = 0
	}
	counter := opts.TokenCounter
	if counter == nil {
		counter = EstimateTokens
	}
	countTokens := func(s string) int {
		n := counter(s)
		if n < 0 {
			return 0
		}
		return n
	}

	idx := ExtractIndexWithOptions(doc, ExtractOptions{
		DrawingTexts: opts.DrawingTexts,
	})
	if len(idx.Blocks) == 0 {
		return []DocumentChunk{}
	}

	cursor := 0
	unitSeq := 0
	var emitted []pendingChunk
	var buf []atomicChunkUnit
	bufTokens := 0
	bufSectionID := ""
	var bufHeadingPath []string
	var headingStack []headingFrame
	var prevEmitted *pendingChunk

	currentHeadingPath := func() []string {
		out := make([]string, len(headingStack))
		for i, f := range headingStack {
			out[i] = f.text
		}
		return out
	}

	flush := func() {
		if len(buf) == 0 {
			return
		}
		unitsCopy := make([]atomicChunkUnit, len(buf))
		copy(unitsCopy, buf)
		hpCopy := make([]string, len(bufHeadingPath))
		copy(hpCopy, bufHeadingPath)
		emitted = append(emitted, pendingChunk{
			sectionID:   bufSectionID,
			headingPath: hpCopy,
			units:       unitsCopy,
			tokens:      bufTokens,
		})
		last := emitted[len(emitted)-1]
		prevEmitted = &last
		buf = nil
		bufTokens = 0
		bufSectionID = ""
		bufHeadingPath = nil
	}

	buildUnit := func(node map[string]any, sectionID string) (atomicChunkUnit, bool) {
		unitIDs := map[string]bool{}
		collectSubtreeIDs(node, unitIDs)
		var entries []ExtractedBlock
		for cursor < len(idx.Blocks) && unitIDs[idx.Blocks[cursor].BlockID] {
			entries = append(entries, idx.Blocks[cursor])
			cursor++
		}
		if len(entries) == 0 {
			return atomicChunkUnit{}, false
		}
		texts := make([]string, len(entries))
		var blockIDs []string
		var blockTypes []string
		seenIDs := map[string]bool{}
		seenTypes := map[string]bool{}
		for i, e := range entries {
			texts[i] = e.Text
			if e.BlockID != "" && !seenIDs[e.BlockID] {
				seenIDs[e.BlockID] = true
				blockIDs = append(blockIDs, e.BlockID)
			}
			if e.BlockType != "" && !seenTypes[e.BlockType] {
				seenTypes[e.BlockType] = true
				blockTypes = append(blockTypes, e.BlockType)
			}
		}
		joined := strings.Join(texts, "\n")
		nodeType, _ := node["type"].(string)
		isHeading := nodeType == "heading"
		level := 0
		if isHeading {
			level = int(nodeAttrInt64(node, "level"))
			if level <= 0 {
				level = 1
			}
		}
		unitSeq++
		return atomicChunkUnit{
			seq:             unitSeq,
			isHeading:       isHeading,
			headingLevel:    level,
			headingText:     joined,
			sectionID:       sectionID,
			topLevelBlockID: entries[0].TopLevelBlockID,
			blockIDs:        blockIDs,
			blockTypes:      blockTypes,
			text:            joined,
			tokens:          countTokens(joined),
		}, true
	}

	processUnit := func(node map[string]any, sectionID string) {
		unit, ok := buildUnit(node, sectionID)
		if !ok {
			return
		}
		if unit.isHeading {
			for len(headingStack) > 0 && headingStack[len(headingStack)-1].level >= unit.headingLevel {
				headingStack = headingStack[:len(headingStack)-1]
			}
			headingStack = append(headingStack, headingFrame{
				level: unit.headingLevel,
				text:  unit.headingText,
			})
			hp := currentHeadingPath()
			hasNonHeading := false
			for _, u := range buf {
				if !u.isHeading {
					hasNonHeading = true
					break
				}
			}
			if len(buf) > 0 && (hasNonHeading || bufTokens+unit.tokens > maxTokens) {
				flush()
			}
			if len(buf) == 0 {
				bufSectionID = sectionID
			}
			bufHeadingPath = hp
			buf = append(buf, unit)
			bufTokens += unit.tokens
			return
		}

		hp := currentHeadingPath()
		if len(buf) > 0 && bufTokens+unit.tokens > maxTokens {
			flush()
			if overlapBlocks > 0 && prevEmitted != nil &&
				prevEmitted.sectionID == sectionID &&
				equalStringSlices(prevEmitted.headingPath, hp) &&
				unit.tokens <= maxTokens {
				maxCarry := overlapBlocks
				if maxCarry > len(prevEmitted.units)-1 {
					maxCarry = len(prevEmitted.units) - 1
				}
				var carryRev []atomicChunkUnit
				carryTokens := 0
				for i := len(prevEmitted.units) - 1; i >= 0 && len(carryRev) < maxCarry; i-- {
					cand := prevEmitted.units[i]
					if cand.isHeading {
						break
					}
					if carryTokens+cand.tokens+unit.tokens > maxTokens {
						break
					}
					carryRev = append(carryRev, cand)
					carryTokens += cand.tokens
				}
				if len(carryRev) > 0 {
					for i := len(carryRev) - 1; i >= 0; i-- {
						buf = append(buf, carryRev[i])
					}
					bufTokens = carryTokens
					bufSectionID = sectionID
					bufHeadingPath = hp
				}
			}
		}
		if len(buf) == 0 {
			bufSectionID = sectionID
			bufHeadingPath = hp
		}
		buf = append(buf, unit)
		bufTokens += unit.tokens
	}

	for _, raw := range nodeContent(doc) {
		node, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		nodeType, _ := node["type"].(string)
		if nodeType == "section" {
			flush()
			prevEmitted = nil
			headingStack = nil
			sectionID, _ := node["id"].(string)
			for _, childRaw := range nodeContent(node) {
				child, ok := childRaw.(map[string]any)
				if !ok {
					continue
				}
				processUnit(child, sectionID)
			}
			flush()
			prevEmitted = nil
			headingStack = nil
			continue
		}
		processUnit(node, "")
	}
	flush()

	if minTokens > 0 && len(emitted) >= 2 {
		last := emitted[len(emitted)-1]
		prev := emitted[len(emitted)-2]
		if last.sectionID == prev.sectionID &&
			equalStringSlices(last.headingPath, prev.headingPath) &&
			last.tokens < minTokens {
			seenSeq := make(map[int]bool, len(prev.units))
			for _, u := range prev.units {
				seenSeq[u.seq] = true
			}
			var extra []atomicChunkUnit
			extraTokens := 0
			for _, u := range last.units {
				if seenSeq[u.seq] {
					continue
				}
				extra = append(extra, u)
				extraTokens += u.tokens
			}
			if prev.tokens+extraTokens <= maxTokens {
				mergedUnits := make([]atomicChunkUnit, 0, len(prev.units)+len(extra))
				mergedUnits = append(mergedUnits, prev.units...)
				mergedUnits = append(mergedUnits, extra...)
				prev.units = mergedUnits
				prev.tokens += extraTokens
				emitted[len(emitted)-2] = prev
				emitted = emitted[:len(emitted)-1]
			}
		}
	}

	out := make([]DocumentChunk, 0, len(emitted))
	for i, pc := range emitted {
		texts := make([]string, len(pc.units))
		var topIDs []string
		var blockIDs []string
		var blockTypes []string
		seenTop := map[string]bool{}
		seenID := map[string]bool{}
		seenType := map[string]bool{}
		for j, u := range pc.units {
			texts[j] = u.text
			if u.topLevelBlockID != "" && !seenTop[u.topLevelBlockID] {
				seenTop[u.topLevelBlockID] = true
				topIDs = append(topIDs, u.topLevelBlockID)
			}
			for _, bid := range u.blockIDs {
				if !seenID[bid] {
					seenID[bid] = true
					blockIDs = append(blockIDs, bid)
				}
			}
			for _, bt := range u.blockTypes {
				if !seenType[bt] {
					seenType[bt] = true
					blockTypes = append(blockTypes, bt)
				}
			}
		}
		if topIDs == nil {
			topIDs = []string{}
		}
		if blockIDs == nil {
			blockIDs = []string{}
		}
		if blockTypes == nil {
			blockTypes = []string{}
		}
		hp := pc.headingPath
		if hp == nil {
			hp = []string{}
		}
		topID := ""
		if len(topIDs) > 0 {
			topID = topIDs[0]
		}
		out = append(out, DocumentChunk{
			ChunkIndex:       i,
			DocumentID:       opts.DocumentID,
			SectionID:        pc.sectionID,
			HeadingPath:      hp,
			TopLevelBlockID:  topID,
			TopLevelBlockIDs: topIDs,
			BlockIDs:         blockIDs,
			BlockTypes:       blockTypes,
			Text:             strings.Join(texts, "\n\n"),
			TokenCount:       pc.tokens,
			Oversized:        pc.tokens > maxTokens,
		})
	}
	return out
}

func collectSubtreeIDs(node map[string]any, dst map[string]bool) {
	if id, ok := node["id"].(string); ok && id != "" {
		dst[id] = true
	}
	for _, raw := range nodeContent(node) {
		if child, ok := raw.(map[string]any); ok {
			collectSubtreeIDs(child, dst)
		}
	}
}

func equalStringSlices(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}
