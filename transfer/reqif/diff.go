package reqif

import (
	"encoding/json"
	"fmt"
	"math"
	"sort"
	"strings"

	"github.com/jacktea/kdoc/kdoc"
	"github.com/jacktea/kdoc/transfer"
)

const (
	// ProtocolVersion mirrors the unified Word/ReqIF round-trip protocol version.
	ProtocolVersion = 1
	// CodePinnedSourceReadonly is returned when an edit targets a pinned composite source.
	CodePinnedSourceReadonly = "pinned_source_readonly"
)

// IncludeMode identifies how a source belongs to an exported specification.
type IncludeMode string

const (
	IncludeModeOwn    IncludeMode = "own"
	IncludeModeLive   IncludeMode = "live"
	IncludeModePinned IncludeMode = "pinned"
)

// SourceScope tracks per-source baseline revision and pinned immutability for composite exports.
type SourceScope struct {
	SourceID         string      `json:"sourceId"`
	SpecID           string      `json:"specId"`
	IncludeMode      IncludeMode `json:"includeMode"`
	BaseRevision     int         `json:"baseRevision"`
	CutTxSeq         int64       `json:"cutTxSeq,omitempty"`
	PinnedBaselineID string      `json:"pinnedBaselineId,omitempty"`
}

// ExportScopeFilter restricts ReqIF diffing to an explicit exported subset (e.g., supplier package).
type ExportScopeFilter struct {
	ExportedObjectIDs        []string            `json:"exportedObjectIds,omitempty"`
	ExportedAttributesByType map[string][]string `json:"exportedAttributesByType,omitempty"`
}

// SectionMeta stores semantic ownership metadata for one exported object/hierarchy entry.
type SectionMeta struct {
	SectionID       string      `json:"sectionId"`
	ObjectID        string      `json:"objectId"`
	RoleKind        RoleKind    `json:"roleKind"`
	SourceSpecID    string      `json:"sourceSpecId"`
	SourceID        string      `json:"sourceId,omitempty"`
	IncludeMode     IncludeMode `json:"includeMode,omitempty"`
	HierarchyDepth  int         `json:"hierarchyDepth,omitempty"`
	ReqNestingLevel int         `json:"reqNestingLevel"`
	ForeignKey      string      `json:"foreignKey,omitempty"`
	Title           string      `json:"title,omitempty"`
	ReadOnly        bool        `json:"readOnly,omitempty"`
}

// ExportSnapshot provides baseline mappings, composite source locks, and subset guards for ReqIF diffing.
type ExportSnapshot struct {
	ExportID          string                      `json:"exportId"`
	ProtocolVersion   int                         `json:"protocolVersion"`
	ScopeID           string                      `json:"scopeId"`
	IsComposite       bool                        `json:"isComposite,omitempty"`
	BaseRevision      int                         `json:"baseRevision"`
	CutTxSeq          int64                       `json:"cutTxSeq,omitempty"`
	SourceScopes      map[string]SourceScope      `json:"sourceScopes,omitempty"`
	ScopeFilter       *ExportScopeFilter          `json:"scopeFilter,omitempty"`
	ObjectIDMap       map[string]string           `json:"objectIdMap,omitempty"`    // ReqIF SpecObject.ID -> base objectId
	HierarchyIDMap    map[string]string           `json:"hierarchyIdMap,omitempty"` // ReqIF SpecHierarchy.ID -> base hierarchyId
	SectionMeta       map[string]SectionMeta      `json:"sectionMeta,omitempty"`
	BaseDocument      map[string]any              `json:"baseDocument,omitempty"`
	AssetFingerprints map[string]AssetFingerprint `json:"assetFingerprints,omitempty"`
	DegradedBlockIDs  []string                    `json:"degradedBlockIds,omitempty"`
}

// ChangeKind mirrors docs/design/kdoc-word-roundtrip-spec.md §7.
type ChangeKind string

const (
	ChangeUnchanged      ChangeKind = "unchanged"
	ChangeModified       ChangeKind = "modified"
	ChangeAdded          ChangeKind = "added"
	ChangeMissing        ChangeKind = "missing"
	ChangeConflict       ChangeKind = "conflict"
	ChangeConverged      ChangeKind = "converged"
	ChangeSuggestedPair  ChangeKind = "suggested_pair"
	ChangeMergedConflict ChangeKind = "merged_conflict"
)

// MatchMethod identifies how an imported ReqIF object was matched to base.
type MatchMethod string

const (
	MatchExactAnchor MatchMethod = "exact_anchor"
	MatchExactKey    MatchMethod = "exact_key"
	MatchManual      MatchMethod = "manual"
)

// FingerprintSource identifies the ReqIF export snapshot linkage source.
type FingerprintSource string

const (
	FingerprintReqIFHeader     FingerprintSource = "reqif_header"
	FingerprintManualSelection FingerprintSource = "manual_selection"
)

// PermissionViolation mirrors Go kdoc.PermissionViolation with nullable blockId.
type PermissionViolation struct {
	BlockID *string `json:"blockId"`
	Code    string  `json:"code"`
	Path    string  `json:"path"`
	Message string  `json:"message"`
}

// BlockDiffSummary summarizes child block changes inside one paired section.
type BlockDiffSummary struct {
	Added    int `json:"added"`
	Modified int `json:"modified"`
	Removed  int `json:"removed"`
	Moved    int `json:"moved"`
}

// AttributeDiff mirrors ReqIFAttributeDiff from kdoc-reqif-spec.md §5.3.
type AttributeDiff struct {
	AttributeName string       `json:"attributeName"`
	ReqIFDatatype DatatypeKind `json:"reqifDatatype"`
	BaseValue     any          `json:"baseValue,omitempty"`
	ImportedValue any          `json:"importedValue,omitempty"`
	CurrentValue  any          `json:"currentValue,omitempty"`
	Status        string       `json:"status"` // "unchanged" | "modified" | "conflict" | "converged" | "read_only"
}

// HierarchyChange mirrors ReqIFHierarchyChange from kdoc-reqif-spec.md §5.3.
type HierarchyChange struct {
	HierarchyID      string  `json:"hierarchyId,omitempty"`
	BaseParentID     *string `json:"baseParentId,omitempty"`
	ImportedParentID *string `json:"importedParentId,omitempty"`
	BasePosition     int     `json:"basePosition,omitempty"`
	ImportedPosition int     `json:"importedPosition,omitempty"`
	InstanceKey      string  `json:"instanceKey,omitempty"`
	Kind             string  `json:"kind"` // "unchanged" | "moved" | "reparented" | "added" | "detached"
}

// RelationDiff mirrors ReqIFRelationDiff from kdoc-reqif-spec.md §5.3.
type RelationDiff struct {
	RelationID         string `json:"relationId,omitempty"`
	RelationTypeID     string `json:"relationTypeId"`
	SourceEndpointKind string `json:"sourceEndpointKind,omitempty"`
	SourceObjectID     string `json:"sourceObjectId"`
	SourceArchNodeID   string `json:"sourceArchNodeId,omitempty"`
	TargetEndpointKind string `json:"targetEndpointKind,omitempty"`
	TargetObjectID     string `json:"targetObjectId"`
	TargetArchNodeID   string `json:"targetArchNodeId,omitempty"`
	Kind               string `json:"kind"` // "unchanged" | "added" | "removed" | "modified" | "conflict"
	PermissionDenied   bool   `json:"permissionDenied,omitempty"`
	DefaultSelected    bool   `json:"defaultSelected"`
}

// RoundTripCommentDelta matches the unified comment schema (empty for ReqIF).
type RoundTripCommentDelta struct {
	ExternalCommentID string `json:"externalCommentId"`
	ImportedAuthor    string `json:"importedAuthor,omitempty"`
	ImportedInitials  string `json:"importedInitials,omitempty"`
	ImportedCreatedAt string `json:"importedCreatedAt,omitempty"`
	Text              string `json:"text"`
	TargetSectionID   string `json:"targetSectionId,omitempty"`
	TargetObjectID    string `json:"targetObjectId,omitempty"`
	DedupeHash        string `json:"dedupeHash"`
	AlreadyImported   bool   `json:"alreadyImported"`
}

