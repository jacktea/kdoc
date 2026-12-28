package docxroundtrip

import (
	"fmt"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
	"github.com/jacktea/kdoc/transfer/internal/kdocclone"
)

// ApplyOptions configures final permission verification when constructing nextDoc.
type ApplyOptions struct {
	Snapshot          *ExportSnapshot
	LivePolicy        kdoc.BlockPermissionConfig
	PermissionOptions []kdoc.PermissionOption
}

// ApplyItemResult records the outcome of single-item isolation for one ApplyDecision.
type ApplyItemResult struct {
	ItemID     string                `json:"itemId"`
	Accepted   bool                  `json:"accepted"`
	Violations []PermissionViolation `json:"violations,omitempty"`
}

// ApplyValidationResult holds isolated per-item results and the full-document final check.
type ApplyValidationResult struct {
	OK              bool                  `json:"ok"`
	FinalNextDoc    map[string]any        `json:"finalNextDoc,omitempty"`
	ItemResults     []ApplyItemResult     `json:"itemResults"`
	FinalViolations []PermissionViolation `json:"finalViolations,omitempty"`
}

func effectiveIncludeMode(snap *ExportSnapshot, meta SectionMeta) IncludeMode {
	if snap != nil && meta.SourceID != "" {
		if src, ok := snap.SourceScopes[meta.SourceID]; ok && src.IncludeMode != "" {
			return src.IncludeMode
		}
	}
	return meta.IncludeMode
}

func isSectionPinned(snap *ExportSnapshot, meta SectionMeta) bool {
	if meta.IncludeMode == IncludeModePinned {
		return true
	}
	if snap == nil {
		return false
	}
	if meta.SourceID != "" {
		if src, ok := snap.SourceScopes[meta.SourceID]; ok && src.IncludeMode == IncludeModePinned {
			return true
		}
	}
	if meta.SourceSpecID != "" && len(snap.SourceScopes) > 0 {
		sawPinned := false
		sawWritable := false
		for _, src := range snap.SourceScopes {
			if src.SpecID == meta.SourceSpecID {
				if src.IncludeMode == IncludeModePinned {
					sawPinned = true
				} else {
					sawWritable = true
				}
			}
		}
		if sawPinned && !sawWritable {
			return true
		}
	}
	return false
}

