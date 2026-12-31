//! Shared import helpers, ID allocation, media sniffing, and validation
//! mirroring `transfer/import_model.go`.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::filename::truncate_runes;
use crate::types::{
    ImportBlockingCode, ImportBlockingError, ImportImageKind, ImportWarning, ImportWarningCode,
    TransferError,
};

pub const MAX_SPACE_TREE_DEPTH: usize = 10;
pub const MAX_IMPORT_TITLE_RUNES: usize = 200;
pub const MAX_IMPORT_WARNING_MESSAGE_RUNES: usize = 500;
pub const MAX_IMPORT_WARNING_PATH_RUNES: usize = 1024;
pub const MAX_IMPORT_WARNINGS: usize = 1000;
pub const MAX_IMPORT_IMAGES: usize = 2000;

/// Allocates whole-document unique, KDoc-valid block IDs (`b_imp_N`) and
/// unique `documentLink` occurrence IDs (`occ_imp_N`).
#[derive(Debug, Default, Clone)]
pub struct BlockIdAllocator {
    block_seq: usize,
    occ_seq: usize,
    has_claimed_generated_prefix: bool,
    used: HashSet<String>,
}

impl BlockIdAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an allocator pre-seeded with IDs that must not be re-issued.
    pub fn with_used<I, S>(used: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut set = HashSet::new();
        let mut has_prefixed = false;
        for id in used {
            let s = id.into();
            if s.starts_with("b_imp_") || s.starts_with("occ_imp_") {
                has_prefixed = true;
            }
            set.insert(s);
        }
        Self {
            block_seq: 0,
            occ_seq: 0,
            has_claimed_generated_prefix: has_prefixed,
            used: set,
        }
    }

    pub fn next_block_id(&mut self) -> String {
        loop {
            self.block_seq += 1;
            let cand = append_prefixed_usize("b_imp_", self.block_seq);
            if !self.has_claimed_generated_prefix || !self.used.contains(&cand) {
                return cand;
            }
        }
    }

    pub fn next_occurrence_id(&mut self) -> String {
        loop {
            self.occ_seq += 1;
            let cand = append_prefixed_usize("occ_imp_", self.occ_seq);
            if !self.has_claimed_generated_prefix || !self.used.contains(&cand) {
                return cand;
            }
        }
    }

    pub fn claim_block_id(&mut self, preferred: &str) -> String {
        if !preferred.is_empty() && is_valid_kdoc_id(preferred) {
            let collides_generated = preferred
                .strip_prefix("b_imp_")
                .and_then(parse_strict_positive_usize)
                .is_some_and(|n| n <= self.block_seq)
                || preferred
                    .strip_prefix("occ_imp_")
                    .and_then(parse_strict_positive_usize)
                    .is_some_and(|n| n <= self.occ_seq);
            if !collides_generated && self.used.insert(preferred.to_string()) {
                if preferred.starts_with("b_imp_") || preferred.starts_with("occ_imp_") {
                    self.has_claimed_generated_prefix = true;
                }
                return preferred.to_string();
            }
        }
        self.next_block_id()
    }
}

fn append_prefixed_usize(prefix: &str, mut n: usize) -> String {
    let mut digits = [0u8; 20];
    let mut pos = digits.len();
    if n == 0 {
        pos -= 1;
        digits[pos] = b'0';
    } else {
        while n > 0 {
            pos -= 1;
            digits[pos] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    let num_slice = &digits[pos..];
    let mut out = String::with_capacity(prefix.len() + num_slice.len());
    out.push_str(prefix);
    out.push_str(std::str::from_utf8(num_slice).unwrap_or("0"));
    out
}

fn parse_strict_positive_usize(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes[0] == b'0' || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    s.parse::<usize>().ok()
}

pub(crate) fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize]);
        out.push(HEX[(b & 0x0f) as usize]);
    }
    String::from_utf8(out).unwrap_or_default()
}

/// Lowercase 64-char hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    encode_hex_lower(&digest)
}

