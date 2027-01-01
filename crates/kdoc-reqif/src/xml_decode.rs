//! Strict streaming OMG ReqIF 1.2 XML decoder built on `quick-xml` 0.41.
//! Rejects `DOCTYPE`/`ENTITY`, unknown entities, multiple roots, and
//! excessive size/depth/token counts, while capturing `REQ-IF-TOOL-EXTENSION`
//! and `ATTRIBUTE-VALUE-XHTML/THE-VALUE` verbatim by byte span.

use std::collections::HashMap;

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::ReqIFError;
use crate::model::{
    AttributeDefinition, AttributeValue, DatatypeDefinition, DatatypeKind, Document, EnumValue,
    RawXmlFragment, RelationGroup, SpecHierarchy, SpecObject, SpecRelation, SpecType, SpecTypeKind,
    Specification,
};

pub const DEFAULT_MAX_XML_BYTES: usize = 32 << 20;
pub const DEFAULT_MAX_XML_DEPTH: usize = 128;
pub const DEFAULT_MAX_XML_TOKENS: usize = 2_000_000;

/// Safety limits for ReqIF XML parsing.
#[derive(Debug, Clone, Copy, Default)]
pub struct DecodeOptions {
    pub max_xml_bytes: usize,
    pub max_xml_depth: usize,
    pub max_xml_tokens: usize,
}

impl DecodeOptions {
    pub fn with_defaults(self) -> Self {
        Self {
            max_xml_bytes: if self.max_xml_bytes == 0 {
                DEFAULT_MAX_XML_BYTES
            } else {
                self.max_xml_bytes
            },
            max_xml_depth: if self.max_xml_depth == 0 {
                DEFAULT_MAX_XML_DEPTH
            } else {
                self.max_xml_depth
            },
            max_xml_tokens: if self.max_xml_tokens == 0 {
                DEFAULT_MAX_XML_TOKENS
            } else {
                self.max_xml_tokens
            },
        }
    }
}

struct Frame {
    local: String,
    attrs: HashMap<String, String>,
    text: String,
    raw_capture: Option<usize>, // byte start offset after '>'
    children: Vec<Elem>,
}

struct Elem {
    local: String,
    attrs: HashMap<String, String>,
    text: String,
    raw_inner: String,
    children: Vec<Elem>,
}

impl Elem {
    fn attr(&self, name: &str) -> &str {
        self.attrs.get(name).map(String::as_str).unwrap_or("")
    }

    fn child(&self, local: &str) -> Option<&Elem> {
        self.children.iter().find(|c| c.local == local)
    }

    fn children<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a Elem> {
        self.children.iter().filter(move |c| c.local == local)
    }
}