// RoundTripItemDiff matches kdoc-word-roundtrip-spec.md §7 with ReqIF extensions populated.
type RoundTripItemDiff struct {
	ItemID               string                `json:"itemId"`
	Kind                 ChangeKind            `json:"kind"`
	MatchMethod          MatchMethod           `json:"matchMethod,omitempty"`
	Similarity           float64               `json:"similarity,omitempty"`
	BaseSectionID        string                `json:"baseSectionId,omitempty"`
	BaseObjectID         string                `json:"baseObjectId,omitempty"`
	RoleKind             RoleKind              `json:"roleKind,omitempty"`
	ForeignKey           string                `json:"foreignKey,omitempty"`
	TargetSpecID         string                `json:"targetSpecId,omitempty"`
	SourceID             string                `json:"sourceId,omitempty"`
	IncludeMode          IncludeMode           `json:"includeMode,omitempty"`
	BoundaryAmbiguous    bool                  `json:"boundaryAmbiguous,omitempty"`
	Moved                bool                  `json:"moved,omitempty"`
	RewriteRatio         float64               `json:"rewriteRatio,omitempty"`
	DegradedWarning      bool                  `json:"degradedWarning,omitempty"`
	PermissionViolations []PermissionViolation `json:"permissionViolations,omitempty"`
	CollidedSectionIDs   []string              `json:"collidedSectionIds,omitempty"`
	BaseSection          map[string]any        `json:"baseSection,omitempty"`
	ImportedSection      map[string]any        `json:"importedSection,omitempty"`
	CurrentSection       map[string]any        `json:"currentSection,omitempty"`
	BlockDiffSummary     *BlockDiffSummary     `json:"blockDiffSummary,omitempty"`
	AttributeDiffs       []AttributeDiff       `json:"attributeDiffs,omitempty"`
	HierarchyChange      *HierarchyChange      `json:"hierarchyChange,omitempty"`
	DefaultSelected      bool                  `json:"defaultSelected"`
	insertAfterBaseID    string
	insertBeforeBaseID   string
}

// RoundTripImportReportSummary mirrors the unified summary shape.
type RoundTripImportReportSummary struct {
	Unchanged        int `json:"unchanged"`
	Modified         int `json:"modified"`
	Added            int `json:"added"`
	Missing          int `json:"missing"`
	Conflict         int `json:"conflict"`
	SuggestedPair    int `json:"suggestedPair"`
	MergedConflict   int `json:"mergedConflict"`
	PermissionDenied int `json:"permissionDenied"`
	Moved            int `json:"moved"`
	CommentsNew      int `json:"commentsNew"`
}

// RoundTripImportReport is isomorphic with docxroundtrip.ImportReport and spec §7.
type RoundTripImportReport struct {
	ProtocolVersion   int                          `json:"protocolVersion"`
	SourceFormat      string                       `json:"sourceFormat"`
	ExportMode        string                       `json:"exportMode"`
	ExportID          string                       `json:"exportId,omitempty"`
	ScopeType         string                       `json:"scopeType"`
	IsComposite       bool                         `json:"isComposite,omitempty"`
	ScopeID           string                       `json:"scopeId"`
	BaseRevision      *int                         `json:"baseRevision,omitempty"`
	CurrentRevision   int                          `json:"currentRevision"`
	FingerprintSource FingerprintSource            `json:"fingerprintSource"`
	Warnings          []string                     `json:"warnings"`
	Items             []RoundTripItemDiff          `json:"items"`
	Comments          []RoundTripCommentDelta      `json:"comments"`
	RelationDiffs     []RelationDiff               `json:"relationDiffs,omitempty"`
	Summary           RoundTripImportReportSummary `json:"summary"`
	snapshot          *ExportSnapshot
}

// ApplyAction enumerates allowed human review decisions on a ReqIF round-trip item.
type ApplyAction string

const (
	ActionApplyImported    ApplyAction = "apply_imported"
	ActionKeepCurrent      ApplyAction = "keep_current"
	ActionCreateNew        ApplyAction = "create_new"
	ActionDetachHierarchy  ApplyAction = "detach_hierarchy"
	ActionMarkDeprecated   ApplyAction = "mark_deprecated"
	ActionPairWithBase     ApplyAction = "pair_with_base"
	ActionConvertToComment ApplyAction = "convert_to_comment"
)

// RoundTripApplyDecision mirrors the unified decision schema.
type RoundTripApplyDecision struct {
	ItemID              string         `json:"itemId"`
	Action              ApplyAction    `json:"action"`
	TargetBaseSectionID string         `json:"targetBaseSectionId,omitempty"`
	TargetSpecID        string         `json:"targetSpecId,omitempty"`
	ApplyMove           bool           `json:"applyMove,omitempty"`
	MergedSection       map[string]any `json:"mergedSection,omitempty"`
}

// ApplyItemResult records the outcome of single-item permission isolation.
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

// DiffOptions configures ReqIF three-way diffing, subset filtering, and permission pre-checks.
type DiffOptions struct {
	Base              *MappedDocument
	Imported          *MappedDocument
	Current           *MappedDocument
	Snapshot          *ExportSnapshot
	Profile           MappingProfile
	ScopeID           string
	CurrentRevision   int
	CurrentDocument   map[string]any
	LivePolicy        *kdoc.BlockPermissionConfig
	PermissionOptions []kdoc.PermissionOption
}

// ApplyOptions configures final permission verification when constructing finalNextDoc for ReqIF.
type ApplyOptions struct {
	Snapshot          *ExportSnapshot
	LivePolicy        kdoc.BlockPermissionConfig
	PermissionOptions []kdoc.PermissionOption
}

type flatHierarchyEntry struct {
	specID     string
	viewKind   string
	hID        string
	objectID   string
	instance   string
	parentID   *string
	position   int
	depth      int
	isEditable *bool
}

