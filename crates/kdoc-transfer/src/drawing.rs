//! Drawing ViewSchema validation, SVG streaming XSS/well-formedness checks,
//! dimension extraction, and text extraction mirroring `transfer/drawing.go`.

use std::collections::HashSet;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde_json::{Map, Value};

use crate::bundle::ResolvedBlock;
use crate::filename::{sanitize_filename, truncate_runes};
use crate::import_model::is_valid_kdoc_id;
use crate::types::TransferError;

pub const MAX_DRAWING_SCHEMA_BYTES: usize = 4 << 20;
pub const MAX_DRAWING_SVG_BYTES: usize = 4 << 20;
pub const MAX_DRAWING_PNG_BYTES: usize = 8 << 20;
pub const MAX_DRAWING_TITLE_RUNES: usize = 200;
pub const MAX_DRAWING_DIMENSION_PX: i32 = 16_384;
pub const MAX_DRAWING_EXTRACTED_TEXT_RUNES: usize = 32_768;

/// Canonical map key `"<drawingId>#<version>"`.
pub fn drawing_key(drawing_id: &str, version: i64) -> String {
    format!("{drawing_id}#{version}")
}

/// Canonical relative ZIP path for a drawing SVG.
pub fn drawing_zip_svg_path(drawing_id: &str, version: i64) -> String {
    let safe_id = if is_valid_kdoc_id(drawing_id) {
        drawing_id.to_string()
    } else {
        sanitize_filename(drawing_id, "drawing").0
    };
    format!("assets/drawings/{safe_id}-v{version}.svg")
}

/// Canonical relative ZIP path for a drawing ViewSchema JSON.
pub fn drawing_zip_schema_path(drawing_id: &str, version: i64) -> String {
    let svg_path = drawing_zip_svg_path(drawing_id, version);
    let stem = svg_path.strip_suffix(".svg").unwrap_or(&svg_path);
    format!("{stem}.drawing.json")
}

/// Resolves display caption: `attrs.title` overrides persisted `drawing.title`.
pub fn effective_drawing_title(blk: &ResolvedBlock) -> String {
    if let Some(t) = blk.attrs.get("title").and_then(Value::as_str) {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(dr) = &blk.drawing {
        let trimmed = dr.title.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    String::new()
}

/// Validates a ViewSchema v1 JSON payload (single object with integer
/// `schemaVersion == 1`, `elements[]`, and `edges[]`).
pub fn validate_drawing_schema(raw: &str) -> Result<Map<String, Value>, TransferError> {
    if raw.is_empty() || raw.len() > MAX_DRAWING_SCHEMA_BYTES {
        return Err(TransferError::DrawingSchemaInvalid);
    }
    let mut stream = serde_json::Deserializer::from_str(raw).into_iter::<Value>();
    let parsed = match stream.next() {
        Some(Ok(v)) => v,
        _ => return Err(TransferError::DrawingSchemaInvalid),
    };
    if stream.next().is_some() {
        return Err(TransferError::DrawingSchemaInvalid);
    }
    let Value::Object(obj) = parsed else {
        return Err(TransferError::DrawingSchemaInvalid);
    };
    let version = obj.get("schemaVersion").and_then(|v| {
        if let Some(i) = v.as_i64() {
            Some(i)
        } else {
            v.as_u64().and_then(|u| i64::try_from(u).ok())
        }
    });
    if version != Some(1) {
        return Err(TransferError::DrawingSchemaInvalid);
    }
    if !obj.get("elements").is_some_and(Value::is_array) {
        return Err(TransferError::DrawingSchemaInvalid);
    }
    if !obj.get("edges").is_some_and(Value::is_array) {
        return Err(TransferError::DrawingSchemaInvalid);
    }
    Ok(obj)
}

fn strip_leading_bom_and_ws(data: &[u8]) -> &[u8] {
    let mut body = data;
    while let Some((&b, rest)) = body.split_first() {
        if b.is_ascii_whitespace() {
            body = rest;
        } else {
            break;
        }
    }
    body = body.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(body);
    while let Some((&b, rest)) = body.split_last() {
        if b.is_ascii_whitespace() {
            body = rest;
        } else {
            break;
        }
    }
    body
}

fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(idx) => &raw[idx + 1..],
        None => raw,
    }
}