func collectAllDocIDs(doc map[string]any) map[string]bool {
	used := make(map[string]bool)
	var walk func(node any)
	walk = func(node any) {
		switch v := node.(type) {
		case map[string]any:
			if id, _ := v["id"].(string); id != "" {
				used[id] = true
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
	walk(doc)
	return used
}

func convertKDocViolations(in []kdoc.PermissionViolation) []PermissionViolation {
	if len(in) == 0 {
		return nil
	}
	out := make([]PermissionViolation, len(in))
	for i, v := range in {
		out[i] = PermissionViolation{
			BlockID: v.BlockID,
			Code:    v.Code,
			Path:    v.Path,
			Message: v.Message,
		}
	}
	return out
}

func applyPermissionPreChecks(
	items []ItemDiff,
	currentDoc map[string]any,
	livePolicy kdoc.BlockPermissionConfig,
	permOpts []kdoc.PermissionOption,
) {
	allIDs := collectAllDocIDs(currentDoc)
	for i := range items {
		it := &items[i]
		if len(it.PermissionViolations) > 0 {
			it.DefaultSelected = false
			continue
		}
		var dec ApplyDecision
		switch it.Kind {
		case ChangeModified:
			dec = ApplyDecision{ItemID: it.ItemID, Action: ActionApplyImported, ApplyMove: false}
		case ChangeAdded:
			dec = ApplyDecision{ItemID: it.ItemID, Action: ActionCreateNew}
		case ChangeMissing:
			dec = ApplyDecision{ItemID: it.ItemID, Action: ActionDetachHierarchy}
		default:
			continue
		}
		candidate, err := buildSingleCandidateDoc(currentDoc, *it, dec, allIDs)
		if err != nil {
			it.DefaultSelected = false
			it.PermissionViolations = append(it.PermissionViolations, PermissionViolation{
				BlockID: nullableID(it.BaseSectionID),
				Code:    "candidate_build_error",
				Path:    "/section/" + it.BaseSectionID,
				Message: err.Error(),
			})
			continue
		}
		res := kdoc.ValidateBlockPermissionChanges(currentDoc, candidate, livePolicy, permOpts...)
		if !res.OK {
			it.DefaultSelected = false
			it.PermissionViolations = convertKDocViolations(res.Violations)
		}
	}
}

// BuildAndValidateNextDocument executes the mandatory two-step real-time permission gate:
//  1. Hard-block review-mode body changes and pinned composite sources (code=pinned_source_readonly)
//     regardless of live HEAD write permissions.
//  2. Inherit child block IDs inside every paired section BEFORE calling ValidateBlockPermissionChanges,
//     replace in-place when applyMove==false (so concurrent moves never false-reject), isolate
//     per-item violations (covering modified/missing/moved/added), and finally run a full-document
//     ValidateBlockPermissionChanges check on finalNextDoc.
func BuildAndValidateNextDocument(
	report *ImportReport,
	currentDoc map[string]any,
	decisions []ApplyDecision,
	opts ApplyOptions,
) (*ApplyValidationResult, error) {
	if report == nil || currentDoc == nil {
		return nil, fmt.Errorf("transfer/docxroundtrip: report and currentDoc are required")
	}
	snap := opts.Snapshot
	if snap == nil {
		snap = report.snapshot
	}
	itemByID := make(map[string]ItemDiff, len(report.Items))
	for _, it := range report.Items {
		itemByID[it.ItemID] = it
	}

	out := &ApplyValidationResult{
		OK:          true,
		ItemResults: make([]ApplyItemResult, 0, len(decisions)),
	}

	baseIDs := collectAllDocIDs(currentDoc)
	var accepted []struct {
		item ItemDiff
		dec  ApplyDecision
	}

	for _, dec := range decisions {
		if dec.Action == ActionKeepCurrent || dec.Action == ActionConvertToComment || dec.Action == ActionMarkDeprecated {
			out.ItemResults = append(out.ItemResults, ApplyItemResult{ItemID: dec.ItemID, Accepted: true})
			continue
		}
		it, ok := itemByID[dec.ItemID]
		if !ok {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nil, Code: "unknown_item", Path: "", Message: fmt.Sprintf("item %q not found in report", dec.ItemID),
				}},
			})
			continue
		}
		if report.ExportMode == ExportModeReview {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nullableID(it.BaseSectionID),
					Code:    CodeReviewModeReadonly,
					Path:    "/section/" + it.BaseSectionID,
					Message: "Review-mode imports forbid modifying document body or outline",
				}},
			})
			continue
		}
		if itemIsPinned(snap, it, dec.TargetBaseSectionID) {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nullableID(firstNonEmpty(dec.TargetBaseSectionID, it.BaseSectionID)),
					Code:    CodePinnedSourceReadonly,
					Path:    "/section/" + firstNonEmpty(dec.TargetBaseSectionID, it.BaseSectionID),
					Message: "Pinned source sections are unconditionally read-only regardless of HEAD permissions",
				}},
			})
			continue
		}
		if it.Kind == ChangeMergedConflict && dec.Action == ActionApplyImported && dec.MergedSection == nil {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nullableID(strings.Join(it.CollidedSectionIDs, ",")),
					Code:    "merged_conflict_requires_resolution",
					Path:    "/content",
					Message: "Merged bookmark conflict requires an explicit mergedSection",
				}},
			})
			continue
		}

		// Step 1: Single-item isolated candidateDoc validation against currentDoc.
		candidate, err := buildSingleCandidateDoc(currentDoc, it, dec, baseIDs)
		if err != nil {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nullableID(it.BaseSectionID), Code: "candidate_build_error", Path: "", Message: err.Error(),
				}},
			})
			continue
		}
		res := kdoc.ValidateBlockPermissionChanges(currentDoc, candidate, opts.LivePolicy, opts.PermissionOptions...)
		if !res.OK {
			out.OK = false
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:     dec.ItemID,
				Accepted:   false,
				Violations: convertKDocViolations(res.Violations),
			})
			continue
		}
		out.ItemResults = append(out.ItemResults, ApplyItemResult{ItemID: dec.ItemID, Accepted: true})
		accepted = append(accepted, struct {
			item ItemDiff
			dec  ApplyDecision
		}{item: it, dec: dec})
	}

	// Step 2: Merge all accepted items into finalNextDoc and execute full-document final check.
	finalDoc := kdocclone.CloneMap(currentDoc)
	usedIDs := collectAllDocIDs(finalDoc)
	for _, entry := range accepted {
		var err error
		finalDoc, err = applyItemMutation(finalDoc, entry.item, entry.dec, usedIDs)
		if err != nil {
			out.OK = false
			out.FinalViolations = append(out.FinalViolations, PermissionViolation{
				BlockID: nullableID(entry.item.BaseSectionID), Code: "apply_error", Path: "", Message: err.Error(),
			})
			return out, nil
		}
		for id := range collectAllDocIDs(finalDoc) {
			usedIDs[id] = true
		}
	}

	finalCheck := kdoc.ValidateBlockPermissionChanges(currentDoc, finalDoc, opts.LivePolicy, opts.PermissionOptions...)
	if !finalCheck.OK {
		out.OK = false
		out.FinalViolations = convertKDocViolations(finalCheck.Violations)
	}
	out.FinalNextDoc = finalDoc
	return out, nil
}