/// Decodes OMG ReqIF 1.2 XML bytes into a structured `Document`.
pub fn decode_xml(data: &[u8], opts: DecodeOptions) -> Result<Document, ReqIFError> {
    let opts = opts.with_defaults();
    let body = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    if body.len() > opts.max_xml_bytes {
        return Err(ReqIFError::UnsafeXml(format!(
            "XML size {} exceeds limit {}",
            body.len(),
            opts.max_xml_bytes
        )));
    }
    if body.trim_ascii().is_empty() {
        return Err(ReqIFError::InvalidReqIF("empty XML input".to_string()));
    }

    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;
    reader.config_mut().expand_empty_elements = false;

    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Elem> = None;
    let mut tokens = 0usize;
    let mut buf = Vec::new();

    loop {
        let event_start = reader.buffer_position() as usize;
        buf.clear();
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| ReqIFError::InvalidReqIF(format!("XML parse error: {e}")))?;
        if matches!(event, Event::Eof) {
            break;
        }
        tokens += 1;
        if tokens > opts.max_xml_tokens {
            return Err(ReqIFError::UnsafeXml(format!(
                "XML token count exceeds limit {}",
                opts.max_xml_tokens
            )));
        }
        match event {
            Event::DocType(_) => {
                return Err(ReqIFError::UnsafeXml(
                    "DOCTYPE declarations are forbidden".to_string(),
                ));
            }
            Event::PI(pi) => {
                let s = String::from_utf8_lossy(pi.as_ref()).to_ascii_lowercase();
                if s.contains("<!doctype") || s.contains("<!entity") {
                    return Err(ReqIFError::UnsafeXml(
                        "DOCTYPE/ENTITY directive forbidden".to_string(),
                    ));
                }
            }
            Event::Start(e) => {
                if stack.len() >= opts.max_xml_depth {
                    return Err(ReqIFError::UnsafeXml(format!(
                        "XML nesting depth exceeds limit {}",
                        opts.max_xml_depth
                    )));
                }
                let local = local_name_of(e.name().as_ref());
                let attrs = collect_attrs(&e)?;
                let is_raw = should_capture_raw(&stack, &local);
                let after_start = reader.buffer_position() as usize;
                stack.push(Frame {
                    local,
                    attrs,
                    text: String::new(),
                    raw_capture: is_raw.then_some(after_start),
                    children: Vec::new(),
                });
            }
            Event::Empty(e) => {
                if stack.len() >= opts.max_xml_depth {
                    return Err(ReqIFError::UnsafeXml(format!(
                        "XML nesting depth exceeds limit {}",
                        opts.max_xml_depth
                    )));
                }
                let local = local_name_of(e.name().as_ref());
                let attrs = collect_attrs(&e)?;
                let elem = Elem {
                    local,
                    attrs,
                    text: String::new(),
                    raw_inner: String::new(),
                    children: Vec::new(),
                };
                if let Some(parent) = stack.last_mut() {
                    if parent.raw_capture.is_none() {
                        parent.children.push(elem);
                    }
                } else {
                    if root.is_some() {
                        return Err(ReqIFError::InvalidReqIF(
                            "multiple root elements in XML".to_string(),
                        ));
                    }
                    root = Some(elem);
                }
            }
            Event::End(e) => {
                let end_local = local_name_of(e.name().as_ref());
                let Some(frame) = stack.pop() else {
                    return Err(ReqIFError::InvalidReqIF(format!(
                        "unexpected closing tag </{end_local}>"
                    )));
                };
                if frame.local != end_local {
                    return Err(ReqIFError::InvalidReqIF(format!(
                        "mismatched closing tag: expected </{}>, got </{end_local}>",
                        frame.local
                    )));
                }
                let raw_inner = if let Some(start_pos) = frame.raw_capture {
                    let end_pos = event_start.min(body.len());
                    let sp = start_pos.min(end_pos);
                    std::str::from_utf8(&body[sp..end_pos])
                        .map_err(|err| {
                            ReqIFError::InvalidReqIF(format!("invalid UTF-8 in raw XML: {err}"))
                        })?
                        .to_string()
                } else {
                    String::new()
                };
                let elem = Elem {
                    local: frame.local,
                    attrs: frame.attrs,
                    text: frame.text,
                    raw_inner,
                    children: frame.children,
                };
                if let Some(parent) = stack.last_mut() {
                    if parent.raw_capture.is_none() {
                        parent.children.push(elem);
                    }
                } else {
                    if root.is_some() {
                        return Err(ReqIFError::InvalidReqIF(
                            "multiple root elements in XML".to_string(),
                        ));
                    }
                    root = Some(elem);
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut()
                    && top.raw_capture.is_none()
                {
                    let s = t
                        .decode()
                        .map_err(|e| ReqIFError::InvalidReqIF(format!("invalid UTF-8: {e}")))?;
                    top.text.push_str(&s);
                }
            }
            Event::CData(cd) => {
                if let Some(top) = stack.last_mut()
                    && top.raw_capture.is_none()
                {
                    let s = cd
                        .decode()
                        .map_err(|e| ReqIFError::InvalidReqIF(format!("invalid UTF-8: {e}")))?;
                    top.text.push_str(&s);
                }
            }
            Event::GeneralRef(gr) => {
                let resolved = resolve_strict_general_ref(&gr)?;
                if let Some(top) = stack.last_mut()
                    && top.raw_capture.is_none()
                {
                    top.text.push_str(&resolved);
                }
            }
            Event::Decl(_) | Event::Comment(_) | Event::Eof => {}
        }
    }

    if !stack.is_empty() {
        return Err(ReqIFError::InvalidReqIF(
            "unclosed XML elements at EOF".to_string(),
        ));
    }
    let Some(root_elem) = root else {
        return Err(ReqIFError::InvalidReqIF("missing root element".to_string()));
    };
    if root_elem.local != "REQ-IF" {
        return Err(ReqIFError::InvalidReqIF(format!(
            "root element must be REQ-IF, got {:?}",
            root_elem.local
        )));
    }

    build_document(&root_elem)
}

