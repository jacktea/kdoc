//! Notion Markdown preprocessor reusing `kdoc_markdown::parse_markdown`
//! mirroring `transfer/notion/parse.go`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use kdoc_markdown::{ParseOptions as MdParseOptions, parse_markdown as md_parse_markdown};
use kdoc_transfer::{
    BlockIdAllocator, clamp_title, inherit_block_ids, normalize_kdoc_arrays,
    normalize_kdoc_nesting, posix_path_base, posix_path_ext, sha256_hex, validate_kdoc_body,
};
use regex::Regex;
use serde_json::{Map, Value, json};

use super::{NotionError, ParseOptions, ParsedDocument};

/// Strips a trailing Notion 32-hex page ID (`Page Name <32hex>`) or recognizes
/// a standalone 32-hex ID. Returns `(clean_name, lowercase_id)`.
pub fn strip_notion_id(raw: &str) -> (String, String) {
    static TAIL_RE: OnceLock<Regex> = OnceLock::new();
    static FULL_RE: OnceLock<Regex> = OnceLock::new();
    let tail_re =
        TAIL_RE.get_or_init(|| Regex::new(r"(?i)^(.*?)\s+([0-9a-f]{32})$").expect("valid regex"));
    let full_re =
        FULL_RE.get_or_init(|| Regex::new(r"(?i)^([0-9a-f]{32})$").expect("valid regex"));

    let trimmed = raw.trim();
    if let Some(caps) = full_re.captures(trimmed) {
        let id = caps[1].to_ascii_lowercase();
        return (id.clone(), id);
    }
    if let Some(caps) = tail_re.captures(trimmed) {
        let stem = caps[1].trim().to_string();
        let id = caps[2].to_ascii_lowercase();
        if !stem.is_empty() {
            return (stem, id);
        }
        return (id.clone(), id);
    }
    (trimmed.to_string(), String::new())
}

struct DetailsRepl {
    summary: String,
    body: String,
}

struct MarkRepl {
    inner_text: String,
    mark_type: &'static str,
}

