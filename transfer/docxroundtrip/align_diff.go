package docxroundtrip

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/docx"
	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

const (
	suggestedHighThreshold   = 0.75
	suggestedMediumThreshold = 0.45
	suggestedLocalWindow     = 8
)

// AnalyzeOptions configures Word round-trip parsing, alignment, diffing, and permission pre-checks.
type AnalyzeOptions struct {
	Snapshot              *ExportSnapshot
	ScopeID               string
	BaseRevision          *int
	CurrentDocument       map[string]any
	CurrentRevision       int
	CurrentSectionMeta    map[string]SectionMeta
	ExtractSectionKey     func(text string) (foreignKey, title string, ok bool)
	ExistingCommentHashes map[string]bool
	LivePolicy            *kdoc.BlockPermissionConfig
	PermissionOptions     []kdoc.PermissionOption
	IsSourceWritable      func(sourceID, specID string) bool
}

// Analyze parses edited .docx bytes in round-trip mode, restores unchanged image asset IDs,
// reconstructs freely edited sections, performs L1->L2->L3(Fenwick LCS)->L4(bigram Dice)
// alignment and three-way diffing, enforces review/pinned/scopeFilter guards, computes
// idempotent comment dedupe hashes, and isolates per-item permission violations.
func Analyze(docxBytes []byte, opts AnalyzeOptions) (*ImportReport, error) {
	parsed, err := docx.Parse(docxBytes, docx.ParseOptions{
		RoundTrip: &docx.RoundTripParseOptions{
			StripHeadingNumbers:       true,
			RelaxedCodeBlockDetection: true,
			PreferEditedImageCaption:  true,
		},
	})
	if err != nil {
		return nil, err
	}
	rt := parsed.RoundTrip
	if rt == nil {
		return nil, fmt.Errorf("transfer/docxroundtrip: missing round-trip parse metadata")
	}

	var warnings []string
	for _, w := range parsed.Warnings {
		warnings = append(warnings, string(w.Code)+": "+w.Message)
	}

	// L0 fingerprint detection: custom.xml -> core.xml <dc:description> -> manual_selection.
	fpSource := FingerprintManualSelection
	exportID := ""
	exportMode := ExportModeCollaboration
	isComposite := false
	scopeID := opts.ScopeID
	var baseRevPtr *int
	if opts.BaseRevision != nil {
		v := *opts.BaseRevision
		baseRevPtr = &v
	}
	if id := strings.TrimSpace(rt.CustomProperties["df_rt_export_id"]); id != "" {
		fpSource = FingerprintCustomXML
		exportID = id
		if m := strings.TrimSpace(rt.CustomProperties["df_rt_mode"]); m != "" {
			exportMode = ExportMode(m)
		}
		if rt.CustomProperties["df_rt_is_composite"] == "true" {
			isComposite = true
		}
		if scopeID == "" {
			scopeID = strings.TrimSpace(rt.CustomProperties["df_rt_scope_id"])
		}
		if baseRevPtr == nil {
			if revStr := strings.TrimSpace(rt.CustomProperties["df_rt_base_rev"]); revStr != "" {
				if rev, err := strconv.Atoi(revStr); err == nil {
					baseRevPtr = &rev
				}
			}
		}
	} else if id, ok := ExtractCoreFallback(rt.CoreDescription); ok {
		fpSource = FingerprintCoreFallback
		exportID = id
		warnings = append(warnings, "fingerprint_recovered_from_core_xml")
	} else {
		warnings = append(warnings, "roundtrip_fingerprint_missing")
	}

	var snapCopy *ExportSnapshot
	if opts.Snapshot != nil {
		s := *opts.Snapshot
		snapCopy = &s
		if exportID == "" {
			exportID = s.ExportID
		}
		if s.ExportMode != "" {
			exportMode = s.ExportMode
		}
		if s.IsComposite || len(s.SourceScopes) > 1 {
			isComposite = true
		}
		if scopeID == "" {
			scopeID = s.ScopeID
		}
		if baseRevPtr == nil && s.BaseRevision > 0 {
			r := s.BaseRevision
			baseRevPtr = &r
		}
	}

	// Restore original assetIds for visually unchanged images (SHA-256 + dimension/dHash).
	var assetDims map[string][2]int
	var readonlyMarkers []string
	var degradedSet map[string]bool
	if snapCopy != nil {
		assetDims = assetNaturalDims(snapCopy.AssetFingerprints)
		readonlyMarkers = snapCopy.ReadonlyMarkers
		if rawBlocks, ok := parsed.Body["content"].([]any); ok {
			RestoreImageAssetIDs(rawBlocks, parsed.ImageBytes, snapCopy.AssetFingerprints)
		}
		if len(snapCopy.DegradedBlockIDs) > 0 {
			degradedSet = make(map[string]bool, len(snapCopy.DegradedBlockIDs))
			for _, id := range snapCopy.DegradedBlockIDs {
				degradedSet[id] = true
			}
		}
	}
	if len(readonlyMarkers) == 0 {
		readonlyMarkers = []string{DefaultReadonlyMarker}
	}

	normOpts := NormalizeOptions{
		ReadonlyMarkers: readonlyMarkers,
		AssetDimsByID:   assetDims,
	}
	candidates, blockToCand, recWarnings := reconstructSections(parsed, snapCopy, opts.ExtractSectionKey, normOpts)
	warnings = append(warnings, recWarnings...)

	var baseSections []map[string]any
	if snapCopy != nil && snapCopy.BaseDocument != nil {
		baseSections = extractSectionList(snapCopy.BaseDocument)
	}
	currentDoc := opts.CurrentDocument
	if currentDoc == nil && snapCopy != nil {
		currentDoc = snapCopy.BaseDocument
	}
	currentByID := extractSectionsByID(currentDoc)

	// Build base lookup helpers.
	baseIdxByID := make(map[string]int, len(baseSections))
	baseMetaByID := make(map[string]SectionMeta, len(baseSections))
	for i, sec := range baseSections {
		id, _ := sec["id"].(string)
		baseIdxByID[id] = i
		if snapCopy != nil {
			if m, ok := snapCopy.SectionMeta[id]; ok {
				baseMetaByID[id] = m
			}
		}
	}

	// Mark sections consumed by merged_conflict so they are never falsely reported missing.
	usedBase := make([]bool, len(baseSections))
	usedCand := make([]bool, len(candidates))
	collidedConsumed := make(map[string]bool)
	for ci, cand := range candidates {
		if len(cand.collidedSectionIDs) >= 2 {
			usedCand[ci] = true
			for _, sid := range cand.collidedSectionIDs {
				collidedConsumed[sid] = true
				if bi, ok := baseIdxByID[sid]; ok {
					usedBase[bi] = true
				}
			}
		}
	}

	// Prepare normalized signatures and readable texts for L1..L4 matching.
	baseNormByIdx := make([]map[string]any, len(baseSections))
	baseSigByIdx := make([]string, len(baseSections))
	baseTextByIdx := make([]string, len(baseSections))
	for i, sec := range baseSections {
		id, _ := sec["id"].(string)
		meta := baseMetaByID[id]
		nOpts := NormalizeOptions{
			ReadonlyMarkers: readonlyMarkers,
			ReqNestingLevel: meta.ReqNestingLevel,
			AssetDimsByID:   assetDims,
		}
		norm := NormalizeSectionForCompare(sec, nOpts)
		baseNormByIdx[i] = norm
		baseSigByIdx[i] = CanonicalSectionContentSignature(norm, NormalizeOptions{})
		baseTextByIdx[i] = strings.TrimSpace(meta.Title + " " + sectionPlainText(norm))
	}

	candNormByIdx := make([]map[string]any, len(candidates))
	candSigByIdx := make([]string, len(candidates))
	candTextByIdx := make([]string, len(candidates))
	for j := range candidates {
		c := &candidates[j]
		nOpts := NormalizeOptions{
			ReadonlyMarkers: readonlyMarkers,
			ReqNestingLevel: c.reqNestingLevel,
			AssetDimsByID:   assetDims,
		}
		tmpID := c.anchorSectionID
		if tmpID == "" {
			tmpID = fmt.Sprintf("sec-imp-%d", j+1)
		}
		norm := c.toKDocSection(tmpID, nOpts)
		candNormByIdx[j] = norm
		candSigByIdx[j] = CanonicalSectionContentSignature(norm, NormalizeOptions{})
		candTextByIdx[j] = strings.TrimSpace(c.title + " " + sectionPlainText(norm))
	}

	type secPair struct {
		baseIdx int
		candIdx int
		method  MatchMethod
		score   float64
	}
	var paired []secPair

	// L1: exact _df_s_* bookmark anchor.
	for j, cand := range candidates {
		if usedCand[j] || cand.anchorSectionID == "" {
			continue
		}
		if bi, ok := baseIdxByID[cand.anchorSectionID]; ok && !usedBase[bi] {
			usedBase[bi] = true
			usedCand[j] = true
			paired = append(paired, secPair{baseIdx: bi, candIdx: j, method: MatchExactAnchor, score: 1.0})
		}
	}

	// L2: unique visible ForeignKey match among remaining unmatched sections.
	baseKeyCount := make(map[string]int)
	baseKeyIdx := make(map[string]int)
	for i, sec := range baseSections {
		if usedBase[i] {
			continue
		}
		id, _ := sec["id"].(string)
		fk := strings.TrimSpace(baseMetaByID[id].ForeignKey)
		if fk != "" {
			baseKeyCount[fk]++
			baseKeyIdx[fk] = i
		}
	}
	candKeyCount := make(map[string]int)
	candKeyIdx := make(map[string]int)
	for j, cand := range candidates {
		if usedCand[j] {
			continue
		}
		fk := strings.TrimSpace(cand.foreignKey)
		if fk != "" {
			candKeyCount[fk]++
			candKeyIdx[fk] = j
		}
	}
	for _, fk := range sortedMapKeys(baseKeyCount) {
		if baseKeyCount[fk] == 1 && candKeyCount[fk] == 1 {
			bi, ci := baseKeyIdx[fk], candKeyIdx[fk]
			if !usedBase[bi] && !usedCand[ci] {
				usedBase[bi] = true
				usedCand[ci] = true
				paired = append(paired, secPair{baseIdx: bi, candIdx: ci, method: MatchExactKey, score: 1.0})
			}
		}
	}

	// L3: exact normalized content + title signature using Fenwick LIS skeleton.
	exactBuckets := make(map[string][]int)
	for j := range candidates {
		if usedCand[j] {
			continue
		}
		sig := sectionMatchSignature(candidates[j].roleKind, candidates[j].title, candSigByIdx[j])
		exactBuckets[sig] = append(exactBuckets[sig], j)
	}
	var exactRaw []transfer.IndexPair
	for i, sec := range baseSections {
		if usedBase[i] {
			continue
		}
		id, _ := sec["id"].(string)
		meta := baseMetaByID[id]
		sig := sectionMatchSignature(meta.RoleKind, meta.Title, baseSigByIdx[i])
		for _, j := range exactBuckets[sig] {
			exactRaw = append(exactRaw, transfer.IndexPair{Left: i, Right: j, Score: 1.0})
		}
	}
	exactLIS := transfer.LongestIncreasingIndexPairs(exactRaw)
	for _, p := range exactLIS {
		if !usedBase[p.Left] && !usedCand[p.Right] {
			usedBase[p.Left] = true
			usedCand[p.Right] = true
			paired = append(paired, secPair{baseIdx: p.Left, candIdx: p.Right, method: MatchExactContent, score: 1.0})
		}
	}
	// Remaining exact content matches represent moved unchanged sections.
	for i, sec := range baseSections {
		if usedBase[i] {
			continue
		}
		id, _ := sec["id"].(string)
		meta := baseMetaByID[id]
		sig := sectionMatchSignature(meta.RoleKind, meta.Title, baseSigByIdx[i])
		for _, j := range exactBuckets[sig] {
			if !usedCand[j] {
				usedBase[i] = true
				usedCand[j] = true
				paired = append(paired, secPair{baseIdx: i, candIdx: j, method: MatchExactContent, score: 1.0})
				break
			}
		}
	}

	// L4: bigram Dice similarity (local window +-8 first, then global Top-1 fallback).
	skelPairs := make([]transfer.IndexPair, 0, len(paired))
	for _, p := range paired {
		skelPairs = append(skelPairs, transfer.IndexPair{Left: p.baseIdx, Right: p.candIdx})
	}
	skeleton := transfer.LongestIncreasingIndexPairs(skelPairs)
	projectCand := func(bi int) int {
		if len(skeleton) == 0 {
			if len(baseSections) <= 1 || len(candidates) <= 1 {
				return bi
			}
			return bi * (len(candidates) - 1) / (len(baseSections) - 1)
		}
		prevL, prevR := -1, -1
		nextL, nextR := len(baseSections), len(candidates)
		for _, s := range skeleton {
			if s.Left < bi {
				prevL, prevR = s.Left, s.Right
			} else {
				nextL, nextR = s.Left, s.Right
				break
			}
		}
		span := nextL - prevL
		if span < 1 {
			span = 1
		}
		return prevR + (bi-prevL)*(nextR-prevR)/span
	}

	type diceCand struct {
		baseIdx int
		candIdx int
		score   float64
		dist    int
		local   bool
	}
	var l4Local, l4Global []diceCand
	for i := range baseSections {
		if usedBase[i] {
			continue
		}
		proj := projectCand(i)
		for j := range candidates {
			if usedCand[j] {
				continue
			}
			sim := transfer.BigramDiceSimilarity(baseTextByIdx[i], candTextByIdx[j])
			if sim < suggestedMediumThreshold {
				continue
			}
			dist := absInt(proj - j)
			dc := diceCand{baseIdx: i, candIdx: j, score: sim, dist: dist, local: dist <= suggestedLocalWindow}
			if dc.local {
				l4Local = append(l4Local, dc)
			} else {
				l4Global = append(l4Global, dc)
			}
		}
	}
	sortDice := func(s []diceCand) {
		sort.Slice(s, func(a, b int) bool {
			if s[a].score != s[b].score {
				return s[a].score > s[b].score
			}
			if s[a].dist != s[b].dist {
				return s[a].dist < s[b].dist
			}
			if s[a].baseIdx != s[b].baseIdx {
				return s[a].baseIdx < s[b].baseIdx
			}
			return s[a].candIdx < s[b].candIdx
		})
	}
	sortDice(l4Local)
	sortDice(l4Global)
	for _, list := range [][]diceCand{l4Local, l4Global} {
		for _, dc := range list {
			if usedBase[dc.baseIdx] || usedCand[dc.candIdx] {
				continue
			}
			usedBase[dc.baseIdx] = true
			usedCand[dc.candIdx] = true
			method := MatchSuggestedMedium
			if dc.score >= suggestedHighThreshold {
				method = MatchSuggestedHigh
			}
			paired = append(paired, secPair{baseIdx: dc.baseIdx, candIdx: dc.candIdx, method: method, score: dc.score})
		}
	}

	// Determine moved sections strictly from L1/L2/L3 matched order via Fenwick LIS.
	stablePairs := make([]transfer.IndexPair, 0, len(paired))
	for _, p := range paired {
		if p.method == MatchExactAnchor || p.method == MatchExactKey || p.method == MatchExactContent {
			stablePairs = append(stablePairs, transfer.IndexPair{Left: p.baseIdx, Right: p.candIdx})
		}
	}
	stableLIS := transfer.LongestIncreasingIndexPairs(stablePairs)
	inLIS := make(map[int]bool, len(stableLIS))
	for _, p := range stableLIS {
		inLIS[p.Left] = true
	}

	// Map candidate index -> paired baseSectionID (for comments and previous_fallback_next).
	candToBaseID := make(map[int]string, len(paired))
	pairByCand := make(map[int]secPair, len(paired))
	pairByBase := make(map[int]secPair, len(paired))
	for _, p := range paired {
		id, _ := baseSections[p.baseIdx]["id"].(string)
		candToBaseID[p.candIdx] = id
		pairByCand[p.candIdx] = p
		pairByBase[p.baseIdx] = p
	}

	// Build allowed whitelist for ScopeFilter (subset round-trip).
	hasObjectFilter := snapCopy != nil && snapCopy.ScopeFilter != nil && len(snapCopy.ScopeFilter.ExportedObjectIDs) > 0
	exportedObjSet := make(map[string]bool)
	if hasObjectFilter {
		for _, oid := range snapCopy.ScopeFilter.ExportedObjectIDs {
			exportedObjSet[oid] = true
		}
		warnings = append(warnings, "scope_filter_active")
	}

	reviewMode := exportMode == ExportModeReview
	if reviewMode {
		warnings = append(warnings, "review_mode_body_changes_ignored")
	}

	var items []ItemDiff
	itemSeq := 0
	nextItemID := func() string {
		itemSeq++
		return fmt.Sprintf("rt-item-%d", itemSeq)
	}

	// Emit items following imported document order (then missing base sections).
	for ci := range candidates {
		cand := &candidates[ci]
		if len(cand.collidedSectionIDs) >= 2 {
			item := ItemDiff{
				ItemID:             nextItemID(),
				Kind:               ChangeMergedConflict,
				CollidedSectionIDs: cand.collidedSectionIDs,
				ImportedSection:    candNormByIdx[ci],
				RoleKind:           cand.roleKind,
				DefaultSelected:    false,
			}
			for _, sid := range cand.collidedSectionIDs {
				if meta, ok := baseMetaByID[sid]; ok && isSectionPinned(snapCopy, meta) {
					item.IncludeMode = IncludeModePinned
					item.SourceID = meta.SourceID
					item.TargetSpecID = meta.SourceSpecID
					item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
						BlockID: strPtr(sid),
						Code:    CodePinnedSourceReadonly,
						Path:    "/section/" + sid,
						Message: fmt.Sprintf("Section '%s' belongs to a pinned read-only source", sid),
					})
				}
			}
			items = append(items, item)
			continue
		}

		if p, ok := pairByCand[ci]; ok {
			baseSec := baseSections[p.baseIdx]
			baseID, _ := baseSec["id"].(string)
			baseMeta := baseMetaByID[baseID]
			curSec := currentByID[baseID]
			curNorm := NormalizeSectionForCompare(curSec, NormalizeOptions{
				ReadonlyMarkers: readonlyMarkers,
				ReqNestingLevel: baseMeta.ReqNestingLevel,
				AssetDimsByID:   assetDims,
			})
			curSig := CanonicalSectionContentSignature(curNorm, NormalizeOptions{})
			baseSig := baseSigByIdx[p.baseIdx]
			impSig := candSigByIdx[ci]

			impTitleChanged := cand.hasTitleHeader && (cand.title != baseMeta.Title || (cand.foreignKey != "" && cand.foreignKey != baseMeta.ForeignKey))
			curTitleChanged := false
			if curMeta, hasCurMeta := opts.CurrentSectionMeta[baseID]; hasCurMeta {
				curTitleChanged = curMeta.Title != baseMeta.Title || curMeta.ForeignKey != baseMeta.ForeignKey
			}
			prevBaseID, nextBaseID := neighborBaseIDs(ci, len(candidates), candToBaseID)

			impChanged := impSig != baseSig || impTitleChanged
			curChanged := (curSec != nil && curSig != baseSig) || curTitleChanged

			titlesEqual := true
			if curMeta, hasCurMeta := opts.CurrentSectionMeta[baseID]; hasCurMeta && cand.hasTitleHeader {
				titlesEqual = curMeta.Title == cand.title && (cand.foreignKey == "" || cand.foreignKey == curMeta.ForeignKey)
			} else if impTitleChanged != curTitleChanged {
				titlesEqual = false
			}

			var kind ChangeKind
			switch {
			case p.method == MatchSuggestedHigh || p.method == MatchSuggestedMedium:
				kind = ChangeSuggestedPair
			case !impChanged:
				kind = ChangeUnchanged
			case !curChanged:
				kind = ChangeModified
			case curSig == impSig && titlesEqual:
				kind = ChangeConverged
			default:
				kind = ChangeConflict
			}

			moved := (p.method == MatchExactAnchor || p.method == MatchExactKey || p.method == MatchExactContent) && !inLIS[p.baseIdx]
			degraded := sectionHasDegradedBlock(baseSec, degradedSet)
			rewriteRatio := 0.0
			if impChanged {
				sim := transfer.BigramDiceSimilarity(baseTextByIdx[p.baseIdx], candTextByIdx[ci])
				rewriteRatio = 1.0 - sim
			}

			impForDiff := kdocclone.CloneMap(candNormByIdx[ci])
			impForDiff["id"] = baseID
			// Align base/imported child block IDs directly at section level so
			// PinnedRightToLeftID (_df_b_* indices) matches section children 1:1.
			impAlignedSec := transfer.InheritBlockIDsWithOptions(baseNormByIdx[p.baseIdx], impForDiff, transfer.InheritBlockIDOptions{
				PinnedRightToLeftID: cand.blockBookmarks,
				PositionalFallback:  true,
			})
			if impAlignedSec == nil {
				impAlignedSec = impForDiff
			}
			impAlignedSec["id"] = baseID
			summary := computeBlockDiffSummary(baseNormByIdx[p.baseIdx], impAlignedSec)

			pinned := isSectionPinned(snapCopy, baseMeta)
			item := ItemDiff{
				ItemID:             nextItemID(),
				Kind:               kind,
				MatchMethod:        p.method,
				Similarity:         p.score,
				BaseSectionID:      baseID,
				BaseObjectID:       baseMeta.ObjectID,
				RoleKind:           baseMeta.RoleKind,
				ForeignKey:         firstNonEmpty(baseMeta.ForeignKey, cand.foreignKey),
				ImportedTitle:      cand.title,
				ImportedForeignKey: cand.foreignKey,
				ImportedBlockPins:  cand.blockBookmarks,
				TargetSpecID:       baseMeta.SourceSpecID,
				SourceID:           baseMeta.SourceID,
				IncludeMode:        effectiveIncludeMode(snapCopy, baseMeta),
				Moved:              moved,
				RewriteRatio:       rewriteRatio,
				DegradedWarning:    degraded,
				BaseSection:        baseNormByIdx[p.baseIdx],
				ImportedSection:    impForDiff,
				CurrentSection:     curNorm,
				BlockDiffSummary:   summary,
				DefaultSelected:    false,
				insertAfterBaseID:  prevBaseID,
				insertBeforeBaseID: nextBaseID,
			}

			if reviewMode {
				item.DefaultSelected = false
				if kind != ChangeUnchanged {
					item.Kind = ChangeUnchanged
					item.Moved = false
					item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
						BlockID: strPtr(baseID),
						Code:    CodeReviewModeReadonly,
						Path:    "/section/" + baseID,
						Message: "Review-mode imports ignore body and outline modifications",
					})
				}
			} else if pinned && (kind == ChangeModified || kind == ChangeConflict || kind == ChangeSuggestedPair || moved) {
				item.DefaultSelected = false
				item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
					BlockID: strPtr(baseID),
					Code:    CodePinnedSourceReadonly,
					Path:    "/section/" + baseID,
					Message: fmt.Sprintf("Section '%s' belongs to a pinned read-only source", baseID),
				})
			} else if kind == ChangeModified && !degraded {
				item.DefaultSelected = true
			}

			items = append(items, item)
			continue
		}

		// Unmatched imported candidate -> added.
		prevBaseID, nextBaseID := neighborBaseIDs(ci, len(candidates), candToBaseID)
		targetSpecID, sourceID, incMode, ambiguous := resolveAddedBoundary(
			ci, len(candidates), candToBaseID, baseMetaByID, snapCopy, isComposite, scopeID, opts.IsSourceWritable,
		)
		item := ItemDiff{
			ItemID:             nextItemID(),
			Kind:               ChangeAdded,
			RoleKind:           cand.roleKind,
			ForeignKey:         cand.foreignKey,
			ImportedTitle:      cand.title,
			ImportedForeignKey: cand.foreignKey,
			TargetSpecID:       targetSpecID,
			SourceID:           sourceID,
			IncludeMode:        incMode,
			BoundaryAmbiguous:  ambiguous,
			ImportedSection:    candNormByIdx[ci],
			DefaultSelected:    false,
			insertAfterBaseID:  prevBaseID,
			insertBeforeBaseID: nextBaseID,
		}
		if reviewMode {
			item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
				BlockID: nil,
				Code:    CodeReviewModeReadonly,
				Path:    "/content",
				Message: "Review-mode imports ignore newly added sections",
			})
		}
		items = append(items, item)
	}

	// Emit missing base sections (respecting ScopeFilter.ExportedObjectIDs!).
	for bi, baseSec := range baseSections {
		if usedBase[bi] {
			continue
		}
		baseID, _ := baseSec["id"].(string)
		if collidedConsumed[baseID] {
			continue
		}
		meta := baseMetaByID[baseID]
		if hasObjectFilter && !exportedObjSet[meta.ObjectID] && !exportedObjSet[baseID] {
			continue
		}
		item := ItemDiff{
			ItemID:          nextItemID(),
			Kind:            ChangeMissing,
			BaseSectionID:   baseID,
			BaseObjectID:    meta.ObjectID,
			RoleKind:        meta.RoleKind,
			ForeignKey:      meta.ForeignKey,
			TargetSpecID:    meta.SourceSpecID,
			SourceID:        meta.SourceID,
			IncludeMode:     effectiveIncludeMode(snapCopy, meta),
			BaseSection:     baseNormByIdx[bi],
			CurrentSection:  NormalizeSectionForCompare(currentByID[baseID], NormalizeOptions{ReadonlyMarkers: readonlyMarkers, ReqNestingLevel: meta.ReqNestingLevel, AssetDimsByID: assetDims}),
			DegradedWarning: sectionHasDegradedBlock(baseSec, degradedSet),
			DefaultSelected: false,
		}
		if reviewMode {
			item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
				BlockID: strPtr(baseID),
				Code:    CodeReviewModeReadonly,
				Path:    "/section/" + baseID,
				Message: "Review-mode imports ignore missing sections",
			})
		} else if isSectionPinned(snapCopy, meta) {
			item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
				BlockID: strPtr(baseID),
				Code:    CodePinnedSourceReadonly,
				Path:    "/section/" + baseID,
				Message: fmt.Sprintf("Section '%s' belongs to a pinned read-only source", baseID),
			})
		}
		items = append(items, item)
	}

	// Build idempotent CommentDelta entries with dedupeHash.
	comments := buildCommentDeltas(rt.Comments, blockToCand, candToBaseID, candidates, baseMetaByID, opts.ExistingCommentHashes)

	// Run single-item isolated live permission pre-checks when LivePolicy is provided.
	if opts.LivePolicy != nil && currentDoc != nil && !reviewMode {
		applyPermissionPreChecks(items, currentDoc, *opts.LivePolicy, opts.PermissionOptions)
	}

	// Recompute summary.
	var summary ImportReportSummary
	for _, it := range items {
		switch it.Kind {
		case ChangeUnchanged:
			summary.Unchanged++
		case ChangeModified:
			summary.Modified++
		case ChangeAdded:
			summary.Added++
		case ChangeMissing:
			summary.Missing++
		case ChangeConflict:
			summary.Conflict++
		case ChangeSuggestedPair:
			summary.SuggestedPair++
		case ChangeMergedConflict:
			summary.MergedConflict++
		}
		if it.Moved {
			summary.Moved++
		}
		if len(it.PermissionViolations) > 0 {
			summary.PermissionDenied++
		}
	}
	for _, cm := range comments {
		if !cm.AlreadyImported {
			summary.CommentsNew++
		}
	}

	return &ImportReport{
		ProtocolVersion:   ProtocolVersion,
		SourceFormat:      "docx",
		ExportMode:        exportMode,
		ExportID:          exportID,
		ScopeType:         ScopeTypeSpecification,
		IsComposite:       isComposite,
		ScopeID:           scopeID,
		BaseRevision:      baseRevPtr,
		CurrentRevision:   opts.CurrentRevision,
		FingerprintSource: fpSource,
		Warnings:          warnings,
		Items:             items,
		Comments:          comments,
		Summary:           summary,
		snapshot:          snapCopy,
	}, nil
}