fn should_capture_raw(stack: &[Frame], local: &str) -> bool {
    if stack.iter().any(|f| f.raw_capture.is_some()) {
        return false;
    }
    let Some(parent) = stack.last() else {
        return false;
    };
    (local == "REQ-IF-TOOL-EXTENSION" && parent.local == "TOOL-EXTENSIONS")
        || (local == "THE-VALUE" && parent.local == "ATTRIBUTE-VALUE-XHTML")
}

pub(crate) fn local_name_of(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);
    if let Some((_, local)) = s.split_once(':') {
        local.to_string()
    } else {
        s.into_owned()
    }
}

pub(crate) fn resolve_strict_general_ref(raw_ref: &BytesRef<'_>) -> Result<String, ReqIFError> {
    if let Ok(Some(ch)) = raw_ref.resolve_char_ref() {
        return Ok(ch.to_string());
    }
    let name = raw_ref
        .decode()
        .map_err(|e| ReqIFError::UnsafeXml(format!("invalid entity reference: {e}")))?;
    match name.as_ref() {
        "amp" => Ok("&".to_string()),
        "lt" => Ok("<".to_string()),
        "gt" => Ok(">".to_string()),
        "quot" => Ok("\"".to_string()),
        "apos" => Ok("'".to_string()),
        other => Err(ReqIFError::UnsafeXml(format!(
            "custom entity &{other}; is forbidden"
        ))),
    }
}

fn collect_attrs(e: &BytesStart<'_>) -> Result<HashMap<String, String>, ReqIFError> {
    let mut map = HashMap::new();
    for attr_res in e.attributes() {
        let attr = attr_res
            .map_err(|err| ReqIFError::InvalidReqIF(format!("invalid attribute: {err}")))?;
        let key_bytes = attr.key.as_ref();
        if key_bytes == b"xmlns" || key_bytes.starts_with(b"xmlns:") {
            continue;
        }
        let local = local_name_of(key_bytes);
        let value = normalize_attr_strict(&attr)?;
        map.entry(local).or_insert(value);
    }
    Ok(map)
}

fn normalize_attr_strict(attr: &quick_xml::events::attributes::Attribute<'_>) -> Result<String, ReqIFError> {
    // Reject unknown entities inside attribute values too.
    let raw = std::str::from_utf8(attr.value.as_ref())
        .map_err(|e| ReqIFError::InvalidReqIF(format!("invalid UTF-8 in attribute: {e}")))?;
    let mut rest = raw;
    while let Some(pos) = rest.find('&') {
        let after = &rest[pos + 1..];
        let Some(semi) = after.find(';') else {
            return Err(ReqIFError::InvalidReqIF(
                "unterminated entity reference in attribute".to_string(),
            ));
        };
        let ent = &after[..semi];
        if !matches!(ent, "amp" | "lt" | "gt" | "quot" | "apos")
            && !ent.starts_with('#')
        {
            return Err(ReqIFError::UnsafeXml(format!(
                "custom entity &{ent}; in attribute is forbidden"
            )));
        }
        rest = &after[semi + 1..];
    }
    attr.normalized_value(XmlVersion::Explicit1_0)
        .map(|s| s.into_owned())
        .map_err(|err| ReqIFError::InvalidReqIF(format!("attribute decode failed: {err}")))
}

