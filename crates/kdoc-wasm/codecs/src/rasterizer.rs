//! Host-callback rasterization cache bridging browser `OffscreenCanvas` /
//! `createImageBitmap` into `kdoc_transfer::ImageRasterizer` (zero `resvg` /
//! zero `image` decoder compiled into `kdoc-codecs-wasm`).

use std::collections::HashMap;

use kdoc_transfer::{
    DHashVersion, ImageRasterizer, RasterizedPng, RgbaImage, TransferError, sha256_hex,
};
use serde::{Deserialize, Serialize};

use crate::b64;

/// Kind of browser-side decode/rasterization requested before codec execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RasterTaskKind {
    DecodeRgba,
    SvgToRgba,
    SvgToPng,
}

/// One media item requiring browser-side `OffscreenCanvas` / `createImageBitmap`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RasterTask {
    pub sha256: String,
    pub media_type: String,
    pub kind: RasterTaskKind,
    pub data_base64: String,
}

/// Pre-decoded / pre-rasterized payload returned by the browser host.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreRasterizedEntry {
    pub sha256: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub rgba_base64: String,
    #[serde(default)]
    pub png_base64: String,
}

/// Implements `ImageRasterizer` using host-supplied premultiplied RGBA8 / PNG
/// buffers keyed by lowercase SHA-256 hex, tagging SVG dHashes with `v2:canvas:`.
#[derive(Debug, Default)]
pub struct CachedHostRasterizer {
    rgba: HashMap<String, RgbaImage>,
    png: HashMap<String, RasterizedPng>,
}

impl CachedHostRasterizer {
    pub fn from_entries(entries: &[PreRasterizedEntry]) -> Result<Self, String> {
        let mut out = Self::default();
        for entry in entries {
            let key = entry.sha256.trim().to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            if !entry.rgba_base64.is_empty() {
                let data = b64::decode(&entry.rgba_base64)?;
                let expected = (entry.width as usize)
                    .saturating_mul(entry.height as usize)
                    .saturating_mul(4);
                if entry.width == 0 || entry.height == 0 || data.len() != expected {
                    return Err(format!(
                        "invalid RGBA buffer for {key}: expected {expected} bytes, got {}",
                        data.len()
                    ));
                }
                out.rgba.insert(
                    key.clone(),
                    RgbaImage {
                        width: entry.width,
                        height: entry.height,
                        data,
                    },
                );
            }
            if !entry.png_base64.is_empty() {
                let png_bytes = b64::decode(&entry.png_base64)?;
                out.png.insert(
                    key,
                    RasterizedPng {
                        png_bytes,
                        width: entry.width,
                        height: entry.height,
                    },
                );
            }
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        self.rgba.is_empty() && self.png.is_empty()
    }
}

impl ImageRasterizer for CachedHostRasterizer {
    fn svg_dhash_version(&self) -> DHashVersion {
        DHashVersion::V2Canvas
    }

    fn decode_image_to_rgba(
        &self,
        data: &[u8],
        _media_type: &str,
    ) -> Result<RgbaImage, TransferError> {
        let key = sha256_hex(data);
        self.rgba.get(&key).cloned().ok_or_else(|| {
            TransferError::UnsupportedRasterizer(format!(
                "missing host-decoded RGBA for image sha256={key}"
            ))
        })
    }

    fn rasterize_svg_to_rgba(&self, svg_data: &[u8]) -> Result<RgbaImage, TransferError> {
        let key = sha256_hex(svg_data);
        self.rgba.get(&key).cloned().ok_or_else(|| {
            TransferError::UnsupportedRasterizer(format!(
                "missing host-rasterized SVG RGBA for sha256={key}"
            ))
        })
    }

    fn rasterize_svg_to_png(&self, svg_data: &[u8]) -> Result<RasterizedPng, TransferError> {
        let key = sha256_hex(svg_data);
        self.png.get(&key).cloned().ok_or_else(|| {
            TransferError::UnsupportedRasterizer(format!(
                "missing host-rasterized SVG PNG for sha256={key}"
            ))
        })
    }
}

pub fn make_raster_task(data: &[u8], media_type: &str, kind: RasterTaskKind) -> RasterTask {
    RasterTask {
        sha256: sha256_hex(data),
        media_type: media_type.to_string(),
        kind,
        data_base64: b64::encode(data),
    }
}

pub fn looks_like_svg(media_type: &str, data: &[u8]) -> bool {
    if media_type.to_ascii_lowercase().contains("svg") {
        return true;
    }
    let s = String::from_utf8_lossy(&data[..data.len().min(256)]);
    s.trim_start().starts_with("<svg") || s.contains("<svg")
}
