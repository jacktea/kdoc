//! Pure-Rust, zero-MPL-2.0 image fingerprinting, bit-exact 64-bit dHash
//! mirroring `transfer/internal/imgfp/imgfp.go`, cross-engine SVG version
//! tagging (`v2:resvg:<16hex>`, `v2:canvas:<16hex>`), and `ImageRasterizer`
//! trait abstraction for host/WASM SVG rendering.

use serde::{Deserialize, Serialize};

use crate::types::TransferError;

pub const MAX_DECODE_DIMENSION: u32 = 16_384;
pub const MAX_DECODE_PIXELS: u64 = 25_000_000;
pub const MAX_SVG_RASTER_EDGE: u32 = 1_200;

/// Reports whether an image of size `w x h` is safe to decode.
pub fn within_decode_limits(w: u32, h: u32) -> bool {
    w > 0
        && h > 0
        && w <= MAX_DECODE_DIMENSION
        && h <= MAX_DECODE_DIMENSION
        && u64::from(w) * u64::from(h) <= MAX_DECODE_PIXELS
}

/// Premultiplied RGBA8 image buffer matching Go `*image.RGBA`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// PNG bytes plus rasterized pixel dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterizedPng {
    pub png_bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Engine/algorithm version encoded inside `AssetFingerprint.dHash` strings so
/// snapshots remain 100% compatible with Go `DisallowUnknownFields` decoders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DHashVersion {
    /// Bare 16-hex (all raster formats, and legacy Go `oksvg` SVG snapshots).
    V1,
    /// `v2:resvg:<16hex>` (Rust `resvg` SVG rasterization).
    V2Resvg,
    /// `v2:canvas:<16hex>` (Browser/WASM `OffscreenCanvas` SVG rasterization).
    V2Canvas,
    /// `v2:<engine>:<16hex>` for custom host rasterizers.
    Custom(String),
}

/// Parsed representation of a serialized `dHash` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDHash {
    pub version: DHashVersion,
    pub hash: u64,
    pub hex: String,
}

/// Formats a 64-bit dHash with its version prefix (bare 16-hex for `V1`).
pub fn format_dhash(version: &DHashVersion, hash: u64) -> String {
    match version {
        DHashVersion::V1 => format!("{hash:016x}"),
        DHashVersion::V2Resvg => format!("v2:resvg:{hash:016x}"),
        DHashVersion::V2Canvas => format!("v2:canvas:{hash:016x}"),
        DHashVersion::Custom(engine) => {
            let clean: String = engine
                .trim()
                .to_ascii_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if clean.is_empty() {
                format!("v2:custom:{hash:016x}")
            } else {
                format!("v2:{clean}:{hash:016x}")
            }
        }
    }
}

/// Parses bare 16-hex (`V1`) or `v2:<engine>:<16hex>` (or `v2:<16hex>`).
pub fn parse_dhash(raw: &str) -> Option<ParsedDHash> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() == 16 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let hash = u64::from_str_radix(&trimmed, 16).ok()?;
        return Some(ParsedDHash {
            version: DHashVersion::V1,
            hash,
            hex: trimmed,
        });
    }
    let rest = trimmed.strip_prefix("v2:")?;
    if let Some((engine, hex)) = rest.split_once(':') {
        if hex.len() != 16 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let hash = u64::from_str_radix(hex, 16).ok()?;
        let version = match engine {
            "resvg" => DHashVersion::V2Resvg,
            "canvas" => DHashVersion::V2Canvas,
            other => DHashVersion::Custom(other.to_string()),
        };
        return Some(ParsedDHash {
            version,
            hash,
            hex: hex.to_string(),
        });
    }
    if rest.len() == 16 && rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        let hash = u64::from_str_radix(rest, 16).ok()?;
        return Some(ParsedDHash {
            version: DHashVersion::Custom("v2".to_string()),
            hash,
            hex: rest.to_string(),
        });
    }
    None
}

/// Returns the Hamming distance between two dHash values (version prefix ignored).
pub fn dhash_hamming_distance(a: &str, b: &str) -> Option<u32> {
    let pa = parse_dhash(a)?;
    let pb = parse_dhash(b)?;
    Some((pa.hash ^ pb.hash).count_ones())
}

