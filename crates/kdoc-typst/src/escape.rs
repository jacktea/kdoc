//! Typst markup/string escaping, label sanitization, color blending,
//! and formatting helpers mirroring `transfer/typst/generator.go`.

pub fn has_trailing_odd_backslashes(s: &str) -> bool {
    s.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// Writes `raw_body` enclosed in `[...]` with newline isolation when non-empty,
/// ensuring an even trailing backslash count so `\]` cannot swallow the closing bracket.
pub fn write_bracket_block(out: &mut String, raw_body: &str, closing_indent: &str) {
    let body = raw_body.trim();
    if body.is_empty() {
        out.push_str("[]");
        return;
    }
    out.push('[');
    out.push('\n');
    out.push_str(body);
    if has_trailing_odd_backslashes(body) {
        out.push('\\');
    }
    out.push('\n');
    out.push_str(closing_indent);
    out.push(']');
}

/// Escapes every Typst markup metacharacter so arbitrary user text renders literally.
pub fn escape_typst_markup(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 8);
    for (line_idx, line) in normalized.split('\n').enumerate() {
        if line_idx > 0 {
            out.push_str("#linebreak();");
        }
        let mut lb = String::with_capacity(line.len() + 4);
        for ch in line.chars() {
            match ch {
                '\\' | '#' | '$' | '@' | '<' | '>' | '[' | ']' | '*' | '_' | '`' | '~' | '='
                | '-' | '+' | '/' => {
                    lb.push('\\');
                    lb.push(ch);
                }
                c if (c < '\x20' && c != '\t') || c == '\x7f' => {}
                c => lb.push(c),
            }
        }
        out.push_str(&escape_leading_ordered_list(&lb));
    }
    out
}

pub fn escape_linebreak_ordered_lists(s: &str) -> String {
    const SEP: &str = "#linebreak();";
    if !s.contains(SEP) {
        return escape_leading_ordered_list(s);
    }
    s.split(SEP)
        .map(escape_leading_ordered_list)
        .collect::<Vec<_>>()
        .join(SEP)
}

pub fn escape_leading_ordered_list(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    while idx < s.len() {
        let ch = s[idx..].chars().next().unwrap();
        if !ch.is_whitespace() || ch == '\n' || ch == '\r' {
            break;
        }
        idx += ch.len_utf8();
    }
    let digit_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    if idx == digit_start || idx >= bytes.len() || bytes[idx] != b'.' {
        return s.to_string();
    }
    let dot_idx = idx;
    let after_dot = dot_idx + 1;
    if after_dot < s.len() {
        let next_ch = s[after_dot..].chars().next().unwrap();
        if !next_ch.is_whitespace() {
            return s.to_string();
        }
    }
    format!(r"{}\.{}", &s[..dot_idx], &s[after_dot..])
}

/// Encodes `s` as a double-quoted Typst string literal.
pub fn typst_string(s: &str) -> String {
    let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 4);
    out.push('"');
    for ch in normalized.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '"' => out.push_str(r#"\""#),
            '\n' => out.push_str(r"\n"),
            '\t' => out.push_str(r"\t"),
            c if c < '\x20' || c == '\x7f' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn sanitize_lang(lang: &str) -> String {
    lang.trim()
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '+' | '#'))
        .collect()
}

pub fn sanitize_label_part(s: &str) -> String {
    if s.is_empty() {
        return "x".to_string();
    }
    let mut b = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
            b.push(c);
        } else {
            b.push('-');
        }
    }
    let trimmed = b.trim_matches('-');
    if trimmed.is_empty() {
        "x".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn doc_label(doc_id: &str) -> String {
    format!("doc-{}", sanitize_label_part(doc_id))
}

pub fn folder_label(node_id: &str) -> String {
    format!("sec-{}", sanitize_label_part(node_id))
}

pub fn block_label(doc_id: &str, block_id: &str) -> String {
    format!(
        "blk-{}-{}",
        sanitize_label_part(doc_id),
        sanitize_label_part(block_id)
    )
}

pub fn is_safe_external_href(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
}

pub fn is_safe_hex_color(raw: &str) -> bool {
    let c = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    (c.len() == 3 || c.len() == 6) && c.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn normalize_hex_color(raw: &str) -> String {
    let c = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if c.len() == 3 {
        let bs = c.as_bytes();
        let expanded = [bs[0], bs[0], bs[1], bs[1], bs[2], bs[2]];
        return format!("#{}", std::str::from_utf8(&expanded).unwrap().to_ascii_uppercase());
    }
    format!("#{}", c.to_ascii_uppercase())
}

pub fn blend_hex_on_white(raw_hex: &str, opacity_pct: i32) -> String {
    let c = raw_hex.trim().strip_prefix('#').unwrap_or(raw_hex.trim());
    let expanded: String = if c.len() == 3 {
        let bs = c.as_bytes();
        String::from_utf8(vec![bs[0], bs[0], bs[1], bs[1], bs[2], bs[2]]).unwrap_or_default()
    } else {
        c.to_string()
    };
    if expanded.len() != 6 {
        return "CBD5E1".to_string();
    }
    let Ok(v) = u32::from_str_radix(&expanded, 16) else {
        return "CBD5E1".to_string();
    };
    if opacity_pct >= 100 {
        return expanded.to_ascii_uppercase();
    }
    let op = opacity_pct.max(0);
    let blend = |ch: u32| -> i32 { (ch as i32 * op + 255 * (100 - op) + 50) / 100 };
    let r = blend((v >> 16) & 0xff);
    let g = blend((v >> 8) & 0xff);
    let b = blend(v & 0xff);
    format!("{r:02X}{g:02X}{b:02X}")
}

pub fn wrap_code_lines(code: &str, max_runes: usize) -> String {
    if max_runes == 0 || code.is_empty() {
        return code.to_string();
    }
    let norm = code.replace("\r\n", "\n");
    let mut out = Vec::new();
    for line in norm.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        if chars.len() <= max_runes {
            out.push(line.to_string());
            continue;
        }
        let mut slice = chars.as_slice();
        while slice.len() > max_runes {
            let mut cut = max_runes;
            for i in (max_runes / 2 + 1..max_runes).rev() {
                if matches!(slice[i], ' ' | '\t' | '/' | ',' | ';') {
                    cut = i + 1;
                    break;
                }
            }
            out.push(slice[..cut].iter().collect());
            slice = &slice[cut..];
        }
        if !slice.is_empty() {
            out.push(slice.iter().collect());
        }
    }
    out.join("\n")
}

pub fn format_byte_size(n: i64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", (n as f64) / 1024.0)
    } else {
        format!("{:.1} MB", (n as f64) / (1024.0 * 1024.0))
    }
}

pub fn posix_clean(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

pub fn posix_ext(p: &str) -> &str {
    let base = p.rsplit('/').next().unwrap_or(p);
    match base.rfind('.') {
        Some(idx) => &base[idx..],
        None => "",
    }
}

pub fn posix_join(a: &str, b: &str) -> String {
    if a.is_empty() {
        posix_clean(b)
    } else if b.is_empty() {
        posix_clean(a)
    } else {
        posix_clean(&format!("{a}/{b}"))
    }
}

pub fn root_abs_path(rel: &str) -> String {
    let clean = posix_clean(rel.trim_start_matches('/'));
    if clean.is_empty() || clean == "." || clean.starts_with("..") {
        String::new()
    } else {
        format!("/{clean}")
    }
}
