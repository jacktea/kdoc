//! Heading numbering tracker mirroring `transfer/heading_numbering.go`.

use serde_json::{Map, Value};

/// Clamps/normalizes a heading level into `1..=6`, defaulting to `2`.
pub fn normalize_heading_level(raw: Option<&Value>) -> usize {
    let Some(val) = raw else {
        return 2;
    };
    if let Some(i) = val.as_i64() {
        if (1..=6).contains(&i) {
            return i as usize;
        }
    } else if let Some(u) = val.as_u64() {
        if (1..=6).contains(&u) {
            return u as usize;
        }
    } else if let Some(f) = val.as_f64() {
        let iv = f as i64;
        if (iv as f64) == f && (1..=6).contains(&iv) {
            return iv as usize;
        }
    }
    2
}

/// Extracts `(enabled, level, start)` from a heading block's `attrs`.
pub fn heading_numbering_config(attrs: Option<&Map<String, Value>>) -> (bool, usize, Option<i64>) {
    let level = normalize_heading_level(attrs.and_then(|a| a.get("level")));
    let enabled = attrs
        .and_then(|a| a.get("numbering"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled {
        return (false, level, None);
    }
    let start = attrs
        .and_then(|a| a.get("numberingStart"))
        .and_then(|raw| {
            if let Some(i) = raw.as_i64() {
                (i >= 1).then_some(i)
            } else if let Some(u) = raw.as_u64() {
                (u >= 1).then_some(u as i64)
            } else if let Some(f) = raw.as_f64() {
                let iv = f as i64;
                ((iv as f64) == f && iv >= 1).then_some(iv)
            } else {
                None
            }
        });
    (true, level, start)
}

/// 6-level mutable heading numbering counter matching ADR-067 §D3.
#[derive(Debug, Default, Clone)]
pub struct HeadingTracker {
    counters: [i64; 6],
}

impl HeadingTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn advance(&mut self, level: usize, start: Option<i64>) -> String {
        let norm = if (1..=6).contains(&level) { level } else { 2 };
        let idx = norm - 1;
        if let Some(s) = start
            && s >= 1
        {
            self.counters[idx] = s;
        } else {
            self.counters[idx] += 1;
        }
        for c in &mut self.counters[idx + 1..] {
            *c = 0;
        }
        let mut parts = Vec::with_capacity(idx + 1);
        for &raw in &self.counters[..=idx] {
            let val = if raw <= 0 { 1 } else { raw };
            parts.push(val.to_string());
        }
        parts.join(".")
    }

    pub fn next_for_block(&mut self, blk: &Map<String, Value>) -> String {
        if blk.get("type").and_then(Value::as_str) != Some("heading") {
            return String::new();
        }
        let attrs = blk.get("attrs").and_then(Value::as_object);
        let (enabled, level, start) = heading_numbering_config(attrs);
        if !enabled {
            return String::new();
        }
        self.advance(level, start)
    }
}
