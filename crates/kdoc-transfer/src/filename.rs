//! Cross-platform filename sanitization and case-insensitive sibling
//! deduplication mirroring `transfer/filename.go`.

use std::collections::HashMap;

/// Maximum sanitized file or folder name length in Unicode scalar values.
pub const MAX_FILENAME_RUNES: usize = 120;
const DEFAULT_NODE_NAME: &str = "untitled";

fn is_windows_reserved_name(upper: &str) -> bool {
    matches!(
        upper,
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Normalizes a raw node or asset title into a cross-platform safe path segment.
/// Returns `(sanitized, altered)`.
pub fn sanitize_filename(raw: &str, fallback: &str) -> (String, bool) {
    let fallback = if fallback.trim().is_empty() {
        DEFAULT_NODE_NAME
    } else {
        fallback
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        let (sanitized, _) = sanitize_segment(fallback, DEFAULT_NODE_NAME);
        return (sanitized, true);
    }
    let (sanitized, mut altered) = sanitize_segment(trimmed, fallback);
    if sanitized != raw {
        altered = true;
    }
    (sanitized, altered)
}

/// Normalizes an asset filename while preserving its sanitized lowercase extension
/// within the `MAX_FILENAME_RUNES` budget.
pub fn sanitize_asset_filename(raw: &str, fallback_stem: &str, fallback_ext: &str) -> (String, bool) {
    let fallback_stem = if fallback_stem.is_empty() {
        "asset"
    } else {
        fallback_stem
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        let (stem, _) = sanitize_segment(fallback_stem, "asset");
        let ext = sanitize_ext(fallback_ext);
        return (format!("{stem}{ext}"), true);
    }
    let normalized = trimmed.replace('\\', "/");
    let base = posix_path_base(&normalized);
    let ext = posix_path_ext(base);
    let stem_raw = base.strip_suffix(ext).unwrap_or(base);
    let mut clean_ext = sanitize_ext(ext);
    if clean_ext.is_empty() && !fallback_ext.is_empty() {
        clean_ext = sanitize_ext(fallback_ext);
    }
    let max_stem = MAX_FILENAME_RUNES.saturating_sub(clean_ext.chars().count()).max(1);
    let (stem, mut altered) = sanitize_segment_with_limit(stem_raw, fallback_stem, max_stem);
    let out = format!("{stem}{clean_ext}");
    if out != raw {
        altered = true;
    }
    (out, altered)
}

/// POSIX `path.Base` equivalent without platform separator dependence.
pub fn posix_path_base(p: &str) -> &str {
    if p.is_empty() {
        return ".";
    }
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/";
    }
    match trimmed.rfind('/') {
        Some(idx) => &trimmed[idx + 1..],
        None => trimmed,
    }
}

/// POSIX `path.Ext` equivalent.
pub fn posix_path_ext(p: &str) -> &str {
    let bytes = p.as_bytes();
    for i in (0..bytes.len()).rev() {
        if bytes[i] == b'/' {
            return "";
        }
        if bytes[i] == b'.' {
            return &p[i..];
        }
    }
    ""
}

fn sanitize_ext(ext: &str) -> String {
    let ext = ext.trim();
    if ext.is_empty() || ext == "." {
        return String::new();
    }
    let rest = ext.strip_prefix('.').unwrap_or(ext);
    let mut out = String::with_capacity(rest.len() + 1);
    out.push('.');
    for ch in rest.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        }
    }
    if out.len() <= 1 {
        String::new()
    } else {
        out
    }
}

fn sanitize_segment(raw: &str, fallback: &str) -> (String, bool) {
    sanitize_segment_with_limit(raw, fallback, MAX_FILENAME_RUNES)
}