// Diff compares Base, Imported, and Current MappedDocuments and emits an isomorphic
// RoundTripImportReport with AttributeDiffs, HierarchyChanges (preserving InstanceKey
// for multi-view architecture trees), RelationDiffs (12 link types + polymorphic arch_node
// endpoints), ScopeFilter subset protection, pinned source read-only enforcement, and
// isolated real-time KDoc block permission pre-checks.
func Diff(opts DiffOptions) (*RoundTripImportReport, error) {
	if opts.Base == nil || opts.Imported == nil {
		return nil, fmt.Errorf("%w: base and imported MappedDocuments are required", ErrInvalidReqIF)
	}
	base := opts.Base
	imp := opts.Imported
	cur := opts.Current
	if cur == nil {
		cur = base
	}
	snap := opts.Snapshot
	var snapCopy *ExportSnapshot
	if snap != nil {
		s := *snap
		snapCopy = &s
	}

	var warnings []string
	for _, w := range imp.Warnings {
		warnings = append(warnings, w.Code+": "+w.Message)
	}

	fpSource := FingerprintManualSelection
	exportID := ""
	isComposite := false
	scopeID := opts.ScopeID
	var baseRevPtr *int
	if snapCopy != nil {
		fpSource = FingerprintReqIFHeader
		exportID = snapCopy.ExportID
		isComposite = snapCopy.IsComposite || len(snapCopy.SourceScopes) > 1
		if scopeID == "" {
			scopeID = snapCopy.ScopeID
		}
		if snapCopy.BaseRevision > 0 {
			r := snapCopy.BaseRevision
			baseRevPtr = &r
		}
	} else if len(imp.Specifications) > 0 && scopeID == "" {
		scopeID = imp.Specifications[0].ID
	}

	// Build ScopeFilter whitelists.
	hasObjFilter := snapCopy != nil && snapCopy.ScopeFilter != nil && len(snapCopy.ScopeFilter.ExportedObjectIDs) > 0
	exportedObjSet := make(map[string]bool)
	if hasObjFilter {
		for _, id := range snapCopy.ScopeFilter.ExportedObjectIDs {
			exportedObjSet[id] = true
		}
		warnings = append(warnings, "scope_filter_active")
	}
	hasAttrFilter := snapCopy != nil && snapCopy.ScopeFilter != nil && len(snapCopy.ScopeFilter.ExportedAttributesByType) > 0

	// Build asset natural dimensions map to suppress natural-size noise on <xhtml:object>.
	var assetDims map[string][2]int
	if snapCopy != nil && len(snapCopy.AssetFingerprints) > 0 {
		assetDims = make(map[string][2]int, len(snapCopy.AssetFingerprints))
		for aid, fp := range snapCopy.AssetFingerprints {
			if fp.Width > 0 && fp.Height > 0 {
				assetDims[aid] = [2]int{fp.Width, fp.Height}
			}
		}
	}
	degradedSet := make(map[string]bool)
	if snapCopy != nil {
		for _, id := range snapCopy.DegradedBlockIDs {
			degradedSet[id] = true
		}
	}

	// Flatten hierarchy entries for Base, Imported, and Current.
	baseHier := flattenHierarchies(base.Specifications)
	impHier := flattenHierarchies(imp.Specifications)
	curHier := flattenHierarchies(cur.Specifications)
	baseHierByObj := indexHierByObj(baseHier)
	impHierByObj := indexHierByObj(impHier)
	baseHierByID := make(map[string]flatHierarchyEntry, len(baseHier))
	for _, h := range baseHier {
		baseHierByID[h.hID] = h
	}
	curHierByObj := indexHierByObj(curHier)

	// Index objects.
	baseObjByID := make(map[string]*MappedObject, len(base.Objects))
	for i := range base.Objects {
		baseObjByID[base.Objects[i].ID] = &base.Objects[i]
	}
	curObjByID := make(map[string]*MappedObject, len(cur.Objects))
	for i := range cur.Objects {
		curObjByID[cur.Objects[i].ID] = &cur.Objects[i]
	}

	// Meta lookup helpers (by sectionId or objectId).
	metaByObjID := make(map[string]SectionMeta)
	if snapCopy != nil {
		for _, m := range snapCopy.SectionMeta {
			if m.ObjectID != "" {
				metaByObjID[m.ObjectID] = m
			}
			if m.SectionID != "" {
				if _, exists := metaByObjID[m.SectionID]; !exists {
					metaByObjID[m.SectionID] = m
				}
			}
		}
	}

	// Three-priority object alignment:
	//   P1: SpecObject.IDENTIFIER (via ObjectIDMap or direct match) -> exact_anchor
	//   P2: Unique ReqIF.ForeignID match                            -> exact_key
	//   P3: SpecHierarchy.IDENTIFIER (via HierarchyIDMap or direct) -> flags hierarchy_rebound if object changed
	usedBase := make([]bool, len(base.Objects))
	usedImp := make([]bool, len(imp.Objects))
	baseIdxByID := make(map[string]int, len(base.Objects))
	for i := range base.Objects {
		baseIdxByID[base.Objects[i].ID] = i
	}
	type objPair struct {
		baseIdx          int
		impIdx           int
		method           MatchMethod
		hierarchyRebound bool
		reboundHierarchy string
		reboundOldObjID  string
	}
	var pairs []objPair

	// P1: IDENTIFIER match.
	for j := range imp.Objects {
		impID := imp.Objects[j].ID
		targetID := impID
		if snapCopy != nil && len(snapCopy.ObjectIDMap) > 0 {
			if mapped, ok := snapCopy.ObjectIDMap[impID]; ok && mapped != "" {
				targetID = mapped
			}
		}
		if bi, ok := baseIdxByID[targetID]; ok && !usedBase[bi] {
			usedBase[bi] = true
			usedImp[j] = true
			pairs = append(pairs, objPair{baseIdx: bi, impIdx: j, method: MatchExactAnchor})
		}
	}

	// P2: unique ForeignID match.
	baseFKCount := make(map[string]int)
	baseFKIdx := make(map[string]int)
	for i := range base.Objects {
		if usedBase[i] {
			continue
		}
		fk := strings.TrimSpace(base.Objects[i].ForeignKey)
		if fk != "" {
			baseFKCount[fk]++
			baseFKIdx[fk] = i
		}
	}
	impFKCount := make(map[string]int)
	impFKIdx := make(map[string]int)
	for j := range imp.Objects {
		if usedImp[j] {
			continue
		}
		fk := strings.TrimSpace(imp.Objects[j].ForeignKey)
		if fk != "" {
			impFKCount[fk]++
			impFKIdx[fk] = j
		}
	}
	for _, fk := range sortedKeys(baseFKCount) {
		if baseFKCount[fk] == 1 && impFKCount[fk] == 1 {
			bi, ij := baseFKIdx[fk], impFKIdx[fk]
			if !usedBase[bi] && !usedImp[ij] {
				usedBase[bi] = true
				usedImp[ij] = true
				pairs = append(pairs, objPair{baseIdx: bi, impIdx: ij, method: MatchExactKey})
			}
		}
	}

	// P3: SpecHierarchy.IDENTIFIER fallback (detects hierarchy_rebound when underlying object changed).
	impIdxByID := make(map[string]int, len(imp.Objects))
	for j := range imp.Objects {
		impIdxByID[imp.Objects[j].ID] = j
	}
	for _, ih := range impHier {
		targetHID := ih.hID
		if snapCopy != nil && len(snapCopy.HierarchyIDMap) > 0 {
			if mapped, ok := snapCopy.HierarchyIDMap[ih.hID]; ok && mapped != "" {
				targetHID = mapped
			}
		}
		bh, ok := baseHierByID[targetHID]
		if !ok {
			continue
		}
		bi, okB := baseIdxByID[bh.objectID]
		ij, okI := impIdxByID[ih.objectID]
		if !okB || !okI || usedBase[bi] || usedImp[ij] {
			continue
		}
		usedBase[bi] = true
		usedImp[ij] = true
		rebound := bh.objectID != ih.objectID
		if rebound {
			warnings = append(warnings, fmt.Sprintf("hierarchy_rebound:%s:%s->%s", bh.hID, bh.objectID, ih.objectID))
		}
		pairs = append(pairs, objPair{
			baseIdx:          bi,
			impIdx:           ij,
			method:           MatchExactAnchor,
			hierarchyRebound: rebound,
			reboundHierarchy: bh.hID,
			reboundOldObjID:  bh.objectID,
		})
	}

	// Map baseIdx -> pair and track hierarchy changes per object (and multi-instance architecture nodes!).
	pairByImp := make(map[int]objPair, len(pairs))
	pairByBase := make(map[int]objPair, len(pairs))
	impToBaseObjID := make(map[string]string, len(pairs))
	for _, p := range pairs {
		pairByImp[p.impIdx] = p
		pairByBase[p.baseIdx] = p
		impToBaseObjID[imp.Objects[p.impIdx].ID] = base.Objects[p.baseIdx].ID
	}

	// Build section maps if CurrentDocument / BaseDocument provided.
	baseDocSections := extractSectionsByID(nil)
	if snapCopy != nil && snapCopy.BaseDocument != nil {
		baseDocSections = extractSectionsByID(snapCopy.BaseDocument)
	}
	curDocSections := extractSectionsByID(opts.CurrentDocument)

	var items []RoundTripItemDiff
	itemSeq := 0
	nextItemID := func() string {
		itemSeq++
		return fmt.Sprintf("reqif-item-%d", itemSeq)
	}

	// Emit matched and added objects in imported order.
	// Precompute LIS relative ordering for paired primary nodes so sibling swaps
	// caused by insertions before them (same absolute index, inverted order) still set moved=true.
	impPrimaryRelPairs := make([]transfer.IndexPair, 0, len(pairs))
	basePosByObjID := make(map[string]int, len(baseHier))
	for i, bh := range baseHier {
		if _, exists := basePosByObjID[bh.objectID]; !exists {
			basePosByObjID[bh.objectID] = i
		}
	}
	seenImpBasePos := make(map[int]bool)
	for idx, ih := range impHier {
		if baseObjID, ok := impToBaseObjID[ih.objectID]; ok {
			if bPos, ok := basePosByObjID[baseObjID]; ok && !seenImpBasePos[bPos] {
				seenImpBasePos[bPos] = true
				impPrimaryRelPairs = append(impPrimaryRelPairs, transfer.IndexPair{Left: bPos, Right: idx})
			}
		}
	}
	inRelLIS := make(map[int]bool)
	for _, lp := range transfer.LongestIncreasingIndexPairs(impPrimaryRelPairs) {
		inRelLIS[lp.Left] = true
	}

	for j := range imp.Objects {
		impObj := &imp.Objects[j]
		if p, ok := pairByImp[j]; ok {
			baseObj := &base.Objects[p.baseIdx]
			curObj := curObjByID[baseObj.ID]
			if curObj == nil {
				curObj = baseObj
			}
			meta := metaByObjID[baseObj.ID]
			secID := firstNonEmpty(meta.SectionID, baseObj.ID)
			if len(baseHierByObj[baseObj.ID]) > 0 && meta.SectionID == "" {
				secID = baseHierByObj[baseObj.ID][0].hID
			}

			attrWhitelist := lookupAttrWhitelist(snapCopy, hasAttrFilter, baseObj)
			attrDiffs, hasAttrMod, hasAttrConflict, hasAttrRO := diffObjectAttributes(baseObj, impObj, curObj, base, imp, opts.Profile, attrWhitelist, assetDims)
			if hasAttrRO {
				warnings = append(warnings, "readonly_attribute_modified:"+baseObj.ID)
			}

			hChange, moved := computePrimaryHierarchyChange(baseObj.ID, impObj.ID, baseHierByObj, impHierByObj, snapCopy, impToBaseObjID)
			if !moved {
				if bPos, ok := basePosByObjID[baseObj.ID]; ok && !inRelLIS[bPos] {
					moved = true
					if hChange != nil && hChange.Kind == "unchanged" {
						hChange.Kind = "moved"
					}
				}
			}
			if p.hierarchyRebound && hChange != nil {
				hChange.HierarchyID = p.reboundHierarchy
			}

			// Prepare KDoc section projections for permission validation and UI preview.
			baseSec := sectionForObject(baseDocSections[secID], secID, baseObj.BodyKDoc, assetDims)
			impSec := sectionForObject(nil, secID, impObj.BodyKDoc, assetDims)
			curSec := sectionForObject(curDocSections[secID], secID, curObj.BodyKDoc, assetDims)

			// Compute blockDiffSummary when bodyKdoc is present.
			var summary *BlockDiffSummary
			if baseSec != nil && impSec != nil {
				aligned := transfer.InheritBlockIDsWithOptions(baseSec, impSec, transfer.InheritBlockIDOptions{
					PositionalFallback: true,
				})
				if aligned != nil {
					aligned["id"] = secID
					summary = computeBlockDiffSummary(baseSec, aligned)
				}
			}

			// Determine overall ChangeKind (never silently overwrite conflicts!).
			allConverged := !hasAttrMod && !hasAttrConflict && hasAnyConvergedAttr(attrDiffs)
			var kind ChangeKind
			switch {
			case p.hierarchyRebound || hasAttrConflict:
				kind = ChangeConflict
			case hasAttrMod:
				kind = ChangeModified
			case allConverged:
				kind = ChangeConverged
			default:
				kind = ChangeUnchanged
			}

			degraded := sectionHasDegradedBlock(baseSec, degradedSet)
			pinned := isSectionPinned(snapCopy, meta)
			var moveAfterBaseID, moveBeforeBaseID string
			if hs := impHierByObj[impObj.ID]; len(hs) > 0 {
				moveAfterBaseID, moveBeforeBaseID = neighborBaseSectionIDsForImpObj(impHier, hs[0], impToBaseObjID, metaByObjID, baseHierByObj)
			}
			item := RoundTripItemDiff{
				ItemID:             nextItemID(),
				Kind:               kind,
				MatchMethod:        p.method,
				Similarity:         1.0,
				BaseSectionID:      secID,
				BaseObjectID:       baseObj.ID,
				RoleKind:           baseObj.RoleKind,
				ForeignKey:         firstNonEmpty(baseObj.ForeignKey, impObj.ForeignKey),
				TargetSpecID:       meta.SourceSpecID,
				SourceID:           meta.SourceID,
				IncludeMode:        effectiveIncludeMode(snapCopy, meta),
				Moved:              moved,
				DegradedWarning:    degraded,
				BaseSection:        baseSec,
				ImportedSection:    impSec,
				CurrentSection:     curSec,
				BlockDiffSummary:   summary,
				AttributeDiffs:     attrDiffs,
				HierarchyChange:    hChange,
				DefaultSelected:    false,
				insertAfterBaseID:  moveAfterBaseID,
				insertBeforeBaseID: moveBeforeBaseID,
			}
			if pinned && (kind == ChangeModified || kind == ChangeConflict || moved || hasAttrRO) {
				item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
					BlockID: strPtr(secID),
					Code:    CodePinnedSourceReadonly,
					Path:    "/section/" + secID,
					Message: fmt.Sprintf("Object '%s' belongs to a pinned read-only source", baseObj.ID),
				})
			} else if kind == ChangeModified && !degraded && !hasAttrRO {
				item.DefaultSelected = true
			}
			_ = curHierByObj
			items = append(items, item)
			continue
		}

		// Added object: derive neighbor paired base sections from imported outline order
		// so middle-of-document insertions validate InsertBefore/InsertAfter against the real
		// adjacent siblings instead of blindly appending at EOF.
		var hChange *HierarchyChange
		var insertAfterBaseID, insertBeforeBaseID string
		if hs := impHierByObj[impObj.ID]; len(hs) > 0 {
			h := hs[0]
			hChange = &HierarchyChange{
				HierarchyID:      h.hID,
				ImportedParentID: h.parentID,
				ImportedPosition: h.position,
				InstanceKey:      h.instance,
				Kind:             "added",
			}
			insertAfterBaseID, insertBeforeBaseID = neighborBaseSectionIDsForImpObj(impHier, h, impToBaseObjID, metaByObjID, baseHierByObj)
		}
		impSec := sectionForObject(nil, impObj.ID, impObj.BodyKDoc, assetDims)
		items = append(items, RoundTripItemDiff{
			ItemID:             nextItemID(),
			Kind:               ChangeAdded,
			RoleKind:           impObj.RoleKind,
			ForeignKey:         impObj.ForeignKey,
			TargetSpecID:       scopeID,
			IncludeMode:        IncludeModeOwn,
			ImportedSection:    impSec,
			HierarchyChange:    hChange,
			DefaultSelected:    false,
			insertAfterBaseID:  insertAfterBaseID,
			insertBeforeBaseID: insertBeforeBaseID,
		})
	}

	// Emit missing base objects (strictly respecting ScopeFilter.ExportedObjectIDs!).
	for i := range base.Objects {
		if usedBase[i] {
			continue
		}
		baseObj := &base.Objects[i]
		meta := metaByObjID[baseObj.ID]
		secID := firstNonEmpty(meta.SectionID, baseObj.ID)
		if hasObjFilter && !exportedObjSet[baseObj.ID] && !exportedObjSet[secID] {
			continue
		}
		var hChange *HierarchyChange
		if hs := baseHierByObj[baseObj.ID]; len(hs) > 0 {
			h := hs[0]
			hChange = &HierarchyChange{
				HierarchyID:  h.hID,
				BaseParentID: h.parentID,
				BasePosition: h.position,
				InstanceKey:  h.instance,
				Kind:         "detached",
			}
		}
		item := RoundTripItemDiff{
			ItemID:          nextItemID(),
			Kind:            ChangeMissing,
			BaseSectionID:   secID,
			BaseObjectID:    baseObj.ID,
			RoleKind:        baseObj.RoleKind,
			ForeignKey:      baseObj.ForeignKey,
			TargetSpecID:    meta.SourceSpecID,
			SourceID:        meta.SourceID,
			IncludeMode:     effectiveIncludeMode(snapCopy, meta),
			BaseSection:     sectionForObject(baseDocSections[secID], secID, baseObj.BodyKDoc, assetDims),
			CurrentSection:  sectionForObject(curDocSections[secID], secID, objectBody(curObjByID[baseObj.ID]), assetDims),
			HierarchyChange: hChange,
			DefaultSelected: false,
		}
		if isSectionPinned(snapCopy, meta) {
			item.PermissionViolations = append(item.PermissionViolations, PermissionViolation{
				BlockID: strPtr(secID),
				Code:    CodePinnedSourceReadonly,
				Path:    "/section/" + secID,
				Message: fmt.Sprintf("Object '%s' belongs to a pinned read-only source", baseObj.ID),
			})
		}
		items = append(items, item)
	}

	// Emit additional hierarchy instance changes when the same Component is mounted at
	// multiple ArchitectureNode InstanceKeys within FBS/LBS/PBS specifications.
	items = append(items, diffAdditionalArchitectureInstances(base, imp, baseHier, impHier, exportedObjSet, hasObjFilter, snapCopy, metaByObjID, nextItemID)...)

	// Diff all 12 heavy SE relation types (including arch_node polymorphic endpoints).
	relDiffs := diffRelations(base.Relations, imp.Relations, cur.Relations, impToBaseObjID, hasObjFilter, exportedObjSet, snapCopy, metaByObjID)

	// Optional single-item live KDoc block permission pre-check.
	if opts.LivePolicy != nil && opts.CurrentDocument != nil {
		applyReqIFPermissionPreChecks(items, opts.CurrentDocument, *opts.LivePolicy, opts.PermissionOptions)
	}

	// Compute summary.
	var summary RoundTripImportReportSummary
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

	return &RoundTripImportReport{
		ProtocolVersion:   ProtocolVersion,
		SourceFormat:      "reqif",
		ExportMode:        "reqif_roundtrip",
		ExportID:          exportID,
		ScopeType:         "specification",
		IsComposite:       isComposite,
		ScopeID:           scopeID,
		BaseRevision:      baseRevPtr,
		CurrentRevision:   opts.CurrentRevision,
		FingerprintSource: fpSource,
		Warnings:          warnings,
		Items:             items,
		Comments:          []RoundTripCommentDelta{},
		RelationDiffs:     relDiffs,
		Summary:           summary,
		snapshot:          snapCopy,
	}, nil
}

