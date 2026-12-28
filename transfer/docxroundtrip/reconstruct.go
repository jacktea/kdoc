package docxroundtrip

import (
	"regexp"
	"sort"
	"strings"

	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

var defaultSectionKeyRe = regexp.MustCompile(`^\[([A-Za-z][A-Za-z0-9_-]*[0-9A-Za-z])\]\s*(.*)$`)

// DefaultExtractSectionKey parses standard "[KEY] Title" or "[KEY]" item headers.
func DefaultExtractSectionKey(text string) (foreignKey, title string, ok bool) {
	trimmed := strings.TrimSpace(text)
	if trimmed == "" {
		return "", "", false
	}
	m := defaultSectionKeyRe.FindStringSubmatch(trimmed)
	if len(m) != 3 {
		return "", "", false
	}
	return strings.TrimSpace(m[1]), strings.TrimSpace(m[2]), true
}

type reconstructedSection struct {
	anchorSectionID    string
	collidedSectionIDs []string
	roleKind           RoleKind
	foreignKey         string
	title              string
	hasTitleHeader     bool
	reqNestingLevel    int
	blocks             []map[string]any
	blockIndices       []int // original top-level block indices into ParsedDocument.Body["content"]
	blockBookmarks     map[int]string
	clonedFrom         string
	sourceSpecID       string
	sourceID           string
	includeMode        IncludeMode
	boundaryAmbiguous  bool
	isSplitTail        bool
}

func (rs *reconstructedSection) toKDocSection(id string, opts NormalizeOptions) map[string]any {
	content := make([]any, 0, len(rs.blocks))
	for _, b := range rs.blocks {
		content = append(content, kdocclone.CloneMap(b))
	}
	if len(content) == 0 {
		content = []any{emptyParagraphNode(id + "-empty")}
	}
	sec := map[string]any{
		"type":    "section",
		"id":      id,
		"content": content,
	}
	return NormalizeSectionForCompare(sec, opts)
}

func reconstructSections(
	parsed *docx.ParsedDocument,
	snapshot *ExportSnapshot,
	extractKey func(string) (string, string, bool),
	normOpts NormalizeOptions,
) ([]reconstructedSection, map[int]int, []string) {
	var warnings []string
	if extractKey == nil {
		extractKey = DefaultExtractSectionKey
	}
	rawBlocks, _ := parsed.Body["content"].([]any)
	if len(rawBlocks) == 0 || parsed.RoundTrip == nil {
		return nil, map[int]int{}, warnings
	}
	metaByIdx := make(map[int]docx.RoundTripBlockMeta, len(parsed.RoundTrip.BlockMeta))
	for _, bm := range parsed.RoundTrip.BlockMeta {
		metaByIdx[bm.BlockIndex] = bm
	}

	// Build block -> covering section IDs and block -> child block bookmark target IDs.
	secCovers := make([][]string, len(rawBlocks))
	blockBookmarkByIdx := make(map[int]string)
	for _, bm := range parsed.RoundTrip.Bookmarks {
		if bm.Empty || bm.StartBlock < 0 || bm.EndBlock < bm.StartBlock {
			continue
		}
		if strings.HasPrefix(bm.Name, BookmarkPrefixSection) {
			target, ok := resolveBookmarkTarget(snapshot, bm.Name, "section")
			if !ok {
				continue
			}
			for i := bm.StartBlock; i <= bm.EndBlock && i < len(rawBlocks); i++ {
				if !containsString(secCovers[i], target) {
					secCovers[i] = append(secCovers[i], target)
				}
			}
			continue
		}
		if strings.HasPrefix(bm.Name, BookmarkPrefixBlock) {
			target, ok := resolveBookmarkTarget(snapshot, bm.Name, "block")
			if !ok {
				continue
			}
			if bm.StartBlock < len(rawBlocks) {
				if _, exists := blockBookmarkByIdx[bm.StartBlock]; !exists {
					blockBookmarkByIdx[bm.StartBlock] = target
				}
			}
		}
	}

	// Filter out the non-locking review banner paragraph written by export.go.
	skipped := make([]bool, len(rawBlocks))
	normBanner := normalizeCommentDedupeText(DefaultReviewBannerText)
	for i, raw := range rawBlocks {
		m, ok := raw.(map[string]any)
		if !ok {
			skipped[i] = true
			continue
		}
		if m["type"] == "paragraph" {
			txt := normalizeCommentDedupeText(blockPlainText(m))
			if txt == normBanner {
				skipped[i] = true
			}
		}
	}

	// Partition blocks into contiguous runs sharing the same cover-set signature.
	type blockRun struct {
		coverIDs []string
		indices  []int
	}
	var runs []blockRun
	for i := range rawBlocks {
		if skipped[i] {
			continue
		}
		cov := secCovers[i]
		if len(runs) > 0 && sameStringSet(runs[len(runs)-1].coverIDs, cov) {
			runs[len(runs)-1].indices = append(runs[len(runs)-1].indices, i)
			continue
		}
		runs = append(runs, blockRun{
			coverIDs: append([]string(nil), cov...),
			indices:  []int{i},
		})
	}

	// Build candidate sections from runs, splitting anchored ranges when a new Heading or
	// DFReqTitle appears mid-range ("split one into two").
	var candidates []reconstructedSection
	isSectionHeaderBlock := func(idx int) (isHeading bool, isReqTitle bool, fk, title string, nest int) {
		m, _ := rawBlocks[idx].(map[string]any)
		if m == nil {
			return false, false, "", "", 0
		}
		if m["type"] == "heading" {
			return true, false, "", blockPlainText(m), 0
		}
		bm := metaByIdx[idx]
		rawText := StripReadonlyMarkers(blockPlainText(m), normOpts.ReadonlyMarkers)
		if bm.IsReqTitleStyle {
			k, t, ok := extractKey(rawText)
			if !ok {
				k, t = "", rawText
			}
			n := bm.IndentTwips / 360
			if n <= 0 {
				if attrs, ok := m["attrs"].(map[string]any); ok {
					n = intVal(attrs["indent"])
				}
			}
			return false, true, k, t, n
		}
		if m["type"] == "paragraph" {
			if k, t, ok := extractKey(rawText); ok {
				n := bm.IndentTwips / 360
				if n <= 0 {
					if attrs, ok := m["attrs"].(map[string]any); ok {
						n = intVal(attrs["indent"])
					}
				}
				return false, true, k, t, n
			}
		}
		return false, false, "", "", 0
	}

	buildFromIndices := func(idxs []int, anchorID string, collided []string, isSplitTail bool) reconstructedSection {
		rs := reconstructedSection{
			anchorSectionID:    anchorID,
			collidedSectionIDs: collided,
			blockBookmarks:     make(map[int]string),
			isSplitTail:        isSplitTail,
		}
		var baseMeta SectionMeta
		hasBaseMeta := false
		if snapshot != nil && anchorID != "" {
			baseMeta, hasBaseMeta = snapshot.SectionMeta[anchorID]
		}
		if hasBaseMeta {
			rs.roleKind = baseMeta.RoleKind
			rs.foreignKey = baseMeta.ForeignKey
			rs.title = baseMeta.Title
			rs.reqNestingLevel = baseMeta.ReqNestingLevel
			rs.sourceSpecID = baseMeta.SourceSpecID
			rs.sourceID = baseMeta.SourceID
			rs.includeMode = baseMeta.IncludeMode
		}
		if len(idxs) == 0 {
			return rs
		}
		firstIdx := idxs[0]
		isH, isRT, fk, title, nest := isSectionHeaderBlock(firstIdx)
		startOffset := 0
		switch {
		case hasBaseMeta && baseMeta.RoleKind.IsItemTitleRole() && isRT:
			rs.hasTitleHeader = true
			rs.foreignKey = fk
			rs.title = title
			if nest > 0 {
				rs.reqNestingLevel = nest
			}
			startOffset = 1
		case hasBaseMeta && baseMeta.RoleKind == RoleHeading && isH:
			rs.title = title
		case !hasBaseMeta && len(collided) == 0 && isH:
			rs.roleKind = RoleHeading
			rs.title = title
		case !hasBaseMeta && len(collided) == 0 && isRT:
			rs.roleKind = RoleRequirement
			rs.hasTitleHeader = true
			rs.foreignKey = fk
			rs.title = title
			rs.reqNestingLevel = nest
			startOffset = 1
		case !hasBaseMeta && len(collided) == 0:
			rs.roleKind = RoleInformation
		}

		for pos := startOffset; pos < len(idxs); pos++ {
			bIdx := idxs[pos]
			blkMap, _ := rawBlocks[bIdx].(map[string]any)
			if blkMap == nil {
				continue
			}
			// If this block is the synthetic DFReqTitle header inside a collided span, keep it as content
			// so reviewers see both merged items verbatim during manual conflict resolution.
			outIdx := len(rs.blocks)
			rs.blocks = append(rs.blocks, blkMap)
			rs.blockIndices = append(rs.blockIndices, bIdx)
			if target, ok := blockBookmarkByIdx[bIdx]; ok && anchorID != "" && len(collided) == 0 {
				rs.blockBookmarks[outIdx] = target
			}
		}
		if len(rs.blocks) == 0 && startOffset > 0 {
			// Item had only its DFReqTitle header line; record original index for comment anchoring.
			rs.blockIndices = append(rs.blockIndices, firstIdx)
		} else if startOffset > 0 {
			rs.blockIndices = append([]int{firstIdx}, rs.blockIndices...)
		}
		return rs
	}

	// Track base sections for clone similarity scoring.
	baseSectionByID := extractSectionsByID(nil)
	if snapshot != nil && snapshot.BaseDocument != nil {
		baseSectionByID = extractSectionsByID(snapshot.BaseDocument)
	}

	for _, run := range runs {
		switch {
		case len(run.coverIDs) >= 2:
			collided := append([]string(nil), run.coverIDs...)
			sort.Strings(collided)
			candidates = append(candidates, buildFromIndices(run.indices, "", collided, false))
			warnings = append(warnings, "merged_conflict:"+strings.Join(collided, ","))
		case len(run.coverIDs) == 1:
			anchorID := run.coverIDs[0]
			// Check for split inside a single anchored bookmark span.
			var groups [][]int
			cur := []int{}
			for k, bIdx := range run.indices {
				isH, isRT, fk, _, _ := isSectionHeaderBlock(bIdx)
				shouldSplit := false
				if k > 0 && (isH || isRT) {
					if isRT && snapshot != nil {
						if bm, ok := snapshot.SectionMeta[anchorID]; ok && bm.RoleKind.IsItemTitleRole() && fk != "" && fk == bm.ForeignKey {
							shouldSplit = false
						} else {
							shouldSplit = true
						}
					} else {
						shouldSplit = true
					}
				}
				if shouldSplit && len(cur) > 0 {
					groups = append(groups, cur)
					cur = []int{bIdx}
				} else {
					cur = append(cur, bIdx)
				}
			}
			if len(cur) > 0 {
				groups = append(groups, cur)
			}
			for gIdx, grp := range groups {
				if gIdx == 0 {
					candidates = append(candidates, buildFromIndices(grp, anchorID, nil, false))
				} else {
					candidates = append(candidates, buildFromIndices(grp, "", nil, true))
				}
			}
		default:
			// Unanchored blocks: rebuild Heading / Item / trailing body / Information.
			var current *reconstructedSection
			flushCurrent := func() {
				if current != nil {
					candidates = append(candidates, *current)
					current = nil
				}
			}
			for _, bIdx := range run.indices {
				blkMap, _ := rawBlocks[bIdx].(map[string]any)
				if blkMap == nil {
					continue
				}
				isH, isRT, fk, title, nest := isSectionHeaderBlock(bIdx)
				switch {
				case isH:
					flushCurrent()
					candidates = append(candidates, reconstructedSection{
						roleKind:       RoleHeading,
						title:          title,
						blocks:         []map[string]any{blkMap},
						blockIndices:   []int{bIdx},
						blockBookmarks: map[int]string{},
					})
				case isRT:
					flushCurrent()
					current = &reconstructedSection{
						roleKind:        RoleRequirement,
						hasTitleHeader:  true,
						foreignKey:      fk,
						title:           title,
						reqNestingLevel: nest,
						blockIndices:    []int{bIdx},
						blockBookmarks:  map[int]string{},
					}
				default:
					if current != nil {
						current.blocks = append(current.blocks, blkMap)
						current.blockIndices = append(current.blockIndices, bIdx)
					} else if len(candidates) > 0 && candidates[len(candidates)-1].roleKind.IsItemTitleRole() &&
						candidates[len(candidates)-1].anchorSectionID == "" && len(candidates[len(candidates)-1].collidedSectionIDs) == 0 &&
						!candidates[len(candidates)-1].isSplitTail {
						candidates[len(candidates)-1].blocks = append(candidates[len(candidates)-1].blocks, blkMap)
						candidates[len(candidates)-1].blockIndices = append(candidates[len(candidates)-1].blockIndices, bIdx)
					} else {
						// Plain paragraph at document start or following a Heading becomes an Information section.
						candidates = append(candidates, reconstructedSection{
							roleKind:       RoleInformation,
							blocks:         []map[string]any{blkMap},
							blockIndices:   []int{bIdx},
							blockBookmarks: map[int]string{},
						})
					}
				}
			}
			flushCurrent()
		}
	}

	// Deduplicate copy-paste clones sharing the same anchorSectionID:
	// keep the highest-similarity instance anchored, strip identity from the rest (-> added).
	byAnchor := make(map[string][]int)
	for i := range candidates {
		if id := candidates[i].anchorSectionID; id != "" {
			byAnchor[id] = append(byAnchor[id], i)
		}
	}
	for _, anchorID := range sortedMapKeys(byAnchor) {
		idxs := byAnchor[anchorID]
		if len(idxs) <= 1 {
			continue
		}
		baseSec := baseSectionByID[anchorID]
		var baseMeta SectionMeta
		if snapshot != nil {
			baseMeta = snapshot.SectionMeta[anchorID]
		}
		bestPos := idxs[0]
		bestScore := -1.0
		for _, ci := range idxs {
			sc := scoreSectionSimilarity(&candidates[ci], baseSec, baseMeta, normOpts)
			if sc > bestScore {
				bestScore = sc
				bestPos = ci
			}
		}
		for _, ci := range idxs {
			if ci == bestPos {
				continue
			}
			candidates[ci].clonedFrom = anchorID
			candidates[ci].anchorSectionID = ""
			candidates[ci].blockBookmarks = map[int]string{}
			candidates[ci].sourceSpecID = ""
			candidates[ci].sourceID = ""
			candidates[ci].includeMode = ""
			warnings = append(warnings, "cloned_bookmark_stripped:"+anchorID)
		}
	}

	// Build blockIdx -> reconstructed candidate index for comment anchoring.
	blockToCandidate := make(map[int]int, len(rawBlocks))
	for ci, cand := range candidates {
		for _, bi := range cand.blockIndices {
			if _, exists := blockToCandidate[bi]; !exists {
				blockToCandidate[bi] = ci
			}
		}
	}
	return candidates, blockToCandidate, warnings
}

func resolveBookmarkTarget(snapshot *ExportSnapshot, name, wantKind string) (string, bool) {
	if snapshot != nil && len(snapshot.BookmarkMap) > 0 {
		if bt, ok := snapshot.BookmarkMap[name]; ok && bt.Kind == wantKind && bt.TargetID != "" {
			return bt.TargetID, true
		}
		return "", false
	}
	// Fallback when no snapshot is attached (manual selection mode): keep synthetic token.
	return name, true
}

func scoreSectionSimilarity(cand *reconstructedSection, baseSec map[string]any, baseMeta SectionMeta, normOpts NormalizeOptions) float64 {
	if baseSec == nil {
		return 0
	}
	candSec := cand.toKDocSection("tmp-cand", normOpts)
	baseNorm := NormalizeSectionForCompare(baseSec, NormalizeOptions{
		ReadonlyMarkers: normOpts.ReadonlyMarkers,
		ReqNestingLevel: baseMeta.ReqNestingLevel,
		AssetDimsByID:   normOpts.AssetDimsByID,
	})
	if CanonicalSectionContentSignature(candSec, normOpts) == CanonicalSectionContentSignature(baseNorm, NormalizeOptions{}) {
		if !cand.hasTitleHeader || (cand.title == baseMeta.Title && cand.foreignKey == baseMeta.ForeignKey) {
			return 2.0
		}
		return 1.5
	}
	candText := strings.TrimSpace(cand.title + " " + sectionPlainText(candSec))
	baseText := strings.TrimSpace(baseMeta.Title + " " + sectionPlainText(baseNorm))
	return transfer.BigramDiceSimilarity(candText, baseText)
}

func extractSectionsByID(doc map[string]any) map[string]map[string]any {
	out := make(map[string]map[string]any)
	if doc == nil {
		return out
	}
	content, _ := doc["content"].([]any)
	for _, raw := range content {
		m, ok := raw.(map[string]any)
		if !ok || m["type"] != "section" {
			continue
		}
		if id, _ := m["id"].(string); id != "" {
			out[id] = m
		}
	}
	return out
}

func extractSectionList(doc map[string]any) []map[string]any {
	if doc == nil {
		return nil
	}
	content, _ := doc["content"].([]any)
	out := make([]map[string]any, 0, len(content))
	for _, raw := range content {
		m, ok := raw.(map[string]any)
		if !ok || m["type"] != "section" {
			continue
		}
		out = append(out, m)
	}
	return out
}

func containsString(slice []string, target string) bool {
	for _, s := range slice {
		if s == target {
			return true
		}
	}
	return false
}

func sameStringSet(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	if len(a) == 0 {
		return true
	}
	set := make(map[string]bool, len(a))
	for _, s := range a {
		set[s] = true
	}
	for _, s := range b {
		if !set[s] {
			return false
		}
	}
	return true
}
