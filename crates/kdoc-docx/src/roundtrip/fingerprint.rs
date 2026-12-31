//! Versioned asset fingerprinting and 3-tier perceptual dHash matching.
//!
//! Encodes SVG rasterizer engine versions inside the existing `dHash` string
//! (`"v2:resvg:<16hex>"` / `"v2:canvas:<16hex>"`) while keeping raster images
//! and legacy Go `oksvg` SVG snapshots as bare 16-hex strings (`V1`) so
//! `ExportSnapshot` stays 100% compatible with Go `DisallowUnknownFields`.

use std::collections::HashMap;

use kdoc_transfer::{
    ImageRasterizer, compute_dhash_v1_premultiplied_rgba, extract_svg_dimensions, format_dhash,
    parse_dhash, sha256_hex, sniff_import_image_media_type, within_decode_limits,
};

use super::model::AssetFingerprint;

const TIER2_MAX_HAMMING: u32 = 4;
const TIER3_MAX_HAMMING: u32 = 10;
const TIER3_MIN_MARGIN: u32 = 4;
const MAX_DIM_DELTA: i32 = 4;

/// Computes SHA-256, dimensions, and versioned dHash for an embedded asset.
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
                kdoc_transfer::imgfp::raster::compute_raster_fingerprint_v1(data, &fp.mime_type)
            {
                fp.width = w as i32;
                fp.height = h as i32;
                // Raster formats always stay bare 16-hex (V1) matching Go imgfp.
                fp.d_hash = hex;
            }
        }
    }
    fp
}

/// Computes the Hamming distance between two 16-hex (or version-prefixed) dHashes.
pub fn dhash_distance(a: &str, b: &str) -> Option<u32> {
    kdoc_transfer::dhash_hamming_distance(a, b)
}

/// Matches raw image bytes against `known` using the 3-tier decision machine:
/// - Tier 1: exact SHA-256 (`"sha256"`)
/// - Tier 2: same pixel domain (raster↔raster, raster↔any-SVG, or same-version SVG↔SVG),
///   dim diff `<= 4px`, Hamming distance `<= 4` (`"dhash"`)
/// - Tier 3: cross-engine SVG↔SVG controlled fallback, dim diff `<= 4px`,
///   Hamming distance `<= 10`, and `second_best - best >= 4` or unique candidate
///   (`"dhash_cross_engine"`).
pub fn match_asset_fingerprint(
    data: &[u8],
    mime_type: &str,
    known: &HashMap<String, AssetFingerprint>,
    rasterizer: Option<&dyn ImageRasterizer>,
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
        let Some(dim_penalty) = check_dims(fp.width, fp.height, k.width, k.height) else {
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
            let Some(dim_penalty) = check_dims(fp.width, fp.height, k.width, k.height) else {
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
                Some(&(_, second_dist, _)) => second_dist.saturating_sub(top_dist) >= TIER3_MIN_MARGIN,
            };
            if clear_margin {
                return Some((top_id.to_string(), "dhash_cross_engine"));
            }
        }
    }

    None
}

fn check_dims(w1: i32, h1: i32, w2: i32, h2: i32) -> Option<i32> {
    let mut penalty = 0;
    if w1 > 0 && w2 > 0 {
        let dw = (w1 - w2).abs();
        if dw > MAX_DIM_DELTA {
            return None;
        }
        penalty += dw;
    }
    if h1 > 0 && h2 > 0 {
        let dh = (h1 - h2).abs();
        if dh > MAX_DIM_DELTA {
            return None;
        }
        penalty += dh;
    }
    Some(penalty)
}