// BuildAndValidateNextDocument executes pinned-source locking, child block ID inheritance
// (PositionalFallback + ExternalUsedIDs), in-place replacement when applyMove==false,
// single-item isolation (covering modified/missing/moved/added), and full-document
// ValidateBlockPermissionChanges verification on finalNextDoc.
func BuildAndValidateNextDocument(
	report *RoundTripImportReport,
	currentDoc map[string]any,
	decisions []RoundTripApplyDecision,
	opts ApplyOptions,
) (*ApplyValidationResult, error) {
	if report == nil || currentDoc == nil {
		return nil, fmt.Errorf("%w: report and currentDoc are required", ErrInvalidReqIF)
	}
	snap := opts.Snapshot
	if snap == nil {
		snap = report.snapshot
	}
	itemByID := make(map[string]RoundTripItemDiff, len(report.Items))
	for _, it := range report.Items {
		itemByID[it.ItemID] = it
	}
	out := &ApplyValidationResult{
		OK:          true,
		ItemResults: make([]ApplyItemResult, 0, len(decisions)),
	}
	baseIDs := collectAllDocIDs(currentDoc)
	var accepted []struct {
		item RoundTripItemDiff
		dec  RoundTripApplyDecision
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
		if itemIsPinned(snap, it, dec.TargetBaseSectionID) {
			out.OK = false
			target := firstNonEmpty(dec.TargetBaseSectionID, it.BaseSectionID, it.BaseObjectID)
			out.ItemResults = append(out.ItemResults, ApplyItemResult{
				ItemID:   dec.ItemID,
				Accepted: false,
				Violations: []PermissionViolation{{
					BlockID: nullableID(target),
					Code:    CodePinnedSourceReadonly,
					Path:    "/section/" + target,
					Message: "Pinned source items are unconditionally read-only regardless of HEAD permissions",
				}},
			})
			continue
		}
		candidate, err := applyItemMutation(cloneMap(currentDoc), it, dec, cloneBoolMap(baseIDs))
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
			item RoundTripItemDiff
			dec  RoundTripApplyDecision
		}{item: it, dec: dec})
	}

	finalDoc := cloneMap(currentDoc)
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

