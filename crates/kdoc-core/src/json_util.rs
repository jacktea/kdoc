use std::cmp::Ordering;

use regex::Regex;
use serde_json::{Map, Number, Value};

use crate::error::Issue;

pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Matches JavaScript / Go JSON Schema primitive type checks.
pub fn json_type_is(value: &Value, wanted: &str) -> bool {
    match wanted {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.as_number().is_some_and(|n| {
            n.is_i64()
                || n.is_u64()
                || n.as_f64()
                    .is_some_and(|f| f.is_finite() && f.trunc() == f)
        }),
        "null" => value.is_null(),
        _ => false,
    }
}

/// Compares two JSON numbers by numeric value (e.g., `1 == 1.0`).
pub fn numbers_equal(a: &Number, b: &Number) -> bool {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_u64()) {
        return x >= 0 && (x as u64) == y;
    }
    if let (Some(x), Some(y)) = (a.as_u64(), b.as_i64()) {
        return y >= 0 && x == (y as u64);
    }
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// Deep JSON equality where numerically equal numbers match (`1 == 1.0`).
pub fn json_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => numbers_equal(x, y),
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(lx, ly)| json_equal(lx, ly))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, vx)| y.get(k).is_some_and(|vy| json_equal(vx, vy)))
        }
        _ => false,
    }
}

fn canonicalize_value(value: &Value) -> Value {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Number(Number::from(i))
            } else if let Some(u) = n.as_u64() {
                Value::Number(Number::from(u))
            } else if let Some(f) = n.as_f64() {
                if f == 0.0 {
                    Value::Number(Number::from(0))
                } else if f.is_finite()
                    && f.trunc() == f
                    && f >= (i64::MIN as f64)
                    && f < (i64::MAX as f64)
                {
                    Value::Number(Number::from(f as i64))
                } else if f.is_finite() && f.trunc() == f && f >= 0.0 && f <= (u64::MAX as f64) {
                    Value::Number(Number::from(f as u64))
                } else {
                    Value::Number(n.clone())
                }
            } else {
                Value::Number(n.clone())
            }
        }
        Value::Array(items) => Value::Array(items.iter().map(canonicalize_value).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), canonicalize_value(v));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

/// Produces a deterministic canonical JSON string key for `uniqueItems` dedup.
/// `serde_json::Map` defaults to `BTreeMap`, so object keys are already sorted.
pub fn json_canonical_key(value: &Value) -> String {
    let normalized = canonicalize_value(value);
    serde_json::to_string(&normalized).unwrap_or_default()
}

/// Returns `Some(n)` if `value` is an integer in `1..=MAX_SAFE_INTEGER`.
pub fn positive_safe_integer(value: &Value) -> Option<u64> {
    let n = value.as_number()?;
    if let Some(u) = n.as_u64() {
        return (1..=MAX_SAFE_INTEGER).contains(&u).then_some(u);
    }
    if let Some(i) = n.as_i64() {
        return (i >= 1 && (i as u64) <= MAX_SAFE_INTEGER).then_some(i as u64);
    }
    let f = n.as_f64()?;
    if f.is_finite() && f.trunc() == f && f >= 1.0 && f <= (MAX_SAFE_INTEGER as f64) {
        Some(f as u64)
    } else {
        None
    }
}

/// Renders numbers like JavaScript's `String()` and Go's `formatLimit`.
pub fn format_limit(value: f64) -> String {
    if value.trunc() == value && value.abs() < 1e21 {
        if value == 0.0 {
            "0".to_string()
        } else {
            format!("{value:.0}")
        }
    } else {
        format!("{value}")
    }
}

/// Mirrors Go's `exceedsMinLength`: counts UTF-16 code units like JS `String.length`.
pub fn exceeds_min_length(text: &str, min_length: i64) -> bool {
    if min_length <= 0 {
        return false;
    }
    let min_len = min_length as usize;
    if min_len == 1 {
        return text.is_empty();
    }
    if text.len() < min_len {
        return true;
    }
    if min_len <= text.len() / 3 {
        return false;
    }
    text.encode_utf16().count() < min_len
}

/// Mirrors Go's `maxLength` check: counts Unicode scalar values (runes).
pub fn exceeds_max_length(text: &str, max_length: i64) -> bool {
    if max_length < 0 {
        return true;
    }
    let max_len = max_length as usize;
    text.len() > max_len && text.chars().count() > max_len
}

/// Escapes one JSON Pointer reference token (`~` -> `~0`, `/` -> `~1`).
pub fn escape_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

/// Unescapes one JSON Pointer reference token (`~1` -> `/`, `~0` -> `~`).
pub fn unescape_token(token: &str) -> String {
    token.replace("~1", "/").replace("~0", "~")
}

fn is_ascii_digits(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit())
}

fn split_pointer(pointer: &str) -> Vec<&str> {
    if pointer.is_empty() {
        Vec::new()
    } else {
        pointer[1..].split('/').collect()
    }
}

