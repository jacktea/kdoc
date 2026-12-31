use std::collections::{BTreeMap, HashMap};
use std::fmt;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

pub const MAX_IMPORT_TITLE_RUNES: usize = 200;
pub const MAX_IMPORT_WARNING_MESSAGE_RUNES: usize = 500;
pub const MAX_IMPORT_WARNING_PATH_RUNES: usize = 1024;
pub const MAX_IMPORT_WARNINGS: usize = 1000;
pub const MAX_IMPORT_IMAGES: usize = 2000;
pub const MAX_DRAWING_TITLE_RUNES: usize = 200;

/// Errors returned by `parse_markdown`, `parse_blocks`, and Markdown rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownError {
    InvalidUtf8,
    InvalidKDoc(String),
}

impl fmt::Display for MarkdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUtf8 => write!(f, "kdoc-markdown: input is not valid UTF-8"),
            Self::InvalidKDoc(msg) => write!(f, "kdoc-markdown: invalid kdoc: {msg}"),
        }
    }
}

impl std::error::Error for MarkdownError {}

/// Structured import degradation reason codes mirroring `transfer.ImportWarningCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportWarningCode {
    FrontMatterRemoved,
    HtmlStripped,
    ImageUnavailable,
    LinkTargetUnresolved,
    TableMergedCellsFlattened,
    StyleIgnored,
}

impl ImportWarningCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FrontMatterRemoved => "front_matter_removed",
            Self::HtmlStripped => "html_stripped",
            Self::ImageUnavailable => "image_unavailable",
            Self::LinkTargetUnresolved => "link_target_unresolved",
            Self::TableMergedCellsFlattened => "table_merged_cells_flattened",
            Self::StyleIgnored => "style_ignored",
        }
    }
}

/// One bounded import warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportWarning {
    pub code: ImportWarningCode,
    pub message: String,
    pub path: String,
}

impl ImportWarning {
    pub fn new(code: ImportWarningCode, message: &str, entry_path: &str) -> Self {
        let mut msg = message.trim().to_string();
        if msg.is_empty() {
            msg = code.as_str().to_string();
        }
        msg = truncate_chars(&msg, MAX_IMPORT_WARNING_MESSAGE_RUNES);
        let path = truncate_chars(entry_path.trim(), MAX_IMPORT_WARNING_PATH_RUNES);
        Self {
            code,
            message: msg,
            path,
        }
    }
}

/// Origin category for an imported image reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportImageKind {
    Embedded,
    External,
    Local,
}

impl ImportImageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Embedded => "embedded",
            Self::External => "external",
            Self::Local => "local",
        }
    }
}

/// One discovered image reference inside an imported document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportImageRef {
    pub kind: ImportImageKind,
    pub source_ref: String,
    pub placeholder_asset_id: String,
    pub alt_text: String,
    pub media_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_size: Option<usize>,
}

/// Summary of link resolution outcomes for an imported document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportLinkStats {
    pub external: usize,
    pub relative_total: usize,
    pub resolved: usize,
    pub unresolved: usize,
}

/// Resolved paired `.svg` + `.drawing.json` resource returned by a host callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalDrawing {
    pub valid: bool,
    pub reason: String,
    pub source_svg_path: String,
    pub source_schema_path: String,
    pub title: String,
    pub width_px: i32,
    pub height_px: i32,
    pub svg_bytes: Vec<u8>,
    pub schema_bytes: Vec<u8>,
}

/// One paired drawing artifact collected during parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedDrawing {
    pub placeholder_drawing_id: String,
    pub source_svg_path: String,
    pub source_schema_path: String,
    pub title: String,
    pub width_px: i32,
    pub height_px: i32,
    pub svg_bytes: Vec<u8>,
    pub schema_bytes: Vec<u8>,
}

/// Local image bytes resolved by a host callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalImage {
    pub resolved_source_ref: String,
    pub data: Vec<u8>,
    pub media_type: String,
}

/// Local image metadata resolved by a host callback (streaming/preflight mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalImageMeta {
    pub resolved_source_ref: String,
    pub byte_size: usize,
    pub media_type: String,
}

pub type LocalDrawingResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalDrawing> + 'a;
pub type LocalImageResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalImage> + 'a;
pub type LocalImageMetaResolver<'a> = dyn Fn(&str) -> Option<ResolvedLocalImageMeta> + 'a;