func sectionMatchSignature(role RoleKind, title, bodySig string) string {
	return string(role) + "|" + strings.TrimSpace(title) + "|" + bodySig
}

func sectionHasDegradedBlock(sec map[string]any, degraded map[string]bool) bool {
	if sec == nil || len(degraded) == 0 {
		return false
	}
	found := false
	var walk func(node any)
	walk = func(node any) {
		if found {
			return
		}
		switch v := node.(type) {
		case map[string]any:
			if id, _ := v["id"].(string); id != "" && degraded[id] {
				found = true
				return
			}
			if ch, ok := v["content"].([]any); ok {
				for _, c := range ch {
					walk(c)
				}
			}
		case []any:
			for _, c := range v {
				walk(c)
			}
		}
	}
	walk(sec)
	return found
}

func computeBlockDiffSummary(baseSec, impSec map[string]any) *BlockDiffSummary {
	baseChildren, _ := baseSec["content"].([]any)
	impChildren, _ := impSec["content"].([]any)
	baseByID := make(map[string]int, len(baseChildren))
	baseSig := make(map[string]string, len(baseChildren))
	for i, raw := range baseChildren {
		if m, ok := raw.(map[string]any); ok {
			if id, _ := m["id"].(string); id != "" {
				baseByID[id] = i
				baseSig[id] = transfer.CanonicalBlockSignature(m)
			}
		}
	}
	summary := &BlockDiffSummary{}
	seen := make(map[string]bool, len(impChildren))
	var orderPairs []transfer.IndexPair
	for j, raw := range impChildren {
		m, ok := raw.(map[string]any)
		if !ok {
			continue
		}
		id, _ := m["id"].(string)
		bi, exists := baseByID[id]
		if !exists {
			summary.Added++
			continue
		}
		seen[id] = true
		orderPairs = append(orderPairs, transfer.IndexPair{Left: bi, Right: j})
		if transfer.CanonicalBlockSignature(m) != baseSig[id] {
			summary.Modified++
		}
	}
	for id := range baseByID {
		if !seen[id] {
			summary.Removed++
		}
	}
	lis := transfer.LongestIncreasingIndexPairs(orderPairs)
	summary.Moved = len(orderPairs) - len(lis)
	return summary
}