func itemIsPinned(snap *ExportSnapshot, it ItemDiff, overrideBaseID string) bool {
	if it.IncludeMode == IncludeModePinned {
		return true
	}
	if snap == nil {
		return false
	}
	if overrideBaseID != "" {
		if meta, ok := snap.SectionMeta[overrideBaseID]; ok && isSectionPinned(snap, meta) {
			return true
		}
	}
	if it.BaseSectionID != "" {
		if meta, ok := snap.SectionMeta[it.BaseSectionID]; ok && isSectionPinned(snap, meta) {
			return true
		}
	}
	if it.SourceID != "" {
		if src, ok := snap.SourceScopes[it.SourceID]; ok && src.IncludeMode == IncludeModePinned {
			return true
		}
	}
	for _, cid := range it.CollidedSectionIDs {
		if meta, ok := snap.SectionMeta[cid]; ok && isSectionPinned(snap, meta) {
			return true
		}
	}
	return false
}

func buildSingleCandidateDoc(currentDoc map[string]any, it ItemDiff, dec ApplyDecision, reservedIDs map[string]bool) (map[string]any, error) {
	used := make(map[string]bool, len(reservedIDs))
	for k, v := range reservedIDs {
		used[k] = v
	}
	return applyItemMutation(kdocclone.CloneMap(currentDoc), it, dec, used)
}