/// Configuration for `parse_markdown`.
#[derive(Default)]
pub struct ParseOptions<'a> {
    pub file_name: String,
    pub entry_path: String,
    pub defer_links: bool,
    pub resolve_local_drawing: Option<&'a LocalDrawingResolver<'a>>,
    pub resolve_local_image: Option<&'a LocalImageResolver<'a>>,
    pub resolve_local_image_meta: Option<&'a LocalImageMetaResolver<'a>>,
}

impl fmt::Debug for ParseOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParseOptions")
            .field("file_name", &self.file_name)
            .field("entry_path", &self.entry_path)
            .field("defer_links", &self.defer_links)
            .field("resolve_local_drawing", &self.resolve_local_drawing.is_some())
            .field("resolve_local_image", &self.resolve_local_image.is_some())
            .field(
                "resolve_local_image_meta",
                &self.resolve_local_image_meta.is_some(),
            )
            .finish()
    }
}

/// Output of parsing a single Markdown document into KDoc V1.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedDocument {
    pub suggested_title: String,
    pub explicit_title: String,
    pub document: Value,
    pub images: Vec<ImportImageRef>,
    pub image_bytes: HashMap<String, Vec<u8>>,
    pub drawings: Vec<ImportedDrawing>,
    pub warnings: Vec<ImportWarning>,
    pub link_stats: ImportLinkStats,
    pub heading_slug_to_block: BTreeMap<String, String>,
    pub source_sha256: String,
    pub byte_size: usize,
}

impl ParsedDocument {
    pub(crate) fn add_warning(&mut self, code: ImportWarningCode, message: &str, entry_path: &str) {
        if self.warnings.len() >= MAX_IMPORT_WARNINGS {
            return;
        }
        self.warnings
            .push(ImportWarning::new(code, message, entry_path));
    }
}

/// Allocates whole-document unique KDoc block IDs (`b_imp_N`) and occurrence IDs (`occ_imp_N`).
#[derive(Debug, Default)]
pub struct BlockIdAllocator {
    block_seq: usize,
    occ_seq: usize,
    has_claimed_generated_prefix: bool,
    used: std::collections::HashSet<String>,
}

impl BlockIdAllocator {
    pub fn new() -> Self {
        Self::default()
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
    // Safe because only ASCII digits were written.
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

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize]);
        out.push(HEX[(b & 0x0f) as usize]);
    }
    // Safe because `HEX` contains only ASCII bytes.
    String::from_utf8(out).unwrap_or_default()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    encode_hex_lower(&digest)
}

fn sha256_prefix_hex(input: &str, byte_len: usize) -> String {
    let digest = Sha256::digest(input.as_bytes());
    encode_hex_lower(&digest[..byte_len])
}

pub fn deterministic_placeholder_asset_id(kind: ImportImageKind, source_ref: &str) -> String {
    format!(
        "imp_img_{}",
        sha256_prefix_hex(&format!("{}:{source_ref}", kind.as_str()), 10)
    )
}

pub fn deterministic_placeholder_drawing_id(source_svg_path: &str) -> String {
    format!(
        "imp_drw_{}",
        sha256_prefix_hex(&format!("drawing:{source_svg_path}"), 10)
    )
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

pub fn is_valid_kdoc_code_language(lang: &str) -> bool {
    let bytes = lang.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    bytes.iter().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(*b, b'_' | b'+' | b'.' | b'#' | b'-')
    })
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

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if s.len() <= max_chars {
        return s.to_string();
    }
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => s[..idx].to_string(),
        None => s.to_string(),
    }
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
    let mut clean = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_id_allocator_handles_generated_and_claimed_collisions() {
        let mut alloc = BlockIdAllocator::new();
        assert_eq!(alloc.next_block_id(), "b_imp_1");
        assert_eq!(alloc.claim_block_id("b_imp_1"), "b_imp_2");
        assert_eq!(alloc.claim_block_id("b_imp_01"), "b_imp_01");
        assert_eq!(alloc.claim_block_id("b_imp_3"), "b_imp_3");
        assert_eq!(alloc.next_block_id(), "b_imp_4");
        assert_eq!(alloc.next_occurrence_id(), "occ_imp_1");
        assert_eq!(alloc.claim_block_id("occ_imp_1"), "b_imp_5");
        assert_eq!(alloc.claim_block_id("occ_imp_2"), "occ_imp_2");
        assert_eq!(alloc.next_occurrence_id(), "occ_imp_3");
    }
}