/// Computes the bit-exact Go `imgfp.ComputeDHashHex` value over a premultiplied
/// RGBA8 buffer (matching Go `*image.RGBA`).
pub fn compute_dhash_v1_premultiplied_rgba(img: &RgbaImage) -> String {
    let w = img.width as usize;
    let h = img.height as usize;
    if w == 0 || h == 0 || img.data.len() < w.saturating_mul(h).saturating_mul(4) {
        return String::new();
    }
    compute_dhash_grid(w, h, |sx, sy| {
        let off = (sy * w + sx) * 4;
        let r = u32::from(img.data[off]) * 0x101;
        let g = u32::from(img.data[off + 1]) * 0x101;
        let b = u32::from(img.data[off + 2]) * 0x101;
        0.299 * (r as f64) + 0.587 * (g as f64) + 0.114 * (b as f64)
    })
}

/// Computes the bit-exact Go `imgfp.ComputeDHashHex` value over a straight
/// (non-premultiplied) RGBA8 buffer (matching Go `*image.NRGBA` and Rust `image::RgbaImage`).
pub fn compute_dhash_v1_straight_rgba(width: u32, height: u32, data: &[u8]) -> String {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || data.len() < w.saturating_mul(h).saturating_mul(4) {
        return String::new();
    }
    compute_dhash_grid(w, h, |sx, sy| {
        let off = (sy * w + sx) * 4;
        let a = u32::from(data[off + 3]);
        let r0 = u32::from(data[off]);
        let r = ((r0 | (r0 << 8)) * a) / 0xff;
        let g0 = u32::from(data[off + 1]);
        let g = ((g0 | (g0 << 8)) * a) / 0xff;
        let b0 = u32::from(data[off + 2]);
        let b = ((b0 | (b0 << 8)) * a) / 0xff;
        0.299 * (r as f64) + 0.587 * (g as f64) + 0.114 * (b as f64)
    })
}

/// Computes the bit-exact Go `imgfp.ComputeDHashHex` value over an 8-bit
/// grayscale buffer (matching Go `*image.Gray` with the 3-term IEEE-754 sum).
pub fn compute_dhash_v1_gray(width: u32, height: u32, data: &[u8]) -> String {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || data.len() < w.saturating_mul(h) {
        return String::new();
    }
    compute_dhash_grid(w, h, |sx, sy| {
        let fy = (u32::from(data[sy * w + sx]) * 0x101) as f64;
        0.299 * fy + 0.587 * fy + 0.114 * fy
    })
}

fn compute_dhash_grid(src_w: usize, src_h: usize, lum_at: impl Fn(usize, usize) -> f64) -> String {
    const W: usize = 9;
    const H: usize = 8;

    let mut xs0 = [0usize; W];
    let mut xs1 = [0usize; W];
    for x in 0..W {
        let x0 = x * src_w / W;
        let mut x1 = (x + 1) * src_w / W;
        if x1 <= x0 {
            x1 = x0 + 1;
        }
        if x1 > src_w {
            x1 = src_w;
        }
        xs0[x] = x0;
        xs1[x] = x1;
    }

    let mut gray = [[0.0f64; W]; H];
    for (y, row) in gray.iter_mut().enumerate() {
        let y0 = y * src_h / H;
        let mut y1 = (y + 1) * src_h / H;
        if y1 <= y0 {
            y1 = y0 + 1;
        }
        if y1 > src_h {
            y1 = src_h;
        }
        for (x, cell) in row.iter_mut().enumerate() {
            let x0 = xs0[x];
            let x1 = xs1[x];
            let mut sum = 0.0f64;
            let mut count = 0usize;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    sum += lum_at(sx, sy);
                    count += 1;
                }
            }
            if count > 0 {
                *cell = sum / (count as f64);
            }
        }
    }

    let mut hash: u64 = 0;
    for row in &gray {
        for x in 0..(W - 1) {
            hash <<= 1;
            if row[x] > row[x + 1] {
                hash |= 1;
            }
        }
    }
    format!("{hash:016x}")
}

/// Host-injected rasterization and SVG rendering boundary.
/// Default `kdoc-transfer` carries zero MPL-2.0 or C graphics dependencies.
pub trait ImageRasterizer: Send + Sync {
    /// Engine version tag emitted for SVG dHash values.
    fn svg_dhash_version(&self) -> DHashVersion {
        DHashVersion::V2Resvg
    }