func diffObjectAttributes(
	baseObj, impObj, curObj *MappedObject,
	baseDoc, impDoc *MappedDocument,
	profile MappingProfile,
	whitelist map[string]bool,
	assetDims map[string][2]int,
) (diffs []AttributeDiff, hasMod bool, hasConflict bool, hasReadOnly bool) {
	isAllowed := func(name string) bool {
		if whitelist == nil {
			return true
		}
		return whitelist[name]
	}
	isReadOnlyAttr := func(name string) bool {
		if name == "createdBy" || name == "createdOn" || name == "modifiedBy" || name == "modifiedOn" {
			return true
		}
		candidates := reqifAttrNameCandidates(name)
		checkProfile := func(typeKey string) bool {
			if byType, ok := profile.AttributeMapByType[typeKey]; ok {
				for _, cand := range candidates {
					if m, ok := byType[cand]; ok && m.ReadOnly {
						return true
					}
				}
			}
			return false
		}
		if checkProfile(baseObj.TypeID) || checkProfile(baseObj.TypeName) || checkProfile("*") {
			return true
		}
		checkMeta := func(attrMap map[string]map[string]AttributeMeta, typeKey string) bool {
			if metaMap, ok := attrMap[typeKey]; ok {
				for _, cand := range candidates {
					if am, ok := metaMap[cand]; ok && !am.IsEditable {
						return true
					}
				}
			}
			return false
		}
		if checkMeta(baseDoc.AttrMetaByType, baseObj.TypeName) || checkMeta(baseDoc.AttrMetaByType, baseObj.TypeID) || checkMeta(baseDoc.AttrMetaByType, "") {
			return true
		}
		if checkMeta(impDoc.AttrMetaByType, impObj.TypeName) || checkMeta(impDoc.AttrMetaByType, impObj.TypeID) || checkMeta(impDoc.AttrMetaByType, "") {
			return true
		}
		return false
	}
	metaForAttr := func(name string) (AttributeMeta, bool) {
		if metaMap, ok := baseDoc.AttrMetaByType[baseObj.TypeName]; ok {
			if am, ok := metaMap[name]; ok {
				return am, true
			}
		}
		if metaMap, ok := baseDoc.AttrMetaByType[baseObj.TypeID]; ok {
			if am, ok := metaMap[name]; ok {
				return am, true
			}
		}
		if metaMap, ok := impDoc.AttrMetaByType[impObj.TypeName]; ok {
			if am, ok := metaMap[name]; ok {
				return am, true
			}
		}
		if metaMap, ok := impDoc.AttrMetaByType[impObj.TypeID]; ok {
			if am, ok := metaMap[name]; ok {
				return am, true
			}
		}
		if metaMap, ok := baseDoc.AttrMetaByType[""]; ok {
			if am, ok := metaMap[name]; ok {
				return am, true
			}
		}
		return AttributeMeta{IsEditable: true}, false
	}

	addDiff := func(name string, dt DatatypeKind, baseVal, impVal, curVal any, eq func(a, b any) bool) {
		if !isAllowed(name) {
			return
		}
		impEqBase := eq(baseVal, impVal)
		curEqBase := eq(baseVal, curVal)
		status := "unchanged"
		switch {
		case impEqBase:
			status = "unchanged"
		case isReadOnlyAttr(name):
			status = "read_only"
			hasReadOnly = true
		case curEqBase:
			status = "modified"
			hasMod = true
		case eq(curVal, impVal):
			status = "converged"
		default:
			status = "conflict"
			hasConflict = true
		}
		if status != "unchanged" {
			diffs = append(diffs, AttributeDiff{
				AttributeName: name,
				ReqIFDatatype: dt,
				BaseValue:     baseVal,
				ImportedValue: impVal,
				CurrentValue:  curVal,
				Status:        status,
			})
		}
	}

	strEq := func(a, b any) bool {
		return fmt.Sprint(emptyIfNil(a)) == fmt.Sprint(emptyIfNil(b))
	}
	addDiff("title", DatatypeString, baseObj.Title, impObj.Title, curObj.Title, strEq)
	addDiff("foreignKey", DatatypeString, baseObj.ForeignKey, impObj.ForeignKey, curObj.ForeignKey, strEq)

	bodyEq := func(a, b any) bool {
		ma, _ := a.(map[string]any)
		mb, _ := b.(map[string]any)
		return canonicalBodySignature(ma, assetDims) == canonicalBodySignature(mb, assetDims)
	}
	addDiff("bodyKdoc", DatatypeXHTML, baseObj.BodyKDoc, impObj.BodyKDoc, curObj.BodyKDoc, bodyEq)

	// Union of all custom attribute names across Base / Imported / Current.
	attrSet := make(map[string]bool)
	for k := range baseObj.Attributes {
		attrSet[k] = true
	}
	for k := range impObj.Attributes {
		attrSet[k] = true
	}
	for k := range curObj.Attributes {
		attrSet[k] = true
	}
	for _, name := range sortedKeys(attrSet) {
		am, hasMeta := metaForAttr(name)
		bVal := baseObj.Attributes[name]
		iVal := impObj.Attributes[name]
		cVal := curObj.Attributes[name]
		dt := am.Kind
		if !hasMeta || dt == "" {
			dt = inferDatatype(bVal, iVal, cVal)
		}
		acc := am.Accuracy
		addDiff(name, dt, bVal, iVal, cVal, func(a, b any) bool {
			return reqifAttrValuesEqual(dt, acc, a, b)
		})
	}
	return diffs, hasMod, hasConflict, hasReadOnly
}

func reqifAttrNameCandidates(logicalName string) []string {
	switch logicalName {
	case "title":
		return []string{"title", "ReqIF.Name", "ReqIF.ChapterName"}
	case "foreignKey":
		return []string{"foreignKey", "ReqIF.ForeignID"}
	case "bodyKdoc":
		return []string{"bodyKdoc", "ReqIF.Text"}
	default:
		return []string{logicalName}
	}
}

func neighborBaseSectionIDsForImpObj(
	impHier []flatHierarchyEntry,
	target flatHierarchyEntry,
	impToBaseObjID map[string]string,
	metaByObjID map[string]SectionMeta,
	baseHierByObj map[string][]flatHierarchyEntry,
) (prevBaseSecID, nextBaseSecID string) {
	pos := -1
	for i, h := range impHier {
		if h.hID == target.hID {
			pos = i
			break
		}
	}
	if pos < 0 {
		return "", ""
	}
	resolveSec := func(impObjID string) string {
		baseObjID, ok := impToBaseObjID[impObjID]
		if !ok || baseObjID == "" {
			return ""
		}
		if meta, ok := metaByObjID[baseObjID]; ok && meta.SectionID != "" {
			return meta.SectionID
		}
		if bh := baseHierByObj[baseObjID]; len(bh) > 0 && bh[0].hID != "" {
			return bh[0].hID
		}
		return baseObjID
	}
	for i := pos - 1; i >= 0; i-- {
		if sid := resolveSec(impHier[i].objectID); sid != "" {
			prevBaseSecID = sid
			break
		}
	}
	for i := pos + 1; i < len(impHier); i++ {
		if sid := resolveSec(impHier[i].objectID); sid != "" {
			nextBaseSecID = sid
			break
		}
	}
	return prevBaseSecID, nextBaseSecID
}