/// Orders JSON Pointers identically to Go `comparePaths` and TS `comparePaths`:
/// digit-only segments first by numeric value (raw byte tie-break), other
/// segments by UTF-8 bytes, shorter prefix first.
pub fn compare_paths(a: &str, b: &str) -> Ordering {
    let left = split_pointer(a);
    let right = split_pointer(b);
    for (x, y) in left.iter().zip(right.iter()) {
        let x_num = is_ascii_digits(x);
        let y_num = is_ascii_digits(y);
        if x_num != y_num {
            return if x_num {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let mut ord = Ordering::Equal;
        if x_num && y_num {
            let px = x.trim_start_matches('0');
            let py = y.trim_start_matches('0');
            ord = px.len().cmp(&py.len()).then_with(|| px.cmp(py));
        }
        if ord == Ordering::Equal {
            ord = x.cmp(y);
        }
        if ord != Ordering::Equal {
            return ord;
        }
    }
    left.len().cmp(&right.len())
}

/// Stable-sorts validation issues by path, code, and message.
pub fn sort_issues(issues: &mut [Issue]) {
    if issues.len() <= 1 {
        return;
    }
    issues.sort_by(|a, b| {
        compare_paths(&a.path, &b.path)
            .then_with(|| a.code.cmp(&b.code))
            .then_with(|| a.message.cmp(&b.message))
    });
}

/// Replaces unescaped `\d` with ASCII `0-9` / `[0-9]` while keeping Unicode
/// mode enabled so explicit Unicode whitespace classes (e.g. `\u{00a0}`) match
/// Go RE2 and ECMA-262 behavior identically.
pub fn ascii_digit_pattern(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_char_class = false;
    let mut class_start = false;
    let mut class_negated = false;

    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(&next) = chars.peek() {
                chars.next();
                class_start = false;
                class_negated = false;
                if next == 'd' {
                    if in_char_class {
                        out.push_str("0-9");
                    } else {
                        out.push_str("[0-9]");
                    }
                } else {
                    out.push('\\');
                    out.push(next);
                }
            } else {
                out.push('\\');
            }
            continue;
        }
        if !in_char_class && ch == '[' {
            in_char_class = true;
            class_start = true;
            class_negated = false;
            out.push(ch);
            continue;
        }
        if in_char_class {
            if class_start && ch == '^' {
                class_start = false;
                class_negated = true;
                out.push(ch);
                continue;
            }
            if (class_start || class_negated) && ch == ']' {
                class_start = false;
                class_negated = false;
                out.push(ch);
                continue;
            }
            class_start = false;
            class_negated = false;
            if ch == ']' {
                in_char_class = false;
            }
            out.push(ch);
            continue;
        }
        out.push(ch);
    }
    out
}

/// Compiles a JSON Schema regular expression with ASCII-only `\d` semantics.
pub fn compile_json_schema_regex(pattern: &str) -> Result<Regex, regex::Error> {
    let transformed = ascii_digit_pattern(pattern);
    Regex::new(&transformed)
}

/// Extracts a string property from `node["attrs"][name]`.
pub fn node_attr_str<'a>(node: &'a Map<String, Value>, name: &str) -> &'a str {
    node.get("attrs")
        .and_then(Value::as_object)
        .and_then(|attrs| attrs.get(name))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// Extracts an `i64` property from `node["attrs"][name]` (mirroring Go `nodeAttrInt64`).
pub fn node_attr_i64(node: &Map<String, Value>, name: &str) -> i64 {
    let Some(val) = node
        .get("attrs")
        .and_then(Value::as_object)
        .and_then(|attrs| attrs.get(name))
    else {
        return 0;
    };
    if let Some(i) = val.as_i64() {
        i
    } else if let Some(u) = val.as_u64() {
        u as i64
    } else if let Some(f) = val.as_f64() {
        f as i64
    } else {
        0
    }
}

/// Returns the `content` slice of an object node if present and an array.
pub fn node_content(node: &Map<String, Value>) -> &[Value] {
    node.get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Resolves a JSON Pointer fragment (starting with `/` or empty) inside `root`.
pub fn lookup_pointer<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    if pointer.is_empty() {
        return Some(root);
    }
    let rest = pointer.strip_prefix('/')?;
    let mut current = root;
    for token in rest.split('/') {
        let key = unescape_token(token);
        current = match current {
            Value::Object(map) => map.get(&key)?,
            Value::Array(arr) => {
                let idx: usize = key.parse().ok()?;
                arr.get(idx)?
            }
            _ => return None,
        };
    }
    Some(current)
}

/// Zero-allocation-per-push JSON Pointer buffer storing full `/seg1/seg2` string.
pub(crate) struct PathStack {
    buf: String,
    lens: Vec<usize>,
}

impl PathStack {
    pub(crate) fn new() -> Self {
        Self {
            buf: String::with_capacity(64),
            lens: Vec::with_capacity(16),
        }
    }

    pub(crate) fn push(&mut self, seg: &str) {
        self.lens.push(self.buf.len());
        self.buf.push('/');
        self.buf.push_str(seg);
    }

    pub(crate) fn push_content_index(&mut self, index: usize) {
        self.lens.push(self.buf.len());
        self.buf.push_str("/content/");
        let mut num_buf = [0u8; 20];
        self.buf.push_str(format_usize(index, &mut num_buf));
    }

    pub(crate) fn pop(&mut self) {
        if let Some(prev) = self.lens.pop() {
            self.buf.truncate(prev);
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.buf
    }

    pub(crate) fn render(&self) -> String {
        self.buf.clone()
    }

    pub(crate) fn render_with_suffix(&self, suffix: &str) -> String {
        let mut out = String::with_capacity(self.buf.len() + suffix.len());
        out.push_str(&self.buf);
        out.push_str(suffix);
        out
    }
}

pub(crate) fn format_usize(mut n: usize, buf: &mut [u8; 20]) -> &str {
    if n == 0 {
        return "0";
    }
    let mut pos = buf.len();
    while n > 0 {
        pos -= 1;
        buf[pos] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    // Safe because only ASCII digits were written.
    std::str::from_utf8(&buf[pos..]).unwrap_or("0")
}
