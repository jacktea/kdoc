//! Deterministic slug disambiguation mirroring `transfer/nativepkg/slug.go`.

use std::collections::{HashMap, HashSet};

const MAX_SLUG_LEN: usize = 64;

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Resolves slug collisions within one scope by appending `-2`, `-3`, ... while
/// keeping total byte length `<= 64` and ensuring no trailing `'-'`.
pub fn disambiguate_slug(base: &str, taken: Option<&HashSet<String>>) -> (String, bool) {
    let mut clean = base.trim_matches('-').to_string();
    if clean.is_empty() {
        clean = "item".to_string();
    }
    if clean.len() > MAX_SLUG_LEN {
        clean = truncate_utf8_bytes(&clean, MAX_SLUG_LEN)
            .trim_end_matches('-')
            .to_string();
        if clean.is_empty() {
            clean = "item".to_string();
        }
    }
    if taken.is_none_or(|t| !t.contains(&clean)) {
        return (clean, false);
    }
    let taken = taken.expect("checked Some above");
    for suffix_num in 2usize.. {
        let suffix = format!("-{suffix_num}");
        let max_base = MAX_SLUG_LEN.saturating_sub(suffix.len());
        let mut prefix = if clean.len() > max_base {
            truncate_utf8_bytes(&clean, max_base)
                .trim_end_matches('-')
                .to_string()
        } else {
            clean.clone()
        };
        if prefix.is_empty() {
            prefix = if "item".len() > max_base {
                "x".to_string()
            } else {
                "item".to_string()
            };
        }
        let candidate = format!("{prefix}{suffix}");
        if !taken.contains(&candidate) {
            return (candidate, true);
        }
    }
    unreachable!("unbounded suffix loop always finds a free slug")
}

/// Tracks occupied slugs per scope key (for example parent node ID or `"space"`)
/// and deterministically disambiguates collisions.
#[derive(Debug, Default, Clone)]
pub struct SlugRegistry {
    scopes: HashMap<String, HashSet<String>>,
}

impl SlugRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks an already-occupied slug in `scope_key`.
    pub fn seed(&mut self, scope_key: &str, slug: &str) {
        if slug.is_empty() {
            return;
        }
        self.scopes
            .entry(scope_key.to_string())
            .or_default()
            .insert(slug.to_string());
    }

    /// Allocates a unique slug within `scope_key` based on `base` and reports
    /// whether disambiguation (`-2`, `-3`, ...) occurred.
    pub fn reserve(&mut self, scope_key: &str, base: &str) -> (String, bool) {
        let taken = self.scopes.entry(scope_key.to_string()).or_default();
        let (resolved, disambiguated) = disambiguate_slug(base, Some(taken));
        taken.insert(resolved.clone());
        (resolved, disambiguated)
    }
}