func inferDatatype(vals ...any) DatatypeKind {
	allNonEmptyDates := true
	sawNonEmpty := false
	for _, v := range vals {
		switch tv := v.(type) {
		case bool:
			return DatatypeBoolean
		case int, int64, int32:
			return DatatypeInteger
		case float64, float32:
			return DatatypeReal
		case []string, []any:
			return DatatypeEnumeration
		case string:
			if strings.TrimSpace(tv) != "" {
				sawNonEmpty = true
				if _, err := NormalizeDateUTC(tv); err != nil {
					allNonEmptyDates = false
				}
			}
		}
	}
	if sawNonEmpty && allNonEmptyDates {
		return DatatypeDate
	}
	return DatatypeString
}

func reqifAttrValuesEqual(dt DatatypeKind, accuracy *int, a, b any) bool {
	if a == nil && b == nil {
		return true
	}
	switch dt {
	case DatatypeDate:
		sa := strings.TrimSpace(fmt.Sprint(emptyIfNil(a)))
		sb := strings.TrimSpace(fmt.Sprint(emptyIfNil(b)))
		if sa == "" && sb == "" {
			return true
		}
		if na, err := NormalizeDateUTC(sa); err == nil {
			sa = na
		}
		if nb, err := NormalizeDateUTC(sb); err == nil {
			sb = nb
		}
		return sa == sb
	case DatatypeReal:
		fa, okA := toFloat64(a)
		fb, okB := toFloat64(b)
		if !okA && !okB {
			return true
		}
		if okA != okB {
			return false
		}
		tol := 1e-9
		if accuracy != nil && *accuracy >= 0 && *accuracy <= 15 {
			tol = math.Pow10(-(*accuracy)) * 0.5
		}
		return math.Abs(fa-fb) <= tol
	case DatatypeInteger:
		ia, okA := toFloat64(a)
		ib, okB := toFloat64(b)
		return okA == okB && (!okA || ia == ib)
	case DatatypeBoolean:
		ba, _ := a.(bool)
		bb, _ := b.(bool)
		return (a == nil) == (b == nil) && ba == bb
	case DatatypeEnumeration:
		sa := sortedStringSlice(a)
		sb := sortedStringSlice(b)
		if len(sa) != len(sb) {
			return false
		}
		for i := range sa {
			if sa[i] != sb[i] {
				return false
			}
		}
		return true
	default:
		return fmt.Sprint(emptyIfNil(a)) == fmt.Sprint(emptyIfNil(b))
	}
}

func lookupAttrWhitelist(snap *ExportSnapshot, hasFilter bool, obj *MappedObject) map[string]bool {
	if !hasFilter || snap == nil || snap.ScopeFilter == nil {
		return nil
	}
	byType := snap.ScopeFilter.ExportedAttributesByType
	for _, key := range []string{obj.TypeID, obj.TypeName, string(obj.RoleKind), "*"} {
		if key == "" {
			continue
		}
		if list, ok := byType[key]; ok {
			out := make(map[string]bool, len(list))
			for _, attr := range list {
				out[attr] = true
			}
			return out
		}
	}
	return map[string]bool{}
}

func flattenHierarchies(specs []MappedSpecification) []flatHierarchyEntry {
	var out []flatHierarchyEntry
	var walk func(specID, viewKind string, parentID *string, depth int, nodes []MappedHierarchyNode)
	walk = func(specID, viewKind string, parentID *string, depth int, nodes []MappedHierarchyNode) {
		for pos, n := range nodes {
			out = append(out, flatHierarchyEntry{
				specID:     specID,
				viewKind:   viewKind,
				hID:        n.ID,
				objectID:   n.ObjectID,
				instance:   n.InstanceKey,
				parentID:   parentID,
				position:   pos,
				depth:      depth,
				isEditable: n.IsEditable,
			})
			pid := n.ID
			walk(specID, viewKind, &pid, depth+1, n.Children)
		}
	}
	for _, sp := range specs {
		walk(sp.ID, sp.ViewKind, nil, 0, sp.Children)
	}
	return out
}

func indexHierByObj(entries []flatHierarchyEntry) map[string][]flatHierarchyEntry {
	out := make(map[string][]flatHierarchyEntry)
	for _, e := range entries {
		out[e.objectID] = append(out[e.objectID], e)
	}
	return out
}

func computePrimaryHierarchyChange(
	baseObjID, impObjID string,
	baseByObj, impByObj map[string][]flatHierarchyEntry,
	snap *ExportSnapshot,
	impToBaseObj map[string]string,
) (*HierarchyChange, bool) {
	bList := baseByObj[baseObjID]
	iList := impByObj[impObjID]
	if len(bList) == 0 && len(iList) == 0 {
		return nil, false
	}
	if len(bList) == 0 && len(iList) > 0 {
		ih := iList[0]
		return &HierarchyChange{
			HierarchyID:      ih.hID,
			ImportedParentID: ih.parentID,
			ImportedPosition: ih.position,
			InstanceKey:      ih.instance,
			Kind:             "added",
		}, false
	}
	if len(bList) > 0 && len(iList) == 0 {
		bh := bList[0]
		return &HierarchyChange{
			HierarchyID:  bh.hID,
			BaseParentID: bh.parentID,
			BasePosition: bh.position,
			InstanceKey:  bh.instance,
			Kind:         "detached",
		}, false
	}
	// Match primary node by HierarchyID (with optional HierarchyIDMap) or fallback index 0.
	bh := bList[0]
	ih := iList[0]
	for _, cand := range iList {
		mapped := cand.hID
		if snap != nil && snap.HierarchyIDMap != nil {
			if m, ok := snap.HierarchyIDMap[cand.hID]; ok {
				mapped = m
			}
		}
		if mapped == bh.hID {
			ih = cand
			break
		}
	}
	_ = impToBaseObj
	parentChanged := strPtrVal(bh.parentID) != strPtrVal(ih.parentID)
	posChanged := bh.position != ih.position
	instChanged := bh.instance != ih.instance
	kind := "unchanged"
	moved := false
	switch {
	case parentChanged:
		kind = "reparented"
		moved = true
	case posChanged || instChanged:
		kind = "moved"
		moved = true
	}
	return &HierarchyChange{
		HierarchyID:      bh.hID,
		BaseParentID:     bh.parentID,
		ImportedParentID: ih.parentID,
		BasePosition:     bh.position,
		ImportedPosition: ih.position,
		InstanceKey:      firstNonEmpty(ih.instance, bh.instance),
		Kind:             kind,
	}, moved
}