    /// Decodes a raster image into premultiplied RGBA8 pixels.
    fn decode_image_to_rgba(
        &self,
        data: &[u8],
        media_type: &str,
    ) -> Result<RgbaImage, TransferError>;

    /// Rasterizes SVG bytes into premultiplied RGBA8 pixels (clamped to `MAX_SVG_RASTER_EDGE`).
    fn rasterize_svg_to_rgba(&self, svg_data: &[u8]) -> Result<RgbaImage, TransferError>;

    /// Rasterizes SVG bytes into PNG bytes plus output dimensions.
    fn rasterize_svg_to_png(&self, svg_data: &[u8]) -> Result<RasterizedPng, TransferError>;
}

/// Default empty rasterizer returning `UnsupportedRasterizer`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopRasterizer;

impl ImageRasterizer for NoopRasterizer {
    fn decode_image_to_rgba(
        &self,
        _data: &[u8],
        _media_type: &str,
    ) -> Result<RgbaImage, TransferError> {
        Err(TransferError::UnsupportedRasterizer(
            "no image decoder configured".to_string(),
        ))
    }

    fn rasterize_svg_to_rgba(&self, _svg_data: &[u8]) -> Result<RgbaImage, TransferError> {
        Err(TransferError::UnsupportedRasterizer(
            "no SVG rasterizer configured".to_string(),
        ))
    }

    fn rasterize_svg_to_png(&self, _svg_data: &[u8]) -> Result<RasterizedPng, TransferError> {
        Err(TransferError::UnsupportedRasterizer(
            "no SVG rasterizer configured".to_string(),
        ))
    }
}

/// Computes the exact V1 raster dHash using the pure-Rust `image` crate when
/// the `raster-image` feature is enabled.
#[cfg(feature = "raster-image")]
pub mod raster {
    use std::io::Cursor;

    use image::{DynamicImage, ImageFormat, ImageReader};

    use super::*;

    /// Pure-Rust raster decoder & PNG transcoder (SVG methods still return
    /// `UnsupportedRasterizer` so callers supply their own SVG renderer).
    #[derive(Debug, Default, Clone, Copy)]
    pub struct RasterImageDecoder;

    pub fn decode_dynamic_image(
        data: &[u8],
        media_type: &str,
    ) -> Result<DynamicImage, TransferError> {
        let format = match media_type.trim().to_ascii_lowercase().as_str() {
            "image/png" => Some(ImageFormat::Png),
            "image/jpeg" | "image/jpg" => Some(ImageFormat::Jpeg),
            "image/gif" => Some(ImageFormat::Gif),
            "image/webp" => Some(ImageFormat::WebP),
            _ => None,
        };
        let reader = match format {
            Some(fmt) => ImageReader::with_format(Cursor::new(data), fmt),
            None => ImageReader::new(Cursor::new(data))
                .with_guessed_format()
                .map_err(|e| TransferError::ImageDecode(e.to_string()))?,
        };
        let dims = reader
            .into_dimensions()
            .map_err(|e| TransferError::ImageDecode(e.to_string()))?;
        if !within_decode_limits(dims.0, dims.1) {
            return Err(TransferError::ImageDecode(format!(
                "image dimensions exceed limit: {}x{}",
                dims.0, dims.1
            )));
        }
        let reader2 = match format {
            Some(fmt) => ImageReader::with_format(Cursor::new(data), fmt),
            None => ImageReader::new(Cursor::new(data))
                .with_guessed_format()
                .map_err(|e| TransferError::ImageDecode(e.to_string()))?,
        };
        reader2
            .decode()
            .map_err(|e| TransferError::ImageDecode(e.to_string()))
    }

