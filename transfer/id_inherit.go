package transfer

import (
	"bytes"
	"encoding/json"
	"math"
	"sort"
	"strconv"
	"strings"
	"sync"
	"unicode"
	"unicode/utf8"

	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

const (
	inheritSimilarityThreshold = 0.45
	inheritSimilarityWindow    = 8
	inheritMaxLCSCells         = 250000
)

var inheritContainerTypes = map[string]bool{
	"section":     true,
	"blockquote":  true,
	"callout":     true,
	"bulletList":  true,
	"orderedList": true,
	"taskList":    true,
	"listItem":    true,
	"taskItem":    true,
	"table":       true,
	"tableRow":    true,
	"tableCell":   true,
	"tableHeader": true,
	"steps":       true,
	"step":        true,
	"tabs":        true,
	"tab":         true,
	"columns":     true,
	"column":      true,
	"details":     true,
}

var (
	inheritInlineHostTypes = map[string]bool{
		"paragraph": true,
		"heading":   true,
		"codeBlock": true,
	}
	inheritOpacityAttrs = map[string]bool{
		"opacity":           true,
		"backgroundOpacity": true,
		"borderOpacity":     true,
	}
	inheritHexColorAttrs = map[string]bool{
		"color":           true,
		"backgroundColor": true,
		"borderColor":     true,
	}
)

var inheritCompatibleTextTypes = map[string]bool{
	"paragraph":  true,
	"heading":    true,
	"blockquote": true,
}

type inheritPair struct {
	left  int
	right int
	score float64
	dist  int
}

// IndexPair represents a matched (Left, Right) index pair with optional similarity metadata.
type IndexPair struct {
	Left  int
	Right int
	Score float64
	Dist  int
}

// InheritBlockIDOptions configures pinned anchors, cross-section collision avoidance,
// and gap-based positional fallback when inheriting existing block IDs.
type InheritBlockIDOptions struct {
	// PinnedRightToLeftID maps a top-level imported child index to an existing child block ID
	// (e.g., from _df_b_* OOXML bookmarks).
	PinnedRightToLeftID map[int]string
	// ExternalUsedIDs reserves IDs used elsewhere in the host document so newly minted IDs
	// never collide across sections.
	ExternalUsedIDs map[string]bool
	// PositionalFallback pairs remaining compatible unmatched top-level blocks in order inside
	// skeleton gaps so heavily rewritten blocks keep their original ID instead of bypassing
	// Edit:false or triggering Delete+InsertChild false positives.
	PositionalFallback bool
}

// CanonicalBlockSignature returns the canonical content signature of a KDoc block,
// ignoring block IDs, split adjacent identical-mark text runs, and default-equivalent attrs.
func CanonicalBlockSignature(node map[string]any) string {
	return canonicalInheritSignature(node)
}

// CanonicalizeKDocNode returns a normalized clone of value using the shared canonicalization rules.
func CanonicalizeKDocNode(value any) any {
	return canonicalizeInheritNode(value)
}

// BlockReadableText extracts whitespace-normalized plain text from a KDoc block.
func BlockReadableText(node map[string]any) string {
	return inheritReadableText(node)
}

// BigramDiceSimilarity computes whitespace-normalized Unicode bigram Dice similarity in [0, 1].
func BigramDiceSimilarity(a, b string) float64 {
	na := collapseInheritWhitespace(a)
	nb := collapseInheritWhitespace(b)
	if na == "" && nb == "" {
		return 1.0
	}
	if na == "" || nb == "" {
		return 0.0
	}
	if na == nb {
		return 1.0
	}
	pa, lenA := inheritBigramProfile(na)
	pb, lenB := inheritBigramProfile(nb)
	return inheritDiceScore(pa, lenA, pb, lenB)
}

// LongestIncreasingIndexPairs computes the strictly increasing subsequence of pairs
// in O(N log N) time using a Fenwick prefix-max tree.
func LongestIncreasingIndexPairs(pairs []IndexPair) []IndexPair {
	if len(pairs) <= 1 {
		out := make([]IndexPair, len(pairs))
		copy(out, pairs)
		return out
	}
	internal := make([]inheritPair, len(pairs))
	for i, p := range pairs {
		internal[i] = inheritPair{left: p.Left, right: p.Right, score: p.Score, dist: p.Dist}
	}
	res := longestIncreasingPairs(internal)
	out := make([]IndexPair, len(res))
	for i, p := range res {
		out[i] = IndexPair{Left: p.left, Right: p.right, Score: p.score, Dist: p.dist}
	}
	return out
}

// InheritBlockIDs aligns an imported KDoc body against an existing draft body
// using canonical exact-content LCS plus local-window bigram Dice similarity,
// reusing valid existing block IDs wherever possible and assigning collision-free
// fresh IDs to unmatched blocks. The input maps are never mutated.
func InheritBlockIDs(existingBody, importedBody map[string]any) map[string]any {
	return InheritBlockIDsWithOptions(existingBody, importedBody, InheritBlockIDOptions{})
}

// InheritBlockIDsWithOptions aligns importedBody against existingBody while honoring
// optional pinned anchor hints, external reserved IDs, and gap-based positional fallback.
// The input maps are never mutated.
func InheritBlockIDsWithOptions(existingBody, importedBody map[string]any, opts InheritBlockIDOptions) map[string]any {
	if importedBody == nil {
		return nil
	}
	cloned := kdocclone.CloneMap(importedBody)
	if existingBody == nil {
		return cloned
	}
	existingContent, okE := existingBody["content"].([]any)
	importedContent, okI := cloned["content"].([]any)
	if !okE || !okI || len(importedContent) == 0 {
		return cloned
	}

	claimed := make(map[string]bool)
	inherited := make(map[string]string)

	if len(existingContent) > 0 {
		inheritAlignListWithOpts(existingContent, importedContent, "", claimed, inherited, opts.PinnedRightToLeftID, opts.PositionalFallback)
	}

	allocUsed := make(map[string]bool, len(claimed)+len(opts.ExternalUsedIDs))
	for id := range claimed {
		allocUsed[id] = true
	}
	for id := range opts.ExternalUsedIDs {
		allocUsed[id] = true
	}
	alloc := NewBlockIDAllocatorWithUsed(allocUsed)
	assignInheritedBlockIDs(importedContent, "", inherited, alloc)
	return cloned
}

func inheritAlignList(existing, imported []any, parentPath string, claimed map[string]bool, inherited map[string]string) {
	inheritAlignListWithOpts(existing, imported, parentPath, claimed, inherited, nil, false)
}

func inheritAlignListWithOpts(
	existing, imported []any,
	parentPath string,
	claimed map[string]bool,
	inherited map[string]string,
	pinnedRightToLeftID map[int]string,
	positionalFallback bool,
) {
	nL := len(existing)
	nR := len(imported)
	if nL == 0 || nR == 0 {
		return
	}

	leftNodes := make([]map[string]any, nL)
	rightNodes := make([]map[string]any, nR)
	leftSig := make([]string, nL)
	rightSig := make([]string, nR)
	leftIdxByID := make(map[string]int, nL)
	enc := acquireCanonicalEncoder()
	defer releaseCanonicalEncoder(enc)

	for i := 0; i < nL; i++ {
		if m, ok := existing[i].(map[string]any); ok {
			leftNodes[i] = m
			leftSig[i] = enc.signature(m)
			if eID, ok := m["id"].(string); ok && eID != "" {
				if _, exists := leftIdxByID[eID]; !exists {
					leftIdxByID[eID] = i
				}
			}
		}
	}
	for j := 0; j < nR; j++ {
		if m, ok := imported[j].(map[string]any); ok {
			rightNodes[j] = m
			rightSig[j] = enc.signature(m)
		}
	}

	usedL := make([]bool, nL)
	usedR := make([]bool, nR)
	var pairs []inheritPair

	// Stage 0: explicit pinned anchors (e.g. _df_b_* child bookmarks).
	if len(pinnedRightToLeftID) > 0 {
		rKeys := make([]int, 0, len(pinnedRightToLeftID))
		for rIdx := range pinnedRightToLeftID {
			rKeys = append(rKeys, rIdx)
		}
		sort.Ints(rKeys)
		for _, rIdx := range rKeys {
			if rIdx < 0 || rIdx >= nR || usedR[rIdx] || rightNodes[rIdx] == nil {
				continue
			}
			targetID := pinnedRightToLeftID[rIdx]
			if targetID == "" || claimed[targetID] {
				continue
			}
			lIdx, ok := leftIdxByID[targetID]
			if !ok || usedL[lIdx] || leftNodes[lIdx] == nil {
				continue
			}
			usedL[lIdx] = true
			usedR[rIdx] = true
			pairs = append(pairs, inheritPair{left: lIdx, right: rIdx, score: 1})
		}
	}

	// Stage A: exact canonical content LCS over remaining unmatched nodes.
	remL := make([]int, 0, nL)
	for i := 0; i < nL; i++ {
		if !usedL[i] && leftNodes[i] != nil {
			remL = append(remL, i)
		}
	}
	remR := make([]int, 0, nR)
	for j := 0; j < nR; j++ {
		if !usedR[j] && rightNodes[j] != nil {
			remR = append(remR, j)
		}
	}
	if len(remL) > 0 && len(remR) > 0 {
		if len(remL)*len(remR) <= inheritMaxLCSCells {
			cols := len(remR) + 1
			dp := make([]int32, (len(remL)+1)*cols)
			for i := len(remL) - 1; i >= 0; i-- {
				row := i * cols
				nextRow := (i + 1) * cols
				li := remL[i]
				for j := len(remR) - 1; j >= 0; j-- {
					rj := remR[j]
					if leftSig[li] == rightSig[rj] {
						dp[row+j] = dp[nextRow+j+1] + 1
					} else {
						a := dp[nextRow+j]
						b := dp[row+j+1]
						if a >= b {
							dp[row+j] = a
						} else {
							dp[row+j] = b
						}
					}
				}
			}
			i, j := 0, 0
			for i < len(remL) && j < len(remR) {
				li, rj := remL[i], remR[j]
				if leftSig[li] == rightSig[rj] {
					pairs = append(pairs, inheritPair{left: li, right: rj, score: 1})
					usedL[li] = true
					usedR[rj] = true
					i++
					j++
				} else if dp[(i+1)*cols+j] >= dp[i*cols+j+1] {
					i++
				} else {
					j++
				}
			}
		} else {
			rightBuckets := make(map[string][]int, len(remR))
			for _, rj := range remR {
				rightBuckets[rightSig[rj]] = append(rightBuckets[rightSig[rj]], rj)
			}
			usedTmp := make(map[int]bool)
			var rawMatches []inheritPair
			for _, li := range remL {
				bucket := rightBuckets[leftSig[li]]
				for _, rIdx := range bucket {
					if !usedTmp[rIdx] {
						usedTmp[rIdx] = true
						rawMatches = append(rawMatches, inheritPair{left: li, right: rIdx, score: 1})
						break
					}
				}
			}
			for _, p := range longestIncreasingPairs(rawMatches) {
				pairs = append(pairs, p)
				usedL[p.left] = true
				usedR[p.right] = true
			}
		}
	}

	// Also pair remaining exact canonical matches (moved unchanged blocks).
	// Skip dividers and empty paragraphs so deleting one in one section and inserting
	// another elsewhere does not cross-inherit an unrelated block ID.
	isNonMovableExact := func(node map[string]any) bool {
		t := canonicalBlockType(node)
		return t == "divider" || (t == "paragraph" && inheritReadableText(node) == "")
	}
	movedBuckets := make(map[string][]int)
	for j := 0; j < nR; j++ {
		if rightNodes[j] == nil || usedR[j] || isNonMovableExact(rightNodes[j]) {
			continue
		}
		movedBuckets[rightSig[j]] = append(movedBuckets[rightSig[j]], j)
	}
	for i := 0; i < nL; i++ {
		if leftNodes[i] == nil || usedL[i] || isNonMovableExact(leftNodes[i]) {
			continue
		}
		for _, rIdx := range movedBuckets[leftSig[i]] {
			if !usedR[rIdx] {
				pairs = append(pairs, inheritPair{left: i, right: rIdx, score: 1})
				usedL[i] = true
				usedR[rIdx] = true
				break
			}
		}
	}

	// Stage B: local-window bigram Dice similarity for compatible types, plus
	// exact assetId matching for image blocks.
	skeleton := longestIncreasingPairs(pairs)
	projectRight := func(lIdx int) float64 {
		if len(skeleton) == 0 {
			if nL <= 1 || nR <= 1 {
				return float64(lIdx)
			}
			return float64(lIdx) / float64(nL-1) * float64(nR-1)
		}
		prevL, prevR := -1, -1
		nextL, nextR := nL, nR
		for _, p := range skeleton {
			if p.left < lIdx {
				prevL, prevR = p.left, p.right
			} else {
				nextL, nextR = p.left, p.right
				break
			}
		}
		spanL := nextL - prevL
		if spanL < 1 {
			spanL = 1
		}
		return float64(prevR) + float64(lIdx-prevL)/float64(spanL)*float64(nextR-prevR)
	}

	leftText := make([]map[uint64]int, nL)
	leftLen := make([]int, nL)
	rightText := make([]map[uint64]int, nR)
	rightLen := make([]int, nR)
	for i := 0; i < nL; i++ {
		if !usedL[i] && leftNodes[i] != nil {
			leftText[i], leftLen[i] = inheritBigramProfile(inheritReadableText(leftNodes[i]))
		}
	}
	for j := 0; j < nR; j++ {
		if !usedR[j] && rightNodes[j] != nil {
			rightText[j], rightLen[j] = inheritBigramProfile(inheritReadableText(rightNodes[j]))
		}
	}

	var candidates []inheritPair
	for i := 0; i < nL; i++ {
		if usedL[i] || leftNodes[i] == nil {
			continue
		}
		lType := canonicalBlockType(leftNodes[i])
		expectedR := projectRight(i)
		lAsset := inheritImageAssetID(leftNodes[i])
		for j := 0; j < nR; j++ {
			if usedR[j] || rightNodes[j] == nil {
				continue
			}
			dist := int(expectedR - float64(j))
			if dist < 0 {
				dist = -dist
			}
			if dist > inheritSimilarityWindow {
				continue
			}
			rType := canonicalBlockType(rightNodes[j])
			if !inheritTypesCompatible(lType, rType) {
				continue
			}
			if lType == "image" && rType == "image" {
				rAsset := inheritImageAssetID(rightNodes[j])
				if lAsset != "" && lAsset == rAsset {
					candidates = append(candidates, inheritPair{left: i, right: j, score: 1, dist: dist})
				}
				continue
			}
			score := inheritDiceScore(leftText[i], leftLen[i], rightText[j], rightLen[j])
			if score >= inheritSimilarityThreshold {
				candidates = append(candidates, inheritPair{left: i, right: j, score: score, dist: dist})
			}
		}
	}

	sort.Slice(candidates, func(a, b int) bool {
		if candidates[a].score != candidates[b].score {
			return candidates[a].score > candidates[b].score
		}
		if candidates[a].dist != candidates[b].dist {
			return candidates[a].dist < candidates[b].dist
		}
		if candidates[a].left != candidates[b].left {
			return candidates[a].left < candidates[b].left
		}
		return candidates[a].right < candidates[b].right
	})
	for _, c := range candidates {
		if usedL[c.left] || usedR[c.right] {
			continue
		}
		usedL[c.left] = true
		usedR[c.right] = true
		pairs = append(pairs, c)
	}

	// Stage C: positional fallback inside skeleton gaps for compatible unmatched blocks.
	if positionalFallback {
		skel := longestIncreasingPairs(pairs)
		bounds := make([]inheritPair, 0, len(skel)+2)
		bounds = append(bounds, inheritPair{left: -1, right: -1})
		bounds = append(bounds, skel...)
		bounds = append(bounds, inheritPair{left: nL, right: nR})
		for bi := 0; bi < len(bounds)-1; bi++ {
			loL, hiL := bounds[bi].left+1, bounds[bi+1].left
			loR, hiR := bounds[bi].right+1, bounds[bi+1].right
			var gapL, gapR []int
			for i := loL; i < hiL; i++ {
				if !usedL[i] && leftNodes[i] != nil {
					gapL = append(gapL, i)
				}
			}
			for j := loR; j < hiR; j++ {
				if !usedR[j] && rightNodes[j] != nil {
					gapR = append(gapR, j)
				}
			}
			ri := 0
			for _, li := range gapL {
				lType := canonicalBlockType(leftNodes[li])
				for k := ri; k < len(gapR); k++ {
					rj := gapR[k]
					rType := canonicalBlockType(rightNodes[rj])
					if inheritTypesCompatible(lType, rType) {
						usedL[li] = true
						usedR[rj] = true
						pairs = append(pairs, inheritPair{left: li, right: rj, score: 0})
						ri = k + 1
						break
					}
				}
			}
		}
	}

	for _, p := range pairs {
		lNode := leftNodes[p.left]
		rNode := rightNodes[p.right]
		childPath := joinInheritPath(parentPath, p.right)
		if eID, ok := lNode["id"].(string); ok && IsValidKDocID(eID) && !claimed[eID] {
			inherited[childPath] = eID
			claimed[eID] = true
		}
		lType := canonicalBlockType(lNode)
		rType := canonicalBlockType(rNode)
		if lType == rType && inheritContainerTypes[lType] {
			if lChildren, ok1 := lNode["content"].([]any); ok1 {
				if rChildren, ok2 := rNode["content"].([]any); ok2 {
					inheritAlignListWithOpts(lChildren, rChildren, childPath, claimed, inherited, nil, positionalFallback)
				}
			}
		}
	}
}

func assignInheritedBlockIDs(nodes []any, parentPath string, inherited map[string]string, alloc *BlockIDAllocator) {
	for idx, raw := range nodes {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		p := joinInheritPath(parentPath, idx)
		if _, hasID := m["id"].(string); hasID {
			if reused, ok := inherited[p]; ok && reused != "" {
				m["id"] = reused
			} else {
				m["id"] = alloc.NextBlockID()
			}
		}
		if children, ok := m["content"].([]any); ok {
			assignInheritedBlockIDs(children, p, inherited, alloc)
		}
	}
}

func joinInheritPath(parent string, idx int) string {
	s := strconv.Itoa(idx)
	if parent == "" {
		return s
	}
	return parent + "/" + s
}

func longestIncreasingPairs(pairs []inheritPair) []inheritPair {
	if len(pairs) <= 1 {
		out := make([]inheritPair, len(pairs))
		copy(out, pairs)
		return out
	}
	sorted := make([]inheritPair, len(pairs))
	copy(sorted, pairs)
	// Sort by left asc, right desc so equal-left pairs cannot chain into one subsequence.
	sort.Slice(sorted, func(a, b int) bool {
		if sorted[a].left != sorted[b].left {
			return sorted[a].left < sorted[b].left
		}
		return sorted[a].right > sorted[b].right
	})

	// Coordinate-compress right indices into 1..M for the Fenwick prefix-max tree.
	coords := make([]int, len(sorted))
	for i, p := range sorted {
		coords[i] = p.right
	}
	sort.Ints(coords)
	unique := coords[:0]
	for _, v := range coords {
		if len(unique) == 0 || unique[len(unique)-1] != v {
			unique = append(unique, v)
		}
	}

	type fenwickNode struct {
		length int
		idx    int
	}
	tree := make([]fenwickNode, len(unique)+1)
	for i := range tree {
		tree[i].idx = -1
	}
	query := func(pos int) fenwickNode {
		best := fenwickNode{length: 0, idx: -1}
		for p := pos; p > 0; p -= p & -p {
			if tree[p].length > best.length ||
				(tree[p].length == best.length && tree[p].length > 0 && (best.idx == -1 || tree[p].idx < best.idx)) {
				best = tree[p]
			}
		}
		return best
	}
	update := func(pos int, cand fenwickNode) {
		for p := pos; p < len(tree); p += p & -p {
			if cand.length > tree[p].length {
				tree[p] = cand
			}
		}
	}

	prev := make([]int, len(sorted))
	bestLen, bestEnd := 0, -1
	for i, p := range sorted {
		rank := sort.SearchInts(unique, p.right) + 1
		before := query(rank - 1)
		curLen := before.length + 1
		prev[i] = before.idx
		update(rank, fenwickNode{length: curLen, idx: i})
		if curLen > bestLen {
			bestLen = curLen
			bestEnd = i
		}
	}

	out := make([]inheritPair, 0, bestLen)
	for cur := bestEnd; cur != -1; cur = prev[cur] {
		out = append(out, sorted[cur])
	}
	for l, r := 0, len(out)-1; l < r; l, r = l+1, r-1 {
		out[l], out[r] = out[r], out[l]
	}
	return out
}

func canonicalBlockType(node map[string]any) string {
	t, _ := node["type"].(string)
	if t == "horizontalRule" {
		return "divider"
	}
	return t
}

func inheritTypesCompatible(lType, rType string) bool {
	if lType == "" || rType == "" {
		return false
	}
	if lType == rType {
		return lType != "divider"
	}
	return inheritCompatibleTextTypes[lType] && inheritCompatibleTextTypes[rType]
}

func inheritImageAssetID(node map[string]any) string {
	attrs, _ := node["attrs"].(map[string]any)
	if attrs == nil {
		return ""
	}
	id, _ := attrs["assetId"].(string)
	return id
}

var canonicalEncoderPool = sync.Pool{
	New: func() any {
		return &canonicalEncoder{}
	},
}

type canonicalEncoder struct {
	buf        bytes.Buffer
	markBuf    bytes.Buffer
	scratchBuf bytes.Buffer
}

func acquireCanonicalEncoder() *canonicalEncoder {
	enc := canonicalEncoderPool.Get().(*canonicalEncoder)
	enc.buf.Reset()
	enc.markBuf.Reset()
	enc.scratchBuf.Reset()
	return enc
}

func releaseCanonicalEncoder(enc *canonicalEncoder) {
	// Drop oversized buffers to avoid retaining unbounded memory in the pool.
	if enc.buf.Cap() > 1<<20 || enc.markBuf.Cap() > 256<<10 || enc.scratchBuf.Cap() > 256<<10 {
		return
	}
	canonicalEncoderPool.Put(enc)
}

func canonicalInheritSignature(node map[string]any) string {
	enc := acquireCanonicalEncoder()
	sig := enc.signature(node)
	releaseCanonicalEncoder(enc)
	return sig
}

func (e *canonicalEncoder) signature(node map[string]any) string {
	e.buf.Reset()
	e.markBuf.Reset()
	e.scratchBuf.Reset()
	if err := e.writeCanonicalNodeMap(node); err != nil {
		return ""
	}
	return e.buf.String()
}

func sortSmallStrings(keys []string) {
	if len(keys) <= 24 {
		for i := 1; i < len(keys); i++ {
			k := keys[i]
			j := i - 1
			for j >= 0 && keys[j] > k {
				keys[j+1] = keys[j]
				j--
			}
			keys[j+1] = k
		}
		return
	}
	sort.Strings(keys)
}

const canonicalHexDigits = "0123456789abcdef"

func writeJSONStringTo(dst *bytes.Buffer, s string) {
	// Fast path: check if s requires no escaping and is valid UTF-8.
	needsEscape := false
	for i := 0; i < len(s); {
		b := s[i]
		if b < utf8.RuneSelf {
			if b < 0x20 || b == '"' || b == '\\' || b == '<' || b == '>' || b == '&' {
				needsEscape = true
				break
			}
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if (r == utf8.RuneError && size == 1) || r == '\u2028' || r == '\u2029' {
			needsEscape = true
			break
		}
		i += size
	}
	if !needsEscape {
		dst.WriteByte('"')
		dst.WriteString(s)
		dst.WriteByte('"')
		return
	}

	dst.WriteByte('"')
	start := 0
	for i := 0; i < len(s); {
		b := s[i]
		if b < utf8.RuneSelf {
			if b >= 0x20 && b != '"' && b != '\\' && b != '<' && b != '>' && b != '&' {
				i++
				continue
			}
			if start < i {
				dst.WriteString(s[start:i])
			}
			switch b {
			case '\\', '"':
				dst.WriteByte('\\')
				dst.WriteByte(b)
			case '\b':
				dst.WriteString(`\b`)
			case '\f':
				dst.WriteString(`\f`)
			case '\n':
				dst.WriteString(`\n`)
			case '\r':
				dst.WriteString(`\r`)
			case '\t':
				dst.WriteString(`\t`)
			default:
				dst.WriteString(`\u00`)
				dst.WriteByte(canonicalHexDigits[b>>4])
				dst.WriteByte(canonicalHexDigits[b&0x0f])
			}
			i++
			start = i
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if r == utf8.RuneError && size == 1 {
			if start < i {
				dst.WriteString(s[start:i])
			}
			dst.WriteString("\xef\xbf\xbd")
			i++
			start = i
			continue
		}
		if r == '\u2028' || r == '\u2029' {
			if start < i {
				dst.WriteString(s[start:i])
			}
			if r == '\u2028' {
				dst.WriteString(`\u2028`)
			} else {
				dst.WriteString(`\u2029`)
			}
			i += size
			start = i
			continue
		}
		i += size
	}
	if start < len(s) {
		dst.WriteString(s[start:])
	}
	dst.WriteByte('"')
}

func writeJSONFloatTo(dst *bytes.Buffer, f float64, bits int) error {
	if math.IsInf(f, 0) || math.IsNaN(f) {
		return &json.UnsupportedValueError{Str: strconv.FormatFloat(f, 'g', -1, bits)}
	}
	abs := math.Abs(f)
	fmtByte := byte('f')
	if abs != 0 {
		if bits == 64 && (abs < 1e-6 || abs >= 1e21) || bits == 32 && (float32(abs) < 1e-6 || float32(abs) >= 1e21) {
			fmtByte = 'e'
		}
	}
	var scratch [32]byte
	b := strconv.AppendFloat(scratch[:0], f, fmtByte, -1, bits)
	if fmtByte == 'e' {
		// Match encoding/json: strip leading zero in negative two-digit exponents (e-07 -> e-7).
		n := len(b)
		if n >= 4 && b[n-4] == 'e' && b[n-3] == '-' && b[n-2] == '0' {
			b[n-2] = b[n-1]
			b = b[:n-1]
		}
	}
	dst.Write(b)
	return nil
}

func writeJSONRawFallback(dst *bytes.Buffer, val any) error {
	raw, err := json.Marshal(val)
	if err != nil {
		return err
	}
	dst.Write(raw)
	return nil
}

func (e *canonicalEncoder) writeCanonicalNode(value any) error {
	switch v := value.(type) {
	case nil:
		e.buf.WriteString("null")
		return nil
	case string:
		writeJSONStringTo(&e.buf, v)
		return nil
	case bool:
		if v {
			e.buf.WriteString("true")
		} else {
			e.buf.WriteString("false")
		}
		return nil
	case float64:
		return writeJSONFloatTo(&e.buf, v, 64)
	case float32:
		return writeJSONFloatTo(&e.buf, float64(v), 32)
	case int:
		var scratch [24]byte
		e.buf.Write(strconv.AppendInt(scratch[:0], int64(v), 10))
		return nil
	case int64:
		var scratch [24]byte
		e.buf.Write(strconv.AppendInt(scratch[:0], v, 10))
		return nil
	case int32:
		var scratch [16]byte
		e.buf.Write(strconv.AppendInt(scratch[:0], int64(v), 10))
		return nil
	case []any:
		return e.writeCanonicalNodeSlice(v)
	case map[string]any:
		return e.writeCanonicalNodeMap(v)
	default:
		return writeJSONRawFallback(&e.buf, v)
	}
}

func (e *canonicalEncoder) writeCanonicalNodeSlice(items []any) error {
	e.buf.WriteByte('[')
	markBase := e.markBuf.Len()
	wroteAny := false

	hasPending := false
	var pendingNode map[string]any
	var pendingText string
	var pendingMerged strings.Builder
	pendingMarkStart := markBase
	pendingMarkEnd := markBase

	flushPending := func() error {
		if !hasPending {
			return nil
		}
		if wroteAny {
			e.buf.WriteByte(',')
		}
		textVal := pendingText
		if pendingMerged.Len() > 0 {
			textVal = pendingMerged.String()
		}
		marksBytes := e.markBuf.Bytes()[pendingMarkStart:pendingMarkEnd]
		if err := e.writeCanonicalTextNode(pendingNode, textVal, marksBytes); err != nil {
			return err
		}
		wroteAny = true
		hasPending = false
		pendingNode = nil
		pendingText = ""
		pendingMerged.Reset()
		e.markBuf.Truncate(markBase)
		pendingMarkStart = markBase
		pendingMarkEnd = markBase
		return nil
	}

	for _, item := range items {
		if m, ok := item.(map[string]any); ok && canonicalBlockType(m) == "text" {
			txt, _ := m["text"].(string)
			if txt == "" {
				continue
			}
			curStart := e.markBuf.Len()
			if rawMarks, ok := m["marks"].([]any); ok {
				if err := e.writeCanonicalMarksTo(&e.markBuf, rawMarks); err != nil {
					e.markBuf.Truncate(markBase)
					return err
				}
			}
			curEnd := e.markBuf.Len()
			if hasPending && bytes.Equal(e.markBuf.Bytes()[pendingMarkStart:pendingMarkEnd], e.markBuf.Bytes()[curStart:curEnd]) {
				if pendingMerged.Len() == 0 {
					pendingMerged.WriteString(pendingText)
				}
				pendingMerged.WriteString(txt)
				e.markBuf.Truncate(curStart)
				continue
			}
			if hasPending {
				// Copy current marks before flushPending truncates markBuf back to markBase.
				curLen := curEnd - curStart
				var curCopyBuf [128]byte
				var curCopy []byte
				if curLen <= len(curCopyBuf) {
					curCopy = curCopyBuf[:curLen]
				} else {
					curCopy = make([]byte, curLen)
				}
				copy(curCopy, e.markBuf.Bytes()[curStart:curEnd])
				if err := flushPending(); err != nil {
					e.markBuf.Truncate(markBase)
					return err
				}
				e.markBuf.Write(curCopy)
				pendingMarkStart = markBase
				pendingMarkEnd = markBase + curLen
			} else {
				pendingMarkStart = curStart
				pendingMarkEnd = curEnd
			}
			pendingNode = m
			pendingText = txt
			hasPending = true
			continue
		}

		if err := flushPending(); err != nil {
			e.markBuf.Truncate(markBase)
			return err
		}
		if wroteAny {
			e.buf.WriteByte(',')
		}
		if err := e.writeCanonicalNode(item); err != nil {
			e.markBuf.Truncate(markBase)
			return err
		}
		wroteAny = true
	}

	if err := flushPending(); err != nil {
		e.markBuf.Truncate(markBase)
		return err
	}
	e.markBuf.Truncate(markBase)
	e.buf.WriteByte(']')
	return nil
}

func (e *canonicalEncoder) writeCanonicalTextNode(node map[string]any, text string, marksBytes []byte) error {
	// Fast path for standard text nodes containing only type/text/marks/id/nil entries.
	hasExtra := false
	for k, v := range node {
		if k == "id" || v == nil || k == "type" || k == "text" || k == "marks" {
			continue
		}
		hasExtra = true
		break
	}
	if !hasExtra {
		e.buf.WriteByte('{')
		if len(marksBytes) > 0 {
			e.buf.WriteString(`"marks":`)
			e.buf.Write(marksBytes)
			e.buf.WriteByte(',')
		}
		e.buf.WriteString(`"text":`)
		writeJSONStringTo(&e.buf, text)
		e.buf.WriteString(`,"type":"text"}`)
		return nil
	}

	var keyBuf [12]string
	keys := keyBuf[:0]
	for k, v := range node {
		if k == "id" || v == nil {
			continue
		}
		if k == "marks" {
			if len(marksBytes) == 0 {
				continue
			}
		}
		keys = append(keys, k)
	}
	sortSmallStrings(keys)

	e.buf.WriteByte('{')
	wroteAny := false
	for _, k := range keys {
		val := node[k]
		savedLen := e.buf.Len()
		if wroteAny {
			e.buf.WriteByte(',')
		}
		switch k {
		case "type":
			writeJSONStringTo(&e.buf, "type")
			e.buf.WriteString(`:"text"`)
		case "text":
			writeJSONStringTo(&e.buf, "text")
			e.buf.WriteByte(':')
			writeJSONStringTo(&e.buf, text)
		case "marks":
			writeJSONStringTo(&e.buf, "marks")
			e.buf.WriteByte(':')
			e.buf.Write(marksBytes)
		case "attrs":
			am, ok := val.(map[string]any)
			if !ok {
				e.buf.Truncate(savedLen)
				continue
			}
			writeJSONStringTo(&e.buf, "attrs")
			e.buf.WriteByte(':')
			wroteAttrs, err := e.writeCanonicalAttrsTo(&e.buf, "text", am)
			if err != nil {
				return err
			}
			if !wroteAttrs {
				e.buf.Truncate(savedLen)
				continue
			}
		default:
			writeJSONStringTo(&e.buf, k)
			e.buf.WriteByte(':')
			if err := e.writeCanonicalNode(val); err != nil {
				return err
			}
		}
		wroteAny = true
	}
	e.buf.WriteByte('}')
	return nil
}

func (e *canonicalEncoder) writeCanonicalNodeMap(v map[string]any) error {
	typ := canonicalBlockType(v)
	needEmptyContent := inheritInlineHostTypes[typ]
	hasValidContent := false
	var keyBuf [12]string
	keys := keyBuf[:0]
	for k, val := range v {
		if k == "id" || val == nil {
			continue
		}
		if k == "content" {
			if _, ok := val.([]any); ok {
				hasValidContent = true
			} else if needEmptyContent {
				continue
			}
		}
		keys = append(keys, k)
	}
	if needEmptyContent && !hasValidContent {
		keys = append(keys, "content")
	}
	sortSmallStrings(keys)

	e.buf.WriteByte('{')
	wroteAny := false
	for _, k := range keys {
		if k == "content" && needEmptyContent && !hasValidContent {
			if wroteAny {
				e.buf.WriteByte(',')
			}
			e.buf.WriteString(`"content":[]`)
			wroteAny = true
			continue
		}
		val := v[k]
		savedLen := e.buf.Len()
		if wroteAny {
			e.buf.WriteByte(',')
		}
		switch k {
		case "type":
			writeJSONStringTo(&e.buf, "type")
			e.buf.WriteByte(':')
			writeJSONStringTo(&e.buf, typ)
		case "attrs":
			am, ok := val.(map[string]any)
			if !ok {
				e.buf.Truncate(savedLen)
				continue
			}
			writeJSONStringTo(&e.buf, "attrs")
			e.buf.WriteByte(':')
			wroteAttrs, err := e.writeCanonicalAttrsTo(&e.buf, typ, am)
			if err != nil {
				return err
			}
			if !wroteAttrs {
				e.buf.Truncate(savedLen)
				continue
			}
		case "marks":
			if typ == "text" {
				rawMarks, ok := val.([]any)
				if !ok {
					e.buf.Truncate(savedLen)
					continue
				}
				writeJSONStringTo(&e.buf, "marks")
				e.buf.WriteByte(':')
				marksStart := e.buf.Len()
				if err := e.writeCanonicalMarksTo(&e.buf, rawMarks); err != nil {
					return err
				}
				if e.buf.Len() == marksStart {
					e.buf.Truncate(savedLen)
					continue
				}
			} else {
				writeJSONStringTo(&e.buf, "marks")
				e.buf.WriteByte(':')
				if err := e.writeCanonicalNode(val); err != nil {
					return err
				}
			}
		default:
			writeJSONStringTo(&e.buf, k)
			e.buf.WriteByte(':')
			if err := e.writeCanonicalNode(val); err != nil {
				return err
			}
		}
		wroteAny = true
	}
	e.buf.WriteByte('}')
	return nil
}

func isDefaultInheritAttr(typ, k string, v any, numberingEnabled bool) bool {
	if inheritOpacityAttrs[k] && isJSONNumEqual(v, 100) {
		return true
	}
	switch typ {
	case "paragraph":
		if k == "align" && v == "left" {
			return true
		}
		if k == "indent" && isJSONNumEqual(v, 0) {
			return true
		}
	case "heading":
		if k == "align" && v == "left" {
			return true
		}
		if k == "indent" && isJSONNumEqual(v, 0) {
			return true
		}
		if k == "numbering" && v == false {
			return true
		}
		if k == "numberingStart" && !numberingEnabled {
			return true
		}
	case "orderedList":
		if k == "start" && isJSONNumEqual(v, 1) {
			return true
		}
	case "codeBlock":
		if (k == "wrap" && v == false) ||
			(k == "collapsed" && v == false) ||
			(k == "title" && v == "") ||
			(k == "language" && v == "") {
			return true
		}
	case "documentInclude":
		if k == "headingOffset" && isJSONNumEqual(v, 0) {
			return true
		}
	case "tableCell", "tableHeader":
		if (k == "colspan" || k == "rowspan") && isJSONNumEqual(v, 1) {
			return true
		}
	case "image":
		if k == "align" && v == "left" {
			return true
		}
	case "mathBlock", "mermaidBlock", "drawingBlock":
		if k == "align" && v == "center" {
			return true
		}
	}
	return false
}

func (e *canonicalEncoder) writeCanonicalAttrsTo(dst *bytes.Buffer, typ string, attrs map[string]any) (bool, error) {
	numberingEnabled, _ := attrs["numbering"].(bool)
	var keyBuf [12]string
	keys := keyBuf[:0]
	for k, v := range attrs {
		if k == "id" || v == nil {
			continue
		}
		if isDefaultInheritAttr(typ, k, v, numberingEnabled) {
			continue
		}
		keys = append(keys, k)
	}
	if len(keys) == 0 {
		return false, nil
	}
	sortSmallStrings(keys)

	dst.WriteByte('{')
	for i, k := range keys {
		if i > 0 {
			dst.WriteByte(',')
		}
		writeJSONStringTo(dst, k)
		dst.WriteByte(':')
		if err := writeNormalizedJSONValueTo(dst, attrs[k], k); err != nil {
			return false, err
		}
	}
	dst.WriteByte('}')
	return true, nil
}

func writeNormalizedJSONValueTo(dst *bytes.Buffer, value any, key string) error {
	if value == nil {
		dst.WriteString("null")
		return nil
	}
	switch v := value.(type) {
	case string:
		if key != "" && inheritHexColorAttrs[key] && IsValidKDocHex6(v) {
			writeJSONStringTo(dst, strings.ToUpper(v))
			return nil
		}
		writeJSONStringTo(dst, v)
		return nil
	case bool:
		if v {
			dst.WriteString("true")
		} else {
			dst.WriteString("false")
		}
		return nil
	case float64:
		return writeJSONFloatTo(dst, v, 64)
	case float32:
		return writeJSONFloatTo(dst, float64(v), 32)
	case int:
		var scratch [24]byte
		dst.Write(strconv.AppendInt(scratch[:0], int64(v), 10))
		return nil
	case int64:
		var scratch [24]byte
		dst.Write(strconv.AppendInt(scratch[:0], v, 10))
		return nil
	case int32:
		var scratch [16]byte
		dst.Write(strconv.AppendInt(scratch[:0], int64(v), 10))
		return nil
	case []any:
		dst.WriteByte('[')
		for i, item := range v {
			if i > 0 {
				dst.WriteByte(',')
			}
			if err := writeNormalizedJSONValueTo(dst, item, ""); err != nil {
				return err
			}
		}
		dst.WriteByte(']')
		return nil
	case map[string]any:
		var keyBuf [12]string
		keys := keyBuf[:0]
		for k, item := range v {
			if item == nil {
				continue
			}
			keys = append(keys, k)
		}
		sortSmallStrings(keys)
		dst.WriteByte('{')
		for i, k := range keys {
			if i > 0 {
				dst.WriteByte(',')
			}
			writeJSONStringTo(dst, k)
			dst.WriteByte(':')
			if err := writeNormalizedJSONValueTo(dst, v[k], k); err != nil {
				return err
			}
		}
		dst.WriteByte('}')
		return nil
	default:
		return writeJSONRawFallback(dst, v)
	}
}

func (e *canonicalEncoder) writeCanonicalMarksTo(dst *bytes.Buffer, marks []any) error {
	if len(marks) == 0 {
		return nil
	}
	type markSpan struct {
		start int
		end   int
	}
	candBase := e.scratchBuf.Len()
	defer e.scratchBuf.Truncate(candBase)

	var spanBuf [8]markSpan
	spans := spanBuf[:0]
	for _, raw := range marks {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		typ, _ := m["type"].(string)
		if typ == "" {
			continue
		}
		if typ == "strong" {
			typ = "bold"
		} else if typ == "em" {
			typ = "italic"
		}

		start := e.scratchBuf.Len()
		e.scratchBuf.WriteByte('{')
		wroteAttrs := false
		if am, ok := m["attrs"].(map[string]any); ok {
			e.scratchBuf.WriteString(`"attrs":`)
			var err error
			wroteAttrs, err = e.writeCanonicalAttrsTo(&e.scratchBuf, typ, am)
			if err != nil {
				return err
			}
			if wroteAttrs {
				e.scratchBuf.WriteByte(',')
			} else {
				e.scratchBuf.Truncate(start + 1)
			}
		}
		if typ == "textStyle" && !wroteAttrs {
			e.scratchBuf.Truncate(start)
			continue
		}
		e.scratchBuf.WriteString(`"type":`)
		writeJSONStringTo(&e.scratchBuf, typ)
		e.scratchBuf.WriteByte('}')
		end := e.scratchBuf.Len()

		allBytes := e.scratchBuf.Bytes()
		cand := allBytes[start:end]
		dup := false
		for _, prev := range spans {
			if bytes.Equal(allBytes[prev.start:prev.end], cand) {
				dup = true
				break
			}
		}
		if dup {
			e.scratchBuf.Truncate(start)
			continue
		}
		spans = append(spans, markSpan{start: start, end: end})
	}
	if len(spans) == 0 {
		return nil
	}

	allBytes := e.scratchBuf.Bytes()
	if len(spans) > 1 {
		for i := 1; i < len(spans); i++ {
			cur := spans[i]
			curBytes := allBytes[cur.start:cur.end]
			j := i - 1
			for j >= 0 && bytes.Compare(allBytes[spans[j].start:spans[j].end], curBytes) > 0 {
				spans[j+1] = spans[j]
				j--
			}
			spans[j+1] = cur
		}
	}

	dst.WriteByte('[')
	for i, sp := range spans {
		if i > 0 {
			dst.WriteByte(',')
		}
		dst.Write(allBytes[sp.start:sp.end])
	}
	dst.WriteByte(']')
	return nil
}

func canonicalizeInheritNode(value any) any {
	switch v := value.(type) {
	case []any:
		out := make([]any, 0, len(v))
		var enc canonicalEncoder
		var prevMarks []byte
		prevIsText := false
		for _, item := range v {
			c := canonicalizeInheritNode(item)
			m, ok := c.(map[string]any)
			if ok && m["type"] == "text" {
				txt, _ := m["text"].(string)
				if txt == "" {
					continue
				}
				enc.markBuf.Reset()
				if marks, ok := m["marks"].([]any); ok {
					_ = enc.writeCanonicalMarksTo(&enc.markBuf, marks)
				}
				curMarks := enc.markBuf.Bytes()
				if prevIsText && bytes.Equal(curMarks, prevMarks) {
					prev := out[len(out)-1].(map[string]any)
					prevTxt, _ := prev["text"].(string)
					prev["text"] = prevTxt + txt
					continue
				}
				out = append(out, m)
				prevMarks = append(prevMarks[:0], curMarks...)
				prevIsText = true
				continue
			}
			prevIsText = false
			prevMarks = prevMarks[:0]
			out = append(out, c)
		}
		return out
	case map[string]any:
		typ := canonicalBlockType(v)
		out := make(map[string]any, len(v))
		for k, val := range v {
			if k == "id" || val == nil {
				continue
			}
			switch k {
			case "type":
				out["type"] = typ
			case "attrs":
				if am, ok := val.(map[string]any); ok {
					cleaned := canonicalizeInheritAttrs(typ, am)
					if len(cleaned) > 0 {
						out["attrs"] = cleaned
					}
				}
			case "marks":
				if typ == "text" {
					if marks, ok := val.([]any); ok {
						cleaned := canonicalizeInheritMarks(marks)
						if len(cleaned) > 0 {
							out["marks"] = cleaned
						}
					}
				} else {
					out[k] = canonicalizeInheritNode(val)
				}
			default:
				out[k] = canonicalizeInheritNode(val)
			}
		}
		if inheritInlineHostTypes[typ] {
			if _, ok := out["content"].([]any); !ok {
				out["content"] = []any{}
			}
		}
		return out
	default:
		return value
	}
}

func normalizeInheritJSONValue(value any, key string) (any, bool) {
	if value == nil {
		return nil, false
	}
	switch v := value.(type) {
	case string:
		if key != "" && inheritHexColorAttrs[key] {
			return upperHexIfColor(v), true
		}
		return v, true
	case bool, float64, float32, int, int64, int32:
		return v, true
	case []any:
		out := make([]any, len(v))
		for i, item := range v {
			if norm, ok := normalizeInheritJSONValue(item, ""); ok {
				out[i] = norm
			} else {
				out[i] = nil
			}
		}
		return out, true
	case map[string]any:
		out := make(map[string]any, len(v))
		for k, item := range v {
			if norm, ok := normalizeInheritJSONValue(item, k); ok {
				out[k] = norm
			}
		}
		return out, true
	default:
		return value, true
	}
}

func canonicalizeInheritAttrs(typ string, attrs map[string]any) map[string]any {
	out := make(map[string]any, len(attrs))
	numberingEnabled, _ := attrs["numbering"].(bool)
	for k, v := range attrs {
		if k == "id" || v == nil {
			continue
		}
		if isDefaultInheritAttr(typ, k, v, numberingEnabled) {
			continue
		}
		if norm, ok := normalizeInheritJSONValue(v, k); ok {
			out[k] = norm
		}
	}
	return out
}

func canonicalizeInheritMarks(marks []any) []any {
	type keyedMark struct {
		key string
		val map[string]any
	}
	var enc canonicalEncoder
	seen := make(map[string]bool, len(marks))
	items := make([]keyedMark, 0, len(marks))
	for _, raw := range marks {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		typ, _ := m["type"].(string)
		if typ == "" {
			continue
		}
		if typ == "strong" {
			typ = "bold"
		} else if typ == "em" {
			typ = "italic"
		}
		var attrs map[string]any
		if am, ok := m["attrs"].(map[string]any); ok {
			attrs = canonicalizeInheritAttrs(typ, am)
		}
		if typ == "textStyle" && len(attrs) == 0 {
			continue
		}
		outMark := map[string]any{"type": typ}
		enc.scratchBuf.Reset()
		enc.scratchBuf.WriteByte('{')
		if len(attrs) > 0 {
			outMark["attrs"] = attrs
			enc.scratchBuf.WriteString(`"attrs":`)
			_, _ = enc.writeCanonicalAttrsTo(&enc.scratchBuf, typ, attrs)
			enc.scratchBuf.WriteByte(',')
		}
		enc.scratchBuf.WriteString(`"type":`)
		writeJSONStringTo(&enc.scratchBuf, typ)
		enc.scratchBuf.WriteByte('}')
		key := enc.scratchBuf.String()
		if !seen[key] {
			seen[key] = true
			items = append(items, keyedMark{key: key, val: outMark})
		}
	}
	sort.Slice(items, func(a, b int) bool { return items[a].key < items[b].key })
	out := make([]any, len(items))
	for i, it := range items {
		out[i] = it.val
	}
	return out
}

func isJSONNumEqual(v any, target int) bool {
	switch n := v.(type) {
	case float64:
		return n == float64(target)
	case int:
		return n == target
	case int64:
		return n == int64(target)
	default:
		return false
	}
}

func upperHexIfColor(v any) any {
	s, ok := v.(string)
	if ok && IsValidKDocHex6(s) {
		return strings.ToUpper(s)
	}
	return v
}

func inheritReadableText(node map[string]any) string {
	var b strings.Builder
	var walk func(n map[string]any)
	walk = func(n map[string]any) {
		typ, _ := n["type"].(string)
		switch typ {
		case "text":
			if t, ok := n["text"].(string); ok {
				b.WriteString(t)
			}
		case "hardBreak":
			b.WriteByte(' ')
		case "inlineMath", "mathBlock":
			if attrs, ok := n["attrs"].(map[string]any); ok {
				if l, ok := attrs["latex"].(string); ok {
					b.WriteString(l)
				}
			}
		case "mermaidBlock":
			if attrs, ok := n["attrs"].(map[string]any); ok {
				if c, ok := attrs["code"].(string); ok {
					b.WriteString(c)
				}
			}
		case "image":
			if attrs, ok := n["attrs"].(map[string]any); ok {
				if alt, ok := attrs["altText"].(string); ok {
					b.WriteString(alt)
				}
				if aid, ok := attrs["assetId"].(string); ok {
					b.WriteByte(' ')
					b.WriteString(aid)
				}
			}
		default:
			if children, ok := n["content"].([]any); ok {
				for _, raw := range children {
					if cm, ok := raw.(map[string]any); ok {
						if b.Len() > 0 && typ != "paragraph" && typ != "heading" {
							b.WriteByte(' ')
						}
						walk(cm)
					}
				}
			}
		}
	}
	walk(node)
	return collapseInheritWhitespace(b.String())
}

func collapseInheritWhitespace(s string) string {
	// Fast check: if s contains no leading/trailing/repeated/non-space whitespace,
	// return s directly with zero allocations.
	needsCollapse := false
	prevSpace := true
	lastNonSpace := -1
	for i := 0; i < len(s); {
		b := s[i]
		if b < utf8.RuneSelf {
			if b == ' ' {
				if prevSpace {
					needsCollapse = true
					break
				}
				prevSpace = true
			} else if b == '\t' || b == '\n' || b == '\v' || b == '\f' || b == '\r' {
				needsCollapse = true
				break
			} else {
				prevSpace = false
				lastNonSpace = i
			}
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if unicode.IsSpace(r) {
			needsCollapse = true
			break
		}
		prevSpace = false
		lastNonSpace = i + size - 1
		i += size
	}
	if !needsCollapse {
		if lastNonSpace < 0 {
			return ""
		}
		if prevSpace {
			return s[:lastNonSpace+1]
		}
		return s
	}

	var b strings.Builder
	b.Grow(len(s))
	pendingSpace := false
	wrote := false
	for _, r := range s {
		if unicode.IsSpace(r) {
			if wrote {
				pendingSpace = true
			}
			continue
		}
		if pendingSpace {
			b.WriteByte(' ')
			pendingSpace = false
		}
		b.WriteRune(r)
		wrote = true
	}
	return b.String()
}

func inheritBigramProfile(normalized string) (map[uint64]int, int) {
	runeCount := utf8.RuneCountInString(normalized)
	if runeCount < 2 {
		return nil, runeCount
	}
	grams := make(map[uint64]int, runeCount-1)
	var prev rune
	first := true
	for _, r := range normalized {
		if first {
			prev = r
			first = false
			continue
		}
		key := (uint64(uint32(prev)) << 32) | uint64(uint32(r))
		grams[key]++
		prev = r
	}
	return grams, runeCount
}

func inheritDiceScore(a map[uint64]int, lenA int, b map[uint64]int, lenB int) float64 {
	if lenA == 0 || lenB == 0 {
		return 0
	}
	if lenA < 2 || lenB < 2 || a == nil || b == nil {
		return 0
	}
	smaller, larger := a, b
	if len(b) < len(a) {
		smaller, larger = b, a
	}
	intersection := 0
	for g, cntA := range smaller {
		if cntB := larger[g]; cntB > 0 {
			if cntA < cntB {
				intersection += cntA
			} else {
				intersection += cntB
			}
		}
	}
	total := (lenA - 1) + (lenB - 1)
	if total == 0 {
		return 0
	}
	return float64(2*intersection) / float64(total)
}
