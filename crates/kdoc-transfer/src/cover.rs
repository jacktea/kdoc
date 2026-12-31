//! Cover image resolution helpers mirroring `transfer/cover.go`.

use crate::bundle::{ExportAsset, ExportBundle, ExportResolver};
use crate::types::{CoverImageMode, ExportWarningCode, TriState};

/// Resolves the effective cover hero image asset ID from an explicit
/// `CoverImageMode` + asset ID pair and the Space's default cover image.
pub fn resolve_cover_image_asset_id(
    mode: Option<CoverImageMode>,
    explicit: &TriState<String>,
    space_cover_asset_id: &str,
    allow_inherit_default: bool,
) -> String {
    if let Some(m) = mode {
        return match m {
            CoverImageMode::Inherit => space_cover_asset_id.trim().to_string(),
            CoverImageMode::Custom => explicit
                .get()
                .map(|v| v.trim().to_string())
                .unwrap_or_default(),
            CoverImageMode::None => String::new(),
        };
    }
    if explicit.is_specified() {
        return explicit
            .get()
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
    }
    if allow_inherit_default {
        return space_cover_asset_id.trim().to_string();
    }
    String::new()
}

/// Loads a cover logo or cover image asset via `resolver`, emitting a
/// package-wide `image_unavailable` warning on failure.
pub fn resolve_optional_cover_asset(
    resolver: &dyn ExportResolver,
    asset_id: &str,
    kind: &str,
    bundle: &mut ExportBundle,
) -> Option<ExportAsset> {
    let trimmed = asset_id.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(asset) = resolver.resolve_asset(trimmed) {
        return Some(asset);
    }
    bundle.add_warning(
        ExportWarningCode::ImageUnavailable,
        &format!("{kind} asset {trimmed:?} unavailable"),
        "",
    );
    None
}