/// Lowercase hex SHA-256 prefix of `byte_len` bytes.
pub fn sha256_prefix_hex(input: &str, byte_len: usize) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let len = byte_len.min(digest.len());
    encode_hex_lower(&digest[..len])
}

/// Generates a stable placeholder KDoc asset ID (`imp_img_` + 20 hex).
pub fn deterministic_placeholder_asset_id(kind: ImportImageKind, source_ref: &str) -> String {
    format!(
        "imp_img_{}",
        sha256_prefix_hex(&format!("{}:{source_ref}", kind.as_str()), 10)
    )
}

/// Generates a stable placeholder KDoc drawing ID (`imp_drw_` + 20 hex).
pub fn deterministic_placeholder_drawing_id(source_svg_path: &str) -> String {
    format!(
        "imp_drw_{}",
        sha256_prefix_hex(&format!("drawing:{source_svg_path}"), 10)
    )
}

/// Generates a stable placeholder document ID (`imp_doc_<seq>_` + 12 hex)
/// for two-phase ZIP relative link resolution.
pub fn deterministic_doc_placeholder_id(entry_path: &str, seq: usize) -> String {
    format!("imp_doc_{seq}_{}", sha256_prefix_hex(entry_path, 6))
}

pub fn is_supported_import_image_media_type(media_type: &str) -> bool {
    matches!(
        media_type,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif" | "image/svg+xml"
    )
}

pub fn is_valid_kdoc_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

pub fn is_valid_kdoc_hex6(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

pub fn is_valid_kdoc_code_language(lang: &str) -> bool {
    let bytes = lang.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'+' | b'.' | b'#' | b'-'))
}

pub fn is_safe_kdoc_link_href(href: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r#"^(?:https?://[^ \t\n\x0b\f\r\u{00a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}<>"\\]+|mailto:[^ \t\n\x0b\f\r\u{00a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}<>"\\]+|#[A-Za-z0-9][A-Za-z0-9_-]{0,127})$"#,
        )
        .expect("kdoc link href regex compiles")
    });
    re.is_match(href)
}

