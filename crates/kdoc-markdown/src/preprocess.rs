//! Line-ending normalization, YAML frontmatter extraction, and custom block
//! preprocessing for `$$...$$` display math and `:::columns`/`:::column` containers.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::OnceLock;

use regex::Regex;
use yaml_rust2::{Yaml, YamlLoader};

pub fn normalize_markdown_newlines(raw: &str) -> Cow<'_, str> {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if !stripped.contains('\r') {
        return Cow::Borrowed(stripped);
    }
    let mut out = String::with_capacity(stripped.len());
    let bytes = stripped.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push_str(&stripped[start..i]);
            out.push('\n');
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&stripped[start..]);
    Cow::Owned(out)
}

/// Extracts optional YAML frontmatter mirroring `transfer/markdown/parse.go`.
pub fn extract_yaml_frontmatter(src: &str) -> (String, &str, bool) {
    if !src.starts_with("---\n") {
        return (String::new(), src, false);
    }
    let mut pos = 4usize;
    let mut line_idx = 1usize;
    let mut end_info: Option<(usize, usize, usize)> = None;
    while pos <= src.len() {
        let line_end = src[pos..].find('\n').map_or(src.len(), |off| pos + off);
        let trimmed = src[pos..line_end].trim();
        if trimmed == "---" || trimmed == "..." {
            let after_end = if line_end < src.len() {
                line_end + 1
            } else {
                src.len()
            };
            end_info = Some((line_idx, pos - 1, after_end));
            break;
        }
        if line_end == src.len() {
            break;
        }
        pos = line_end + 1;
        line_idx += 1;
    }
    let Some((end_idx, fm_end, after_end)) = end_info.filter(|&(idx, _, _)| idx > 1) else {
        return (String::new(), src, false);
    };
    let fm_raw = &src[4..fm_end];
    let Ok(docs) = YamlLoader::load_from_str(fm_raw) else {
        return (String::new(), src, false);
    };
    let Some(Yaml::Hash(map)) = docs.first() else {
        return (String::new(), src, false);
    };
    if map.is_empty() {
        return (String::new(), src, false);
    }
    let _ = end_idx;
    let title = map
        .get(&Yaml::String("title".to_string()))
        .and_then(Yaml::as_str)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let rest = src[after_end..].trim_start_matches('\n');
    (title, rest, true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomBlockToken {
    MathBlock { latex: String },
    ColumnsOpen { gap: Option<i64> },
    ColumnsClose,
    ColumnOpen { width: Option<i64> },
    ColumnClose,
}

#[derive(Debug)]
pub struct PreprocessedMarkdown<'a> {
    pub sentinel_prefix: String,
    pub text: Cow<'a, str>,
    pub tokens: Vec<CustomBlockToken>,
}

impl PreprocessedMarkdown<'_> {
    pub fn parse_sentinel(&self, raw: &str) -> Option<&CustomBlockToken> {
        if self.tokens.is_empty() {
            return None;
        }
        let trimmed = raw.trim();
        let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?;
        let rest = inner.strip_prefix(&self.sentinel_prefix)?;
        let (_kind, idx_str) = rest.split_once(':')?;
        let idx: usize = idx_str.parse().ok()?;
        self.tokens.get(idx)
    }
}

fn columns_open_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*:::\s*columns(?:\{([^}]*)\})?\s*$").unwrap())
}

fn column_open_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*:::\s*column(?:\{([^}]*)\})?\s*$").unwrap())
}

fn parse_directive_int_attrs(raw: &str) -> HashMap<String, i64> {
    let mut attrs = HashMap::new();
    for field in raw.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        if field.is_empty() {
            continue;
        }
        let Some((k, v)) = field.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches(|c| c == '"' || c == '\'');
        if let Ok(n) = val.parse::<i64>() {
            attrs.insert(key, n);
        }
    }
    attrs
}

fn unique_sentinel_prefix(body: &str) -> String {
    let mut seq = 0usize;
    loop {
        let candidate = if seq == 0 {
            "kdoc_sent_:".to_string()
        } else {
            format!("kdoc_sent_{seq}:")
        };
        if !body.contains(&candidate) {
            return candidate;
        }
        seq += 1;
    }
}

/// Strips optional leading blockquote markers (`> `) and returns `(prefix, rest)`.
fn split_container_prefix(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut idx = 0usize;
    let mut last_prefix_end = 0usize;
    loop {
        let mut spaces = 0usize;
        while idx + spaces < bytes.len() && bytes[idx + spaces] == b' ' && spaces < 3 {
            spaces += 1;
        }
        if idx + spaces < bytes.len() && bytes[idx + spaces] == b'>' {
            idx += spaces + 1;
            if idx < bytes.len() && bytes[idx] == b' ' {
                idx += 1;
            }
            last_prefix_end = idx;
        } else {
            break;
        }
    }
    (&line[..last_prefix_end], &line[last_prefix_end..])
}

