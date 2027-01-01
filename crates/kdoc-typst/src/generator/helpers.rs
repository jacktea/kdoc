//! Small shared attribute, anchor, and localization helpers for Typst generation.

use kdoc_transfer::ResolvedBlock;
use serde_json::{Map, Value};

pub(crate) const EDITOR_DEFAULT_FONT_SIZE_PX: f64 = 16.0;

pub(crate) fn parse_internal_anchor_href(href: &str) -> Option<&str> {
    let target = href.trim().strip_prefix('#')?.trim();
    if target.is_empty() {
        None
    } else {
        Some(target)
    }
}

pub(crate) fn localized_text<'a>(locale: &str, zh: &'a str, en: &'a str) -> &'a str {
    if locale == "zh" { zh } else { en }
}

pub(crate) fn starts_with_h1(blocks: &[ResolvedBlock]) -> bool {
    blocks
        .first()
        .is_some_and(|b| b.block_type == "heading" && int_attr(&b.attrs, "level", 2) == 1)
}

pub(crate) fn int_from_value(v: Option<&Value>) -> i32 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .map(|i| i as i32)
            .or_else(|| n.as_f64().map(|f| f as i32))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i32>().unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn int_attr(attrs: &Map<String, Value>, key: &str, def: i32) -> i32 {
    let Some(v) = attrs.get(key) else {
        return def;
    };
    let parsed = int_from_value(Some(v));
    if parsed == 0 {
        match v {
            Value::Number(_) => 0,
            _ => def,
        }
    } else {
        parsed
    }
}

pub(crate) fn str_attr<'a>(attrs: &'a Map<String, Value>, key: &str, def: &'a str) -> &'a str {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(def)
}

pub(crate) fn truncate_with_ellipsis(s: &str, max_len: usize) -> String {
    if max_len == 0 || s.is_empty() {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_len {
        s.to_string()
    } else {
        format!("{}...", s.chars().take(max_len).collect::<String>())
    }
}