/// Parses a single Notion-exported Markdown page into a validated KDoc V1 document.
pub fn parse_markdown(
    raw: &[u8],
    opts: &ParseOptions<'_>,
) -> Result<ParsedDocument, NotionError> {
    let text = std::str::from_utf8(raw).map_err(|_| NotionError::InvalidUtf8)?;
    let normalized = text
        .strip_prefix('\u{FEFF}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let (after_header, heading_page_id, properties) =
        extract_notion_header_and_properties(&normalized);

    // 1. Mask fenced code blocks so sample HTML/tags inside code stay literal.
    let (masked_fences, fences) = mask_fenced_code_blocks(&after_header);

    // 2. Extract <details><summary>...</summary>...</details> into placeholder tokens.
    let (after_details, mut details_map) = extract_details_blocks(&masked_fences);

    // 3. Rewrite <aside>...</aside> to GFM Alert blockquotes for kdoc-markdown.
    let after_asides = rewrite_asides(&after_details);

    // 4. Mask inline code spans.
    let (masked_inline, inline_codes) = mask_inline_code_spans(&after_asides);

    // 5. Rewrite inline HTML marks (sub, sup, u, mark) to placeholder tokens.
    let (after_marks, marks_map) = extract_inline_html_marks(&masked_inline);

    // 6. Restore inline code spans and fenced blocks (including inside details bodies).
    let restored_inline = restore_tokens(&after_marks, &inline_codes);
    let restored_src = restore_tokens(&restored_inline, &fences);
    for det in details_map.values_mut() {
        det.body = restore_tokens(&det.body, &fences);
    }

    // 7. Delegate core Markdown parsing to kdoc-markdown.
    let md_parsed = md_parse_markdown(
        restored_src.as_bytes(),
        &MdParseOptions {
            file_name: opts.file_name.clone(),
            entry_path: opts.entry_path.clone(),
            defer_links: opts.defer_links,
            resolve_local_image: opts.resolve_local_image,
            resolve_local_drawing: None,
            resolve_local_image_meta: None,
        },
    )
    .map_err(|e| NotionError::InvalidInput(e.to_string()))?;

    let mut body = md_parsed.document;
    let mut used_ids = HashSet::new();
    collect_ids(&body, &mut used_ids);
    let mut alloc = BlockIdAllocator::with_used(used_ids);

    // 8. Expand <details> placeholder paragraphs and inline mark tokens.
    if !details_map.is_empty() {
        expand_details_in_body(&mut body, &details_map, &mut alloc);
    }
    if !marks_map.is_empty() {
        expand_inline_marks_in_body(&mut body, &marks_map);
    }

    let _ = normalize_kdoc_nesting(&mut body, &mut alloc);
    normalize_kdoc_arrays(&mut body);
    if let Some(prev) = opts.previous_body {
        body = inherit_block_ids(prev, &body);
    }
    if !opts.defer_links {
        validate_kdoc_body(&body).map_err(|e| NotionError::InvalidInput(e.to_string()))?;
    }

    let fname_norm = opts.file_name.replace('\\', "/");
    let base = posix_path_base(&fname_norm);
    let ext = posix_path_ext(base);
    let raw_stem = base.strip_suffix(ext).unwrap_or(base);
    let (clean_file_stem, file_page_id) = strip_notion_id(raw_stem);

    let notion_page_id = if !heading_page_id.is_empty() {
        heading_page_id
    } else {
        file_page_id
    };
    let explicit_title = md_parsed.explicit_title.clone();
    let suggested_title = if !explicit_title.is_empty() {
        let (clean, _) = strip_notion_id(&explicit_title);
        clamp_title(&clean, "Untitled Document")
    } else {
        clamp_title(&clean_file_stem, "Untitled Document")
    };

    Ok(ParsedDocument {
        suggested_title,
        explicit_title,
        notion_page_id,
        properties,
        body,
        images: md_parsed.images,
        image_bytes: md_parsed.image_bytes,
        warnings: md_parsed.warnings,
        link_stats: md_parsed.link_stats,
        heading_slug_to_block: md_parsed.heading_slug_to_block,
        source_sha256: sha256_hex(raw),
        byte_size: raw.len(),
    })
}

fn extract_notion_header_and_properties(src: &str) -> (String, String, HashMap<String, String>) {
    static PROP_RE: OnceLock<Regex> = OnceLock::new();
    let prop_re = PROP_RE.get_or_init(|| {
        Regex::new(r"^([A-Za-z0-9_\p{Han}][^:\n]{0,40}):\s+(.+)$").expect("valid prop regex")
    });

    let lines: Vec<&str> = src.split('\n').collect();
    if lines.is_empty() {
        return (String::new(), String::new(), HashMap::new());
    }
    let first_trimmed = lines[0].trim();
    if !first_trimmed.starts_with("# ") {
        return (src.to_string(), String::new(), HashMap::new());
    }
    let (clean_title, page_id) = strip_notion_id(&first_trimmed[2..]);
    let new_h1 = format!("# {clean_title}");

    let mut idx = 1usize;
    while idx < lines.len() && lines[idx].trim().is_empty() {
        idx += 1;
    }
    let mut props = HashMap::new();
    while idx < lines.len() {
        let line = lines[idx].trim();
        if line.is_empty() {
            break;
        }
        let Some(caps) = prop_re.captures(line) else {
            break;
        };
        let key = caps[1].trim();
        if key.to_ascii_lowercase().starts_with("http")
            || key.contains('[')
            || key.contains('`')
        {
            break;
        }
        props.insert(key.to_string(), caps[2].trim().to_string());
        idx += 1;
    }

    if props.is_empty() {
        let mut out = Vec::with_capacity(lines.len());
        out.push(new_h1);
        for &l in &lines[1..] {
            out.push(l.to_string());
        }
        return (out.join("\n"), page_id, props);
    }

    let mut out = Vec::new();
    out.push(new_h1);
    out.push(String::new());
    for &l in &lines[idx..] {
        out.push(l.to_string());
    }
    (out.join("\n"), page_id, props)
}

fn mask_fenced_code_blocks(src: &str) -> (String, Vec<(String, String)>) {
    let mut out_lines = Vec::new();
    let mut fences = Vec::new();
    let lines: Vec<&str> = src.split('\n').collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if let Some((fence_ch, fence_len)) = detect_fence(trimmed) {
            let start = i;
            i += 1;
            while i < lines.len() {
                let ct = lines[i].trim_start();
                if let Some((c2, l2)) = detect_fence(ct)
                    && c2 == fence_ch
                    && l2 >= fence_len
                    && ct[l2..].trim().is_empty()
                {
                    i += 1;
                    break;
                }
                i += 1;
            }
            let block = lines[start..i].join("\n");
            let tok = format!("\x00NOTIONFENCE{}\x00", fences.len());
            fences.push((tok.clone(), block));
            out_lines.push(tok);
        } else {
            out_lines.push(line.to_string());
            i += 1;
        }
    }
    (out_lines.join("\n"), fences)
}

fn detect_fence(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    (count >= 3).then_some((first, count))
}

