//! Sandbox media validation & WebP->PNG transcoding mirroring `transfer/typst/generator.go`.

use kdoc_transfer::is_well_formed_svg;

use crate::escape::{posix_clean, posix_ext};

/// Validates image/SVG bytes and returns `(sanitized_rel_path, bytes)` for staging
/// inside the Typst sandbox. Rejects BMP/ICO/CUR/TIFF/ISO-BMFF, truncated PNGs,
/// scanless JPEGs, and malformed SVGs.
pub fn prepare_sandbox_asset(rel_path: &str, _media_type: &str, data: &[u8]) -> Option<(String, Vec<u8>)> {
    if data.is_empty() {
        return None;
    }
    let mut clean = posix_clean(rel_path.trim_start_matches('/'));
    if clean == "." || clean.starts_with("..") {
        clean = "assets/asset.bin".to_string();
    }
    if has_unsupported_image_magic(data) {
        return None;
    }

    if data.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
        if !is_structurally_complete_png(data) {
            return None;
        }
        let sz = imagesize::blob_size(data).ok()?;
        if sz.width == 0 || sz.height == 0 {
            return None;
        }
        return Some((replace_ext(&clean, ".png"), data.to_vec()));
    }

    if data.len() >= 3 && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF {
        let sz = imagesize::blob_size(data).ok()?;
        if sz.width == 0 || sz.height == 0 || !jpeg_has_scan_data(data) {
            return None;
        }
        let ext = if posix_ext(&clean).eq_ignore_ascii_case(".jpeg") {
            ".jpeg"
        } else {
            ".jpg"
        };
        return Some((replace_ext(&clean, ext), data.to_vec()));
    }

    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        let sz = imagesize::blob_size(data).ok()?;
        if sz.width == 0 || sz.height == 0 {
            return None;
        }
        return Some((replace_ext(&clean, ".gif"), data.to_vec()));
    }

    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        #[cfg(feature = "webp-transcode")]
        {
            let transcoded = kdoc_transfer::imgfp::raster::transcode_webp_to_png(data).ok()?;
            if transcoded.width == 0 || transcoded.height == 0 || transcoded.png_bytes.is_empty() {
                return None;
            }
            return Some((replace_ext(&clean, ".png"), transcoded.png_bytes));
        }
        #[cfg(not(feature = "webp-transcode"))]
        {
            return None;
        }
    }

    if looks_like_svg_data(data) {
        if !is_well_formed_svg(data) {
            return None;
        }
        return Some((replace_ext(&clean, ".svg"), data.to_vec()));
    }

    None
}

fn has_unsupported_image_magic(data: &[u8]) -> bool {
    if data.len() >= 2 && data[0] == b'B' && data[1] == b'M' {
        return true; // BMP
    }
    if data.len() >= 4
        && data[0] == 0
        && data[1] == 0
        && (data[2] == 1 || data[2] == 2)
        && data[3] == 0
    {
        return true; // ICO / CUR
    }
    if data.len() >= 4
        && ((data[0] == b'I' && data[1] == b'I' && data[2] == 42 && data[3] == 0)
            || (data[0] == b'M' && data[1] == b'M' && data[2] == 0 && data[3] == 42))
    {
        return true; // TIFF
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        return true; // ISO BMFF (AVIF / HEIC / HEIF)
    }
    false
}

fn is_structurally_complete_png(data: &[u8]) -> bool {
    if data.len() < 8 {
        return false;
    }
    let mut pos = 8usize;
    let mut seen_ihdr = false;
    let mut seen_idat = false;
    while pos + 12 <= data.len() {
        let chunk_len = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        let Some(end) = pos.checked_add(12).and_then(|v| v.checked_add(chunk_len)) else {
            return false;
        };
        if end > data.len() {
            return false;
        }
        match &data[pos + 4..pos + 8] {
            b"IHDR" => {
                if seen_ihdr || chunk_len != 13 {
                    return false;
                }
                seen_ihdr = true;
            }
            b"IDAT" => {
                if !seen_ihdr {
                    return false;
                }
                if chunk_len > 0 {
                    seen_idat = true;
                }
            }
            b"IEND" => return seen_ihdr && seen_idat && chunk_len == 0,
            _ => {}
        }
        pos = end;
    }
    false
}

fn jpeg_has_scan_data(data: &[u8]) -> bool {
    let mut pos = 2usize;
    while pos + 1 < data.len() {
        if data[pos] != 0xFF {
            return false;
        }
        while pos < data.len() && data[pos] == 0xFF {
            pos += 1;
        }
        if pos >= data.len() {
            return false;
        }
        let marker = data[pos];
        pos += 1;
        if marker == 0x00 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 || marker == 0xD8 {
            continue;
        }
        if marker == 0xD9 {
            return false;
        }
        if pos + 2 > data.len() {
            return false;
        }
        let seg_len = u16::from_be_bytes([data[pos], data[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > data.len() {
            return false;
        }
        if marker == 0xDA {
            return pos + seg_len < data.len();
        }
        pos += seg_len;
    }
    false
}

pub fn looks_like_svg_data(data: &[u8]) -> bool {
    let trimmed = trim_ascii_ws(data);
    let trimmed = trimmed.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(trimmed);
    trim_ascii_ws(trimmed).starts_with(b"<")
}

fn trim_ascii_ws(mut b: &[u8]) -> &[u8] {
    while let Some(&first) = b.first() {
        if first.is_ascii_whitespace() {
            b = &b[1..];
        } else {
            break;
        }
    }
    b
}

pub fn replace_ext(clean_path: &str, target_ext: &str) -> String {
    let cur = posix_ext(clean_path);
    if cur.is_empty() {
        format!("{clean_path}{target_ext}")
    } else {
        format!("{}{target_ext}", &clean_path[..clean_path.len() - cur.len()])
    }
}

pub fn ext_for_asset(filename: &str, media_type: &str) -> String {
    let ext = posix_ext(filename).to_ascii_lowercase();
    if !ext.is_empty() {
        return ext;
    }
    match media_type.to_ascii_lowercase().as_str() {
        "image/png" => ".png".to_string(),
        "image/jpeg" | "image/jpg" => ".jpg".to_string(),
        "image/gif" => ".gif".to_string(),
        "image/svg+xml" => ".svg".to_string(),
        "image/webp" => ".png".to_string(),
        _ => ".png".to_string(),
    }
}

pub fn sanitize_typst_mime_type(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let main = trimmed.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let Some((t, sub)) = main.split_once('/') else {
        return String::new();
    };
    if t.is_empty()
        || sub.is_empty()
        || sub.contains('/')
        || main.chars().any(char::is_whitespace)
        || !main
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'+' | b'.' | b'_'))
    {
        return String::new();
    }
    main
}

pub fn attachment_fallback_ext(media_type: &str) -> &'static str {
    match sanitize_typst_mime_type(media_type).as_str() {
        "application/pdf" => ".pdf",
        "application/zip" => ".zip",
        "text/plain" => ".txt",
        "text/markdown" => ".md",
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        _ => "",
    }
}