fn attr_prefix(raw: &[u8]) -> &[u8] {
    match raw.iter().position(|&b| b == b':') {
        Some(idx) => &raw[..idx],
        None => &[],
    }
}

/// Parses the complete XML stream and verifies a single balanced `<svg>` root
/// with no trailing garbage, trailing directives, or post-root `<?xml?>`.
pub fn is_well_formed_svg(data: &[u8]) -> bool {
    let body = strip_leading_bom_and_ws(data);
    if !body.starts_with(b"<") {
        return false;
    }
    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;

    let mut seen_root = false;
    let mut depth: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth == 0 && (seen_root || local_name(e.name().as_ref()) != b"svg") {
                    return false;
                }
                if depth == 0 {
                    seen_root = true;
                }
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                if depth == 0 && (seen_root || local_name(e.name().as_ref()) != b"svg") {
                    return false;
                }
                if depth == 0 {
                    seen_root = true;
                }
            }
            Ok(Event::End(_)) => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Ok(Event::Text(t)) => {
                if depth == 0 && t.iter().any(|b| !matches!(*b, b' ' | b'\t' | b'\r' | b'\n')) {
                    return false;
                }
            }
            Ok(Event::CData(_)) => {
                if depth == 0 {
                    return false;
                }
            }
            Ok(Event::DocType(_)) => {
                if seen_root {
                    return false;
                }
            }
            Ok(Event::Decl(_)) => {
                if seen_root {
                    return false;
                }
            }
            Ok(Event::PI(pi)) => {
                let target = pi.target();
                if seen_root && target.eq_ignore_ascii_case(b"xml") {
                    return false;
                }
            }
            Ok(Event::GeneralRef(_)) => {
                if depth == 0 {
                    return false;
                }
            }
            Ok(Event::Comment(_)) => {}
            Ok(Event::Eof) => return seen_root && depth == 0,
            Err(_) => return false,
        }
    }
}

fn compact_lower_ascii(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b <= 0x20 || b == 0x7f {
            continue;
        }
        out.push(if b.is_ascii_uppercase() {
            (b + (b'a' - b'A')) as char
        } else {
            b as char
        });
    }
    out
}

fn contains_dangerous_uri(compact: &str) -> bool {
    compact.contains("javascript:")
        || compact.contains("vbscript:")
        || compact.contains("data:text/html")
}

fn contains_external_http(compact: &str) -> bool {
    compact.contains("http://") || compact.contains("https://")
}

fn contains_css_import(compact: &str) -> bool {
    compact.contains("@import")
}

fn is_event_handler_attr(name: &str) -> bool {
    name == "on"
        || (name.len() > 2
            && name.starts_with("on")
            && name.as_bytes()[2].is_ascii_lowercase())
}

fn check_svg_start_attrs(
    e: &BytesStart<'_>,
    xml_version: quick_xml::XmlVersion,
    seen_root: &mut bool,
    depth: usize,
    style_depth: &mut usize,
    is_empty: bool,
) -> Result<(), TransferError> {
    let raw_name = e.name();
    let local_bytes = local_name(raw_name.as_ref());
    if depth == 0 && (*seen_root || local_bytes != b"svg") {
        return Err(TransferError::DrawingSvgUnsafe);
    }
    if depth == 0 {
        *seen_root = true;
    }
    let local = String::from_utf8_lossy(local_bytes).to_ascii_lowercase();
    if local == "script" || local == "foreignobject" {
        return Err(TransferError::DrawingSvgUnsafe);
    }
    if local == "style" && !is_empty {
        *style_depth += 1;
    }
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|_| TransferError::DrawingSvgUnsafe)?;
        let key = attr.key.as_ref();
        let attr_name = String::from_utf8_lossy(local_name(key)).to_ascii_lowercase();
        let prefix = String::from_utf8_lossy(attr_prefix(key)).to_ascii_lowercase();
        if is_event_handler_attr(&attr_name) {
            return Err(TransferError::DrawingSvgUnsafe);
        }
        let val = attr
            .normalized_value(xml_version)
            .map_err(|_| TransferError::DrawingSvgUnsafe)?;
        let compact = compact_lower_ascii(&val);
        if contains_dangerous_uri(&compact) {
            return Err(TransferError::DrawingSvgUnsafe);
        }
        let is_xmlns = attr_name == "xmlns" || prefix == "xmlns";
        if !is_xmlns && contains_external_http(&compact) {
            return Err(TransferError::DrawingSvgUnsafe);
        }
        if attr_name == "style" && contains_css_import(&compact) {
            return Err(TransferError::DrawingSvgUnsafe);
        }
    }
    Ok(())
}

