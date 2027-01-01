//! Tolerant Confluence Storage Format XML fragment parser built on
//! `quick-xml` 0.41 + `html-escape` 0.2. Rejects `DOCTYPE`/`ENTITY`,
//! enforces size/depth/token limits, auto-closes the 12 HTML void elements
//! (deliberately excluding `link` so `<ac:link>` stays a container), and
//! decodes entities strictly once.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use html_escape::decode_html_entities;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use regex::Regex;

use super::ConfluenceError;

#[derive(Debug, Clone)]
pub(crate) enum CNode {
    Elem(CElem),
    Text(String),
}

#[derive(Debug, Clone)]
pub(crate) struct CElem {
    pub(crate) name: String,
    pub(crate) attrs: BTreeMap<String, String>,
    pub(crate) children: Vec<CNode>,
}

impl CElem {
    pub(crate) fn attr(&self, key: &str) -> &str {
        self.attrs.get(key).map(String::as_str).unwrap_or("")
    }

    pub(crate) fn child(&self, name: &str) -> Option<&CElem> {
        self.children.iter().find_map(|c| match c {
            CNode::Elem(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CElem> {
        self.children.iter().filter_map(move |c| match c {
            CNode::Elem(e) if e.name == name => Some(e),
            _ => None,
        })
    }

    pub(crate) fn plain_text(&self) -> String {
        let mut out = String::new();
        for c in &self.children {
            match c {
                CNode::Text(t) => out.push_str(t),
                CNode::Elem(e) => out.push_str(&e.plain_text()),
            }
        }
        out
    }
}

fn doctype_or_entity_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<!\s*(?:doctype|entity)\b").expect("valid regex"))
}

fn is_auto_close_html(name: &str) -> bool {
    matches!(
        name,
        "basefont"
            | "br"
            | "area"
            | "img"
            | "param"
            | "hr"
            | "input"
            | "col"
            | "frame"
            | "isindex"
            | "base"
            | "meta"
    )
}

fn normalize_qname(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    let lower = s.to_ascii_lowercase();
    if let Some((prefix, local)) = lower.split_once(':') {
        match prefix {
            "ac" | "http://atlassian.com/content" => format!("ac:{local}"),
            "ri" | "http://atlassian.com/resource/identifier" => format!("ri:{local}"),
            other => format!("{other}:{local}"),
        }
    } else {
        lower
    }
}

pub(crate) fn parse_fragment_xml(
    raw: &[u8],
    max_bytes: usize,
    max_depth: usize,
    max_tokens: usize,
) -> Result<CElem, ConfluenceError> {
    if raw.len() > max_bytes {
        return Err(ConfluenceError::InvalidInput(format!(
            "input size {} exceeds limit {max_bytes}",
            raw.len()
        )));
    }
    let text = std::str::from_utf8(raw)
        .map_err(|_| ConfluenceError::InvalidInput("input must be valid UTF-8".to_string()))?;
    let body = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    if doctype_or_entity_re().is_match(body) {
        return Err(ConfluenceError::InvalidInput(
            "DOCTYPE and ENTITY declarations are forbidden".to_string(),
        ));
    }

    let wrapped = format!(
        r#"<root xmlns:ac="http://atlassian.com/content" xmlns:ri="http://atlassian.com/resource/identifier">{body}</root>"#
    );
    let mut reader = Reader::from_str(&wrapped);
    reader.config_mut().check_end_names = false;
    reader.config_mut().expand_empty_elements = false;
    reader.config_mut().trim_text(false);

    let mut stack: Vec<CElem> = Vec::new();
    let mut tokens = 0usize;
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| ConfluenceError::InvalidInput(format!("XML parse error: {e}")))?;
        if matches!(ev, Event::Eof) {
            break;
        }
        tokens += 1;
        if tokens > max_tokens {
            return Err(ConfluenceError::InvalidInput(format!(
                "XML token count exceeds limit {max_tokens}"
            )));
        }
        match ev {
            Event::DocType(_) => {
                return Err(ConfluenceError::InvalidInput(
                    "DOCTYPE declarations are forbidden".to_string(),
                ));
            }
            Event::Start(e) => {
                if stack.len() > max_depth {
                    return Err(ConfluenceError::InvalidInput(format!(
                        "XML nesting depth exceeds limit {max_depth}"
                    )));
                }
                let el = build_celem(&e)?;
                if is_auto_close_html(&el.name) {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(CNode::Elem(el));
                    }
                } else {
                    stack.push(el);
                }
            }
            Event::Empty(e) => {
                if stack.len() > max_depth {
                    return Err(ConfluenceError::InvalidInput(format!(
                        "XML nesting depth exceeds limit {max_depth}"
                    )));
                }
                let el = build_celem(&e)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(CNode::Elem(el));
                }
            }
            Event::End(e) => {
                let end_name = normalize_qname(e.name().as_ref());
                if let Some(pos) = stack[1..].iter().rposition(|f| f.name == end_name) {
                    let target_idx = pos + 1;
                    while stack.len() > target_idx {
                        let node = stack.pop().expect("non-empty");
                        if let Some(parent) = stack.last_mut() {
                            parent.children.push(CNode::Elem(node));
                        }
                    }
                }
            }
            Event::Text(t) => {
                if let Some(parent) = stack.last_mut() {
                    let s = t
                        .decode()
                        .map_err(|e| ConfluenceError::InvalidInput(format!("UTF-8 error: {e}")))?;
                    parent.children.push(CNode::Text(s.into_owned()));
                }
            }
            Event::CData(cd) => {
                if let Some(parent) = stack.last_mut() {
                    let s = cd
                        .decode()
                        .map_err(|e| ConfluenceError::InvalidInput(format!("UTF-8 error: {e}")))?;
                    parent.children.push(CNode::Text(s.into_owned()));
                }
            }
            Event::GeneralRef(gr) => {
                if let Some(parent) = stack.last_mut() {
                    if let Ok(Some(ch)) = gr.resolve_char_ref() {
                        parent.children.push(CNode::Text(ch.to_string()));
                    } else {
                        let name = gr.decode().unwrap_or_default();
                        let raw_ent = format!("&{name};");
                        let decoded = decode_html_entities(&raw_ent).into_owned();
                        parent.children.push(CNode::Text(decoded));
                    }
                }
            }
            _ => {}
        }
    }

    while stack.len() > 1 {
        let node = stack.pop().expect("non-empty");
        if let Some(parent) = stack.last_mut() {
            parent.children.push(CNode::Elem(node));
        }
    }
    stack
        .pop()
        .ok_or_else(|| ConfluenceError::InvalidInput("empty XML fragment".to_string()))
}

fn build_celem(e: &BytesStart<'_>) -> Result<CElem, ConfluenceError> {
    let name = normalize_qname(e.name().as_ref());
    let mut attrs = BTreeMap::new();
    for attr_res in e.attributes() {
        let attr = attr_res
            .map_err(|err| ConfluenceError::InvalidInput(format!("invalid attribute: {err}")))?;
        let key_bytes = attr.key.as_ref();
        if key_bytes == b"xmlns" || key_bytes.starts_with(b"xmlns:") {
            continue;
        }
        let k = normalize_qname(key_bytes);
        let raw_val = std::str::from_utf8(attr.value.as_ref())
            .map_err(|err| ConfluenceError::InvalidInput(format!("attr UTF-8 error: {err}")))?;
        let val = decode_html_entities(raw_val).into_owned();
        attrs.entry(k).or_insert(val);
    }
    Ok(CElem {
        name,
        attrs,
        children: Vec::new(),
    })
}
