//! Round-trip protocol types mirroring `transfer/docxroundtrip/model.go`.
//! Zero extra JSON fields are added to `ExportSnapshot` so snapshots remain
//! 100% compatible with Go `cmd/kdoc` `DisallowUnknownFields` decoders.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROTOCOL_VERSION: i32 = 1;

pub const STYLE_ID_REQ_TITLE: &str = "DFReqTitle";
pub const STYLE_ID_READONLY_HINT: &str = "DFReadonlyHint";

pub const BOOKMARK_PREFIX_SECTION: &str = "_df_s_";
pub const BOOKMARK_PREFIX_BLOCK: &str = "_df_b_";
pub const MAX_BOOKMARK_LENGTH: usize = 40;

pub const DEFAULT_READONLY_MARKER: &str = "〔只读〕";
pub const DEFAULT_REVIEW_BANNER_TEXT: &str = "审阅模式：仅收集批注，导入时将忽略正文修改 〔只读〕";

pub const CODE_PINNED_SOURCE_READONLY: &str = "pinned_source_readonly";
pub const CODE_REVIEW_MODE_READONLY: &str = "review_mode_readonly";

static CORE_FALLBACK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[df-rt:v1:([^\]\s]+)\]").expect("valid core fallback regex"));

pub fn format_core_fallback(export_id: &str) -> String {
    format!("[df-rt:v1:{}]", export_id.trim())
}

