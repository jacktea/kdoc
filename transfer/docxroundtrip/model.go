// Package docxroundtrip implements DocFabric's pure-Go (CGO_ENABLED=0) Word
// round-trip export prototype, triple-layer anchor writer, ExportSnapshot
// contract, and pure-Go SHA-256 + dHash media fingerprinting.
package docxroundtrip

import (
	"regexp"
	"strings"
)

const (
	// ProtocolVersion is the current Word/ReqIF round-trip protocol version.
	ProtocolVersion = 1

	// StyleIDReqTitle is the dedicated non-Heading paragraph style for item titles.
	StyleIDReqTitle = "DFReqTitle"
	// StyleIDReadonlyHint is the subtle character style used for non-locking read-only markers.
	StyleIDReadonlyHint = "DFReadonlyHint"

	// BookmarkPrefixSection prefixes short OOXML bookmarks anchoring top-level KDoc sections.
	BookmarkPrefixSection = "_df_s_"
	// BookmarkPrefixBlock prefixes short OOXML bookmarks anchoring key child KDoc blocks.
	BookmarkPrefixBlock = "_df_b_"
	// MaxBookmarkLength enforces OOXML / Microsoft Word's 40-character bookmark name limit.
	MaxBookmarkLength = 40

	// DefaultReadonlyMarker is the visible soft hint appended to read-only items.
	DefaultReadonlyMarker = "〔只读〕"
	// DefaultReviewBannerText is the non-locking notice shown at the top of review-mode exports.
	DefaultReviewBannerText = "审阅模式：仅收集批注，导入时将忽略正文修改 〔只读〕"
)

// ExportMode identifies the round-trip export mode.
type ExportMode string

const (
	ExportModeCollaboration  ExportMode = "collaboration"
	ExportModeReview         ExportMode = "review"
	ExportModeReqIFRoundTrip ExportMode = "reqif_roundtrip"
)

// RoleKind classifies a top-level section semantically (aligned with ReqIF 1.2 & heavy SE model).
type RoleKind string

const (
	RoleHeading       RoleKind = "heading"
	RoleRequirement   RoleKind = "requirement"
	RoleInterfaceReq  RoleKind = "interface_req"
	RoleDesignItem    RoleKind = "design_item"
	RoleInformation   RoleKind = "information"
	RoleTestCase      RoleKind = "testcase"
	RoleRisk          RoleKind = "risk"
	RoleIssue         RoleKind = "issue"
	RoleChangeRequest RoleKind = "change_request"
	RoleTask          RoleKind = "task"
	// RoleComponent is used only when projecting architecture views (FBS/LBS/PBS) for export;
	// in the repository domain model Component is a standalone first-class entity.
	RoleComponent RoleKind = "component"
)

// IsItemTitleRole reports whether role renders a non-Heading DFReqTitle header line.
func (r RoleKind) IsItemTitleRole() bool {
	switch r {
	case RoleRequirement,
		RoleInterfaceReq,
		RoleDesignItem,
		RoleTestCase,
		RoleRisk,
		RoleIssue,
		RoleChangeRequest,
		RoleTask,
		RoleComponent:
		return true
	default:
		return false
	}
}

// ScopeType identifies the exported specification scope.
// Composite specifications use ScopeTypeSpecification together with IsComposite=true.
type ScopeType string