func diffAdditionalArchitectureInstances(
	base, imp *MappedDocument,
	baseHier, impHier []flatHierarchyEntry,
	exportedObjSet map[string]bool,
	hasObjFilter bool,
	snap *ExportSnapshot,
	metaByObjID map[string]SectionMeta,
	nextItemID func() string,
) []RoundTripItemDiff {
	// Only track additional placements for objects mounted >=2 times (e.g., same Component at BMS.U1 & MCU.U3).
	baseByID := make(map[string]flatHierarchyEntry)
	baseCountByObj := make(map[string]int)
	for _, bh := range baseHier {
		baseByID[bh.hID] = bh
		baseCountByObj[bh.objectID]++
	}
	impCountByObj := make(map[string]int)
	impByID := make(map[string]flatHierarchyEntry)
	for _, ih := range impHier {
		impByID[ih.hID] = ih
		impCountByObj[ih.objectID]++
	}
	var out []RoundTripItemDiff
	seenPrimary := make(map[string]bool)
	for _, bh := range baseHier {
		if baseCountByObj[bh.objectID] <= 1 && impCountByObj[bh.objectID] <= 1 {
			continue
		}
		if !seenPrimary[bh.objectID] {
			seenPrimary[bh.objectID] = true
			continue
		}
		if hasObjFilter && !exportedObjSet[bh.objectID] {
			continue
		}
		ih, exists := impByID[bh.hID]
		meta := metaByObjID[bh.objectID]
		if !exists {
			it := RoundTripItemDiff{
				ItemID:        nextItemID(),
				Kind:          ChangeMissing,
				BaseSectionID: bh.hID,
				BaseObjectID:  bh.objectID,
				RoleKind:      RoleComponent,
				HierarchyChange: &HierarchyChange{
					HierarchyID:  bh.hID,
					BaseParentID: bh.parentID,
					BasePosition: bh.position,
					InstanceKey:  bh.instance,
					Kind:         "detached",
				},
			}
			if isSectionPinned(snap, meta) {
				it.PermissionViolations = []PermissionViolation{{
					BlockID: strPtr(bh.hID), Code: CodePinnedSourceReadonly, Path: "/hierarchy/" + bh.hID,
					Message: "Pinned architecture view item cannot be detached",
				}}
			}
			out = append(out, it)
			continue
		}
		if bh.instance != ih.instance || bh.position != ih.position || strPtrVal(bh.parentID) != strPtrVal(ih.parentID) {
			hk := "moved"
			if strPtrVal(bh.parentID) != strPtrVal(ih.parentID) {
				hk = "reparented"
			}
			it := RoundTripItemDiff{
				ItemID:        nextItemID(),
				Kind:          ChangeModified,
				MatchMethod:   MatchExactAnchor,
				Similarity:    1.0,
				BaseSectionID: bh.hID,
				BaseObjectID:  bh.objectID,
				RoleKind:      RoleComponent,
				Moved:         true,
				HierarchyChange: &HierarchyChange{
					HierarchyID:      bh.hID,
					BaseParentID:     bh.parentID,
					ImportedParentID: ih.parentID,
					BasePosition:     bh.position,
					ImportedPosition: ih.position,
					InstanceKey:      ih.instance,
					Kind:             hk,
				},
				DefaultSelected: !isSectionPinned(snap, meta),
			}
			if isSectionPinned(snap, meta) {
				it.PermissionViolations = []PermissionViolation{{
					BlockID: strPtr(bh.hID), Code: CodePinnedSourceReadonly, Path: "/hierarchy/" + bh.hID,
					Message: "Pinned architecture view item cannot be moved",
				}}
			}
			out = append(out, it)
		}
	}
	seenPrimaryImp := make(map[string]bool)
	for _, ih := range impHier {
		if baseCountByObj[ih.objectID] <= 1 && impCountByObj[ih.objectID] <= 1 {
			continue
		}
		if !seenPrimaryImp[ih.objectID] {
			seenPrimaryImp[ih.objectID] = true
			continue
		}
		if _, exists := baseByID[ih.hID]; !exists {
			out = append(out, RoundTripItemDiff{
				ItemID:       nextItemID(),
				Kind:         ChangeAdded,
				BaseObjectID: ih.objectID,
				RoleKind:     RoleComponent,
				HierarchyChange: &HierarchyChange{
					HierarchyID:      ih.hID,
					ImportedParentID: ih.parentID,
					ImportedPosition: ih.position,
					InstanceKey:      ih.instance,
					Kind:             "added",
				},
				DefaultSelected: false,
			})
		}
	}
	_ = base
	_ = imp
	return out
}

func relationEndpointTuple(r MappedRelation, remapObj map[string]string) (srcKind, srcObj, srcArch, dstKind, dstObj, dstArch string) {
	srcObj = r.SourceID
	if mapped, ok := remapObj[srcObj]; ok && mapped != "" {
		srcObj = mapped
	}
	dstObj = r.TargetID
	if mapped, ok := remapObj[dstObj]; ok && mapped != "" {
		dstObj = mapped
	}
	if r.Attributes != nil {
		if s, ok := r.Attributes["df_source_endpoint_kind"].(string); ok {
			srcKind = s
		}
		if s, ok := r.Attributes["df_source_arch_node_id"].(string); ok {
			srcArch = s
		}
		if s, ok := r.Attributes["df_target_endpoint_kind"].(string); ok {
			dstKind = s
		}
		if s, ok := r.Attributes["df_target_arch_node_id"].(string); ok {
			dstArch = s
		}
	}
	return srcKind, srcObj, srcArch, dstKind, dstObj, dstArch
}

func relationSignature(r MappedRelation, remapObj map[string]string) string {
	sk, so, sa, dk, do, da := relationEndpointTuple(r, remapObj)
	raw, _ := json.Marshal(map[string]any{
		"type": r.TypeID, "sk": sk, "so": so, "sa": sa, "dk": dk, "do": do, "da": da, "attrs": r.Attributes,
	})
	return string(raw)
}

func diffRelations(
	baseRels, impRels, curRels []MappedRelation,
	impToBaseObj map[string]string,
	hasObjFilter bool,
	exportedObjSet map[string]bool,
	snap *ExportSnapshot,
	metaByObjID map[string]SectionMeta,
) []RelationDiff {
	baseByID := make(map[string]MappedRelation, len(baseRels))
	baseByKey := make(map[string]MappedRelation, len(baseRels))
	for _, r := range baseRels {
		baseByID[r.ID] = r
		sk, so, sa, dk, do, da := relationEndpointTuple(r, nil)
		baseByKey[fmt.Sprintf("%s|%s|%s|%s|%s|%s|%s", r.TypeID, sk, so, sa, dk, do, da)] = r
	}
	curByID := make(map[string]MappedRelation, len(curRels))
	for _, r := range curRels {
		curByID[r.ID] = r
	}

	matchedBase := make(map[string]bool)
	var out []RelationDiff

	for _, ir := range impRels {
		sk, so, sa, dk, do, da := relationEndpointTuple(ir, impToBaseObj)
		key := fmt.Sprintf("%s|%s|%s|%s|%s|%s|%s", ir.TypeID, sk, so, sa, dk, do, da)
		br, found := baseByID[ir.ID]
		if !found {
			br, found = baseByKey[key]
		}
		if !found {
			pinned := isSectionPinned(snap, metaByObjID[so]) || isSectionPinned(snap, metaByObjID[do])
			out = append(out, RelationDiff{
				RelationID:         ir.ID,
				RelationTypeID:     ir.TypeID,
				SourceEndpointKind: sk,
				SourceObjectID:     so,
				SourceArchNodeID:   sa,
				TargetEndpointKind: dk,
				TargetObjectID:     do,
				TargetArchNodeID:   da,
				Kind:               "added",
				PermissionDenied:   pinned,
				DefaultSelected:    !pinned,
			})
			continue
		}
		matchedBase[br.ID] = true
		cr, hasCur := curByID[br.ID]
		if !hasCur {
			cr = br
		}
		bSig := relationSignature(br, nil)
		iSig := relationSignature(ir, impToBaseObj)
		cSig := relationSignature(cr, nil)
		pinned := isSectionPinned(snap, metaByObjID[so]) || isSectionPinned(snap, metaByObjID[do])
		var kind string
		switch {
		case iSig == bSig:
			kind = "unchanged"
		case cSig == bSig:
			kind = "modified"
		case cSig == iSig:
			kind = "unchanged"
		default:
			kind = "conflict"
		}
		out = append(out, RelationDiff{
			RelationID:         br.ID,
			RelationTypeID:     ir.TypeID,
			SourceEndpointKind: sk,
			SourceObjectID:     so,
			SourceArchNodeID:   sa,
			TargetEndpointKind: dk,
			TargetObjectID:     do,
			TargetArchNodeID:   da,
			Kind:               kind,
			PermissionDenied:   pinned && kind != "unchanged",
			DefaultSelected:    kind == "modified" && !pinned,
		})
	}

	for _, br := range baseRels {
		if matchedBase[br.ID] {
			continue
		}
		sk, so, sa, dk, do, da := relationEndpointTuple(br, nil)
		if hasObjFilter && (!exportedObjSet[so] || !exportedObjSet[do]) {
			continue
		}
		pinned := isSectionPinned(snap, metaByObjID[so]) || isSectionPinned(snap, metaByObjID[do])
		out = append(out, RelationDiff{
			RelationID:         br.ID,
			RelationTypeID:     br.TypeID,
			SourceEndpointKind: sk,
			SourceObjectID:     so,
			SourceArchNodeID:   sa,
			TargetEndpointKind: dk,
			TargetObjectID:     do,
			TargetArchNodeID:   da,
			Kind:               "removed",
			PermissionDenied:   pinned,
			DefaultSelected:    false,
		})
	}
	return out
}

func sectionForObject(existingSec map[string]any, secID string, body map[string]any, assetDims map[string][2]int) map[string]any {
	if existingSec != nil {
		out := cloneMap(existingSec)
		denoiseImageNaturalDims(out, assetDims)
		return out
	}
	if body == nil {
		return nil
	}
	rawContent, _ := body["content"].([]any)
	content := make([]any, 0, len(rawContent))
	for _, c := range rawContent {
		if m, ok := c.(map[string]any); ok {
			content = append(content, cloneMap(m))
		}
	}
	if len(content) == 0 {
		content = []any{map[string]any{"type": "paragraph", "id": secID + "-empty", "content": []any{}}}
	}
	sec := map[string]any{"type": "section", "id": secID, "content": content}
	denoiseImageNaturalDims(sec, assetDims)
	return sec
}

func canonicalBodySignature(body map[string]any, assetDims map[string][2]int) string {
	if body == nil {
		return ""
	}
	cloned := cloneMap(body)
	denoiseImageNaturalDims(cloned, assetDims)
	children, _ := cloned["content"].([]any)
	sigs := make([]string, 0, len(children))
	for _, raw := range children {
		if m, ok := raw.(map[string]any); ok {
			sigs = append(sigs, transfer.CanonicalBlockSignature(m))
		}
	}
	raw, _ := json.Marshal(sigs)
	return string(raw)
}