pub fn extract_core_fallback(description: &str) -> Option<String> {
    let caps = CORE_FALLBACK_RE.captures(description)?;
    let id = caps.get(1)?.as_str().trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ExportMode {
    #[default]
    #[serde(rename = "collaboration")]
    Collaboration,
    #[serde(rename = "review")]
    Review,
    #[serde(rename = "reqif_roundtrip")]
    ReqIFRoundTrip,
}

impl ExportMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Collaboration => "collaboration",
            Self::Review => "review",
            Self::ReqIFRoundTrip => "reqif_roundtrip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "collaboration" => Some(Self::Collaboration),
            "review" => Some(Self::Review),
            "reqif_roundtrip" => Some(Self::ReqIFRoundTrip),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RoleKind {
    #[default]
    #[serde(rename = "")]
    Unset,
    #[serde(rename = "heading")]
    Heading,
    #[serde(rename = "requirement")]
    Requirement,
    #[serde(rename = "interface_req")]
    InterfaceReq,
    #[serde(rename = "design_item")]
    DesignItem,
    #[serde(rename = "information")]
    Information,
    #[serde(rename = "testcase")]
    TestCase,
    #[serde(rename = "risk")]
    Risk,
    #[serde(rename = "issue")]
    Issue,
    #[serde(rename = "change_request")]
    ChangeRequest,
    #[serde(rename = "task")]
    Task,
    #[serde(rename = "component")]
    Component,
    #[serde(untagged)]
    Other(String),
}

impl RoleKind {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Unset) || matches!(self, Self::Other(s) if s.is_empty())
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Unset => "",
            Self::Heading => "heading",
            Self::Requirement => "requirement",
            Self::InterfaceReq => "interface_req",
            Self::DesignItem => "design_item",
            Self::Information => "information",
            Self::TestCase => "testcase",
            Self::Risk => "risk",
            Self::Issue => "issue",
            Self::ChangeRequest => "change_request",
            Self::Task => "task",
            Self::Component => "component",
            Self::Other(s) => s.as_str(),
        }
    }

    pub fn is_item_title_role(&self) -> bool {
        matches!(
            self,
            Self::Requirement
                | Self::InterfaceReq
                | Self::DesignItem
                | Self::TestCase
                | Self::Risk
                | Self::Issue
                | Self::ChangeRequest
                | Self::Task
                | Self::Component
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScopeType {
    #[default]
    #[serde(rename = "specification")]
    Specification,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum IncludeMode {
    #[default]
    #[serde(rename = "")]
    Unset,
    #[serde(rename = "own")]
    Own,
    #[serde(rename = "live")]
    Live,
    #[serde(rename = "pinned")]
    Pinned,
    #[serde(untagged)]
    Other(String),
}

impl IncludeMode {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Unset) || matches!(self, Self::Other(s) if s.is_empty())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceScope {
    pub source_id: String,
    pub spec_id: String,
    pub include_mode: IncludeMode,
    pub base_revision: i32,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub cut_tx_seq: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pinned_baseline_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportScopeFilter {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exported_object_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub exported_attributes_by_type: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionMeta {
    pub section_id: String,
    pub object_id: String,
    pub role_kind: RoleKind,
    pub source_spec_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    #[serde(default, skip_serializing_if = "IncludeMode::is_empty")]
    pub include_mode: IncludeMode,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub hierarchy_depth: i32,
    // Intentionally NO skip_serializing_if to match Go JSON contract.
    #[serde(default)]
    pub req_nesting_level: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub foreign_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkTarget {
    pub kind: String, // "section" | "block"
    pub target_id: String,
    pub section_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetFingerprint {
    pub sha256: String,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub width: i32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub height: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub d_hash: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExportSnapshot {
    pub export_id: String,
    pub protocol_version: i32,
    pub source_format: String,
    pub export_mode: ExportMode,
    pub scope_type: ScopeType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_composite: bool,
    pub scope_id: String,
    pub base_revision: i32,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub cut_tx_seq: i64,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_by: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub source_scopes: HashMap<String, SourceScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose_source_map: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_filter: Option<ExportScopeFilter>,
    // Always serialized even when empty (no omitempty in Go).
    #[serde(default)]
    pub bookmark_map: HashMap<String, BookmarkTarget>,
    #[serde(default)]
    pub section_meta: HashMap<String, SectionMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_document: Option<Value>,
    #[serde(default)]
    pub asset_fingerprints: HashMap<String, AssetFingerprint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readonly_markers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded_block_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChangeKind {
    #[default]
    #[serde(rename = "unchanged")]
    Unchanged,
    #[serde(rename = "modified")]
    Modified,
    #[serde(rename = "added")]
    Added,
    #[serde(rename = "missing")]
    Missing,
    #[serde(rename = "conflict")]
    Conflict,
    #[serde(rename = "converged")]
    Converged,
    #[serde(rename = "suggested_pair")]
    SuggestedPair,
    #[serde(rename = "merged_conflict")]
    MergedConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MatchMethod {
    #[default]
    #[serde(rename = "")]
    None,
    #[serde(rename = "exact_anchor")]
    ExactAnchor,
    #[serde(rename = "exact_key")]
    ExactKey,
    #[serde(rename = "exact_content")]
    ExactContent,
    #[serde(rename = "suggested_high")]
    SuggestedHigh,
    #[serde(rename = "suggested_medium")]
    SuggestedMedium,
    #[serde(rename = "manual")]
    Manual,
}

impl MatchMethod {
    pub fn is_empty(&self) -> bool {
        matches!(self, Self::None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum FingerprintSource {
    #[default]
    #[serde(rename = "manual_selection")]
    ManualSelection,
    #[serde(rename = "custom_xml")]
    CustomXML,
    #[serde(rename = "core_fallback")]
    CoreFallback,
    #[serde(rename = "reqif_header")]
    ReqIFHeader,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentDelta {
    pub external_comment_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub imported_author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub imported_initials: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub imported_created_at: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_section_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_object_id: String,
    pub dedupe_hash: String,
    pub already_imported: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionViolation {
    pub block_id: Option<String>,
    pub code: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockDiffSummary {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub moved: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDiff {
    pub item_id: String,
    pub kind: ChangeKind,
    #[serde(default, skip_serializing_if = "MatchMethod::is_empty")]
    pub match_method: MatchMethod,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub similarity: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_section_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_object_id: String,
    #[serde(default, skip_serializing_if = "RoleKind::is_empty")]
    pub role_kind: RoleKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub foreign_key: String,
    #[serde(skip)]
    pub imported_title: String,
    #[serde(skip)]
    pub imported_foreign_key: String,
    #[serde(skip)]
    pub imported_block_pins: HashMap<usize, String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_spec_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_id: String,
    #[serde(default, skip_serializing_if = "IncludeMode::is_empty")]
    pub include_mode: IncludeMode,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub boundary_ambiguous: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub rewrite_ratio: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub degraded_warning: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permission_violations: Vec<PermissionViolation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collided_section_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_section: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_section: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_section: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_diff_summary: Option<BlockDiffSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attribute_diffs: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_change: Option<Value>,
    // Intentionally NO skip_serializing_if.
    pub default_selected: bool,
    #[serde(skip)]
    pub(crate) insert_after_base_id: String,
    #[serde(skip)]
    pub(crate) insert_before_base_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReportSummary {
    pub unchanged: usize,
    pub modified: usize,
    pub added: usize,
    pub missing: usize,
    pub conflict: usize,
    pub suggested_pair: usize,
    pub merged_conflict: usize,
    pub permission_denied: usize,
    pub moved: usize,
    pub comments_new: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub protocol_version: i32,
    pub source_format: String,
    pub export_mode: ExportMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub export_id: String,
    pub scope_type: ScopeType,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_composite: bool,
    pub scope_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<i32>,
    pub current_revision: i32,
    pub fingerprint_source: FingerprintSource,
    pub warnings: Vec<String>,
    pub items: Vec<ItemDiff>,
    pub comments: Vec<CommentDelta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relation_diffs: Vec<Value>,
    pub summary: ImportReportSummary,
    #[serde(skip)]
    pub(crate) snapshot: Option<ExportSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApplyAction {
    #[serde(rename = "apply_imported")]
    ApplyImported,
    #[serde(rename = "keep_current")]
    KeepCurrent,
    #[serde(rename = "create_new")]
    CreateNew,
    #[serde(rename = "detach_hierarchy")]
    DetachHierarchy,
    #[serde(rename = "mark_deprecated")]
    MarkDeprecated,
    #[serde(rename = "pair_with_base")]
    PairWithBase,
    #[serde(rename = "convert_to_comment")]
    ConvertToComment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyDecision {
    pub item_id: String,
    pub action: ApplyAction,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_base_section_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_spec_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub apply_move: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_section: Option<Value>,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}
