//! Deterministic OMG ReqIF 1.2 XML encoder mirroring `transfer/reqif/xml_encode.go`.

use std::collections::HashMap;
use std::fmt::Write;

use crate::ReqIFError;
use crate::model::{
    AttributeDefinition, AttributeValue, DatatypeDefinition, DatatypeKind, Document, Header,
    REQIF_NAMESPACE, RelationGroup, SpecHierarchy, SpecObject, SpecRelation, SpecType,
    Specification, XHTML_NAMESPACE,
};

/// Controls deterministic ordering during ReqIF XML encoding.
#[derive(Debug, Clone, Copy, Default)]
pub struct EncodeOptions {
    /// When `false` (default), `DATATYPES`, `SPEC-TYPES`, `SPEC-ATTRIBUTES`,
    /// `SPEC-OBJECTS`, `SPEC-RELATIONS`, `SPEC-RELATION-GROUPS`, `SPEC-RELATIONS` refs,
    /// and `VALUES` are stably sorted by identifier for deterministic diffs.
    pub preserve_order: bool,
}

/// Serializes a `Document` into canonical OMG ReqIF 1.2 XML.
pub fn encode_xml(doc: &Document, opts: EncodeOptions) -> Result<Vec<u8>, ReqIFError> {
    let mut b = String::new();
    b.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        b,
        r#"<REQ-IF xmlns="{REQIF_NAMESPACE}" xmlns:xhtml="{XHTML_NAMESPACE}">"#
    );

    encode_header(&mut b, &doc.header);

    b.push_str("  <CORE-CONTENT>\n");
    b.push_str("    <REQ-IF-CONTENT>\n");

    let mut datatypes: Vec<&DatatypeDefinition> = doc.content.datatypes.iter().collect();
    if !opts.preserve_order {
        datatypes.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    }
    if !datatypes.is_empty() {
        b.push_str("      <DATATYPES>\n");
        for dt in datatypes {
            encode_datatype(&mut b, dt);
        }
        b.push_str("      </DATATYPES>\n");
    }

    let mut spec_types: Vec<&SpecType> = doc.content.spec_types.iter().collect();
    if !opts.preserve_order {
        spec_types.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.identifier.cmp(&b.identifier)));
    }
    if !spec_types.is_empty() {
        b.push_str("      <SPEC-TYPES>\n");
        for st in spec_types {
            encode_spec_type(&mut b, st, opts);
        }
        b.push_str("      </SPEC-TYPES>\n");
    }

    let mut spec_objects: Vec<&SpecObject> = doc.content.spec_objects.iter().collect();
    if !opts.preserve_order {
        spec_objects.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    }
    if !spec_objects.is_empty() {
        b.push_str("      <SPEC-OBJECTS>\n");
        for obj in spec_objects {
            encode_spec_object(&mut b, obj, opts);
        }
        b.push_str("      </SPEC-OBJECTS>\n");
    }

    let mut spec_relations: Vec<&SpecRelation> = doc.content.spec_relations.iter().collect();
    if !opts.preserve_order {
        spec_relations.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    }
    if !spec_relations.is_empty() {
        b.push_str("      <SPEC-RELATIONS>\n");
        for rel in spec_relations {
            encode_spec_relation(&mut b, rel, opts);
        }
        b.push_str("      </SPEC-RELATIONS>\n");
    }

    let mut attr_kind_by_id: HashMap<&str, DatatypeKind> = HashMap::new();
    for st in &doc.content.spec_types {
        for ad in &st.spec_attributes {
            if !ad.identifier.is_empty() {
                attr_kind_by_id.insert(ad.identifier.as_str(), ad.kind);
            }
        }
    }

    if !doc.content.specifications.is_empty() {
        b.push_str("      <SPECIFICATIONS>\n");
        for spec in &doc.content.specifications {
            encode_specification(&mut b, spec, opts, &attr_kind_by_id);
        }
        b.push_str("      </SPECIFICATIONS>\n");
    }

    let mut rel_groups: Vec<&RelationGroup> = doc.content.spec_relation_groups.iter().collect();
    if !opts.preserve_order {
        rel_groups.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    }
    if !rel_groups.is_empty() {
        b.push_str("      <SPEC-RELATION-GROUPS>\n");
        for rg in rel_groups {
            encode_relation_group(&mut b, rg, opts);
        }
        b.push_str("      </SPEC-RELATION-GROUPS>\n");
    }

    b.push_str("    </REQ-IF-CONTENT>\n");
    b.push_str("  </CORE-CONTENT>\n");

    if !doc.tool_extensions.is_empty() {
        b.push_str("  <TOOL-EXTENSIONS>\n");
        for ext in &doc.tool_extensions {
            if ext.inner_xml.is_empty() {
                b.push_str("    <REQ-IF-TOOL-EXTENSION/>\n");
            } else {
                b.push_str("    <REQ-IF-TOOL-EXTENSION>");
                b.push_str(&ext.inner_xml);
                b.push_str("</REQ-IF-TOOL-EXTENSION>\n");
            }
        }
        b.push_str("  </TOOL-EXTENSIONS>\n");
    }

    b.push_str("</REQ-IF>\n");
    Ok(b.into_bytes())
}