fn build_document(root: &Elem) -> Result<Document, ReqIFError> {
    let mut doc = Document::default();
    if let Some(the_header) = root.child("THE-HEADER")
        && let Some(h) = the_header.child("REQ-IF-HEADER")
    {
        doc.header.identifier = h.attr("IDENTIFIER").to_string();
        doc.header.comment = child_text(h, "COMMENT");
        doc.header.creation_time = child_text(h, "CREATION-TIME");
        doc.header.repository_id = child_text(h, "REPOSITORY-ID");
        doc.header.reqif_tool_id = child_text(h, "REQ-IF-TOOL-ID");
        doc.header.reqif_version = child_text(h, "REQ-IF-VERSION");
        doc.header.source_tool_id = child_text(h, "SOURCE-TOOL-ID");
        doc.header.title = child_text(h, "TITLE");
    }

    if let Some(core) = root.child("CORE-CONTENT")
        && let Some(content) = core.child("REQ-IF-CONTENT")
    {
        if let Some(dts) = content.child("DATATYPES") {
            for child in &dts.children {
                if let Some(dt) = decode_datatype(child)? {
                    doc.content.datatypes.push(dt);
                }
            }
        }
        if let Some(sts) = content.child("SPEC-TYPES") {
            for child in &sts.children {
                if let Some(st) = decode_spec_type(child)? {
                    doc.content.spec_types.push(st);
                }
            }
        }
        if let Some(objs) = content.child("SPEC-OBJECTS") {
            for child in objs.children("SPEC-OBJECT") {
                doc.content.spec_objects.push(decode_spec_object(child)?);
            }
        }
        if let Some(rels) = content.child("SPEC-RELATIONS") {
            for child in rels.children("SPEC-RELATION") {
                doc.content.spec_relations.push(decode_spec_relation(child)?);
            }
        }
        if let Some(specs) = content.child("SPECIFICATIONS") {
            for child in specs.children("SPECIFICATION") {
                doc.content.specifications.push(decode_specification(child)?);
            }
        }
        if let Some(rgs) = content.child("SPEC-RELATION-GROUPS") {
            for child in rgs.children("RELATION-GROUP") {
                doc.content
                    .spec_relation_groups
                    .push(decode_relation_group(child));
            }
        }
    }

    if let Some(exts) = root.child("TOOL-EXTENSIONS") {
        for ext in exts.children("REQ-IF-TOOL-EXTENSION") {
            doc.tool_extensions.push(RawXmlFragment {
                inner_xml: ext.raw_inner.clone(),
            });
        }
    }
    Ok(doc)
}

fn child_text(elem: &Elem, name: &str) -> String {
    elem.child(name)
        .map(|c| c.text.clone())
        .unwrap_or_default()
}

fn parse_opt_bool(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn parse_opt_i64(s: &str, label: &str) -> Result<Option<i64>, ReqIFError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<i64>()
        .map(Some)
        .map_err(|_| ReqIFError::InvalidReqIF(format!("invalid integer for {label}: {s:?}")))
}

fn parse_opt_i32(s: &str, label: &str) -> Result<Option<i32>, ReqIFError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<i32>()
        .map(Some)
        .map_err(|_| ReqIFError::InvalidReqIF(format!("invalid integer for {label}: {s:?}")))
}

fn parse_opt_f64(s: &str, label: &str) -> Result<Option<f64>, ReqIFError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<f64>()
        .map(Some)
        .map_err(|_| ReqIFError::InvalidReqIF(format!("invalid float for {label}: {s:?}")))
}