/// Validates SVG well-formedness and blocks XSS vectors, event handlers,
/// dangerous URIs, external `http(s)://` references, `<foreignObject>`,
/// `<!ENTITY`, and CSS `@import` in a single streaming XML pass.
pub fn validate_drawing_svg(data: &[u8]) -> Result<(), TransferError> {
    if data.is_empty() || data.len() > MAX_DRAWING_SVG_BYTES {
        return Err(TransferError::DrawingSvgUnsafe);
    }
    let body = strip_leading_bom_and_ws(data);
    if !body.starts_with(b"<") {
        return Err(TransferError::DrawingSvgUnsafe);
    }
    // Reject entity expansion declarations before XML parsing.
    let raw_compact = compact_lower_ascii(&String::from_utf8_lossy(body));
    if raw_compact.contains("<!entity") {
        return Err(TransferError::DrawingSvgUnsafe);
    }

    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;

    let mut seen_root = false;
    let mut depth: usize = 0;
    let mut style_depth: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                check_svg_start_attrs(
                    &e,
                    quick_xml::XmlVersion::Explicit1_0,
                    &mut seen_root,
                    depth,
                    &mut style_depth,
                    false,
                )?;
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                check_svg_start_attrs(
                    &e,
                    quick_xml::XmlVersion::Explicit1_0,
                    &mut seen_root,
                    depth,
                    &mut style_depth,
                    true,
                )?;
            }
            Ok(Event::End(e)) => {
                if depth == 0 {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                depth -= 1;
                if local_name(e.name().as_ref()).eq_ignore_ascii_case(b"style") && style_depth > 0 {
                    style_depth -= 1;
                }
            }
            Ok(Event::Text(t)) => {
                if depth == 0 && t.iter().any(|b| !matches!(*b, b' ' | b'\t' | b'\r' | b'\n')) {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                let text = String::from_utf8_lossy(t.as_ref());
                let compact = compact_lower_ascii(&text);
                if contains_dangerous_uri(&compact) {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                if style_depth > 0
                    && (contains_css_import(&compact) || contains_external_http(&compact))
                {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
            }
            Ok(Event::CData(cd)) => {
                if depth == 0 {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                let text = String::from_utf8_lossy(cd.as_ref());
                let compact = compact_lower_ascii(&text);
                if contains_dangerous_uri(&compact) {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                if style_depth > 0
                    && (contains_css_import(&compact) || contains_external_http(&compact))
                {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
            }
            Ok(Event::Decl(_)) => {
                if seen_root {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
            }
            Ok(Event::PI(pi)) => {
                let target = pi.target();
                if target.eq_ignore_ascii_case(b"xml") {
                    if seen_root {
                        return Err(TransferError::DrawingSvgUnsafe);
                    }
                } else {
                    let inst = String::from_utf8_lossy(pi.content());
                    let compact = compact_lower_ascii(&inst);
                    if contains_dangerous_uri(&compact)
                        || contains_external_http(&compact)
                        || contains_css_import(&compact)
                    {
                        return Err(TransferError::DrawingSvgUnsafe);
                    }
                }
            }
            Ok(Event::DocType(dt)) => {
                if seen_root {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
                let content = String::from_utf8_lossy(dt.as_ref());
                let compact = compact_lower_ascii(&content);
                if contains_external_http(&compact) || compact.contains("<!entity") {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
            }
            Ok(Event::GeneralRef(_)) => {
                if depth == 0 {
                    return Err(TransferError::DrawingSvgUnsafe);
                }
            }
            Ok(Event::Comment(_)) => {}
            Ok(Event::Eof) => {
                return if seen_root && depth == 0 {
                    Ok(())
                } else {
                    Err(TransferError::DrawingSvgUnsafe)
                };
            }
            Err(_) => return Err(TransferError::DrawingSvgUnsafe),
        }
    }
}

/// Extracts positive pixel dimensions from the root `<svg>` `width`/`height`
/// attributes or `viewBox`, falling back to `(800, 600)` when absent.
pub fn extract_svg_dimensions(data: &[u8]) -> (i32, i32) {
    let body = strip_leading_bom_and_ws(data);
    let mut reader = Reader::from_reader(body);
    reader.config_mut().trim_text(false);

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) != b"svg" {
                    break;
                }
                let mut w = 0i32;
                let mut h = 0i32;
                let mut vb_w = 0i32;
                let mut vb_h = 0i32;
                for attr in e.attributes().flatten() {
                    let name = String::from_utf8_lossy(local_name(attr.key.as_ref()))
                        .to_ascii_lowercase();
                    let Ok(val) = attr.normalized_value(quick_xml::XmlVersion::Explicit1_0) else {
                        continue;
                    };
                    match name.as_str() {
                        "width" => w = parse_svg_dim_px(&val),
                        "height" => h = parse_svg_dim_px(&val),
                        "viewbox" => {
                            let normalized = val.replace(',', " ");
                            let parts: Vec<&str> = normalized.split_whitespace().collect();
                            if parts.len() == 4 {
                                vb_w = parse_svg_dim_px(parts[2]);
                                vb_h = parse_svg_dim_px(parts[3]);
                            }
                        }
                        _ => {}
                    }
                }
                if w <= 0 {
                    w = vb_w;
                }
                if h <= 0 {
                    h = vb_h;
                }
                if w <= 0 {
                    w = 800;
                }
                if h <= 0 {
                    h = 600;
                }
                return (
                    w.min(MAX_DRAWING_DIMENSION_PX),
                    h.min(MAX_DRAWING_DIMENSION_PX),
                );
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (800, 600)
}

fn parse_svg_dim_px(raw: &str) -> i32 {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s.ends_with('%') {
        return 0;
    }
    let s = s.strip_suffix("px").unwrap_or(&s).trim();
    let Ok(f) = s.parse::<f64>() else {
        return 0;
    };
    if !f.is_finite() || f <= 0.0 {
        return 0;
    }
    ((f + 0.5) as i32).max(1)
}

fn extract_text_value_depth(val: &Value, depth: usize) -> &str {
    if depth > 4 {
        return "";
    }
    match val {
        Value::String(s) => s.as_str(),
        Value::Object(map) => {
            for key in ["value", "text", "label", "content", "title"] {
                if let Some(child) = map.get(key) {
                    let s = extract_text_value_depth(child, depth + 1);
                    if !s.trim().is_empty() {
                        return s;
                    }
                }
            }
            ""
        }
        _ => "",
    }
}

/// Extracts deduplicated, whitespace-normalized readable labels from a
/// ViewSchema v1 object up to `MAX_DRAWING_EXTRACTED_TEXT_RUNES`.
pub fn extract_drawing_text(schema: &Map<String, Value>) -> String {
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    let mut add = |raw: Option<&Value>| {
        let Some(val) = raw else {
            return;
        };
        let text = extract_text_value_depth(val, 0)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if text.is_empty() || !seen.insert(text.clone()) {
            return;
        }
        tokens.push(text);
    };

    if let Some(elements) = schema.get("elements").and_then(Value::as_array) {
        for el in elements.iter().filter_map(Value::as_object) {
            add(el.get("text"));
            add(el.get("label"));
            add(el.get("title"));
            if let Some(cells) = el
                .get("table")
                .and_then(Value::as_object)
                .and_then(|t| t.get("cells"))
                .and_then(Value::as_array)
            {
                for cell in cells.iter().filter_map(Value::as_object) {
                    add(cell.get("text"));
                    add(cell.get("label"));
                }
            }
        }
    }
    if let Some(edges) = schema.get("edges").and_then(Value::as_array) {
        for edge in edges.iter().filter_map(Value::as_object) {
            add(edge.get("text"));
            add(edge.get("label"));
            if let Some(labels) = edge.get("labels").and_then(Value::as_array) {
                for label in labels {
                    add(Some(label));
                }
            }
        }
    }

    let joined = tokens.join(" ");
    if joined.chars().count() <= MAX_DRAWING_EXTRACTED_TEXT_RUNES {
        joined
    } else {
        truncate_runes(&joined, MAX_DRAWING_EXTRACTED_TEXT_RUNES).to_string()
    }
}
