package transfer

import (
	"encoding/json"
	"sort"
	"strconv"
	"strings"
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
	na := strings.Join(strings.Fields(a), " ")
	nb := strings.Join(strings.Fields(b), " ")
	if na == "" && nb == "" {
		return 1.0
	}
	if na == "" || nb == "" {
		return 0.0
	}
	if na == nb {
		return 1.0
	}
	ra := []rune(na)
	rb := []rune(nb)
	if len(ra) < 2 || len(rb) < 2 {
		return 0.0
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
	cloned := cloneGenericMap(importedBody)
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

func cloneGenericMap(src map[string]any) map[string]any {
	raw, err := json.Marshal(src)
	if err != nil {
		return src
	}
	var out map[string]any
	if err := json.Unmarshal(raw, &out); err != nil {
		return src
	}
	return out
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
	for i := 0; i < nL; i++ {
		if m, ok := existing[i].(map[string]any); ok {
			leftNodes[i] = m
			leftSig[i] = canonicalInheritSignature(m)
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
			rightSig[j] = canonicalInheritSignature(m)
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

	leftText := make([]map[string]int, nL)
	leftLen := make([]int, nL)
	rightText := make([]map[string]int, nR)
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

func canonicalInheritSignature(node map[string]any) string {
	raw, err := json.Marshal(canonicalizeInheritNode(node))
	if err != nil {
		return ""
	}
	return string(raw)
}

func canonicalizeInheritNode(value any) any {
	switch v := value.(type) {
	case []any:
		out := make([]any, 0, len(v))
		prevMarkKey := ""
		prevIsText := false
		for _, item := range v {
			c := canonicalizeInheritNode(item)
			m, ok := c.(map[string]any)
			if ok && m["type"] == "text" {
				txt, _ := m["text"].(string)
				if txt == "" {
					continue
				}
				markKey := ""
				if marks, ok := m["marks"].([]any); ok {
					rawMarks, _ := json.Marshal(marks)
					markKey = string(rawMarks)
				}
				if prevIsText && markKey == prevMarkKey {
					prev := out[len(out)-1].(map[string]any)
					prevTxt, _ := prev["text"].(string)
					prev["text"] = prevTxt + txt
					continue
				}
				out = append(out, m)
				prevMarkKey = markKey
				prevIsText = true
				continue
			}
			prevIsText = false
			prevMarkKey = ""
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
		if inheritOpacityAttrs[k] && isJSONNumEqual(v, 100) {
			continue
		}
		switch typ {
		case "paragraph":
			if k == "align" && v == "left" {
				continue
			}
			if k == "indent" && isJSONNumEqual(v, 0) {
				continue
			}
		case "heading":
			if k == "align" && v == "left" {
				continue
			}
			if k == "indent" && isJSONNumEqual(v, 0) {
				continue
			}
			if k == "numbering" && v == false {
				continue
			}
			if k == "numberingStart" && !numberingEnabled {
				continue
			}
		case "orderedList":
			if k == "start" && isJSONNumEqual(v, 1) {
				continue
			}
		case "codeBlock":
			if (k == "wrap" && v == false) ||
				(k == "collapsed" && v == false) ||
				(k == "title" && v == "") ||
				(k == "language" && v == "") {
				continue
			}
		case "documentInclude":
			if k == "headingOffset" && isJSONNumEqual(v, 0) {
				continue
			}
		case "tableCell", "tableHeader":
			if (k == "colspan" || k == "rowspan") && isJSONNumEqual(v, 1) {
				continue
			}
		case "image":
			if k == "align" && v == "left" {
				continue
			}
		case "mathBlock", "mermaidBlock", "drawingBlock":
			if k == "align" && v == "center" {
				continue
			}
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
		if len(attrs) > 0 {
			outMark["attrs"] = attrs
		}
		rawKey, _ := json.Marshal(outMark)
		key := string(rawKey)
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
	return strings.Join(strings.Fields(b.String()), " ")
}

func inheritBigramProfile(normalized string) (map[string]int, int) {
	runes := []rune(normalized)
	if len(runes) < 2 {
		return nil, len(runes)
	}
	grams := make(map[string]int, len(runes)-1)
	for i := 0; i < len(runes)-1; i++ {
		g := string(runes[i : i+2])
		grams[g]++
	}
	return grams, len(runes)
}

func inheritDiceScore(a map[string]int, lenA int, b map[string]int, lenB int) float64 {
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