fn decode_datatype(e: &Elem) -> Result<Option<DatatypeDefinition>, ReqIFError> {
    let kind = match e.local.as_str() {
        "DATATYPE-DEFINITION-STRING" => DatatypeKind::String,
        "DATATYPE-DEFINITION-INTEGER" => DatatypeKind::Integer,
        "DATATYPE-DEFINITION-REAL" => DatatypeKind::Real,
        "DATATYPE-DEFINITION-BOOLEAN" => DatatypeKind::Boolean,
        "DATATYPE-DEFINITION-DATE" => DatatypeKind::Date,
        "DATATYPE-DEFINITION-ENUMERATION" => DatatypeKind::Enumeration,
        "DATATYPE-DEFINITION-XHTML" => DatatypeKind::Xhtml,
        _ => return Ok(None),
    };
    let mut dt = DatatypeDefinition::new(kind, e.attr("IDENTIFIER"));
    dt.long_name = e.attr("LONG-NAME").to_string();
    dt.desc = e.attr("DESC").to_string();
    dt.last_change = e.attr("LAST-CHANGE").to_string();
    match kind {
        DatatypeKind::String => {
            dt.max_length = parse_opt_i64(e.attr("MAX-LENGTH"), "MAX-LENGTH")?;
        }
        DatatypeKind::Integer => {
            dt.int_min = parse_opt_i64(e.attr("MIN"), "MIN")?;
            dt.int_max = parse_opt_i64(e.attr("MAX"), "MAX")?;
        }
        DatatypeKind::Real => {
            dt.accuracy = parse_opt_i32(e.attr("ACCURACY"), "ACCURACY")?;
            dt.real_min = parse_opt_f64(e.attr("MIN"), "MIN")?;
            dt.real_max = parse_opt_f64(e.attr("MAX"), "MAX")?;
        }
        DatatypeKind::Enumeration => {
            if let Some(sv) = e.child("SPECIFIED-VALUES") {
                for ev in sv.children("ENUM-VALUE") {
                    let mut item = EnumValue {
                        identifier: ev.attr("IDENTIFIER").to_string(),
                        long_name: ev.attr("LONG-NAME").to_string(),
                        desc: ev.attr("DESC").to_string(),
                        last_change: ev.attr("LAST-CHANGE").to_string(),
                        key: String::new(),
                        other_content: String::new(),
                    };
                    if let Some(props) = ev.child("PROPERTIES")
                        && let Some(emb) = props.child("EMBEDDED-VALUE")
                    {
                        item.key = emb.attr("KEY").to_string();
                        item.other_content = emb.attr("OTHER-CONTENT").to_string();
                    }
                    dt.specified_values.push(item);
                }
            }
        }
        DatatypeKind::Boolean | DatatypeKind::Date | DatatypeKind::Xhtml => {}
    }
    Ok(Some(dt))
}

fn decode_spec_type(e: &Elem) -> Result<Option<SpecType>, ReqIFError> {
    let kind = match e.local.as_str() {
        "SPEC-OBJECT-TYPE" => SpecTypeKind::SpecObject,
        "SPECIFICATION-TYPE" => SpecTypeKind::Specification,
        "SPEC-RELATION-TYPE" => SpecTypeKind::SpecRelation,
        "RELATION-GROUP-TYPE" => SpecTypeKind::RelationGroup,
        _ => return Ok(None),
    };
    let mut st = SpecType::new(kind, e.attr("IDENTIFIER"));
    st.long_name = e.attr("LONG-NAME").to_string();
    st.desc = e.attr("DESC").to_string();
    st.last_change = e.attr("LAST-CHANGE").to_string();
    if let Some(sa) = e.child("SPEC-ATTRIBUTES") {
        for ad_elem in &sa.children {
            if let Some(ad) = decode_attribute_def(ad_elem)? {
                st.spec_attributes.push(ad);
            }
        }
    }
    Ok(Some(st))
}

fn decode_attribute_def(e: &Elem) -> Result<Option<AttributeDefinition>, ReqIFError> {
    let kind = match e.local.as_str() {
        "ATTRIBUTE-DEFINITION-STRING" => DatatypeKind::String,
        "ATTRIBUTE-DEFINITION-INTEGER" => DatatypeKind::Integer,
        "ATTRIBUTE-DEFINITION-REAL" => DatatypeKind::Real,
        "ATTRIBUTE-DEFINITION-BOOLEAN" => DatatypeKind::Boolean,
        "ATTRIBUTE-DEFINITION-DATE" => DatatypeKind::Date,
        "ATTRIBUTE-DEFINITION-ENUMERATION" => DatatypeKind::Enumeration,
        "ATTRIBUTE-DEFINITION-XHTML" => DatatypeKind::Xhtml,
        _ => return Ok(None),
    };
    let dt_ref = e
        .child("TYPE")
        .and_then(|t| t.children.first())
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let mut ad = AttributeDefinition::new(kind, e.attr("IDENTIFIER"), dt_ref);
    ad.long_name = e.attr("LONG-NAME").to_string();
    ad.desc = e.attr("DESC").to_string();
    ad.last_change = e.attr("LAST-CHANGE").to_string();
    ad.is_editable = parse_opt_bool(e.attr("IS-EDITABLE"));
    if kind == DatatypeKind::Enumeration {
        ad.multi_valued = parse_opt_bool(e.attr("MULTI-VALUED"));
    }
    if let Some(dv) = e.child("DEFAULT-VALUE")
        && let Some(first) = dv.children.first()
        && let Some(val) = decode_attribute_value(first)?
    {
        ad.default_value = Some(Box::new(val));
    }
    Ok(Some(ad))
}

