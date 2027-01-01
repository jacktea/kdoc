//! ReqIF three-way round-trip diffing, snapshot contract, and two-step
//! real-time `BlockPermission` gate mirroring `transfer/reqif/diff.go`.

mod engine;
mod permissions;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use engine::{DiffOptions, diff};
pub use kdoc_transfer::roundtrip::{
    ApplyAction, ApplyDecision, ApplyItemResult, ApplyValidationResult, AssetFingerprint,
    BlockDiffSummary, CODE_PINNED_SOURCE_READONLY, ChangeKind, CommentDelta, ExportScopeFilter,
    FingerprintSource, ImportReportSummary, IncludeMode, MatchMethod, PROTOCOL_VERSION,
    PermissionViolation, RoleKind, SectionMeta, SourceScope,
};
pub use permissions::{ApplyOptions, build_and_validate_next_document};

use crate::model::DatatypeKind;

/// Baseline snapshot contract for ReqIF round-trip diffing (14 fields).
/// Deliberately separate from `kdoc_docx::roundtrip::ExportSnapshot` so Go
/// `cmd/kdoc` `DisallowUnknownFields` decoders stay 100% compatible.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReqIFExportSnapshot {
    pub export_id: String,
    pub protocol_version: i32,
    pub scope_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_composite: bool,
    pub base_revision: i32,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub cut_tx_seq: i64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_scopes: BTreeMap<String, SourceScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_filter: Option<ExportScopeFilter>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_id_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub hierarchy_id_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub section_meta: BTreeMap<String, SectionMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_document: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub asset_fingerprints: BTreeMap<String, AssetFingerprint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub degraded_block_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributeDiff {
    pub attribute_name: String,
    pub reqif_datatype: DatatypeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<Value>,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HierarchyChange {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hierarchy_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub base_position: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub imported_position: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instance_key: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationDiff {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relation_id: String,
    pub relation_type_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_endpoint_kind: String,
    pub source_object_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_arch_node_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_endpoint_kind: String,
    pub target_object_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_arch_node_id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission_denied: bool,
    pub default_selected: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundTripItemDiff {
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
    pub attribute_diffs: Vec<AttributeDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hierarchy_change: Option<HierarchyChange>,
    pub default_selected: bool,
    #[serde(skip)]
    pub(crate) insert_after_base_id: String,
    #[serde(skip)]
    pub(crate) insert_before_base_id: String,
}

/// Top-level report isomorphic with `kdoc_docx::roundtrip::ImportReport`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundTripImportReport {
    pub protocol_version: i32,
    pub source_format: String,
    pub export_mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub export_id: String,
    pub scope_type: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_composite: bool,
    pub scope_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<i32>,
    pub current_revision: i32,
    pub fingerprint_source: FingerprintSource,
    pub warnings: Vec<String>,
    pub items: Vec<RoundTripItemDiff>,
    pub comments: Vec<CommentDelta>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relation_diffs: Vec<RelationDiff>,
    pub summary: ImportReportSummary,
    #[serde(skip)]
    pub(crate) snapshot: Option<ReqIFExportSnapshot>,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}