func neighborBaseIDs(ci, total int, candToBase map[int]string) (prevID, nextID string) {
	for i := ci - 1; i >= 0; i-- {
		if id, ok := candToBase[i]; ok && id != "" {
			prevID = id
			break
		}
	}
	for i := ci + 1; i < total; i++ {
		if id, ok := candToBase[i]; ok && id != "" {
			nextID = id
			break
		}
	}
	return prevID, nextID
}

func resolveAddedBoundary(
	ci, total int,
	candToBase map[int]string,
	baseMeta map[string]SectionMeta,
	snap *ExportSnapshot,
	isComposite bool,
	defaultSpecID string,
	isWritable func(sourceID, specID string) bool,
) (targetSpecID, sourceID string, incMode IncludeMode, ambiguous bool) {
	if !isComposite {
		return defaultSpecID, "", IncludeModeOwn, false
	}
	checkMeta := func(meta SectionMeta) (string, string, IncludeMode, bool) {
		if meta.SourceSpecID == "" {
			return "", "", "", false
		}
		if isSectionPinned(snap, meta) {
			return "", "", "", false
		}
		if isWritable != nil && !isWritable(meta.SourceID, meta.SourceSpecID) {
			return "", "", "", false
		}
		return meta.SourceSpecID, meta.SourceID, effectiveIncludeMode(snap, meta), true
	}
	// previous_fallback_next: prefer nearest writable non-pinned predecessor, then successor.
	for i := ci - 1; i >= 0; i-- {
		if id, ok := candToBase[i]; ok {
			if specID, srcID, mode, ok := checkMeta(baseMeta[id]); ok {
				return specID, srcID, mode, false
			}
			break
		}
	}
	for i := ci + 1; i < total; i++ {
		if id, ok := candToBase[i]; ok {
			if specID, srcID, mode, ok := checkMeta(baseMeta[id]); ok {
				return specID, srcID, mode, false
			}
			break
		}
	}
	return "", "", "", true
}