fn sanitize_segment_with_limit(raw: &str, fallback: &str, limit: usize) -> (String, bool) {
    let limit = limit.max(1);
    let mut replaced = String::with_capacity(raw.len());
    let mut altered = false;
    for ch in raw.chars() {
        if is_illegal_filename_char(ch) {
            replaced.push('-');
            altered = true;
        } else {
            replaced.push(ch);
        }
    }
    let trimmed = replaced.trim_matches(|c| c == ' ' || c == '.');
    if trimmed != replaced {
        altered = true;
    }
    let mut s = if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        altered = true;
        let fb = fallback.trim_matches(|c| c == ' ' || c == '.');
        if fb.is_empty() || fb == "." || fb == ".." {
            DEFAULT_NODE_NAME.to_string()
        } else {
            fb.to_string()
        }
    } else {
        trimmed.to_string()
    };

    if s.chars().count() > limit {
        let mut t = truncate_runes(&s, limit).trim_end_matches([' ', '.']).to_string();
        if t.is_empty() {
            t = DEFAULT_NODE_NAME.to_string();
        }
        s = t;
        altered = true;
    }
    if is_windows_reserved_name(&s.to_ascii_uppercase()) {
        if s.chars().count() + 1 > limit {
            s = truncate_runes(&s, limit.saturating_sub(1)).to_string();
        }
        s.push('_');
        altered = true;
    }
    (s, altered)
}

fn is_illegal_filename_char(ch: char) -> bool {
    let code = ch as u32;
    if code < 0x20 || code == 0x7f {
        return true;
    }
    matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

pub(crate) fn truncate_runes(s: &str, max_runes: usize) -> &str {
    if max_runes == 0 {
        return "";
    }
    match s.char_indices().nth(max_runes) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Allocates unique sibling names (case-insensitively) within one directory
/// level by appending `" (2)"`, `" (3)"`, ... on collisions.
#[derive(Debug, Default, Clone)]
pub struct NameDeduplicator {
    used: HashMap<String, usize>,
}

impl NameDeduplicator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn allocate(&mut self, sanitized: &str) -> (String, bool) {
        let sanitized = if sanitized.is_empty() {
            DEFAULT_NODE_NAME
        } else {
            sanitized
        };
        let key = sanitized.to_lowercase();
        let Some(&last_n) = self.used.get(&key) else {
            self.used.insert(key, 1);
            return (sanitized.to_string(), false);
        };
        let mut n = last_n + 1;
        loop {
            let suffix = format!(" ({n})");
            let max_base = MAX_FILENAME_RUNES.saturating_sub(suffix.chars().count()).max(1);
            let mut base = truncate_runes(sanitized, max_base)
                .trim_end_matches([' ', '.'])
                .to_string();
            if base.is_empty() {
                base = DEFAULT_NODE_NAME.to_string();
            }
            let candidate = format!("{base}{suffix}");
            let cand_key = candidate.to_lowercase();
            if !self.used.contains_key(&cand_key) {
                self.used.insert(key, n);
                self.used.insert(cand_key, 1);
                return (candidate, true);
            }
            n += 1;
        }
    }

    pub fn allocate_with_ext(&mut self, sanitized: &str) -> (String, bool) {
        let sanitized = if sanitized.is_empty() {
            DEFAULT_NODE_NAME
        } else {
            sanitized
        };
        let key = sanitized.to_lowercase();
        let Some(&last_n) = self.used.get(&key) else {
            self.used.insert(key, 1);
            return (sanitized.to_string(), false);
        };
        let ext = posix_path_ext(sanitized);
        let stem = sanitized.strip_suffix(ext).unwrap_or(sanitized);
        let mut n = last_n + 1;
        loop {
            let suffix = format!(" ({n})");
            let max_stem = MAX_FILENAME_RUNES
                .saturating_sub(ext.chars().count())
                .saturating_sub(suffix.chars().count())
                .max(1);
            let mut base = truncate_runes(stem, max_stem)
                .trim_end_matches([' ', '.'])
                .to_string();
            if base.is_empty() {
                base = "asset".to_string();
            }
            let candidate = format!("{base}{suffix}{ext}");
            let cand_key = candidate.to_lowercase();
            if !self.used.contains_key(&cand_key) {
                self.used.insert(key, n);
                self.used.insert(cand_key, 1);
                return (candidate, true);
            }
            n += 1;
        }
    }
}