/// Validates an `ImportTreeNode.path` against OpenAPI rules.
pub fn is_valid_tree_node_path(p: &str) -> bool {
    if p.is_empty() || p.chars().count() > 1024 || p.starts_with('/') {
        return false;
    }
    if p.chars().any(|c| (c as u32) < 0x20) {
        return false;
    }
    p.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Ensures any explicit `null` `content`/`marks` arrays are normalized to `[]`.
pub fn normalize_kdoc_arrays(body: &mut Value) {
    match body {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if matches!(key.as_str(), "content" | "marks") && child.is_null() {
                    *child = Value::Array(Vec::new());
                } else {
                    normalize_kdoc_arrays(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_kdoc_arrays(item);
            }
        }
        _ => {}
    }
}

/// Runs formal KDoc V1 authoring validation on a document value.
pub fn validate_kdoc_body(body: &Value) -> Result<(), TransferError> {
    if !body.is_object() {
        return Err(TransferError::InvalidKDoc("body must be an object".to_string()));
    }
    let validator = kdoc_core::Validator::formal();
    let result = validator.validate(body);
    if result.verdict != kdoc_core::Verdict::Valid {
        if let Some(first) = result.issues.first() {
            return Err(TransferError::InvalidKDoc(format!(
                "{} ({}: {})",
                first.path, first.code, first.message
            )));
        }
        return Err(TransferError::InvalidKDoc("validation failed".to_string()));
    }
    Ok(())
}

/// Constructs a bounded `ImportWarning`.
pub fn new_import_warning(code: ImportWarningCode, message: &str, entry_path: &str) -> ImportWarning {
    let mut msg = message.trim().to_string();
    if msg.is_empty() {
        msg = code.as_str().to_string();
    }
    msg = truncate_chars(&msg, MAX_IMPORT_WARNING_MESSAGE_RUNES);
    let path = truncate_chars(entry_path.trim(), MAX_IMPORT_WARNING_PATH_RUNES);
    ImportWarning {
        code,
        message: msg,
        path,
    }
}

/// Constructs a bounded `ImportBlockingError`.
pub fn new_import_blocking_error(
    code: ImportBlockingCode,
    message: &str,
    entry_path: &str,
) -> ImportBlockingError {
    let mut msg = message.trim().to_string();
    if msg.is_empty() {
        msg = code.as_str().to_string();
    }
    msg = truncate_chars(&msg, MAX_IMPORT_WARNING_MESSAGE_RUNES);
    let path = truncate_chars(entry_path.trim(), MAX_IMPORT_WARNING_PATH_RUNES);
    ImportBlockingError {
        code,
        message: msg,
        path,
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    truncate_runes(s, max_chars).to_string()
}

pub fn clamp_trimmed_string(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if max_chars > 0 {
        truncate_chars(trimmed, max_chars)
    } else {
        trimmed.to_string()
    }
}

pub fn clamp_title(raw: &str, fallback: &str) -> String {
    let mut clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        clean = fallback.trim().to_string();
    }
    if clean.is_empty() {
        clean = "Untitled Document".to_string();
    }
    if clean.chars().count() > MAX_IMPORT_TITLE_RUNES {
        clean = truncate_chars(&clean, MAX_IMPORT_TITLE_RUNES)
            .trim()
            .to_string();
    }
    if clean.is_empty() {
        "Untitled Document".to_string()
    } else {
        clean
    }
}

pub fn title_from_filename(filename: &str) -> String {
    let norm = filename.trim().replace('\\', "/");
    let base = norm.rsplit('/').next().unwrap_or("");
    if base.is_empty() || base == "." {
        return "Untitled Document".to_string();
    }
    let stem = match base.rfind('.') {
        Some(dot) if dot > 0 => base[..dot].trim(),
        _ => base,
    };
    let stem = if stem.is_empty() { base } else { stem };
    clamp_title(stem, "Untitled Document")
}

/// Deterministic GFM anchor slug matching `transfer/markdown/export.go`.
pub fn github_heading_slug(text: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in text.trim().to_lowercase().chars() {
        if ch.is_alphabetic() || ch.is_numeric() || ch == '_' {
            out.push(ch);
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// Detects supported image formats from raw bytes and filename extension with
/// zero dependency on the `image` crate (uses `imagesize` + magic headers + SVG check).
pub fn sniff_import_image_media_type(data: &[u8], filename: &str) -> Option<&'static str> {
    if data.is_empty() {
        return None;
    }
    let ext = crate::filename::posix_path_ext(filename.trim()).to_ascii_lowercase();
    if ext == ".svg" || looks_like_svg(data) {
        return looks_like_svg(data).then_some("image/svg+xml");
    }

    if let Ok(img_type) = imagesize::image_type(data) {
        match img_type {
            imagesize::ImageType::Png => return Some("image/png"),
            imagesize::ImageType::Jpeg => return Some("image/jpeg"),
            imagesize::ImageType::Gif => return Some("image/gif"),
            imagesize::ImageType::Webp => return Some("image/webp"),
            _ => {}
        }
    }

    detect_supported_image_magic(data)
}

fn detect_supported_image_magic(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
        Some("image/png")
    } else if data.len() >= 3 && data[0] == 0xff && data[1] == 0xd8 && data[2] == 0xff {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn looks_like_svg(data: &[u8]) -> bool {
    let trimmed = trim_ascii_whitespace(data);
    if trimmed.is_empty() {
        return false;
    }
    let sample_len = trimmed.len().min(1024);
    let lower = String::from_utf8_lossy(&trimmed[..sample_len]).to_ascii_lowercase();
    if lower.contains("<script") {
        return lower.contains("<svg");
    }
    lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg"))
}

fn trim_ascii_whitespace(mut data: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = data.split_first() {
        if b.is_ascii_whitespace() {
            data = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = data.split_last() {
        if b.is_ascii_whitespace() {
            data = rest;
        } else {
            break;
        }
    }
    data
}
