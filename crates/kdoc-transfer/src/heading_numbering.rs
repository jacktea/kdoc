//! Heading numbering tracker and 3-layer ordered list marker formatting
//! mirroring `transfer/heading_numbering.go`.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::bundle::ResolvedBlock;

/// Formats an ordered list item marker using the 3-layer cycle:
/// `depth % 3 == 0 -> decimal ("1.")`, `1 -> lower-alpha ("a.", "aa.")`,
/// `2 -> lower-roman ("i.", "iv.", >3999 decimal)`.
pub fn format_ordered_marker(value: i64, depth: i64) -> String {
    let value = value.max(1);
    let cycle = depth.rem_euclid(3);
    match cycle {
        1 => format!("{}.", format_lower_alpha(value)),
        2 => format!("{}.", format_lower_roman(value)),
        _ => format!("{value}."),
    }
}

fn format_lower_alpha(mut value: i64) -> String {
    if value < 1 {
        return "a".to_string();
    }
    let mut buf = Vec::with_capacity(8);
    while value > 0 {
        value -= 1;
        buf.push(b'a' + (value % 26) as u8);
        value /= 26;
    }
    buf.reverse();
    String::from_utf8(buf).unwrap_or_else(|_| "a".to_string())
}

fn format_lower_roman(value: i64) -> String {
    if value > 3999 {
        return value.to_string();
    }
    if value < 1 {
        return "i".to_string();
    }
    const UNITS: &[(i64, &str)] = &[
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    let mut rem = value;
    for &(val, sym) in UNITS {
        while rem >= val {
            out.push_str(sym);
            rem -= val;
        }
    }
    out
}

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
    let start = attrs.and_then(|a| a.get("numberingStart")).and_then(|raw| {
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

    /// Advances the tracker for a raw JSON heading block.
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

    /// Advances the tracker for a `ResolvedBlock` heading.
    pub fn next_for_resolved_block(&mut self, blk: &ResolvedBlock) -> String {
        if blk.block_type != "heading" {
            return String::new();
        }
        let (enabled, level, start) = heading_numbering_config(Some(&blk.attrs));
        if !enabled {
            return String::new();
        }
        self.advance(level, start)
    }
}

/// Walks a `ResolvedBlock` tree in DFS order (skipping `codeBlock`) and returns
/// `block_id -> formatted heading number`.
pub fn compute_heading_numbers(blocks: &[ResolvedBlock]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut tracker = HeadingTracker::new();
    walk_heading_numbers(blocks, &mut tracker, &mut out);
    out
}

fn walk_heading_numbers(
    blocks: &[ResolvedBlock],
    tracker: &mut HeadingTracker,
    out: &mut HashMap<String, String>,
) {
    for blk in blocks {
        if blk.block_type == "codeBlock" {
            continue;
        }
        if blk.block_type == "heading" {
            let label = tracker.next_for_resolved_block(blk);
            if !label.is_empty() && !blk.id.is_empty() {
                out.insert(blk.id.clone(), label);
            }
            continue;
        }
        if !blk.content.is_empty() {
            walk_heading_numbers(&blk.content, tracker, out);
        }
    }
}