    /// Computes `(width, height, dhash_v1_hex)` for a supported raster image,
    /// preserving exact Go `image.Gray` / `image.NRGBA` / `image.RGBA` parity.
    pub fn compute_raster_fingerprint_v1(
        data: &[u8],
        media_type: &str,
    ) -> Result<(u32, u32, String), TransferError> {
        let dyn_img = decode_dynamic_image(data, media_type)?;
        let w = dyn_img.width();
        let h = dyn_img.height();
        let dhash = match dyn_img {
            DynamicImage::ImageLuma8(gray) => compute_dhash_v1_gray(w, h, gray.as_raw()),
            DynamicImage::ImageRgb8(rgb) => {
                // Opaque RGB pixels: alpha=255 -> r16 = r * 0x101 (identical to RGBA/NRGBA).
                let raw = rgb.as_raw();
                compute_dhash_grid(w as usize, h as usize, |sx, sy| {
                    let off = (sy * (w as usize) + sx) * 3;
                    let r = u32::from(raw[off]) * 0x101;
                    let g = u32::from(raw[off + 1]) * 0x101;
                    let b = u32::from(raw[off + 2]) * 0x101;
                    0.299 * (r as f64) + 0.587 * (g as f64) + 0.114 * (b as f64)
                })
            }
            DynamicImage::ImageRgba8(rgba) => compute_dhash_v1_straight_rgba(w, h, rgba.as_raw()),
            other => {
                let rgba = other.to_rgba8();
                compute_dhash_v1_straight_rgba(w, h, rgba.as_raw())
            }
        };
        Ok((w, h, dhash))
    }

    /// Transcodes a WebP byte payload to PNG bytes and returns `(png_bytes, width, height)`.
    pub fn transcode_webp_to_png(webp_bytes: &[u8]) -> Result<RasterizedPng, TransferError> {
        let img = decode_dynamic_image(webp_bytes, "image/webp")?;
        let width = img.width();
        let height = img.height();
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)
            .map_err(|e| TransferError::ImageDecode(e.to_string()))?;
        Ok(RasterizedPng {
            png_bytes: out.into_inner(),
            width,
            height,
        })
    }

    /// Converts a premultiplied RGBA8 buffer into PNG bytes.
    pub fn encode_rgba_to_png(img: &RgbaImage) -> Result<Vec<u8>, TransferError> {
        let mut straight = vec![0u8; img.data.len()];
        for (dst, src) in straight.chunks_exact_mut(4).zip(img.data.chunks_exact(4)) {
            let a = src[3];
            if a == 0 {
                dst.copy_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                dst.copy_from_slice(src);
            } else {
                let af = f32::from(a);
                dst[0] = ((f32::from(src[0]) * 255.0 / af).round()).clamp(0.0, 255.0) as u8;
                dst[1] = ((f32::from(src[1]) * 255.0 / af).round()).clamp(0.0, 255.0) as u8;
                dst[2] = ((f32::from(src[2]) * 255.0 / af).round()).clamp(0.0, 255.0) as u8;
                dst[3] = a;
            }
        }
        let buf = image::RgbaImage::from_raw(img.width, img.height, straight)
            .ok_or_else(|| TransferError::ImageDecode("invalid RGBA buffer length".to_string()))?;
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(buf)
            .write_to(&mut out, ImageFormat::Png)
            .map_err(|e| TransferError::ImageDecode(e.to_string()))?;
        Ok(out.into_inner())
    }

    impl ImageRasterizer for RasterImageDecoder {
        fn decode_image_to_rgba(
            &self,
            data: &[u8],
            media_type: &str,
        ) -> Result<RgbaImage, TransferError> {
            let dyn_img = decode_dynamic_image(data, media_type)?;
            let width = dyn_img.width();
            let height = dyn_img.height();
            let rgba = dyn_img.to_rgba8();
            let mut premul = rgba.into_raw();
            for px in premul.chunks_exact_mut(4) {
                let a = u32::from(px[3]);
                if a < 255 {
                    px[0] = ((u32::from(px[0]) * a + 127) / 255) as u8;
                    px[1] = ((u32::from(px[1]) * a + 127) / 255) as u8;
                    px[2] = ((u32::from(px[2]) * a + 127) / 255) as u8;
                }
            }
            Ok(RgbaImage {
                width,
                height,
                data: premul,
            })
        }

        fn rasterize_svg_to_rgba(&self, _svg_data: &[u8]) -> Result<RgbaImage, TransferError> {
            Err(TransferError::UnsupportedRasterizer(
                "SVG rasterizer must be injected by host".to_string(),
            ))
        }

        fn rasterize_svg_to_png(&self, _svg_data: &[u8]) -> Result<RasterizedPng, TransferError> {
            Err(TransferError::UnsupportedRasterizer(
                "SVG rasterizer must be injected by host".to_string(),
            ))
        }
    }
}