fn detect_fence_open(rest: &str) -> Option<(u8, usize)> {
    let trimmed_left = rest.trim_start_matches(' ');
    let indent = rest.len() - trimmed_left.len();
    if indent > 3 {
        return None;
    }
    let bytes = trimmed_left.as_bytes();
    let marker = *bytes.first()?;
    if marker != b'`' && marker != b'~' {
        return None;
    }
    let len = bytes.iter().take_while(|&&b| b == marker).count();
    if len < 3 {
        return None;
    }
    if marker == b'`' && trimmed_left[len..].contains('`') {
        return None;
    }
    Some((marker, len))
}

fn is_fence_close(rest: &str, marker: u8, min_len: usize) -> bool {
    let trimmed_left = rest.trim_start_matches(' ');
    let indent = rest.len() - trimmed_left.len();
    if indent > 3 {
        return false;
    }
    let bytes = trimmed_left.as_bytes();
    let len = bytes.iter().take_while(|&&b| b == marker).count();
    len >= min_len && trimmed_left[len..].trim().is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerKind {
    Columns,
    Column,
}

fn push_line(out: &mut String, has_line: &mut bool, line: &str) {
    if *has_line {
        out.push('\n');
    } else {
        *has_line = true;
    }
    out.push_str(line);
}

fn push_sentinel(
    out: &mut String,
    has_line: &mut bool,
    tokens: &mut Vec<CustomBlockToken>,
    sentinel_prefix: &str,
    prefix: &str,
    tag: &str,
    token: CustomBlockToken,
) {
    if *has_line {
        out.push('\n');
    } else {
        *has_line = true;
    }
    let idx = tokens.len();
    tokens.push(token);
    let _ = write!(out, "{prefix}<!--{sentinel_prefix}{tag}:{idx}-->");
}

/// Replaces `$$...$$` display math blocks and `:::columns`/`:::column`/`:::`
/// container directives with collision-free HTML comment sentinels so
/// `pulldown-cmark` preserves exact CommonMark nesting around them.
pub fn preprocess_custom_blocks(body: &str) -> PreprocessedMarkdown<'_> {
    if !body.contains("$$") && !body.contains(":::") {
        return PreprocessedMarkdown {
            sentinel_prefix: String::new(),
            text: Cow::Borrowed(body),
            tokens: Vec::new(),
        };
    }

    let sentinel_prefix = unique_sentinel_prefix(body);
    let lines: Vec<&str> = body.split('\n').collect();
    let mut out = String::with_capacity(body.len() + 128);
    let mut has_line = false;
    let mut tokens: Vec<CustomBlockToken> = Vec::new();
    let mut open_fence: Option<(u8, usize)> = None;
    let mut container_stack: Vec<ContainerKind> = Vec::new();

    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let (prefix, rest) = split_container_prefix(line);

        if let Some((marker, min_len)) = open_fence {
            push_line(&mut out, &mut has_line, line);
            if is_fence_close(rest, marker, min_len) {
                open_fence = None;
            }
            i += 1;
            continue;
        }

        if let Some((marker, len)) = detect_fence_open(rest) {
            open_fence = Some((marker, len));
            push_line(&mut out, &mut has_line, line);
            i += 1;
            continue;
        }

        // Display math block: $$ formula $$ or multi-line $$ ... $$.
        let trimmed_left = rest.trim_start_matches(' ');
        let indent = rest.len() - trimmed_left.len();
        if indent <= 3 && trimmed_left.starts_with("$$") {
            let after_open = trimmed_left[2..].trim();
            if !after_open.is_empty() && after_open.ends_with("$$") && after_open.len() >= 2 {
                let inner = after_open[..after_open.len() - 2].trim().to_string();
                push_sentinel(
                    &mut out,
                    &mut has_line,
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "M",
                    CustomBlockToken::MathBlock { latex: inner },
                );
                // Blank line ensures an immediately following paragraph is never
                // swallowed into the CommonMark type-2 HTML comment block.
                push_line(&mut out, &mut has_line, prefix.trim_end());
                i += 1;
                continue;
            }
            if after_open.is_empty() {
                let mut body_lines: Vec<&str> = Vec::new();
                i += 1;
                while i < lines.len() {
                    let (_m_prefix, m_rest) = split_container_prefix(lines[i]);
                    if m_rest.trim() == "$$" {
                        i += 1;
                        break;
                    }
                    body_lines.push(m_rest);
                    i += 1;
                }
                let latex = body_lines
                    .join("\n")
                    .trim_end_matches(['\r', '\n'])
                    .to_string();
                push_sentinel(
                    &mut out,
                    &mut has_line,
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "M",
                    CustomBlockToken::MathBlock { latex },
                );
                push_line(&mut out, &mut has_line, prefix.trim_end());
                continue;
            }
        }

        if rest.trim_start().starts_with(":::") {
            // :::columns{...}
            if let Some(caps) = columns_open_re().captures(rest) {
                let gap = caps
                    .get(1)
                    .map(|m| parse_directive_int_attrs(m.as_str()))
                    .and_then(|attrs| attrs.get("gap").copied())
                    .filter(|&g| (0..=64).contains(&g));
                container_stack.push(ContainerKind::Columns);
                push_sentinel(
                    &mut out,
                    &mut has_line,
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "CO",
                    CustomBlockToken::ColumnsOpen { gap },
                );
                push_line(&mut out, &mut has_line, prefix.trim_end());
                i += 1;
                continue;
            }

            // :::column{...}
            if let Some(caps) = column_open_re().captures(rest) {
                let width = caps
                    .get(1)
                    .map(|m| parse_directive_int_attrs(m.as_str()))
                    .and_then(|attrs| attrs.get("width").copied())
                    .filter(|&w| (10..=90).contains(&w));
                container_stack.push(ContainerKind::Column);
                push_sentinel(
                    &mut out,
                    &mut has_line,
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "LO",
                    CustomBlockToken::ColumnOpen { width },
                );
                push_line(&mut out, &mut has_line, prefix.trim_end());
                i += 1;
                continue;
            }

            // ::: closing matching columns/column container.
            if rest.trim() == ":::"
                && let Some(kind) = container_stack.pop()
            {
                match kind {
                    ContainerKind::Columns => push_sentinel(
                        &mut out,
                        &mut has_line,
                        &mut tokens,
                        &sentinel_prefix,
                        prefix,
                        "CC",
                        CustomBlockToken::ColumnsClose,
                    ),
                    ContainerKind::Column => push_sentinel(
                        &mut out,
                        &mut has_line,
                        &mut tokens,
                        &sentinel_prefix,
                        prefix,
                        "LC",
                        CustomBlockToken::ColumnClose,
                    ),
                }
                push_line(&mut out, &mut has_line, prefix.trim_end());
                i += 1;
                continue;
            }
        }

        push_line(&mut out, &mut has_line, line);
        i += 1;
    }

    // Close any unclosed directive containers at EOF so the event stream stays balanced.
    while let Some(kind) = container_stack.pop() {
        push_line(&mut out, &mut has_line, "");
        match kind {
            ContainerKind::Columns => push_sentinel(
                &mut out,
                &mut has_line,
                &mut tokens,
                &sentinel_prefix,
                "",
                "CC",
                CustomBlockToken::ColumnsClose,
            ),
            ContainerKind::Column => push_sentinel(
                &mut out,
                &mut has_line,
                &mut tokens,
                &sentinel_prefix,
                "",
                "LC",
                CustomBlockToken::ColumnClose,
            ),
        }
    }

    PreprocessedMarkdown {
        sentinel_prefix,
        text: Cow::Owned(out),
        tokens,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_edge_cases() {
        let plain = "# Heading\n\nBody";
        let (title, rest, found) = extract_yaml_frontmatter(plain);
        assert!(!found);
        assert_eq!(title, "");
        assert_eq!(rest, plain);

        let dash_closed = "---\ntitle: Spec Doc\nauthor: test\n---\n\n# Body\n";
        let (title, rest, found) = extract_yaml_frontmatter(dash_closed);
        assert!(found);
        assert_eq!(title, "Spec Doc");
        assert_eq!(rest, "# Body\n");

        let dots_closed_eof = "---\ntitle: Dots\n...";
        let (title, rest, found) = extract_yaml_frontmatter(dots_closed_eof);
        assert!(found);
        assert_eq!(title, "Dots");
        assert_eq!(rest, "");

        let empty_fm = "---\n---\n# Title\n";
        let (title, rest, found) = extract_yaml_frontmatter(empty_fm);
        assert!(!found);
        assert_eq!(title, "");
        assert_eq!(rest, empty_fm);

        let invalid_yaml = "---\n: [\n---\n# Title\n";
        let (title, rest, found) = extract_yaml_frontmatter(invalid_yaml);
        assert!(!found);
        assert_eq!(title, "");
        assert_eq!(rest, invalid_yaml);
    }

    #[test]
    fn newline_and_preprocess_fast_paths() {
        let lf = "# Hello\n\nWorld";
        assert!(matches!(normalize_markdown_newlines(lf), Cow::Borrowed(_)));
        assert!(matches!(preprocess_custom_blocks(lf).text, Cow::Borrowed(_)));

        let crlf = "\u{feff}a\r\nb\rc\nd";
        assert_eq!(normalize_markdown_newlines(crlf), "a\nb\nc\nd");
    }
}