func buildCommentDeltas(
	rawComments []docx.RoundTripComment,
	blockToCand map[int]int,
	candToBase map[int]string,
	candidates []reconstructedSection,
	baseMetaByID map[string]SectionMeta,
	existingHashes map[string]bool,
) []CommentDelta {
	if len(rawComments) == 0 {
		return nil
	}
	out := make([]CommentDelta, 0, len(rawComments))
	for _, cm := range rawComments {
		targetSecID := ""
		targetObjID := ""
		if cm.Anchored && cm.StartBlock >= 0 {
			if ci, ok := blockToCand[cm.StartBlock]; ok {
				if sid, ok := candToBase[ci]; ok && sid != "" {
					targetSecID = sid
					targetObjID = baseMetaByID[sid].ObjectID
				} else if ci < len(candidates) && len(candidates[ci].collidedSectionIDs) > 0 {
					targetSecID = candidates[ci].collidedSectionIDs[0]
					targetObjID = baseMetaByID[targetSecID].ObjectID
				}
			}
		}
		targetKey := firstNonEmpty(targetObjID, targetSecID, "document")
		hash := ComputeCommentDedupeHash(targetKey, cm.Author, cm.Date, cm.Text)
		out = append(out, CommentDelta{
			ExternalCommentID: cm.ID,
			ImportedAuthor:    cm.Author,
			ImportedInitials:  cm.Initials,
			ImportedCreatedAt: cm.Date,
			Text:              cm.Text,
			TargetSectionID:   targetSecID,
			TargetObjectID:    targetObjID,
			DedupeHash:        hash,
			AlreadyImported:   existingHashes[hash],
		})
	}
	return out
}

// ComputeCommentDedupeHash builds an idempotent SHA-256 hash over
// (targetID, author, createdAt, normalizedText).
func ComputeCommentDedupeHash(targetID, author, createdAt, text string) string {
	payload := strings.Join([]string{
		"df-rt-comment-v1",
		strings.TrimSpace(targetID),
		strings.TrimSpace(author),
		strings.TrimSpace(createdAt),
		normalizeCommentDedupeText(text),
	}, "|")
	sum := sha256.Sum256([]byte(payload))
	return hex.EncodeToString(sum[:])
}

func wrapDoc(sec map[string]any) map[string]any {
	return map[string]any{
		"schema":  "kdoc",
		"version": float64(1),
		"type":    "document",
		"content": []any{sec},
	}
}

func strPtr(s string) *string {
	v := s
	return &v
}
