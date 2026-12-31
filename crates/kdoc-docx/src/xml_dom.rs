//! Restricted namespace-aware lightweight XML DOM built on `quick-xml` 0.41.
//! Enforces a 256-level nesting cap and exact Go `styles_parse.go` attribute
//! resolution semantics (`attr` first-wins; `attr_ns` last-wins per namespace
//! with empty-value fallthrough), plus explicit `Event::GeneralRef` decoding.

use std::io;

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

pub const MAX_XML_TREE_DEPTH: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct XmlAttr {
    pub space: String,
    pub local: String,
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct XmlNode {
    pub space: String,
    pub local: String,
    pub attrs: Vec<XmlAttr>,
    pub text: String,
    pub children: Vec<XmlNode>,
}

impl XmlNode {
    /// Returns the first attribute matching `local` (even if empty).
    pub fn attr(&self, local: &str) -> &str {
        for a in &self.attrs {
            if a.local == local {
                return a.value.as_str();
            }
        }
        ""
    }

    /// Searches `spaces` in order; inside each non-empty namespace, scans
    /// attributes in reverse order (last-wins), falling through on empty value.
    /// Falls back to `self.attr(local)` if all namespace lookups miss.
    pub fn attr_ns(&self, local: &str, spaces: &[&str]) -> &str {
        for &sp in spaces {
            if sp.is_empty() {
                continue;
            }
            for a in self.attrs.iter().rev() {
                if a.space == sp && a.local == local {
                    if !a.value.is_empty() {
                        return a.value.as_str();
                    }
                    break;
                }
            }
        }
        self.attr(local)
    }

    pub fn child(&self, local: &str) -> Option<&XmlNode> {
        self.children.iter().find(|c| c.local == local)
    }

    pub fn children<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a XmlNode> {
        self.children.iter().filter(move |c| c.local == local)
    }
}

fn resolve_prefix(scopes: &[Vec<(String, String)>], prefix: &str) -> String {
    for scope in scopes.iter().rev() {
        for (p, uri) in scope.iter().rev() {
            if p == prefix {
                return uri.clone();
            }
        }
    }
    String::new()
}

fn split_qname(raw: &[u8]) -> (String, String) {
    let s = String::from_utf8_lossy(raw);
    if let Some((prefix, local)) = s.split_once(':') {
        (prefix.to_string(), local.to_string())
    } else {
        (String::new(), s.into_owned())
    }
}

fn resolve_general_ref(raw_ref: &quick_xml::events::BytesRef<'_>) -> String {
    if let Ok(Some(ch)) = raw_ref.resolve_char_ref() {
        return ch.to_string();
    }
    let name = raw_ref.decode().unwrap_or_default();
    match name.as_ref() {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        other => format!("&{other};"),
    }
}

/// Parses an XML byte slice into an `XmlNode` tree with `MAX_XML_TREE_DEPTH` enforcement.
pub fn parse_xml_tree(data: &[u8]) -> Result<Option<XmlNode>, io::Error> {
    let mut reader = Reader::from_reader(data);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = false;
    reader.config_mut().expand_empty_elements = false;

    let mut scopes: Vec<Vec<(String, String)>> = Vec::new();
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        match event {
            Event::Start(e) => {
                if stack.len() >= MAX_XML_TREE_DEPTH {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "XML nesting depth exceeds 256",
                    ));
                }
                let (node, scope) = build_node(&scopes, &e)?;
                scopes.push(scope);
                stack.push(node);
            }
            Event::Empty(e) => {
                if stack.len() >= MAX_XML_TREE_DEPTH {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "XML nesting depth exceeds 256",
                    ));
                }
                let (node, _scope) = build_node(&scopes, &e)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    root = Some(node);
                }
            }
            Event::End(_) => {
                scopes.pop();
                if let Some(node) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    } else {
                        root = Some(node);
                    }
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    let s = t
                        .decode()
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                    top.text.push_str(&s);
                }
            }
            Event::CData(cd) => {
                if let Some(top) = stack.last_mut() {
                    let s = cd
                        .decode()
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
                    top.text.push_str(&s);
                }
            }
            Event::GeneralRef(gr) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&resolve_general_ref(&gr));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    while let Some(node) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(node);
        } else {
            root = Some(node);
        }
    }
    Ok(root)
}

fn build_node(
    parent_scopes: &[Vec<(String, String)>],
    e: &quick_xml::events::BytesStart<'_>,
) -> Result<(XmlNode, Vec<(String, String)>), io::Error> {
    let mut local_scope: Vec<(String, String)> = Vec::new();
    let mut raw_attrs: Vec<(String, String, String)> = Vec::new();

    for attr_res in e.attributes() {
        let attr = attr_res
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
        let key_bytes = attr.key.as_ref();
        let value = attr
            .normalized_value(XmlVersion::Explicit1_0)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?
            .into_owned();
        if key_bytes == b"xmlns" {
            local_scope.push((String::new(), value));
            continue;
        }
        if let Some(prefix_bytes) = key_bytes.strip_prefix(b"xmlns:") {
            let prefix = String::from_utf8_lossy(prefix_bytes).into_owned();
            local_scope.push((prefix, value));
            continue;
        }
        let (prefix, local) = split_qname(key_bytes);
        raw_attrs.push((prefix, local, value));
    }

    let resolve = |prefix: &str| -> String {
        for (p, uri) in local_scope.iter().rev() {
            if p == prefix {
                return uri.clone();
            }
        }
        resolve_prefix(parent_scopes, prefix)
    };

    let (el_prefix, el_local) = split_qname(e.name().as_ref());
    let space = resolve(&el_prefix);
    let attrs = raw_attrs
        .into_iter()
        .map(|(prefix, local, value)| {
            // In XML namespaces, unprefixed attributes belong to no namespace.
            let attr_space = if prefix.is_empty() {
                String::new()
            } else {
                resolve(&prefix)
            };
            XmlAttr {
                space: attr_space,
                local,
                value,
            }
        })
        .collect();

    Ok((
        XmlNode {
            space,
            local: el_local,
            attrs,
            text: String::new(),
            children: Vec::new(),
        },
        local_scope,
    ))
}

/// Escapes XML text content (matches Go `xml.EscapeText`, including `\n`, `\r`, `\t`, `'`, `"`).
pub fn xml_escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            c => {
                let code = c as u32;
                if code == 0x09
                    || code == 0x0A
                    || code == 0x0D
                    || (0x20..=0xD7FF).contains(&code)
                    || (0xE000..=0xFFFD).contains(&code)
                    || (0x10000..=0x10FFFF).contains(&code)
                {
                    out.push(c);
                } else {
                    out.push('\u{FFFD}');
                }
            }
        }
    }
    out
}

/// Escapes XML attribute values (identical to `xml_escape_text`).
pub fn xml_escape_attr(s: &str) -> String {
    xml_escape_text(s)
}