const (
	ScopeTypeSpecification ScopeType = "specification"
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

// ExportScopeFilter restricts diffing to an explicit exported subset (e.g., supplier subset round-trip)
// so unexported internal objects/attributes are never misclassified as deleted or cleared.
type ExportScopeFilter struct {
	ExportedObjectIDs        []string            `json:"exportedObjectIds,omitempty"`
	ExportedAttributesByType map[string][]string `json:"exportedAttributesByType,omitempty"`
}

// SectionMeta records ReqIF semantic metadata for one projected KDoc section.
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

// BookmarkTarget maps a short bookmark token back to its real KDoc section or child block ID.
type BookmarkTarget struct {
	Kind      string `json:"kind"` // "section" | "block"
	TargetID  string `json:"targetId"`
	SectionID string `json:"sectionId"`
}

// AssetFingerprint stores pure-Go media identity data for round-trip asset deduplication.
type AssetFingerprint struct {
	SHA256   string `json:"sha256"`
	MimeType string `json:"mimeType"`
	Width    int    `json:"width,omitempty"`
	Height   int    `json:"height,omitempty"`
	DHash    string `json:"dHash,omitempty"`
}

// ExportSnapshot mirrors docs/design/kdoc-word-roundtrip-spec.md §4.
type ExportSnapshot struct {
	ExportID          string                      `json:"exportId"`
	ProtocolVersion   int                         `json:"protocolVersion"`
	SourceFormat      string                      `json:"sourceFormat"`
	ExportMode        ExportMode                  `json:"exportMode"`
	ScopeType         ScopeType                   `json:"scopeType"`
	IsComposite       bool                        `json:"isComposite,omitempty"`
	ScopeID           string                      `json:"scopeId"`
	BaseRevision      int                         `json:"baseRevision"`
	CutTxSeq          int64                       `json:"cutTxSeq,omitempty"`
	CreatedAt         string                      `json:"createdAt"`
	CreatedBy         string                      `json:"createdBy,omitempty"`
	SourceScopes      map[string]SourceScope      `json:"sourceScopes,omitempty"`
	ComposeSourceMap  map[string]any              `json:"composeSourceMap,omitempty"`
	ScopeFilter       *ExportScopeFilter          `json:"scopeFilter,omitempty"`
	BookmarkMap       map[string]BookmarkTarget   `json:"bookmarkMap"`
	SectionMeta       map[string]SectionMeta      `json:"sectionMeta"`
	BaseDocument      map[string]any              `json:"baseDocument,omitempty"`
	AssetFingerprints map[string]AssetFingerprint `json:"assetFingerprints"`
	ReadonlyMarkers   []string                    `json:"readonlyMarkers,omitempty"`
	DegradedBlockIDs  []string                    `json:"degradedBlockIds,omitempty"`
}

var coreFallbackRe = regexp.MustCompile(`\[df-rt:v1:([^\]\s]+)\]`)

// FormatCoreFallback returns the docProps/core.xml <dc:description> fallback token.
func FormatCoreFallback(exportID string) string {
	return "[df-rt:v1:" + strings.TrimSpace(exportID) + "]"
}

// ExtractCoreFallback extracts the export ID from a core.xml <dc:description> string.
func ExtractCoreFallback(description string) (string, bool) {
	m := coreFallbackRe.FindStringSubmatch(description)
	if len(m) != 2 || strings.TrimSpace(m[1]) == "" {
		return "", false
	}
	return m[1], true
}

const (
	// CodePinnedSourceReadonly is returned when an edit targets a pinned composite source.
	CodePinnedSourceReadonly = "pinned_source_readonly"
	// CodeReviewModeReadonly is returned when a body/outline mutation targets a review-mode import.
	CodeReviewModeReadonly = "review_mode_readonly"
)

// ChangeKind classifies a three-way round-trip diff entry (aligned with spec §7).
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

// MatchMethod identifies how an imported section was aligned to a base section.
type MatchMethod string

const (
	MatchExactAnchor     MatchMethod = "exact_anchor"
	MatchExactKey        MatchMethod = "exact_key"
	MatchExactContent    MatchMethod = "exact_content"
	MatchSuggestedHigh   MatchMethod = "suggested_high"
	MatchSuggestedMedium MatchMethod = "suggested_medium"
	MatchManual          MatchMethod = "manual"
)

// FingerprintSource identifies where the L0 export snapshot fingerprint came from.
type FingerprintSource string

const (
	FingerprintCustomXML       FingerprintSource = "custom_xml"
	FingerprintCoreFallback    FingerprintSource = "core_fallback"
	FingerprintReqIFHeader     FingerprintSource = "reqif_header"
	FingerprintManualSelection FingerprintSource = "manual_selection"
)

// CommentDelta describes one imported review comment with idempotent deduplication hash.
type CommentDelta struct {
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

// ItemDiff models one item in the unified RoundTripImportReport (spec §7).
type ItemDiff struct {
	ItemID               string                `json:"itemId"`
	Kind                 ChangeKind            `json:"kind"`
	MatchMethod          MatchMethod           `json:"matchMethod,omitempty"`
	Similarity           float64               `json:"similarity,omitempty"`
	BaseSectionID        string                `json:"baseSectionId,omitempty"`
	BaseObjectID         string                `json:"baseObjectId,omitempty"`
	RoleKind             RoleKind              `json:"roleKind,omitempty"`
	ForeignKey           string                `json:"foreignKey,omitempty"`
	ImportedTitle        string                `json:"-"`
	ImportedForeignKey   string                `json:"-"`
	ImportedBlockPins    map[int]string        `json:"-"`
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
	AttributeDiffs       []any                 `json:"attributeDiffs,omitempty"`
	HierarchyChange      any                   `json:"hierarchyChange,omitempty"`
	DefaultSelected      bool                  `json:"defaultSelected"`
	insertAfterBaseID    string
	insertBeforeBaseID   string
}

// ImportReportSummary aggregates counts for RoundTripImportReport.
type ImportReportSummary struct {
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

// ImportReport is the unified preview/apply contract shared by Word and ReqIF round-trips.
type ImportReport struct {
	ProtocolVersion   int                 `json:"protocolVersion"`
	SourceFormat      string              `json:"sourceFormat"`
	ExportMode        ExportMode          `json:"exportMode"`
	ExportID          string              `json:"exportId,omitempty"`
	ScopeType         ScopeType           `json:"scopeType"`
	IsComposite       bool                `json:"isComposite,omitempty"`
	ScopeID           string              `json:"scopeId"`
	BaseRevision      *int                `json:"baseRevision,omitempty"`
	CurrentRevision   int                 `json:"currentRevision"`
	FingerprintSource FingerprintSource   `json:"fingerprintSource"`
	Warnings          []string            `json:"warnings"`
	Items             []ItemDiff          `json:"items"`
	Comments          []CommentDelta      `json:"comments"`
	RelationDiffs     []any               `json:"relationDiffs,omitempty"`
	Summary           ImportReportSummary `json:"summary"`
	snapshot          *ExportSnapshot
}

// ApplyAction enumerates allowed human review decisions on a round-trip diff item.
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

// ApplyDecision represents one confirmed decision from the preview wizard.
type ApplyDecision struct {
	ItemID              string         `json:"itemId"`
	Action              ApplyAction    `json:"action"`
	TargetBaseSectionID string         `json:"targetBaseSectionId,omitempty"`
	TargetSpecID        string         `json:"targetSpecId,omitempty"`
	ApplyMove           bool           `json:"applyMove,omitempty"`
	MergedSection       map[string]any `json:"mergedSection,omitempty"`
}
