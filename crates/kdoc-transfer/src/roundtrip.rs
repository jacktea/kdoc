//! Shared round-trip protocol types and 3-tier versioned asset fingerprinting.
//!
//! Used by both `kdoc-docx` and `kdoc-reqif` so their JSON wire contracts and
//! perceptual dHash matching stay identical while each format keeps its own
//! `ExportSnapshot` (matching Go `cmd/kdoc` `DisallowUnknownFields`).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::drawing::extract_svg_dimensions;
use crate::imgfp::{
    ImageRasterizer, compute_dhash_v1_premultiplied_rgba, dhash_hamming_distance, format_dhash,
    parse_dhash, within_decode_limits,
};
use crate::import_model::{sha256_hex, sniff_import_image_media_type};

pub const PROTOCOL_VERSION: i32 = 1;
pub const CODE_PINNED_SOURCE_READONLY: &str = "pinned_source_readonly";

const TIER2_MAX_HAMMING: u32 = 4;
const TIER3_MAX_HAMMING: u32 = 10;
const TIER3_MIN_MARGIN: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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

    /// Default requirement coverage inclusion policy matching Go `DefaultCountsInCoverage`.
    pub fn default_counts_in_coverage(&self) -> bool {
        matches!(self, Self::Requirement | Self::InterfaceReq)
    }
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

    pub fn as_str(&self) -> &str {
        match self {
            Self::Unset => "",
            Self::Own => "own",
            Self::Live => "live",
            Self::Pinned => "pinned",
            Self::Other(s) => s.as_str(),
        }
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub exported_attributes_by_type: BTreeMap<String, Vec<String>>,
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionViolation {
    pub block_id: Option<String>,
    pub code: String,
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockDiffSummary {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    pub moved: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// Per-item isolated permission validation outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyItemResult {
    pub item_id: String,
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<PermissionViolation>,
}

/// Aggregated result of the two-step apply & validation gate.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyValidationResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_next_doc: Option<Value>,
    pub item_results: Vec<ApplyItemResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub final_violations: Vec<PermissionViolation>,
}

/// Computes SHA-256, dimensions, and versioned dHash for an embedded asset.
///
/// Raster images emit bare 16-hex (`V1`) matching Go `imgfp`.
/// SVG images emit version-prefixed dHash (`v2:resvg:<16hex>` / `v2:canvas:<16hex>`)
/// when a `rasterizer` is provided.
pub fn compute_asset_fingerprint(
    data: &[u8],
    mime_type: &str,
    rasterizer: Option<&dyn ImageRasterizer>,
) -> AssetFingerprint {
    let mut fp = AssetFingerprint {
        sha256: sha256_hex(data),
        mime_type: mime_type.trim().to_ascii_lowercase(),
        width: 0,
        height: 0,
        d_hash: String::new(),
    };
    if fp.mime_type.is_empty() {
        fp.mime_type = sniff_import_image_media_type(data, "")
            .map(str::to_string)
            .unwrap_or_else(|| "application/octet-stream".to_string());
    }

    if fp.mime_type == "image/svg+xml" {
        let (w, h) = extract_svg_dimensions(data);
        fp.width = w;
        fp.height = h;
        if let Some(r) = rasterizer
            && let Ok(rgba) = r.rasterize_svg_to_rgba(data)
            && within_decode_limits(rgba.width, rgba.height)
        {
            let hex = compute_dhash_v1_premultiplied_rgba(&rgba);
            if let Ok(hash) = u64::from_str_radix(&hex, 16) {
                fp.d_hash = format_dhash(&r.svg_dhash_version(), hash);
            }
        }
        return fp;
    }

    if fp.mime_type.starts_with("image/") {
        if let Ok(size) = imagesize::blob_size(data) {
            fp.width = size.width as i32;
            fp.height = size.height as i32;
        }
        #[cfg(feature = "raster-image")]
        {
            if let Ok((w, h, hex)) =
                crate::imgfp::raster::compute_raster_fingerprint_v1(data, &fp.mime_type)
            {
                fp.width = w as i32;
                fp.height = h as i32;
                fp.d_hash = hex;
            }
        }
    }
    fp
}

/// Computes the Hamming distance between two 16-hex (or version-prefixed) dHashes.
pub fn dhash_distance(a: &str, b: &str) -> Option<u32> {
    dhash_hamming_distance(a, b)
}

/// Matches raw image bytes against `known` using the 3-tier decision machine:
/// - Tier 1: exact SHA-256 (`"sha256"`)
/// - Tier 2: same pixel domain (raster↔raster, raster↔any-SVG, or same-version SVG↔SVG),
///   dim diff `<= max_dim_delta`, Hamming distance `<= 4` (`"dhash"`)
/// - Tier 3: cross-engine SVG↔SVG controlled fallback, dim diff `<= max_dim_delta`,
///   Hamming distance `<= 10`, and `second_best - best >= 4` or unique candidate
///   (`"dhash_cross_engine"`).
pub fn match_asset_fingerprint_with_dim_delta(
    data: &[u8],
    mime_type: &str,
    known: &HashMap<String, AssetFingerprint>,
    rasterizer: Option<&dyn ImageRasterizer>,
    max_dim_delta: i32,
) -> Option<(String, &'static str)> {
    if data.is_empty() || known.is_empty() {
        return None;
    }
    let fp = compute_asset_fingerprint(data, mime_type, rasterizer);
    let mut keys: Vec<&String> = known.keys().collect();
    keys.sort();

    // Tier 1: exact SHA-256.
    for id in &keys {
        let k = &known[*id];
        if !k.sha256.is_empty() && k.sha256 == fp.sha256 {
            return Some(((*id).clone(), "sha256"));
        }
    }

    let cur_parsed = parse_dhash(&fp.d_hash)?;
    let cur_is_svg = fp.mime_type == "image/svg+xml";

    // Tier 2: same-domain perceptual match.
    let mut best_id: Option<&str> = None;
    let mut best_dist = TIER2_MAX_HAMMING + 1;
    let mut best_dim_penalty = i32::MAX;

    for id in &keys {
        let k = &known[*id];
        let Some(k_parsed) = parse_dhash(&k.d_hash) else {
            continue;
        };
        let k_is_svg = k.mime_type.eq_ignore_ascii_case("image/svg+xml");
        let same_domain = !cur_is_svg || !k_is_svg || cur_parsed.version == k_parsed.version;
        if !same_domain {
            continue;
        }
        let Some(dim_penalty) = check_dims(fp.width, fp.height, k.width, k.height, max_dim_delta)
        else {
            continue;
        };
        let d = (cur_parsed.hash ^ k_parsed.hash).count_ones();
        if d > TIER2_MAX_HAMMING {
            continue;
        }
        if d < best_dist || (d == best_dist && dim_penalty < best_dim_penalty) {
            best_dist = d;
            best_dim_penalty = dim_penalty;
            best_id = Some(id.as_str());
        }
    }
    if let Some(id) = best_id {
        return Some((id.to_string(), "dhash"));
    }

    // Tier 3: controlled cross-engine SVG↔SVG fallback.
    if cur_is_svg {
        let mut cross: Vec<(&str, u32, i32)> = Vec::new();
        for id in &keys {
            let k = &known[*id];
            if !k.mime_type.eq_ignore_ascii_case("image/svg+xml") {
                continue;
            }
            let Some(k_parsed) = parse_dhash(&k.d_hash) else {
                continue;
            };
            if cur_parsed.version == k_parsed.version {
                continue;
            }
            let Some(dim_penalty) =
                check_dims(fp.width, fp.height, k.width, k.height, max_dim_delta)
            else {
                continue;
            };
            let d = (cur_parsed.hash ^ k_parsed.hash).count_ones();
            if d <= TIER3_MAX_HAMMING {
                cross.push((id.as_str(), d, dim_penalty));
            }
        }
        cross.sort_by(|a, b| a.1.cmp(&b.1).then(a.2.cmp(&b.2)).then(a.0.cmp(b.0)));
        if let Some((top_id, top_dist, _)) = cross.first().copied() {
            let clear_margin = match cross.get(1) {
                None => true,
                Some(&(_, second_dist, _)) => {
                    second_dist.saturating_sub(top_dist) >= TIER3_MIN_MARGIN
                }
            };
            if clear_margin {
                return Some((top_id.to_string(), "dhash_cross_engine"));
            }
        }
    }

    None
}

/// Default 3-tier matcher with `max_dim_delta = 4` (used by DOCX round-trip).
pub fn match_asset_fingerprint(
    data: &[u8],
    mime_type: &str,
    known: &HashMap<String, AssetFingerprint>,
    rasterizer: Option<&dyn ImageRasterizer>,
) -> Option<(String, &'static str)> {
    match_asset_fingerprint_with_dim_delta(data, mime_type, known, rasterizer, 4)
}

fn check_dims(w1: i32, h1: i32, w2: i32, h2: i32, max_dim_delta: i32) -> Option<i32> {
    let mut penalty = 0;
    if w1 > 0 && w2 > 0 {
        let dw = (w1 - w2).abs();
        if dw > max_dim_delta {
            return None;
        }
        penalty += dw;
    }
    if h1 > 0 && h2 > 0 {
        let dh = (h1 - h2).abs();
        if dh > max_dim_delta {
            return None;
        }
        penalty += dh;
    }
    Some(penalty)
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}