fn decode_values(parent: &Elem) -> Result<Vec<AttributeValue>, ReqIFError> {
    let mut out = Vec::new();
    if let Some(vals) = parent.child("VALUES") {
        for c in &vals.children {
            if let Some(v) = decode_attribute_value(c)? {
                out.push(v);
            }
        }
    }
    Ok(out)
}

fn decode_attribute_value(e: &Elem) -> Result<Option<AttributeValue>, ReqIFError> {
    let kind = match e.local.as_str() {
        "ATTRIBUTE-VALUE-STRING" => DatatypeKind::String,
        "ATTRIBUTE-VALUE-INTEGER" => DatatypeKind::Integer,
        "ATTRIBUTE-VALUE-REAL" => DatatypeKind::Real,
        "ATTRIBUTE-VALUE-BOOLEAN" => DatatypeKind::Boolean,
        "ATTRIBUTE-VALUE-DATE" => DatatypeKind::Date,
        "ATTRIBUTE-VALUE-ENUMERATION" => DatatypeKind::Enumeration,
        "ATTRIBUTE-VALUE-XHTML" => DatatypeKind::Xhtml,
        _ => return Ok(None),
    };
    let def_ref = e
        .child("DEFINITION")
        .and_then(|d| d.children.first())
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let mut v = AttributeValue::new(kind, def_ref);
    match kind {
        DatatypeKind::String => {
            v.string_value = e.attr("THE-VALUE").to_string();
        }
        DatatypeKind::Integer => {
            v.integer_value = parse_opt_i64(e.attr("THE-VALUE"), "ATTRIBUTE-VALUE-INTEGER")?;
        }
        DatatypeKind::Real => {
            v.real_value = parse_opt_f64(e.attr("THE-VALUE"), "ATTRIBUTE-VALUE-REAL")?;
        }
        DatatypeKind::Boolean => {
            let raw = e.attr("THE-VALUE").trim();
            if !raw.is_empty() {
                v.boolean_value = Some(parse_opt_bool(raw).ok_or_else(|| {
                    ReqIFError::InvalidReqIF(format!("invalid boolean value {raw:?}"))
                })?);
            }
        }
        DatatypeKind::Date => {
            v.date_value = e.attr("THE-VALUE").to_string();
        }
        DatatypeKind::Enumeration => {
            if let Some(vals) = e.child("VALUES") {
                for r in vals.children("ENUM-VALUE-REF") {
                    v.enum_value_refs.push(r.text.trim().to_string());
                }
            }
        }
        DatatypeKind::Xhtml => {
            v.is_simplified = parse_opt_bool(e.attr("IS-SIMPLIFIED")).unwrap_or(false);
            if let Some(tv) = e.child("THE-VALUE") {
                v.xhtml_value = tv.raw_inner.trim().to_string();
            }
            if let Some(ov) = e.child("THE-ORIGINAL-VALUE") {
                v.simplified_value = ov.text.clone();
            }
        }
    }
    Ok(Some(v))
}

fn decode_spec_object(e: &Elem) -> Result<SpecObject, ReqIFError> {
    let type_ref = e
        .child("TYPE")
        .and_then(|t| t.child("SPEC-OBJECT-TYPE-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    Ok(SpecObject {
        identifier: e.attr("IDENTIFIER").to_string(),
        long_name: e.attr("LONG-NAME").to_string(),
        desc: e.attr("DESC").to_string(),
        last_change: e.attr("LAST-CHANGE").to_string(),
        type_ref,
        values: decode_values(e)?,
    })
}

