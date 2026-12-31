//! Line-ending normalization, YAML frontmatter extraction, and custom block
//! preprocessing for `$$...$$` display math and `:::columns`/`:::column` containers.

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;
use yaml_rust2::{Yaml, YamlLoader};

pub fn normalize_markdown_newlines(raw: &str) -> String {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    stripped.replace("\r\n", "\n").replace('\r', "\n")
}

/// Extracts optional YAML frontmatter mirroring `transfer/markdown/parse.go`.
pub fn extract_yaml_frontmatter(src: &str) -> (String, String, bool) {
    if !src.starts_with("---\n") {
        return (String::new(), src.to_string(), false);
    }
    let lines: Vec<&str> = src.split('\n').collect();
    let mut end_idx: Option<usize> = None;
    for (i, line) in lines.iter().enumerate().skip(1) {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            end_idx = Some(i);
            break;
        }
    }
    let Some(end_idx) = end_idx.filter(|&idx| idx > 1) else {
        return (String::new(), src.to_string(), false);
    };
    let fm_raw = lines[1..end_idx].join("\n");
    let Ok(docs) = YamlLoader::load_from_str(&fm_raw) else {
        return (String::new(), src.to_string(), false);
    };
    let Some(Yaml::Hash(map)) = docs.first() else {
        return (String::new(), src.to_string(), false);
    };
    if map.is_empty() {
        return (String::new(), src.to_string(), false);
    }
    let title = map
        .get(&Yaml::String("title".to_string()))
        .and_then(Yaml::as_str)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let rest = lines[end_idx + 1..].join("\n");
    let rest = rest.trim_start_matches('\n').to_string();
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
pub struct PreprocessedMarkdown {
    pub sentinel_prefix: String,
    pub text: String,
    pub tokens: Vec<CustomBlockToken>,
}

impl PreprocessedMarkdown {
    pub fn parse_sentinel(&self, raw: &str) -> Option<&CustomBlockToken> {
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

fn push_sentinel(
    out: &mut Vec<String>,
    tokens: &mut Vec<CustomBlockToken>,
    sentinel_prefix: &str,
    prefix: &str,
    tag: &str,
    token: CustomBlockToken,
) {
    let idx = tokens.len();
    tokens.push(token);
    out.push(format!("{prefix}<!--{sentinel_prefix}{tag}:{idx}-->"));
}

/// Replaces `$$...$$` display math blocks and `:::columns`/`:::column`/`:::`
/// container directives with collision-free HTML comment sentinels so
/// `pulldown-cmark` preserves exact CommonMark nesting around them.
pub fn preprocess_custom_blocks(body: &str) -> PreprocessedMarkdown {
    let sentinel_prefix = unique_sentinel_prefix(body);
    let lines: Vec<&str> = body.split('\n').collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut tokens: Vec<CustomBlockToken> = Vec::new();
    let mut open_fence: Option<(u8, usize)> = None;
    let mut container_stack: Vec<ContainerKind> = Vec::new();

    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let (prefix, rest) = split_container_prefix(line);

        if let Some((marker, min_len)) = open_fence {
            out.push(line.to_string());
            if is_fence_close(rest, marker, min_len) {
                open_fence = None;
            }
            i += 1;
            continue;
        }

        if let Some((marker, len)) = detect_fence_open(rest) {
            open_fence = Some((marker, len));
            out.push(line.to_string());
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
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "M",
                    CustomBlockToken::MathBlock { latex: inner },
                );
                // Blank line ensures an immediately following paragraph is never
                // swallowed into the CommonMark type-2 HTML comment block.
                out.push(prefix.trim_end().to_string());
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
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "M",
                    CustomBlockToken::MathBlock { latex },
                );
                out.push(prefix.trim_end().to_string());
                continue;
            }
        }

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
                &mut tokens,
                &sentinel_prefix,
                prefix,
                "CO",
                CustomBlockToken::ColumnsOpen { gap },
            );
            out.push(prefix.trim_end().to_string());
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
                &mut tokens,
                &sentinel_prefix,
                prefix,
                "LO",
                CustomBlockToken::ColumnOpen { width },
            );
            out.push(prefix.trim_end().to_string());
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
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "CC",
                    CustomBlockToken::ColumnsClose,
                ),
                ContainerKind::Column => push_sentinel(
                    &mut out,
                    &mut tokens,
                    &sentinel_prefix,
                    prefix,
                    "LC",
                    CustomBlockToken::ColumnClose,
                ),
            }
            out.push(prefix.trim_end().to_string());
            i += 1;
            continue;
        }

        out.push(line.to_string());
        i += 1;
    }

    // Close any unclosed directive containers at EOF so the event stream stays balanced.
    while let Some(kind) = container_stack.pop() {
        out.push(String::new());
        match kind {
            ContainerKind::Columns => push_sentinel(
                &mut out,
                &mut tokens,
                &sentinel_prefix,
                "",
                "CC",
                CustomBlockToken::ColumnsClose,
            ),
            ContainerKind::Column => push_sentinel(
                &mut out,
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
        text: out.join("\n"),
        tokens,
    }
}