func denoiseImageNaturalDims(node map[string]any, assetDims map[string][2]int) {
	if node == nil || len(assetDims) == 0 {
		return
	}
	var walk func(n any)
	walk = func(n any) {
		switch v := n.(type) {
		case map[string]any:
			if v["type"] == "image" {
				if attrs, ok := v["attrs"].(map[string]any); ok {
					aid, _ := attrs["assetId"].(string)
					if dims, ok := assetDims[aid]; ok {
						w := intFromAny(attrs["width"])
						h := intFromAny(attrs["height"])
						if w > 0 && h > 0 && absDiff(w, dims[0]) <= 2 && absDiff(h, dims[1]) <= 2 {
							delete(attrs, "width")
							delete(attrs, "height")
						}
					}
				}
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
	walk(node)
}

func applyReqIFPermissionPreChecks(
	items []RoundTripItemDiff,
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
		var dec RoundTripApplyDecision
		switch it.Kind {
		case ChangeModified:
			if it.ImportedSection == nil {
				continue
			}
			dec = RoundTripApplyDecision{ItemID: it.ItemID, Action: ActionApplyImported, ApplyMove: false}
		case ChangeAdded:
			if it.ImportedSection == nil {
				continue
			}
			dec = RoundTripApplyDecision{ItemID: it.ItemID, Action: ActionCreateNew}
		case ChangeMissing:
			if it.BaseSectionID == "" {
				continue
			}
			dec = RoundTripApplyDecision{ItemID: it.ItemID, Action: ActionDetachHierarchy}
		default:
			continue
		}
		candidate, err := applyItemMutation(cloneMap(currentDoc), *it, dec, cloneBoolMap(allIDs))
		if err != nil {
			continue
		}
		res := kdoc.ValidateBlockPermissionChanges(currentDoc, candidate, livePolicy, permOpts...)
		if !res.OK {
			it.DefaultSelected = false
			it.PermissionViolations = convertKDocViolations(res.Violations)
		}
	}
}

func applyItemMutation(doc map[string]any, it RoundTripItemDiff, dec RoundTripApplyDecision, usedIDs map[string]bool) (map[string]any, error) {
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
		newSec := cloneMap(dec.MergedSection)
		if newSec == nil {
			newSec = cloneMap(it.ImportedSection)
		}
		if newSec == nil {
			return nil, fmt.Errorf("missing importedSection for added item %q", it.ItemID)
		}
		alloc := transfer.NewBlockIDAllocatorWithUsed(usedIDs)
		assignFreshIDs(newSec, alloc)
		insertAt := len(content)
		if it.insertAfterBaseID != "" {
			if idx := findIdx(it.insertAfterBaseID); idx >= 0 {
				insertAt = idx + 1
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
		srcSec := cloneMap(dec.MergedSection)
		if srcSec == nil {
			srcSec = cloneMap(it.ImportedSection)
		}
		if srcSec == nil {
			return nil, fmt.Errorf("missing importedSection for item %q", it.ItemID)
		}
		srcSec["id"] = targetID
		inheritedSec := transfer.InheritBlockIDsWithOptions(curSec, srcSec, transfer.InheritBlockIDOptions{
			ExternalUsedIDs:    usedIDs,
			PositionalFallback: true,
		})
		if inheritedSec == nil {
			return nil, fmt.Errorf("failed to inherit block IDs for item %q", it.ItemID)
		}
		inheritedSec["id"] = targetID
		if !dec.ApplyMove {
			content[idx] = inheritedSec
			doc["content"] = content
			return doc, nil
		}
		without := make([]any, 0, len(content)-1)
		without = append(without, content[:idx]...)
		without = append(without, content[idx+1:]...)
		destIdx := idx
		located := false
		if it.insertAfterBaseID != "" {
			for k, raw := range without {
				if m, ok := raw.(map[string]any); ok && m["id"] == it.insertAfterBaseID {
					destIdx = k + 1
					located = true
					break
				}
			}
		}
		if !located && it.insertBeforeBaseID != "" {
			for k, raw := range without {
				if m, ok := raw.(map[string]any); ok && m["id"] == it.insertBeforeBaseID {
					destIdx = k
					located = true
					break
				}
			}
		}
		if !located && it.HierarchyChange != nil && it.HierarchyChange.ImportedPosition >= 0 {
			destIdx = it.HierarchyChange.ImportedPosition
		}
		if destIdx < 0 {
			destIdx = 0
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
		sawPinned, sawWritable := false, false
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

func itemIsPinned(snap *ExportSnapshot, it RoundTripItemDiff, overrideBaseID string) bool {
	if it.IncludeMode == IncludeModePinned {
		return true
	}
	if snap == nil {
		return false
	}
	for _, key := range []string{overrideBaseID, it.BaseSectionID, it.BaseObjectID} {
		if key != "" {
			if meta, ok := snap.SectionMeta[key]; ok && isSectionPinned(snap, meta) {
				return true
			}
		}
	}
	if it.SourceID != "" {
		if src, ok := snap.SourceScopes[it.SourceID]; ok && src.IncludeMode == IncludeModePinned {
			return true
		}
	}
	return false
}

func effectiveIncludeMode(snap *ExportSnapshot, meta SectionMeta) IncludeMode {
	if snap != nil && meta.SourceID != "" {
		if src, ok := snap.SourceScopes[meta.SourceID]; ok && src.IncludeMode != "" {
			return src.IncludeMode
		}
	}
	return meta.IncludeMode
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

func sectionHasDegradedBlock(sec map[string]any, degraded map[string]bool) bool {
	if sec == nil || len(degraded) == 0 {
		return false
	}
	found := false
	var walk func(n any)
	walk = func(n any) {
		if found {
			return
		}
		switch v := n.(type) {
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

func hasAnyConvergedAttr(diffs []AttributeDiff) bool {
	for _, d := range diffs {
		if d.Status == "converged" {
			return true
		}
	}
	return false
}

func objectBody(obj *MappedObject) map[string]any {
	if obj == nil {
		return nil
	}
	return obj.BodyKDoc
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

func collectAllDocIDs(doc map[string]any) map[string]bool {
	used := make(map[string]bool)
	var walk func(n any)
	walk = func(n any) {
		switch v := n.(type) {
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

func assignFreshIDs(node map[string]any, alloc *transfer.BlockIDAllocator) {
	if node == nil {
		return
	}
	if _, ok := node["id"].(string); ok {
		node["id"] = alloc.NextBlockID()
	}
	if ch, ok := node["content"].([]any); ok {
		for _, c := range ch {
			if m, ok := c.(map[string]any); ok {
				assignFreshIDs(m, alloc)
			}
		}
	}
}

func convertKDocViolations(in []kdoc.PermissionViolation) []PermissionViolation {
	if len(in) == 0 {
		return nil
	}
	out := make([]PermissionViolation, len(in))
	for i, v := range in {
		out[i] = PermissionViolation{
			BlockID: v.BlockID, Code: v.Code, Path: v.Path, Message: v.Message,
		}
	}
	return out
}

func cloneMap(src map[string]any) map[string]any {
	if src == nil {
		return nil
	}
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

func cloneBoolMap(in map[string]bool) map[string]bool {
	out := make(map[string]bool, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

func wrapDoc(sec map[string]any) map[string]any {
	return map[string]any{"schema": "kdoc", "version": float64(1), "type": "document", "content": []any{sec}}
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}

func sortedStringSlice(v any) []string {
	var out []string
	switch s := v.(type) {
	case []string:
		out = append(out, s...)
	case []any:
		for _, e := range s {
			if str, ok := e.(string); ok {
				out = append(out, str)
			}
		}
	case string:
		if s != "" {
			out = append(out, s)
		}
	}
	sort.Strings(out)
	return out
}

func toFloat64(v any) (float64, bool) {
	switch n := v.(type) {
	case float64:
		return n, true
	case float32:
		return float64(n), true
	case int:
		return float64(n), true
	case int64:
		return float64(n), true
	case int32:
		return float64(n), true
	default:
		return 0, false
	}
}

func emptyIfNil(v any) any {
	if v == nil {
		return ""
	}
	return v
}

func firstNonEmpty(vals ...string) string {
	for _, v := range vals {
		if s := strings.TrimSpace(v); s != "" {
			return s
		}
	}
	return ""
}

func strPtr(s string) *string {
	v := s
	return &v
}

func nullableID(id string) *string {
	if strings.TrimSpace(id) == "" {
		return nil
	}
	v := id
	return &v
}

func strPtrVal(p *string) string {
	if p == nil {
		return ""
	}
	return *p
}

func absDiff(a, b int) int {
	if a > b {
		return a - b
	}
	return b - a
}