fn decode_spec_relation(e: &Elem) -> Result<SpecRelation, ReqIFError> {
    let source_ref = e
        .child("SOURCE")
        .and_then(|t| t.child("SPEC-OBJECT-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let target_ref = e
        .child("TARGET")
        .and_then(|t| t.child("SPEC-OBJECT-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let type_ref = e
        .child("TYPE")
        .and_then(|t| t.child("SPEC-RELATION-TYPE-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    Ok(SpecRelation {
        identifier: e.attr("IDENTIFIER").to_string(),
        long_name: e.attr("LONG-NAME").to_string(),
        desc: e.attr("DESC").to_string(),
        last_change: e.attr("LAST-CHANGE").to_string(),
        type_ref,
        source_ref,
        target_ref,
        values: decode_values(e)?,
    })
}

fn decode_specification(e: &Elem) -> Result<Specification, ReqIFError> {
    let type_ref = e
        .child("TYPE")
        .and_then(|t| t.child("SPECIFICATION-TYPE-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let mut children = Vec::new();
    if let Some(ch_wrap) = e.child("CHILDREN") {
        for ch in ch_wrap.children("SPEC-HIERARCHY") {
            children.push(decode_hierarchy(ch));
        }
    }
    Ok(Specification {
        identifier: e.attr("IDENTIFIER").to_string(),
        long_name: e.attr("LONG-NAME").to_string(),
        desc: e.attr("DESC").to_string(),
        last_change: e.attr("LAST-CHANGE").to_string(),
        type_ref,
        values: decode_values(e)?,
        children,
    })
}

fn decode_hierarchy(e: &Elem) -> SpecHierarchy {
    let object_ref = e
        .child("OBJECT")
        .and_then(|o| o.child("SPEC-OBJECT-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let mut editable_atts = Vec::new();
    if let Some(ea) = e.child("EDITABLE-ATTS") {
        for c in &ea.children {
            let trimmed = c.text.trim();
            if !trimmed.is_empty() {
                editable_atts.push(trimmed.to_string());
            }
        }
    }
    let mut children = Vec::new();
    if let Some(ch_wrap) = e.child("CHILDREN") {
        for ch in ch_wrap.children("SPEC-HIERARCHY") {
            children.push(decode_hierarchy(ch));
        }
    }
    SpecHierarchy {
        identifier: e.attr("IDENTIFIER").to_string(),
        long_name: e.attr("LONG-NAME").to_string(),
        desc: e.attr("DESC").to_string(),
        last_change: e.attr("LAST-CHANGE").to_string(),
        is_editable: parse_opt_bool(e.attr("IS-EDITABLE")),
        is_table_internal: parse_opt_bool(e.attr("IS-TABLE-INTERNAL")),
        object_ref,
        editable_atts,
        children,
    }
}

fn decode_relation_group(e: &Elem) -> RelationGroup {
    let type_ref = e
        .child("TYPE")
        .and_then(|t| t.child("RELATION-GROUP-TYPE-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let source_specification_ref = e
        .child("SOURCE-SPECIFICATION")
        .and_then(|t| t.child("SPECIFICATION-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let target_specification_ref = e
        .child("TARGET-SPECIFICATION")
        .and_then(|t| t.child("SPECIFICATION-REF"))
        .map(|c| c.text.trim().to_string())
        .unwrap_or_default();
    let mut spec_relation_refs = Vec::new();
    if let Some(sr) = e.child("SPEC-RELATIONS") {
        for r in sr.children("SPEC-RELATION-REF") {
            let t = r.text.trim();
            if !t.is_empty() {
                spec_relation_refs.push(t.to_string());
            }
        }
    }
    RelationGroup {
        identifier: e.attr("IDENTIFIER").to_string(),
        long_name: e.attr("LONG-NAME").to_string(),
        desc: e.attr("DESC").to_string(),
        last_change: e.attr("LAST-CHANGE").to_string(),
        type_ref,
        source_specification_ref,
        target_specification_ref,
        spec_relation_refs,
    }
}