fn encode_header(b: &mut String, h: &Header) {
    b.push_str("  <THE-HEADER>\n");
    let _ = writeln!(
        b,
        r#"    <REQ-IF-HEADER IDENTIFIER="{}">"#,
        xml_escape_attr(&h.identifier)
    );
    write_opt_text_elem(b, "      ", "COMMENT", &h.comment);
    write_opt_text_elem(b, "      ", "CREATION-TIME", &h.creation_time);
    write_opt_text_elem(b, "      ", "REPOSITORY-ID", &h.repository_id);
    write_opt_text_elem(b, "      ", "REQ-IF-TOOL-ID", &h.reqif_tool_id);
    let ver = if h.reqif_version.trim().is_empty() {
        "1.0"
    } else {
        h.reqif_version.trim()
    };
    write_opt_text_elem(b, "      ", "REQ-IF-VERSION", ver);
    write_opt_text_elem(b, "      ", "SOURCE-TOOL-ID", &h.source_tool_id);
    write_opt_text_elem(b, "      ", "TITLE", &h.title);
    b.push_str("    </REQ-IF-HEADER>\n");
    b.push_str("  </THE-HEADER>\n");
}

fn encode_datatype(b: &mut String, dt: &DatatypeDefinition) {
    let tag = match dt.kind {
        DatatypeKind::String => "DATATYPE-DEFINITION-STRING",
        DatatypeKind::Integer => "DATATYPE-DEFINITION-INTEGER",
        DatatypeKind::Real => "DATATYPE-DEFINITION-REAL",
        DatatypeKind::Boolean => "DATATYPE-DEFINITION-BOOLEAN",
        DatatypeKind::Date => "DATATYPE-DEFINITION-DATE",
        DatatypeKind::Enumeration => "DATATYPE-DEFINITION-ENUMERATION",
        DatatypeKind::Xhtml => "DATATYPE-DEFINITION-XHTML",
    };
    let _ = write!(b, "        <{tag}");
    if dt.kind == DatatypeKind::Real
        && let Some(acc) = dt.accuracy
    {
        let _ = write!(b, r#" ACCURACY="{acc}""#);
    }
    write_common_attrs(b, &dt.desc, &dt.identifier, &dt.last_change, &dt.long_name);
    match dt.kind {
        DatatypeKind::String => {
            if let Some(max_len) = dt.max_length {
                let _ = write!(b, r#" MAX-LENGTH="{max_len}""#);
            }
            b.push_str("/>\n");
        }
        DatatypeKind::Integer => {
            if let Some(max_v) = dt.int_max {
                let _ = write!(b, r#" MAX="{max_v}""#);
            }
            if let Some(min_v) = dt.int_min {
                let _ = write!(b, r#" MIN="{min_v}""#);
            }
            b.push_str("/>\n");
        }
        DatatypeKind::Real => {
            if let Some(max_v) = dt.real_max {
                let _ = write!(b, r#" MAX="{}""#, format_go_g(max_v));
            }
            if let Some(min_v) = dt.real_min {
                let _ = write!(b, r#" MIN="{}""#, format_go_g(min_v));
            }
            b.push_str("/>\n");
        }
        DatatypeKind::Boolean | DatatypeKind::Date | DatatypeKind::Xhtml => {
            b.push_str("/>\n");
        }
        DatatypeKind::Enumeration => {
            if dt.specified_values.is_empty() {
                b.push_str("/>\n");
                return;
            }
            b.push_str(">\n          <SPECIFIED-VALUES>\n");
            for ev in &dt.specified_values {
                b.push_str("            <ENUM-VALUE");
                write_common_attrs(b, &ev.desc, &ev.identifier, &ev.last_change, &ev.long_name);
                b.push_str(">\n");
                if !ev.key.is_empty() || !ev.other_content.is_empty() {
                    b.push_str("              <PROPERTIES>\n");
                    let _ = writeln!(
                        b,
                        r#"                <EMBEDDED-VALUE KEY="{}" OTHER-CONTENT="{}"/>"#,
                        xml_escape_attr(&ev.key),
                        xml_escape_attr(&ev.other_content)
                    );
                    b.push_str("              </PROPERTIES>\n");
                }
                b.push_str("            </ENUM-VALUE>\n");
            }
            b.push_str("          </SPECIFIED-VALUES>\n");
            let _ = writeln!(b, "        </{tag}>");
        }
    }
}

fn encode_spec_type(b: &mut String, st: &SpecType, opts: EncodeOptions) {
    let tag = st.kind.as_str();
    let _ = write!(b, "        <{tag}");
    write_common_attrs(b, &st.desc, &st.identifier, &st.last_change, &st.long_name);
    if st.spec_attributes.is_empty() {
        b.push_str("/>\n");
        return;
    }
    b.push_str(">\n          <SPEC-ATTRIBUTES>\n");
    let mut attrs: Vec<&AttributeDefinition> = st.spec_attributes.iter().collect();
    if !opts.preserve_order {
        attrs.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    }
    for ad in attrs {
        encode_attribute_def(b, ad);
    }
    b.push_str("          </SPEC-ATTRIBUTES>\n");
    let _ = writeln!(b, "        </{tag}>");
}

fn encode_attribute_def(b: &mut String, ad: &AttributeDefinition) {
    let (tag, ref_tag) = match ad.kind {
        DatatypeKind::String => ("ATTRIBUTE-DEFINITION-STRING", "DATATYPE-DEFINITION-STRING-REF"),
        DatatypeKind::Integer => (
            "ATTRIBUTE-DEFINITION-INTEGER",
            "DATATYPE-DEFINITION-INTEGER-REF",
        ),
        DatatypeKind::Real => ("ATTRIBUTE-DEFINITION-REAL", "DATATYPE-DEFINITION-REAL-REF"),
        DatatypeKind::Boolean => (
            "ATTRIBUTE-DEFINITION-BOOLEAN",
            "DATATYPE-DEFINITION-BOOLEAN-REF",
        ),
        DatatypeKind::Date => ("ATTRIBUTE-DEFINITION-DATE", "DATATYPE-DEFINITION-DATE-REF"),
        DatatypeKind::Enumeration => (
            "ATTRIBUTE-DEFINITION-ENUMERATION",
            "DATATYPE-DEFINITION-ENUMERATION-REF",
        ),
        DatatypeKind::Xhtml => ("ATTRIBUTE-DEFINITION-XHTML", "DATATYPE-DEFINITION-XHTML-REF"),
    };
    let _ = write!(b, "            <{tag}");
    write_common_attrs(b, &ad.desc, &ad.identifier, &ad.last_change, &ad.long_name);
    if let Some(ed) = ad.is_editable {
        let _ = write!(b, r#" IS-EDITABLE="{ed}""#);
    }
    if ad.kind == DatatypeKind::Enumeration
        && let Some(mv) = ad.multi_valued
    {
        let _ = write!(b, r#" MULTI-VALUED="{mv}""#);
    }
    b.push_str(">\n");
    if let Some(dv) = &ad.default_value {
        b.push_str("              <DEFAULT-VALUE>\n");
        encode_attribute_value(b, dv, "                ");
        b.push_str("              </DEFAULT-VALUE>\n");
    }
    let _ = writeln!(
        b,
        "              <TYPE>\n                <{ref_tag}>{}</{ref_tag}>\n              </TYPE>",
        xml_escape_text(&ad.datatype_ref)
    );
    let _ = writeln!(b, "            </{tag}>");
}

fn encode_attribute_values(
    b: &mut String,
    vals: &[AttributeValue],
    indent: &str,
    opts: EncodeOptions,
) {
    if vals.is_empty() {
        return;
    }
    let mut list: Vec<&AttributeValue> = vals.iter().collect();
    if !opts.preserve_order {
        list.sort_by(|a, b| a.definition_ref.cmp(&b.definition_ref));
    }
    let _ = writeln!(b, "{indent}<VALUES>");
    let inner_indent = format!("{indent}  ");
    for v in list {
        encode_attribute_value(b, v, &inner_indent);
    }
    let _ = writeln!(b, "{indent}</VALUES>");
}

fn encode_attribute_value(b: &mut String, v: &AttributeValue, indent: &str) {
    match v.kind {
        DatatypeKind::String => {
            let _ = writeln!(
                b,
                r#"{indent}<ATTRIBUTE-VALUE-STRING THE-VALUE="{}">"#,
                xml_escape_attr(&v.string_value)
            );
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-STRING-REF>{}</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-STRING>");
        }
        DatatypeKind::Integer => {
            let val = v
                .integer_value
                .map(|n| n.to_string())
                .unwrap_or_default();
            let _ = writeln!(
                b,
                r#"{indent}<ATTRIBUTE-VALUE-INTEGER THE-VALUE="{}">"#,
                xml_escape_attr(&val)
            );
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-INTEGER-REF>{}</ATTRIBUTE-DEFINITION-INTEGER-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-INTEGER>");
        }
        DatatypeKind::Real => {
            let val = v.real_value.map(format_go_g).unwrap_or_default();
            let _ = writeln!(
                b,
                r#"{indent}<ATTRIBUTE-VALUE-REAL THE-VALUE="{}">"#,
                xml_escape_attr(&val)
            );
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-REAL-REF>{}</ATTRIBUTE-DEFINITION-REAL-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-REAL>");
        }
        DatatypeKind::Boolean => {
            let val = if v.boolean_value.unwrap_or(false) {
                "true"
            } else {
                "false"
            };
            let _ = writeln!(b, r#"{indent}<ATTRIBUTE-VALUE-BOOLEAN THE-VALUE="{val}">"#);
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-BOOLEAN-REF>{}</ATTRIBUTE-DEFINITION-BOOLEAN-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-BOOLEAN>");
        }
        DatatypeKind::Date => {
            let _ = writeln!(
                b,
                r#"{indent}<ATTRIBUTE-VALUE-DATE THE-VALUE="{}">"#,
                xml_escape_attr(&v.date_value)
            );
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-DATE-REF>{}</ATTRIBUTE-DEFINITION-DATE-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-DATE>");
        }
        DatatypeKind::Enumeration => {
            let _ = writeln!(b, "{indent}<ATTRIBUTE-VALUE-ENUMERATION>");
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-ENUMERATION-REF>{}</ATTRIBUTE-DEFINITION-ENUMERATION-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            if !v.enum_value_refs.is_empty() {
                let _ = writeln!(b, "{indent}  <VALUES>");
                for r in &v.enum_value_refs {
                    let _ = writeln!(
                        b,
                        "{indent}    <ENUM-VALUE-REF>{}</ENUM-VALUE-REF>",
                        xml_escape_text(r)
                    );
                }
                let _ = writeln!(b, "{indent}  </VALUES>");
            }
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-ENUMERATION>");
        }
        DatatypeKind::Xhtml => {
            if v.is_simplified {
                let _ = writeln!(b, r#"{indent}<ATTRIBUTE-VALUE-XHTML IS-SIMPLIFIED="true">"#);
            } else {
                let _ = writeln!(b, "{indent}<ATTRIBUTE-VALUE-XHTML>");
            }
            let _ = writeln!(
                b,
                "{indent}  <DEFINITION><ATTRIBUTE-DEFINITION-XHTML-REF>{}</ATTRIBUTE-DEFINITION-XHTML-REF></DEFINITION>",
                xml_escape_text(&v.definition_ref)
            );
            let _ = writeln!(b, "{indent}  <THE-VALUE>{}</THE-VALUE>", v.xhtml_value);
            if !v.simplified_value.is_empty() {
                let _ = writeln!(
                    b,
                    "{indent}  <THE-ORIGINAL-VALUE>{}</THE-ORIGINAL-VALUE>",
                    xml_escape_text(&v.simplified_value)
                );
            }
            let _ = writeln!(b, "{indent}</ATTRIBUTE-VALUE-XHTML>");
        }
    }
}

fn encode_spec_object(b: &mut String, obj: &SpecObject, opts: EncodeOptions) {
    b.push_str("        <SPEC-OBJECT");
    write_common_attrs(b, &obj.desc, &obj.identifier, &obj.last_change, &obj.long_name);
    b.push_str(">\n");
    encode_attribute_values(b, &obj.values, "          ", opts);
    let _ = writeln!(
        b,
        "          <TYPE>\n            <SPEC-OBJECT-TYPE-REF>{}</SPEC-OBJECT-TYPE-REF>\n          </TYPE>",
        xml_escape_text(&obj.type_ref)
    );
    b.push_str("        </SPEC-OBJECT>\n");
}

fn encode_spec_relation(b: &mut String, rel: &SpecRelation, opts: EncodeOptions) {
    b.push_str("        <SPEC-RELATION");
    write_common_attrs(b, &rel.desc, &rel.identifier, &rel.last_change, &rel.long_name);
    b.push_str(">\n");
    encode_attribute_values(b, &rel.values, "          ", opts);
    let _ = writeln!(
        b,
        "          <TARGET>\n            <SPEC-OBJECT-REF>{}</SPEC-OBJECT-REF>\n          </TARGET>",
        xml_escape_text(&rel.target_ref)
    );
    let _ = writeln!(
        b,
        "          <SOURCE>\n            <SPEC-OBJECT-REF>{}</SPEC-OBJECT-REF>\n          </SOURCE>",
        xml_escape_text(&rel.source_ref)
    );
    let _ = writeln!(
        b,
        "          <TYPE>\n            <SPEC-RELATION-TYPE-REF>{}</SPEC-RELATION-TYPE-REF>\n          </TYPE>",
        xml_escape_text(&rel.type_ref)
    );
    b.push_str("        </SPEC-RELATION>\n");
}

fn encode_specification(
    b: &mut String,
    spec: &Specification,
    opts: EncodeOptions,
    attr_kind_by_id: &HashMap<&str, DatatypeKind>,
) {
    b.push_str("        <SPECIFICATION");
    write_common_attrs(
        b,
        &spec.desc,
        &spec.identifier,
        &spec.last_change,
        &spec.long_name,
    );
    b.push_str(">\n");
    encode_attribute_values(b, &spec.values, "          ", opts);
    let _ = writeln!(
        b,
        "          <TYPE>\n            <SPECIFICATION-TYPE-REF>{}</SPECIFICATION-TYPE-REF>\n          </TYPE>",
        xml_escape_text(&spec.type_ref)
    );
    if !spec.children.is_empty() {
        b.push_str("          <CHILDREN>\n");
        for ch in &spec.children {
            encode_hierarchy(b, ch, "            ", attr_kind_by_id);
        }
        b.push_str("          </CHILDREN>\n");
    }
    b.push_str("        </SPECIFICATION>\n");
}

fn encode_hierarchy(
    b: &mut String,
    h: &SpecHierarchy,
    indent: &str,
    attr_kind_by_id: &HashMap<&str, DatatypeKind>,
) {
    let _ = write!(b, "{indent}<SPEC-HIERARCHY");
    write_common_attrs(b, &h.desc, &h.identifier, &h.last_change, &h.long_name);
    if let Some(ed) = h.is_editable {
        let _ = write!(b, r#" IS-EDITABLE="{ed}""#);
    }
    if let Some(ti) = h.is_table_internal {
        let _ = write!(b, r#" IS-TABLE-INTERNAL="{ti}""#);
    }
    b.push_str(">\n");
    if !h.editable_atts.is_empty() {
        let _ = writeln!(b, "{indent}  <EDITABLE-ATTS>");
        for r in &h.editable_atts {
            let ref_tag = attr_kind_by_id
                .get(r.as_str())
                .copied()
                .map(attr_def_ref_tag)
                .unwrap_or("ATTRIBUTE-DEFINITION-STRING-REF");
            let _ = writeln!(
                b,
                "{indent}    <{ref_tag}>{}</{ref_tag}>",
                xml_escape_text(r)
            );
        }
        let _ = writeln!(b, "{indent}  </EDITABLE-ATTS>");
    }
    let _ = writeln!(
        b,
        "{indent}  <OBJECT>\n{indent}    <SPEC-OBJECT-REF>{}</SPEC-OBJECT-REF>\n{indent}  </OBJECT>",
        xml_escape_text(&h.object_ref)
    );
    if !h.children.is_empty() {
        let _ = writeln!(b, "{indent}  <CHILDREN>");
        let child_indent = format!("{indent}    ");
        for ch in &h.children {
            encode_hierarchy(b, ch, &child_indent, attr_kind_by_id);
        }
        let _ = writeln!(b, "{indent}  </CHILDREN>");
    }
    let _ = writeln!(b, "{indent}</SPEC-HIERARCHY>");
}

fn encode_relation_group(b: &mut String, rg: &RelationGroup, opts: EncodeOptions) {
    b.push_str("        <RELATION-GROUP");
    write_common_attrs(b, &rg.desc, &rg.identifier, &rg.last_change, &rg.long_name);
    b.push_str(">\n");
    if !rg.spec_relation_refs.is_empty() {
        let mut refs: Vec<&str> = rg.spec_relation_refs.iter().map(String::as_str).collect();
        if !opts.preserve_order {
            refs.sort();
        }
        b.push_str("          <SPEC-RELATIONS>\n");
        for r in refs {
            let _ = writeln!(
                b,
                "            <SPEC-RELATION-REF>{}</SPEC-RELATION-REF>",
                xml_escape_text(r)
            );
        }
        b.push_str("          </SPEC-RELATIONS>\n");
    }
    let _ = writeln!(
        b,
        "          <TYPE>\n            <RELATION-GROUP-TYPE-REF>{}</RELATION-GROUP-TYPE-REF>\n          </TYPE>",
        xml_escape_text(&rg.type_ref)
    );
    if !rg.source_specification_ref.is_empty() {
        let _ = writeln!(
            b,
            "          <SOURCE-SPECIFICATION>\n            <SPECIFICATION-REF>{}</SPECIFICATION-REF>\n          </SOURCE-SPECIFICATION>",
            xml_escape_text(&rg.source_specification_ref)
        );
    }
    if !rg.target_specification_ref.is_empty() {
        let _ = writeln!(
            b,
            "          <TARGET-SPECIFICATION>\n            <SPECIFICATION-REF>{}</SPECIFICATION-REF>\n          </TARGET-SPECIFICATION>",
            xml_escape_text(&rg.target_specification_ref)
        );
    }
    b.push_str("        </RELATION-GROUP>\n");
}

pub(crate) fn attr_def_ref_tag(kind: DatatypeKind) -> &'static str {
    match kind {
        DatatypeKind::String => "ATTRIBUTE-DEFINITION-STRING-REF",
        DatatypeKind::Integer => "ATTRIBUTE-DEFINITION-INTEGER-REF",
        DatatypeKind::Real => "ATTRIBUTE-DEFINITION-REAL-REF",
        DatatypeKind::Boolean => "ATTRIBUTE-DEFINITION-BOOLEAN-REF",
        DatatypeKind::Date => "ATTRIBUTE-DEFINITION-DATE-REF",
        DatatypeKind::Enumeration => "ATTRIBUTE-DEFINITION-ENUMERATION-REF",
        DatatypeKind::Xhtml => "ATTRIBUTE-DEFINITION-XHTML-REF",
    }
}

fn write_common_attrs(
    b: &mut String,
    desc: &str,
    identifier: &str,
    last_change: &str,
    long_name: &str,
) {
    if !desc.is_empty() {
        let _ = write!(b, r#" DESC="{}""#, xml_escape_attr(desc));
    }
    let _ = write!(b, r#" IDENTIFIER="{}""#, xml_escape_attr(identifier));
    if !last_change.is_empty() {
        let _ = write!(b, r#" LAST-CHANGE="{}""#, xml_escape_attr(last_change));
    }
    if !long_name.is_empty() {
        let _ = write!(b, r#" LONG-NAME="{}""#, xml_escape_attr(long_name));
    }
}

fn write_opt_text_elem(b: &mut String, indent: &str, tag: &str, val: &str) {
    if !val.is_empty() {
        let _ = writeln!(b, "{indent}<{tag}>{}</{tag}>", xml_escape_text(val));
    }
}

/// Formats an `f64` matching Go `strconv.FormatFloat(v, 'G', -1, 64)`.
pub(crate) fn format_go_g(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v.is_sign_positive() {
            "+Inf".to_string()
        } else {
            "-Inf".to_string()
        };
    }
    if v == 0.0 {
        return if v.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let abs = v.abs();
    if !(1e-4..1e6).contains(&abs) {
        let s = format!("{v:E}");
        if let Some((mant, exp)) = s.split_once('E') {
            let clean_mant = mant.trim_end_matches('0').trim_end_matches('.');
            let exp_val: i32 = exp.parse().unwrap_or(0);
            let sign = if exp_val >= 0 { "+" } else { "-" };
            return format!("{clean_mant}E{sign}{:02}", exp_val.abs());
        }
        return s;
    }
    format!("{v}")
}

/// Escapes XML text content (matching Go `xml.EscapeText`, including whitespace entities).
pub(crate) fn xml_escape_text(s: &str) -> String {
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

pub(crate) fn xml_escape_attr(s: &str) -> String {
    xml_escape_text(s)
}