fn extract_details_blocks(src: &str) -> (String, HashMap<String, DetailsRepl>) {
    static DET_RE: OnceLock<Regex> = OnceLock::new();
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let det_re = DET_RE.get_or_init(|| {
        Regex::new(r"(?is)<details\b[^>]*>\s*<summary\b[^>]*>(.*?)</summary>(.*?)</details>")
            .expect("valid details regex")
    });
    let tag_re = TAG_RE.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid tag regex"));

    let mut map = HashMap::new();
    let mut seq = 0usize;
    let out = det_re
        .replace_all(src, |caps: &regex::Captures<'_>| {
            let raw_sum = &caps[1];
            let body = caps[2].trim().to_string();
            let summary = tag_re.replace_all(raw_sum, "").trim().to_string();
            let tok = format!("NOTIONDETAILSBLOCK{seq}TOKEN");
            seq += 1;
            map.insert(tok.clone(), DetailsRepl { summary, body });
            format!("\n\n{tok}\n\n")
        })
        .into_owned();
    (out, map)
}

fn rewrite_asides(src: &str) -> String {
    static ASIDE_RE: OnceLock<Regex> = OnceLock::new();
    let re = ASIDE_RE
        .get_or_init(|| Regex::new(r"(?is)<aside\b[^>]*>(.*?)</aside>").expect("valid aside regex"));

    re.replace_all(src, |caps: &regex::Captures<'_>| {
        let inner = caps[1].trim();
        let (alert, rest) = if let Some(s) = inner.strip_prefix("💡") {
            ("TIP", s.trim())
        } else if let Some(s) = inner.strip_prefix("⚠️") {
            ("WARNING", s.trim())
        } else if let Some(s) = inner.strip_prefix('⚠') {
            ("WARNING", s.trim())
        } else if let Some(s) = inner.strip_prefix("🚨") {
            ("CAUTION", s.trim())
        } else if let Some(s) = inner.strip_prefix('❗') {
            ("CAUTION", s.trim())
        } else if let Some(s) = inner.strip_prefix("🛑") {
            ("CAUTION", s.trim())
        } else if let Some(s) = inner.strip_prefix("ℹ️") {
            ("NOTE", s.trim())
        } else if let Some(s) = inner.strip_prefix('ℹ') {
            ("NOTE", s.trim())
        } else {
            ("NOTE", inner)
        };
        let mut quoted = format!("> [!{alert}]");
        for line in rest.lines() {
            quoted.push('\n');
            quoted.push_str("> ");
            quoted.push_str(line);
        }
        format!("\n\n{quoted}\n\n")
    })
    .into_owned()
}

fn mask_inline_code_spans(src: &str) -> (String, Vec<(String, String)>) {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut codes = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut ticks = 0usize;
            while i + ticks < bytes.len() && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            let start = i;
            let mut j = i + ticks;
            let mut found_end = None;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    let mut c = 0usize;
                    while j + c < bytes.len() && bytes[j + c] == b'`' {
                        c += 1;
                    }
                    if c == ticks {
                        found_end = Some(j + c);
                        break;
                    }
                    j += c;
                } else {
                    j += 1;
                }
            }
            if let Some(end) = found_end {
                let tok = format!("\x00NOTIONCODE{}\x00", codes.len());
                codes.push((tok.clone(), src[start..end].to_string()));
                out.push_str(&tok);
                i = end;
                continue;
            }
        }
        let ch = src[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    (out, codes)
}

fn extract_inline_html_marks(src: &str) -> (String, HashMap<String, MarkRepl>) {
    let mut cur = src.to_string();
    let mut map = HashMap::new();
    let mut seq = 0usize;
    let specs: &[(&str, &str, &'static str)] = &[
        (r"(?is)<sub\b[^>]*>(.*?)</sub>", "sub", "sub"),
        (r"(?is)<sup\b[^>]*>(.*?)</sup>", "sup", "sup"),
        (r"(?is)<u\b[^>]*>(.*?)</u>", "u", "underline"),
        (r"(?is)<mark\b[^>]*>(.*?)</mark>", "mark", "highlight"),
    ];
    for &(pat, _tag, mark_type) in specs {
        let re = Regex::new(pat).expect("valid inline mark regex");
        cur = re
            .replace_all(&cur, |caps: &regex::Captures<'_>| {
                let inner = &caps[1];
                if inner.trim().is_empty() {
                    return String::new();
                }
                let tok = format!("NOTIONMARK{seq}TOKEN");
                seq += 1;
                map.insert(
                    tok.clone(),
                    MarkRepl {
                        inner_text: inner.to_string(),
                        mark_type,
                    },
                );
                tok
            })
            .into_owned();
    }
    (cur, map)
}

fn restore_tokens(src: &str, tokens: &[(String, String)]) -> String {
    let mut out = src.to_string();
    for (tok, orig) in tokens {
        out = out.replace(tok, orig);
    }
    out
}