func applyItemMutation(doc map[string]any, it ItemDiff, dec ApplyDecision, usedIDs map[string]bool) (map[string]any, error) {
	content, _ := doc["content"].([]any)
	findIdx := func(targetID string) int {
		for i, raw := range content {
			if m, ok := raw.(map[string]any); ok && m["id"] == targetID {
				return i
			}
		}
		return -1
	}

	switch dec.Action {
	case ActionDetachHierarchy:
		targetID := firstNonEmpty(dec.TargetBaseSectionID, it.BaseSectionID)
		idx := findIdx(targetID)
		if idx < 0 {
			return doc, nil
		}
		next := make([]any, 0, len(content)-1)
		next = append(next, content[:idx]...)
		next = append(next, content[idx+1:]...)
		doc["content"] = next
		return doc, nil

	case ActionCreateNew:
		newSec := kdocclone.CloneMap(dec.MergedSection)
		if newSec == nil {
			newSec = kdocclone.CloneMap(it.ImportedSection)
		}
		if newSec == nil {
			return nil, fmt.Errorf("missing importedSection for added item %q", it.ItemID)
		}
		// Ensure every ID inside the newly added section is fresh and globally collision-free.
		alloc := transfer.NewBlockIDAllocatorWithUsed(usedIDs)
		assignFreshSectionIDs(newSec, alloc)
		insertAt := len(content)
		if it.insertAfterBaseID != "" {
			if idx := findIdx(it.insertAfterBaseID); idx >= 0 {
				insertAt = idx + 1
			} else if it.insertBeforeBaseID != "" {
				if bi := findIdx(it.insertBeforeBaseID); bi >= 0 {
					insertAt = bi
				}
			}
		} else if it.insertBeforeBaseID != "" {
			if bi := findIdx(it.insertBeforeBaseID); bi >= 0 {
				insertAt = bi
			}
		}
		next := make([]any, 0, len(content)+1)
		next = append(next, content[:insertAt]...)
		next = append(next, newSec)
		next = append(next, content[insertAt:]...)
		doc["content"] = next
		return doc, nil

	case ActionApplyImported, ActionPairWithBase:
		targetID := firstNonEmpty(dec.TargetBaseSectionID, it.BaseSectionID)
		idx := findIdx(targetID)
		if idx < 0 {
			return nil, fmt.Errorf("target section %q not found in currentDoc", targetID)
		}
		curSec, _ := content[idx].(map[string]any)
		srcSec := kdocclone.CloneMap(dec.MergedSection)
		if srcSec == nil {
			srcSec = kdocclone.CloneMap(it.ImportedSection)
		}
		if srcSec == nil {
			return nil, fmt.Errorf("missing importedSection for item %q", it.ItemID)
		}
		srcSec["id"] = targetID
		// Mandatory child block ID inheritance at section level BEFORE ValidateBlockPermissionChanges
		// so PinnedRightToLeftID (_df_b_* child indices) aligns directly to section children.
		inheritedSec := transfer.InheritBlockIDsWithOptions(
			curSec,
			srcSec,
			transfer.InheritBlockIDOptions{
				PinnedRightToLeftID: it.ImportedBlockPins,
				ExternalUsedIDs:     usedIDs,
				PositionalFallback:  true,
			},
		)
		if inheritedSec == nil {
			return nil, fmt.Errorf("failed to inherit block IDs for item %q", it.ItemID)
		}
		inheritedSec["id"] = targetID
		if !dec.ApplyMove {
			// Replace strictly in-place at currentDoc position so concurrent moves never false-reject.
			content[idx] = inheritedSec
			doc["content"] = content
			return doc, nil
		}
		// ApplyMove == true: reposition relative to predecessor/successor when present.
		without := make([]any, 0, len(content)-1)
		without = append(without, content[:idx]...)
		without = append(without, content[idx+1:]...)
		destIdx := idx
		if it.insertAfterBaseID != "" {
			for k, raw := range without {
				if m, ok := raw.(map[string]any); ok && m["id"] == it.insertAfterBaseID {
					destIdx = k + 1
					break
				}
			}
		} else if it.insertBeforeBaseID != "" {
			for k, raw := range without {
				if m, ok := raw.(map[string]any); ok && m["id"] == it.insertBeforeBaseID {
					destIdx = k
					break
				}
			}
		} else if it.Moved && idx == 0 && len(without) > 0 {
			destIdx = len(without)
		} else if it.Moved && idx > 0 {
			destIdx = idx - 1
		}
		if destIdx > len(without) {
			destIdx = len(without)
		}
		next := make([]any, 0, len(content))
		next = append(next, without[:destIdx]...)
		next = append(next, inheritedSec)
		next = append(next, without[destIdx:]...)
		doc["content"] = next
		return doc, nil

	default:
		return doc, nil
	}
}

func assignFreshSectionIDs(node map[string]any, alloc *transfer.BlockIDAllocator) {
	if node == nil {
		return
	}
	if _, hasID := node["id"].(string); hasID {
		node["id"] = alloc.NextBlockID()
	}
	if children, ok := node["content"].([]any); ok {
		for _, raw := range children {
			if cm, ok := raw.(map[string]any); ok {
				assignFreshSectionIDs(cm, alloc)
			}
		}
	}
}

func nullableID(id string) *string {
	if strings.TrimSpace(id) == "" {
		return nil
	}
	v := id
	return &v
}