fn collect_ids(val: &Value, used: &mut HashSet<String>) {
    match val {
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str)
                && !id.is_empty()
            {
                used.insert(id.to_string());
            }
            if let Some(ch) = map.get("content") {
                collect_ids(ch, used);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_ids(item, used);
            }
        }
        _ => {}
    }
}

fn rekey_block_ids(val: &mut Value, alloc: &mut BlockIdAllocator) {
    match val {
        Value::Object(map) => {
            if map.get("id").and_then(Value::as_str).is_some() {
                map.insert("id".to_string(), Value::String(alloc.next_block_id()));
            }
            if let Some(ch) = map.get_mut("content") {
                rekey_block_ids(ch, alloc);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                rekey_block_ids(item, alloc);
            }
        }
        _ => {}
    }
}

fn expand_details_in_body(
    val: &mut Value,
    details_map: &HashMap<String, DetailsRepl>,
    alloc: &mut BlockIdAllocator,
) {
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    if obj.get("type").and_then(Value::as_str) == Some("codeBlock") {
        return;
    }
    let Some(content) = obj.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    for node in content.iter_mut() {
        let token_opt = if node.get("type").and_then(Value::as_str) == Some("paragraph") {
            node.get("content")
                .and_then(Value::as_array)
                .and_then(|arr| (arr.len() == 1).then(|| arr[0].get("text").and_then(Value::as_str)))
                .flatten()
                .map(str::trim)
                .filter(|t| details_map.contains_key(*t))
                .map(str::to_string)
        } else {
            None
        };
        if let Some(tok) = token_opt {
            let det = &details_map[&tok];
            let mut inner_blocks = if det.body.trim().is_empty() {
                vec![json!({
                    "type": "paragraph",
                    "id": alloc.next_block_id(),
                    "content": []
                })]
            } else if let Ok(parsed) =
                md_parse_markdown(det.body.as_bytes(), &MdParseOptions::default())
            {
                let mut doc = parsed.document;
                rekey_block_ids(&mut doc, alloc);
                doc.get("content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            } else {
                vec![]
            };
            if inner_blocks.is_empty() {
                inner_blocks.push(json!({
                    "type": "paragraph",
                    "id": alloc.next_block_id(),
                    "content": []
                }));
            }
            let summary = if det.summary.trim().is_empty() {
                "Details".to_string()
            } else {
                det.summary.trim().to_string()
            };
            *node = json!({
                "type": "details",
                "id": alloc.next_block_id(),
                "attrs": { "summary": summary },
                "content": inner_blocks
            });
        } else {
            expand_details_in_body(node, details_map, alloc);
        }
    }
}

fn expand_inline_marks_in_body(val: &mut Value, marks_map: &HashMap<String, MarkRepl>) {
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    if obj.get("type").and_then(Value::as_str) == Some("codeBlock") {
        return;
    }
    let Some(content) = obj.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    let has_text = content
        .iter()
        .any(|c| c.get("type").and_then(Value::as_str) == Some("text"));
    if !has_text {
        for child in content.iter_mut() {
            expand_inline_marks_in_body(child, marks_map);
        }
        return;
    }

    let max_passes = marks_map.len() + 1;
    let mut cur = std::mem::take(content);
    for _ in 0..max_passes {
        let mut changed = false;
        let mut next_nodes = Vec::with_capacity(cur.len());
        for node in cur {
            if node.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = node.get("text").and_then(Value::as_str)
                && text.contains("NOTIONMARK")
                && let Some((tok, repl)) = marks_map
                    .iter()
                    .find(|(k, _)| text.contains(k.as_str()))
            {
                changed = true;
                let base_marks = node
                    .get("marks")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut parts = text.splitn(2, tok.as_str());
                let before = parts.next().unwrap_or("");
                let after = parts.next().unwrap_or("");
                if !before.is_empty() {
                    next_nodes.push(make_text_with_marks(before, &base_marks));
                }
                let mut merged_marks = base_marks.clone();
                if !merged_marks
                    .iter()
                    .any(|m| m.get("type").and_then(Value::as_str) == Some(repl.mark_type))
                {
                    merged_marks.push(json!({ "type": repl.mark_type }));
                }
                next_nodes.push(make_text_with_marks(&repl.inner_text, &merged_marks));
                if !after.is_empty() {
                    next_nodes.push(make_text_with_marks(after, &base_marks));
                }
                continue;
            }
            next_nodes.push(node);
        }
        cur = next_nodes;
        if !changed {
            break;
        }
    }
    *content = cur;
}

fn make_text_with_marks(text: &str, marks: &[Value]) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_string(), Value::String("text".to_string()));
    obj.insert("text".to_string(), Value::String(text.to_string()));
    if !marks.is_empty() {
        obj.insert("marks".to_string(), Value::Array(marks.to_vec()));
    }
    Value::Object(obj)
}
