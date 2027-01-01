//! Configurable ReqIF mapping profiles (`omg_standard` / `polarion_doors_compat`),
//! extension parsing/building, `map_document`, and `build_document` mirroring
//! `transfer/reqif/mapping.go`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;

use kdoc_transfer::{BlockIdAllocator, ImageRasterizer, sha256_prefix_hex};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ReqIFError;
use crate::AssetFingerprint;
use crate::date::normalize_date_utc;
use crate::model::{
    AttributeDefinition, AttributeValue, ConversionWarning,
    DOORS_REQIF_NAMESPACE, DatatypeDefinition, DatatypeKind, Document, EnumValue, Header,
    REQIF_NAMESPACE, RawXmlFragment, RelationGroup, SpecHierarchy, SpecObject, SpecRelation,
    SpecType, SpecTypeKind, Specification,
};
use crate::xhtml_kdoc::{
    AssetResolverFn, KDocToXHTMLOptions, MediaResource, XHTMLToKDocOptions, kdoc_to_xhtml,
    xhtml_to_kdoc,
};
use crate::xml_decode::local_name_of;
use crate::xml_encode::xml_escape_text;
use kdoc_transfer::RoleKind;

pub const DOCFABRIC_REQIF_NAMESPACE: &str = "https://docfabric.dev/reqif/xmlns/1.0";
const MAX_EXTENSION_TOKENS: usize = 100_000;

/// Built-in or custom ReqIF mapping preset.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresetKind {
    #[default]
    #[serde(rename = "omg_standard")]
    OmgStandard,
    #[serde(rename = "polarion_doors_compat")]
    PolarionDoorsCompat,
    #[serde(rename = "custom")]
    Custom,
}

impl PresetKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OmgStandard => "omg_standard",
            Self::PolarionDoorsCompat => "polarion_doors_compat",
            Self::Custom => "custom",
        }
    }
}

/// Maps one ReqIF attribute definition LONG-NAME/ID to a host field name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributeMapping {
    pub target_field: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
}

/// Configurable type, attribute, enum, and extension handling rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingProfile {
    pub profile_id: String,
    pub preset: PresetKind,
    pub object_type_map: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub object_type_roles: BTreeMap<String, RoleKind>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub default_counts_in_coverage_by_role: BTreeMap<String, bool>,
    pub relation_type_map: BTreeMap<String, String>,
    pub attribute_map_by_type: BTreeMap<String, BTreeMap<String, AttributeMapping>>,
    pub enum_match_mode: String,
    pub missing_schema_policy: String,
    pub missing_object_policy: String,
    pub preserve_unknown_tool_extensions: bool,
    pub emit_readonly_hints: bool,
}

pub fn default_counts_in_coverage(role: &RoleKind) -> bool {
    role.default_counts_in_coverage()
}

/// Default OMG ReqIF 1.2 profile (`ReqIF.Name` for requirements, `ReqIF.ChapterName` for headings).
pub fn omg_standard_profile() -> MappingProfile {
    let mut object_type_map = BTreeMap::new();
    let mut object_type_roles = BTreeMap::new();
    for (label, mapped, role) in [
        ("Heading", "heading", RoleKind::Heading),
        ("Requirement", "requirement", RoleKind::Requirement),
        ("System Requirement", "requirement", RoleKind::Requirement),
        ("Software Requirement", "requirement", RoleKind::Requirement),
        ("Interface Requirement", "interface_req", RoleKind::InterfaceReq),
        ("Design Item", "design_item", RoleKind::DesignItem),
        ("Information", "information", RoleKind::Information),
        ("Test Case", "testcase", RoleKind::TestCase),
        ("System Test Case", "testcase", RoleKind::TestCase),
        ("Risk", "risk", RoleKind::Risk),
        ("Hazard", "risk", RoleKind::Risk),
        ("Issue", "issue", RoleKind::Issue),
        ("Defect", "issue", RoleKind::Issue),
        ("Change Request", "change_request", RoleKind::ChangeRequest),
        ("Task", "task", RoleKind::Task),
        ("Component", "component", RoleKind::Component),
        ("Architecture Element", "component", RoleKind::Component),
    ] {
        object_type_map.insert(label.to_string(), mapped.to_string());
        object_type_roles.insert(label.to_string(), role);
    }

    let mut coverage = BTreeMap::new();
    for (r, v) in [
        ("requirement", true),
        ("interface_req", true),
        ("heading", false),
        ("design_item", false),
        ("information", false),
        ("testcase", false),
        ("risk", false),
        ("issue", false),
        ("change_request", false),
        ("task", false),
        ("component", false),
    ] {
        coverage.insert(r.to_string(), v);
    }

    let mut relation_type_map = BTreeMap::new();
    for rel in [
        "allocated_to",
        "exposes",
        "consumes",
        "derives_from",
        "has_hazard",
        "mitigates",
        "realized_by",
        "verifies",
        "triggered_by",
        "affects",
        "refines",
        "satisfies",
    ] {
        relation_type_map.insert(rel.to_string(), rel.to_string());
    }

    let mut heading_attrs = BTreeMap::new();
    heading_attrs.insert("ReqIF.ChapterName".into(), am("title", false));
    heading_attrs.insert("ReqIF.ForeignID".into(), am("foreignKey", false));
    heading_attrs.insert("ReqIF.Text".into(), am("bodyKdoc", false));
    heading_attrs.insert("ReqIF.ForeignCreatedBy".into(), am("createdBy", true));
    heading_attrs.insert("ReqIF.ForeignCreatedOn".into(), am("createdOn", true));

    let mut star_attrs = BTreeMap::new();
    star_attrs.insert("ReqIF.Name".into(), am("title", false));
    star_attrs.insert("ReqIF.ChapterName".into(), am("title", false));
    star_attrs.insert("ReqIF.Text".into(), am("bodyKdoc", false));
    star_attrs.insert("ReqIF.ForeignID".into(), am("foreignKey", false));
    star_attrs.insert("ReqIF.ForeignCreatedBy".into(), am("createdBy", true));
    star_attrs.insert("ReqIF.ForeignCreatedOn".into(), am("createdOn", true));
    star_attrs.insert("ReqIF.ForeignModifiedBy".into(), am("modifiedBy", true));
    star_attrs.insert("ReqIF.ForeignModifiedOn".into(), am("modifiedOn", true));

    let mut attribute_map_by_type = BTreeMap::new();
    attribute_map_by_type.insert("heading".to_string(), heading_attrs);
    attribute_map_by_type.insert("*".to_string(), star_attrs);

    MappingProfile {
        profile_id: "omg_standard".to_string(),
        preset: PresetKind::OmgStandard,
        object_type_map,
        object_type_roles,
        default_counts_in_coverage_by_role: coverage,
        relation_type_map,
        attribute_map_by_type,
        enum_match_mode: "identifier_or_key".to_string(),
        missing_schema_policy: "ignore_with_warning".to_string(),
        missing_object_policy: "ignore".to_string(),
        preserve_unknown_tool_extensions: true,
        emit_readonly_hints: false,
    }
}

/// Compatibility profile for Siemens Polarion ALM and IBM DOORS Classic.
pub fn polarion_doors_compat_profile() -> MappingProfile {
    let mut p = omg_standard_profile();
    p.profile_id = "polarion_doors_compat".to_string();
    p.preset = PresetKind::PolarionDoorsCompat;
    p.emit_readonly_hints = true;
    p.preserve_unknown_tool_extensions = true;
    p.object_type_map
        .insert("Polarion Live Document".into(), "specification".into());
    p.object_type_map
        .insert("Software Test Case".into(), "testcase".into());
    p.object_type_roles
        .insert("Software Test Case".into(), RoleKind::TestCase);
    p
}

fn am(target: &str, read_only: bool) -> AttributeMapping {
    AttributeMapping {
        target_field: target.to_string(),
        read_only,
    }
}

/// Recommends `PolarionDoorsCompat` vs `OmgStandard` from headers, datatype IDs,
/// tool extensions, and spec type attribute conventions.
pub fn detect_preset(doc: &Document) -> PresetKind {
    let tool_lower = format!("{} {}", doc.header.source_tool_id, doc.header.reqif_tool_id)
        .to_ascii_lowercase();
    if tool_lower.contains("polarion") || tool_lower.contains("doors") {
        return PresetKind::PolarionDoorsCompat;
    }
    for dt in &doc.content.datatypes {
        if dt.identifier.to_ascii_lowercase().starts_with("polarion_") {
            return PresetKind::PolarionDoorsCompat;
        }
    }
    for ext in &doc.tool_extensions {
        if ext.inner_xml.contains("DOORS-RIF-DEFINITION")
            || ext.inner_xml.contains("POLARION-REQIF-DEFINITION")
            || ext.inner_xml.contains("READONLY-ATTRIBUTES")
        {
            return PresetKind::PolarionDoorsCompat;
        }
    }
    for st in &doc.content.spec_types {
        if st.kind != SpecTypeKind::SpecObject || st.long_name.eq_ignore_ascii_case("Heading") {
            continue;
        }
        let has_chapter = st
            .spec_attributes
            .iter()
            .any(|a| a.long_name == "ReqIF.ChapterName");
        let has_name = st
            .spec_attributes
            .iter()
            .any(|a| a.long_name == "ReqIF.Name");
        if has_chapter && !has_name {
            return PresetKind::PolarionDoorsCompat;
        }
    }
    PresetKind::OmgStandard
}

/// Extracts all attribute definition IDs listed in `<READONLY-ATTRIBUTES>`.
pub fn extract_readonly_attribute_refs(doc: &Document) -> HashSet<String> {
    let mut out = HashSet::new();
    for ext in &doc.tool_extensions {
        if !ext.inner_xml.contains("READONLY-ATTRIBUTES") {
            continue;
        }
        let wrapped = format!("<__ext>{}</__ext>", ext.inner_xml);
        let mut reader = Reader::from_str(&wrapped);
        reader.config_mut().check_end_names = false;
        let mut in_ro = 0usize;
        let mut capture = false;
        let mut buf_text = String::new();
        let mut tokens = 0usize;
        loop {
            match reader.read_event() {
                Ok(Event::Eof) | Err(_) => break,
                Ok(ev) => {
                    tokens += 1;
                    if tokens > MAX_EXTENSION_TOKENS {
                        break;
                    }
                    match ev {
                        Event::Start(e) => {
                            let local = local_name_of(e.name().as_ref());
                            if local == "READONLY-ATTRIBUTES" {
                                in_ro += 1;
                            } else if in_ro > 0 && local.starts_with("ATTRIBUTE-DEFINITION-") {
                                capture = true;
                                buf_text.clear();
                            }
                        }
                        Event::End(e) => {
                            let local = local_name_of(e.name().as_ref());
                            if local == "READONLY-ATTRIBUTES" {
                                in_ro = in_ro.saturating_sub(1);
                            } else if capture && local.starts_with("ATTRIBUTE-DEFINITION-") {
                                let t = buf_text.trim();
                                if !t.is_empty() {
                                    out.insert(t.to_string());
                                }
                                capture = false;
                                buf_text.clear();
                            }
                        }
                        Event::Text(t) if capture => {
                            if let Ok(s) = t.decode() {
                                buf_text.push_str(&s);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

/// Extracts `SPECIFICATION-REF -> VIEW-KIND` entries from `<DF-SPEC-VIEW-MAP>`.
pub fn extract_spec_view_kinds(doc: &Document) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for ext in &doc.tool_extensions {
        if !ext.inner_xml.contains("DF-SPEC-VIEW-MAP") {
            continue;
        }
        let wrapped = format!("<__ext>{}</__ext>", ext.inner_xml);
        let mut reader = Reader::from_str(&wrapped);
        reader.config_mut().check_end_names = false;
        let mut in_map = false;
        let mut tokens = 0usize;
        loop {
            match reader.read_event() {
                Ok(Event::Eof) | Err(_) => break,
                Ok(ev) => {
                    tokens += 1;
                    if tokens > MAX_EXTENSION_TOKENS {
                        break;
                    }
                    match ev {
                        Event::Start(e) | Event::Empty(e) => {
                            let local = local_name_of(e.name().as_ref());
                            if local == "DF-SPEC-VIEW-MAP" {
                                in_map = true;
                            } else if in_map && local == "SPEC-VIEW" {
                                let mut spec_ref = String::new();
                                let mut view_kind = String::new();
                                for a in e.attributes().flatten() {
                                    let k = local_name_of(a.key.as_ref());
                                    let v = a
                                        .normalized_value(quick_xml::XmlVersion::Explicit1_0)
                                        .unwrap_or_default();
                                    match k.as_str() {
                                        "SPECIFICATION-REF" => spec_ref = v.trim().to_string(),
                                        "VIEW-KIND" => view_kind = v.trim().to_ascii_lowercase(),
                                        _ => {}
                                    }
                                }
                                if !spec_ref.is_empty()
                                    && matches!(
                                        view_kind.as_str(),
                                        "functional" | "logical" | "physical"
                                    )
                                {
                                    out.insert(spec_ref, view_kind);
                                }
                            }
                        }
                        Event::End(e) => {
                            if local_name_of(e.name().as_ref()) == "DF-SPEC-VIEW-MAP" {
                                in_map = false;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

pub fn build_spec_view_map_extension(view_kinds: &BTreeMap<String, String>) -> RawXmlFragment {
    let mut b = String::new();
    let _ = write!(
        b,
        r#"<DF-SPEC-VIEW-MAP xmlns="{DOCFABRIC_REQIF_NAMESPACE}">"#
    );
    for (spec_id, kind) in view_kinds {
        if !spec_id.is_empty() && !kind.is_empty() {
            let _ = write!(
                b,
                r#"<SPEC-VIEW SPECIFICATION-REF="{}" VIEW-KIND="{}"/>"#,
                xml_escape_text(spec_id),
                xml_escape_text(kind)
            );
        }
    }
    b.push_str("</DF-SPEC-VIEW-MAP>");
    RawXmlFragment { inner_xml: b }
}

pub fn build_readonly_attributes_extension(defs: &[AttributeDefinition]) -> RawXmlFragment {
    let mut sorted: Vec<&AttributeDefinition> = defs.iter().collect();
    sorted.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    let mut b = String::new();
    let _ = write!(
        b,
        r#"<READONLY-ATTRIBUTES xmlns="{DOORS_REQIF_NAMESPACE}">"#
    );
    for ad in sorted {
        if ad.identifier.is_empty() {
            continue;
        }
        let ref_tag = crate::xml_encode::attr_def_ref_tag(ad.kind);
        let _ = write!(
            b,
            r#"<{ref_tag} xmlns="{REQIF_NAMESPACE}">{}</{ref_tag}>"#,
            xml_escape_text(&ad.identifier)
        );
    }
    b.push_str("</READONLY-ATTRIBUTES>");
    RawXmlFragment { inner_xml: b }
}

#[derive(Debug, Clone, Default)]
pub struct AttributeMeta {
    pub kind: DatatypeKind,
    pub accuracy: Option<i32>,
    pub is_editable: bool,
    pub multi_valued: bool,
}

#[derive(Default)]
pub struct MapOptions<'a> {
    pub package_files: Option<&'a HashMap<String, Vec<u8>>>,
    pub known_fingerprints: Option<&'a HashMap<String, AssetFingerprint>>,
    pub base_reqif_path: String,
    pub rasterizer: Option<&'a dyn ImageRasterizer>,
}

/// Host-agnostic representation produced by applying a `MappingProfile`.
#[derive(Debug, Clone, Default)]
pub struct MappedDocument {
    pub header: Header,
    pub preset: PresetKind,
    pub objects: Vec<MappedObject>,
    pub relations: Vec<MappedRelation>,
    pub specifications: Vec<MappedSpecification>,
    pub relation_groups: Vec<MappedRelationGroup>,
    pub readonly_attr_refs: HashSet<String>,
    pub attr_meta_by_type: BTreeMap<String, BTreeMap<String, AttributeMeta>>,
    pub tool_extensions: Vec<RawXmlFragment>,
    pub media_files: HashMap<String, Vec<u8>>,
    pub asset_fingerprints: HashMap<String, AssetFingerprint>,
    pub warnings: Vec<ConversionWarning>,
}

#[derive(Debug, Clone, Default)]
pub struct MappedObject {
    pub id: String,
    pub type_id: String,
    pub type_name: String,
    pub role_kind: RoleKind,
    pub foreign_key: String,
    pub title: String,
    pub body_kdoc: Option<Value>,
    pub raw_xhtml: String,
    pub created_by: String,
    pub created_on: String,
    pub modified_by: String,
    pub modified_on: String,
    pub last_change: String,
    pub attributes: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct MappedSpecification {
    pub id: String,
    pub long_name: String,
    pub type_id: String,
    pub spec_type_name: String,
    pub view_kind: String,
    pub children: Vec<MappedHierarchyNode>,
}

#[derive(Debug, Clone, Default)]
pub struct MappedHierarchyNode {
    pub id: String,
    pub object_id: String,
    pub instance_key: String,
    pub is_editable: Option<bool>,
    pub children: Vec<MappedHierarchyNode>,
}

#[derive(Debug, Clone, Default)]
pub struct MappedRelation {
    pub id: String,
    pub type_id: String,
    pub type_name: String,
    pub source_id: String,
    pub target_id: String,
    pub attributes: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default)]
pub struct MappedRelationGroup {
    pub id: String,
    pub long_name: String,
    pub type_id: String,
    pub source_spec_id: String,
    pub target_spec_id: String,
    pub relation_ids: Vec<String>,
}

pub fn map_document(
    doc: &Document,
    profile: &MappingProfile,
    pkg_files: Option<&HashMap<String, Vec<u8>>>,
) -> Result<MappedDocument, ReqIFError> {
    map_document_with_options(
        doc,
        profile,
        MapOptions {
            package_files: pkg_files,
            ..Default::default()
        },
    )
}

pub fn map_document_with_options(
    doc: &Document,
    profile: &MappingProfile,
    opts: MapOptions<'_>,
) -> Result<MappedDocument, ReqIFError> {
    let mut res = MappedDocument {
        header: doc.header.clone(),
        preset: profile.preset.clone(),
        readonly_attr_refs: extract_readonly_attribute_refs(doc),
        media_files: opts.package_files.cloned().unwrap_or_default(),
        ..Default::default()
    };
    if profile.preserve_unknown_tool_extensions && !doc.tool_extensions.is_empty() {
        res.tool_extensions = doc.tool_extensions.clone();
    }

    let datatypes: HashMap<&str, &DatatypeDefinition> = doc
        .content
        .datatypes
        .iter()
        .map(|d| (d.identifier.as_str(), d))
        .collect();
    let spec_types: HashMap<&str, &SpecType> = doc
        .content
        .spec_types
        .iter()
        .map(|s| (s.identifier.as_str(), s))
        .collect();
    let mut attr_defs: HashMap<&str, &AttributeDefinition> = HashMap::new();
    for st in &doc.content.spec_types {
        for ad in &st.spec_attributes {
            attr_defs.insert(ad.identifier.as_str(), ad);
        }
    }

    let mut id_alloc = BlockIdAllocator::new();
    for obj in &doc.content.spec_objects {
        let st = spec_types.get(obj.type_ref.as_str()).copied();
        let type_name = st.map(|s| s.long_name.clone()).unwrap_or_default();
        let mut mapped_type = lookup_type(&profile.object_type_map, &obj.type_ref, &type_name);
        if mapped_type.is_empty() {
            mapped_type = obj.type_ref.clone();
            res.warnings.push(ConversionWarning {
                code: "unmapped_spec_object_type".to_string(),
                message: format!(
                    "unmapped SPEC-OBJECT-TYPE {:?} ({type_name:?})",
                    obj.type_ref
                ),
                block_id: obj.identifier.clone(),
                path: String::new(),
            });
        }
        let role = lookup_role(
            &profile.object_type_roles,
            &obj.type_ref,
            &type_name,
            &mapped_type,
        );

        let mut mo = MappedObject {
            id: obj.identifier.clone(),
            type_id: mapped_type.clone(),
            type_name: type_name.clone(),
            role_kind: role.clone(),
            last_change: obj.last_change.clone(),
            ..Default::default()
        };

        // Populate attribute metadata (including Polarion IsEditable==true exception).
        if let Some(st) = st {
            let meta_map = res
                .attr_meta_by_type
                .entry(mapped_type.clone())
                .or_default();
            for ad in &st.spec_attributes {
                let is_ro_ref = res.readonly_attr_refs.contains(&ad.identifier);
                let polarion_editable_override = profile.preset == PresetKind::PolarionDoorsCompat
                    && ad.is_editable == Some(true)
                    && matches!(
                        ad.long_name.as_str(),
                        "ReqIF.Text" | "ReqIF.Name" | "ReqIF.ChapterName"
                    );
                let is_editable = match ad.is_editable {
                    Some(false) => false,
                    _ => polarion_editable_override || !is_ro_ref,
                };
                let accuracy = datatypes
                    .get(ad.datatype_ref.as_str())
                    .and_then(|dt| dt.accuracy);
                meta_map.insert(
                    ad.long_name.clone(),
                    AttributeMeta {
                        kind: ad.kind,
                        accuracy,
                        is_editable,
                        multi_valued: ad.multi_valued.unwrap_or(false),
                    },
                );
                if let Some(m) = lookup_attr_mapping(profile, &mapped_type, &ad.long_name) {
                    meta_map
                        .entry(m.target_field.clone())
                        .or_insert(AttributeMeta {
                            kind: ad.kind,
                            accuracy,
                            is_editable: is_editable && !m.read_only,
                            multi_valued: ad.multi_valued.unwrap_or(false),
                        });
                }
            }
        }

        let mut title_name = String::new();
        let mut title_chapter = String::new();
        for val in &obj.values {
            let ad = attr_defs.get(val.definition_ref.as_str()).copied();
            let ad_name = ad.map(|a| a.long_name.as_str()).unwrap_or(&val.definition_ref);
            let dt = ad.and_then(|a| datatypes.get(a.datatype_ref.as_str()).copied());
            let multi = ad.and_then(|a| a.multi_valued).unwrap_or(false);

            match ad_name {
                "ReqIF.Name" => {
                    title_name = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    continue;
                }
                "ReqIF.ChapterName" => {
                    title_chapter = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    continue;
                }
                "ReqIF.ForeignID" => {
                    mo.foreign_key = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    continue;
                }
                "ReqIF.ForeignCreatedBy" => {
                    mo.created_by = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    continue;
                }
                "ReqIF.ForeignCreatedOn" => {
                    let raw = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    mo.created_on = normalize_date_utc(&raw).unwrap_or(raw);
                    continue;
                }
                "ReqIF.ForeignModifiedBy" => {
                    mo.modified_by = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    continue;
                }
                "ReqIF.ForeignModifiedOn" => {
                    let raw = extract_string_like(val, dt, multi, &profile.enum_match_mode);
                    mo.modified_on = normalize_date_utc(&raw).unwrap_or(raw);
                    continue;
                }
                _ => {}
            }

            let mapping = lookup_attr_mapping(profile, &mapped_type, ad_name);
            let target = mapping.map(|m| m.target_field.as_str()).unwrap_or(ad_name);
            if target == "bodyKdoc" || (ad_name == "ReqIF.Text" && val.kind == DatatypeKind::Xhtml)
            {
                mo.raw_xhtml = val.xhtml_value.clone();
                let conv = xhtml_to_kdoc(
                    &val.xhtml_value,
                    XHTMLToKDocOptions {
                        base_reqif_path: opts.base_reqif_path.clone(),
                        package_files: opts.package_files,
                        known_fingerprints: opts.known_fingerprints,
                        rasterizer: opts.rasterizer,
                        id_allocator: Some(&mut id_alloc),
                    },
                )?;
                mo.body_kdoc = Some(conv.body);
                for m in conv.media {
                    res.asset_fingerprints
                        .insert(m.asset_id, m.fingerprint);
                }
                res.warnings.extend(conv.warnings);
                continue;
            }
            let decoded = decode_mapped_value(val, dt, multi, &profile.enum_match_mode);
            if target == "title" {
                if let Some(s) = decoded.as_str() {
                    if ad_name == "ReqIF.ChapterName" {
                        title_chapter = s.to_string();
                    } else {
                        title_name = s.to_string();
                    }
                }
            } else {
                mo.attributes.insert(target.to_string(), decoded);
            }
        }

        let prefer_chapter =
            role == RoleKind::Heading || profile.preset == PresetKind::PolarionDoorsCompat;
        mo.title = if prefer_chapter {
            if !title_chapter.is_empty() {
                title_chapter
            } else {
                title_name
            }
        } else if !title_name.is_empty() {
            title_name
        } else {
            title_chapter
        };
        if mo.title.is_empty() && !obj.long_name.is_empty() {
            mo.title = obj.long_name.clone();
        }
        res.objects.push(mo);
    }

    for rel in &doc.content.spec_relations {
        let st = spec_types.get(rel.type_ref.as_str()).copied();
        let type_name = st.map(|s| s.long_name.clone()).unwrap_or_default();
        let mut mapped_type = lookup_type(&profile.relation_type_map, &rel.type_ref, &type_name);
        if mapped_type.is_empty() {
            mapped_type = if !type_name.is_empty() {
                type_name.clone()
            } else {
                rel.type_ref.clone()
            };
        }
        let mut mr = MappedRelation {
            id: rel.identifier.clone(),
            type_id: mapped_type,
            type_name,
            source_id: rel.source_ref.clone(),
            target_id: rel.target_ref.clone(),
            attributes: BTreeMap::new(),
        };
        for val in &rel.values {
            let ad = attr_defs.get(val.definition_ref.as_str()).copied();
            let ad_name = ad.map(|a| a.long_name.as_str()).unwrap_or(&val.definition_ref);
            let dt = ad.and_then(|a| datatypes.get(a.datatype_ref.as_str()).copied());
            let multi = ad.and_then(|a| a.multi_valued).unwrap_or(false);
            mr.attributes.insert(
                ad_name.to_string(),
                decode_mapped_value(val, dt, multi, &profile.enum_match_mode),
            );
        }
        res.relations.push(mr);
    }

    let ext_view_kinds = extract_spec_view_kinds(doc);
    for spec in &doc.content.specifications {
        let spec_type_name = spec_types
            .get(spec.type_ref.as_str())
            .map(|s| s.long_name.clone())
            .unwrap_or_default();
        let view_kind = ext_view_kinds
            .get(&spec.identifier)
            .cloned()
            .unwrap_or_else(|| infer_arch_view_kind_exact(&spec.type_ref, &spec_type_name));
        res.specifications.push(MappedSpecification {
            id: spec.identifier.clone(),
            long_name: spec.long_name.clone(),
            type_id: spec.type_ref.clone(),
            spec_type_name,
            view_kind,
            children: spec.children.iter().map(map_hierarchy_node).collect(),
        });
    }

    for rg in &doc.content.spec_relation_groups {
        res.relation_groups.push(MappedRelationGroup {
            id: rg.identifier.clone(),
            long_name: rg.long_name.clone(),
            type_id: rg.type_ref.clone(),
            source_spec_id: rg.source_specification_ref.clone(),
            target_spec_id: rg.target_specification_ref.clone(),
            relation_ids: rg.spec_relation_refs.clone(),
        });
    }

    Ok(res)
}

fn map_hierarchy_node(h: &SpecHierarchy) -> MappedHierarchyNode {
    MappedHierarchyNode {
        id: h.identifier.clone(),
        object_id: h.object_ref.clone(),
        instance_key: h.long_name.clone(),
        is_editable: h.is_editable,
        children: h.children.iter().map(map_hierarchy_node).collect(),
    }
}

fn infer_arch_view_kind_exact(type_ref: &str, type_name: &str) -> String {
    match type_ref.trim().to_ascii_lowercase().as_str() {
        "st_arch_functional" => return "functional".to_string(),
        "st_arch_logical" => return "logical".to_string(),
        "st_arch_physical" => return "physical".to_string(),
        _ => {}
    }
    match type_name.trim().to_ascii_lowercase().as_str() {
        "fbs-view" => "functional".to_string(),
        "lbs-view" => "logical".to_string(),
        "pbs-view" => "physical".to_string(),
        _ => String::new(),
    }
}

fn lookup_type(map: &BTreeMap<String, String>, id: &str, long_name: &str) -> String {
    if let Some(v) = map.get(id) {
        return v.clone();
    }
    if !long_name.is_empty()
        && let Some(v) = map.get(long_name)
    {
        return v.clone();
    }
    for (k, v) in map {
        if (!id.is_empty() && k.eq_ignore_ascii_case(id))
            || (!long_name.is_empty() && k.eq_ignore_ascii_case(long_name))
        {
            return v.clone();
        }
    }
    String::new()
}

fn lookup_role(
    map: &BTreeMap<String, RoleKind>,
    id: &str,
    long_name: &str,
    mapped_type: &str,
) -> RoleKind {
    for cand in [id, long_name, mapped_type] {
        if cand.is_empty() {
            continue;
        }
        if let Some(r) = map.get(cand) {
            return r.clone();
        }
        for (k, r) in map {
            if k.eq_ignore_ascii_case(cand) {
                return r.clone();
            }
        }
    }
    let lower = long_name.to_ascii_lowercase();
    if lower.contains("heading") {
        RoleKind::Heading
    } else if lower.contains("interface") {
        RoleKind::InterfaceReq
    } else if lower.contains("design") {
        RoleKind::DesignItem
    } else if lower.contains("info") {
        RoleKind::Information
    } else if lower.contains("test") {
        RoleKind::TestCase
    } else if lower.contains("risk") || lower.contains("hazard") {
        RoleKind::Risk
    } else if lower.contains("change") {
        RoleKind::ChangeRequest
    } else if lower.contains("task") {
        RoleKind::Task
    } else if lower.contains("component") || lower.contains("architecture") {
        RoleKind::Component
    } else if lower.contains("issue") || lower.contains("defect") {
        RoleKind::Issue
    } else {
        RoleKind::Requirement
    }
}

fn lookup_attr_mapping<'a>(
    profile: &'a MappingProfile,
    mapped_type: &str,
    attr_name: &str,
) -> Option<&'a AttributeMapping> {
    if let Some(by_type) = profile.attribute_map_by_type.get(mapped_type)
        && let Some(m) = by_type.get(attr_name)
    {
        return Some(m);
    }
    profile
        .attribute_map_by_type
        .get("*")
        .and_then(|star| star.get(attr_name))
}

fn resolve_enum_label(ev: &EnumValue, mode: &str) -> String {
    if mode == "long_name" && !ev.long_name.is_empty() {
        return ev.long_name.clone();
    }
    if !ev.key.is_empty() {
        ev.key.clone()
    } else if !ev.long_name.is_empty() {
        ev.long_name.clone()
    } else {
        ev.identifier.clone()
    }
}

fn decode_mapped_value(
    val: &AttributeValue,
    dt: Option<&DatatypeDefinition>,
    multi_valued: bool,
    enum_mode: &str,
) -> Value {
    match val.kind {
        DatatypeKind::String => Value::String(val.string_value.clone()),
        DatatypeKind::Integer => val.integer_value.map(|n| json!(n)).unwrap_or(Value::Null),
        DatatypeKind::Real => val.real_value.map(|f| json!(f)).unwrap_or(Value::Null),
        DatatypeKind::Boolean => val.boolean_value.map(Value::Bool).unwrap_or(Value::Null),
        DatatypeKind::Date => Value::String(
            normalize_date_utc(&val.date_value).unwrap_or_else(|_| val.date_value.clone()),
        ),
        DatatypeKind::Enumeration => {
            let labels: Vec<String> = val
                .enum_value_refs
                .iter()
                .map(|r| {
                    if let Some(dt_def) = dt
                        && let Some(ev) = dt_def
                            .specified_values
                            .iter()
                            .find(|e| e.identifier == *r || (!e.key.is_empty() && e.key == *r))
                    {
                        resolve_enum_label(ev, enum_mode)
                    } else {
                        r.clone()
                    }
                })
                .collect();
            if multi_valued {
                json!(labels)
            } else {
                Value::String(labels.into_iter().next().unwrap_or_default())
            }
        }
        DatatypeKind::Xhtml => Value::String(val.xhtml_value.clone()),
    }
}

fn extract_string_like(
    val: &AttributeValue,
    dt: Option<&DatatypeDefinition>,
    multi_valued: bool,
    enum_mode: &str,
) -> String {
    match decode_mapped_value(val, dt, multi_valued, enum_mode) {
        Value::String(s) => s,
        Value::Array(arr) => arr
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Output of `build_document`.
#[derive(Debug, Clone, Default)]
pub struct BuildDocumentOutput {
    pub document: Document,
    pub media_files: HashMap<String, Vec<u8>>,
    pub warnings: Vec<ConversionWarning>,
}

/// Options for `build_document`.
#[derive(Default)]
pub struct BuildDocumentOptions<'a> {
    pub assets: Option<&'a HashMap<String, MediaResource>>,
    pub resolve_asset: Option<&'a AssetResolverFn<'a>>,
    pub mermaid_renders: Option<&'a HashMap<String, MediaResource>>,
    pub drawings: Option<&'a HashMap<String, MediaResource>>,
    pub rasterizer: Option<&'a dyn ImageRasterizer>,
    pub rasterize_svg: bool,
    pub strict_no_class: bool,
}

#[derive(Default)]
struct AttrTypeStats {
    saw_int: bool,
    saw_float: bool,
    saw_bool: bool,
    saw_str_slice: bool,
    saw_other: bool,
    enum_values: BTreeSet<String>,
}

impl AttrTypeStats {
    fn observe(&mut self, v: &Value) {
        match v {
            Value::Null => {}
            Value::Bool(_) => self.saw_bool = true,
            Value::Number(n) => {
                if n.is_i64() || n.is_u64() {
                    self.saw_int = true;
                } else {
                    self.saw_float = true;
                }
            }
            Value::Array(arr) => {
                if !arr.is_empty() && arr.iter().all(Value::is_string) {
                    self.saw_str_slice = true;
                    for s in arr.iter().filter_map(Value::as_str) {
                        self.enum_values.insert(s.to_string());
                    }
                } else if !arr.is_empty() {
                    self.saw_other = true;
                }
            }
            _ => self.saw_other = true,
        }
    }

    fn resolve_kind(&self) -> (DatatypeKind, bool) {
        let num_family = self.saw_int || self.saw_float;
        let kind_count = usize::from(num_family)
            + usize::from(self.saw_bool)
            + usize::from(self.saw_str_slice)
            + usize::from(self.saw_other);
        if kind_count > 1 {
            return (DatatypeKind::String, true);
        }
        if self.saw_float {
            (DatatypeKind::Real, false)
        } else if self.saw_int {
            (DatatypeKind::Integer, false)
        } else if self.saw_bool {
            (DatatypeKind::Boolean, false)
        } else if self.saw_str_slice {
            (DatatypeKind::Enumeration, false)
        } else {
            (DatatypeKind::String, false)
        }
    }
}

/// Converts a `MappedDocument` back into a canonical OMG ReqIF 1.2 `Document`.
pub fn build_document(
    mapped: &MappedDocument,
    profile: &MappingProfile,
    opts: BuildDocumentOptions<'_>,
) -> Result<BuildDocumentOutput, ReqIFError> {
    let mut doc = Document {
        header: mapped.header.clone(),
        ..Default::default()
    };
    if doc.header.identifier.is_empty() {
        doc.header.identifier = "df-reqif-header".to_string();
    }
    if doc.header.reqif_version.is_empty() {
        doc.header.reqif_version = "1.0".to_string();
    }

    // Core shared datatypes.
    let mut dt_str = DatatypeDefinition::new(DatatypeKind::String, "dt-string");
    dt_str.long_name = "String".to_string();
    let mut dt_int = DatatypeDefinition::new(DatatypeKind::Integer, "dt-integer");
    dt_int.long_name = "Integer".to_string();
    let mut dt_real = DatatypeDefinition::new(DatatypeKind::Real, "dt-real");
    dt_real.long_name = "Real".to_string();
    let mut dt_bool = DatatypeDefinition::new(DatatypeKind::Boolean, "dt-boolean");
    dt_bool.long_name = "Boolean".to_string();
    let mut dt_date = DatatypeDefinition::new(DatatypeKind::Date, "dt-date");
    dt_date.long_name = "Date".to_string();
    let mut dt_xhtml = DatatypeDefinition::new(DatatypeKind::Xhtml, "dt-xhtml");
    dt_xhtml.long_name = "XHTML".to_string();

    doc.content.datatypes.extend([
        dt_str, dt_int, dt_real, dt_bool, dt_date, dt_xhtml,
    ]);

    let mut warnings: Vec<ConversionWarning> = Vec::new();
    let mut media_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut used_media_paths: HashSet<String> = HashSet::new();
    let mut readonly_defs: Vec<AttributeDefinition> = Vec::new();
    let mut seen_attr_ids: HashSet<String> = HashSet::new();

    // Prescan custom attribute types across objects per spec type.
    let mut obj_custom_stats: BTreeMap<String, BTreeMap<String, AttrTypeStats>> = BTreeMap::new();
    let mut obj_type_role: BTreeMap<String, RoleKind> = BTreeMap::new();
    for obj in &mapped.objects {
        let type_key = if obj.type_id.is_empty() {
            if obj.role_kind.is_empty() {
                "requirement".to_string()
            } else {
                obj.role_kind.as_str().to_string()
            }
        } else {
            obj.type_id.clone()
        };
        obj_type_role
            .entry(type_key.clone())
            .or_insert_with(|| obj.role_kind.clone());
        let stats_map = obj_custom_stats.entry(type_key).or_default();
        for (k, v) in &obj.attributes {
            if is_builtin_reqif_attr(k) {
                continue;
            }
            stats_map.entry(k.clone()).or_default().observe(v);
        }
    }

    let mut obj_type_id_map: BTreeMap<String, String> = BTreeMap::new();
    let mut obj_attr_defs_map: BTreeMap<String, BTreeMap<String, AttributeDefinition>> =
        BTreeMap::new();
    let mut enum_val_id_map: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();

    let title_attr_name_for = |role: &RoleKind| -> &'static str {
        if *role == RoleKind::Heading || profile.preset == PresetKind::PolarionDoorsCompat {
            "ReqIF.ChapterName"
        } else {
            "ReqIF.Name"
        }
    };

    for (type_key, stats_map) in &obj_custom_stats {
        let role = obj_type_role
            .get(type_key)
            .cloned()
            .unwrap_or(RoleKind::Requirement);
        let st_id = format!("sot-{type_key}");
        obj_type_id_map.insert(type_key.clone(), st_id.clone());
        let mut st = SpecType::new(SpecTypeKind::SpecObject, &st_id);
        st.long_name = default_spec_type_long_name(&role, type_key);

        let mut ad_map = BTreeMap::new();
        let title_name = title_attr_name_for(&role);
        for (long_name, kind, dt_ref, editable) in [
            (title_name, DatatypeKind::String, "dt-string", true),
            ("ReqIF.ForeignID", DatatypeKind::String, "dt-string", true),
            ("ReqIF.Text", DatatypeKind::Xhtml, "dt-xhtml", true),
            ("ReqIF.ForeignCreatedBy", DatatypeKind::String, "dt-string", false),
            ("ReqIF.ForeignCreatedOn", DatatypeKind::Date, "dt-date", false),
            ("ReqIF.ForeignModifiedBy", DatatypeKind::String, "dt-string", false),
            ("ReqIF.ForeignModifiedOn", DatatypeKind::Date, "dt-date", false),
        ] {
            let aid = claim_attr_id(
                &format!("ad-{type_key}-{long_name}"),
                &mut seen_attr_ids,
            );
            let mut ad = AttributeDefinition::new(kind, &aid, dt_ref);
            ad.long_name = long_name.to_string();
            ad.is_editable = Some(editable);
            if !editable {
                readonly_defs.push(ad.clone());
            }
            ad_map.insert(long_name.to_string(), ad.clone());
            st.spec_attributes.push(ad);
        }

        for (attr_name, stats) in stats_map {
            let (kind, widened) = stats.resolve_kind();
            if widened {
                warnings.push(ConversionWarning {
                    code: "attribute_type_widened_to_string".to_string(),
                    message: format!(
                        "custom attribute {attr_name:?} on type {type_key:?} widened to STRING due to mixed types"
                    ),
                    block_id: String::new(),
                    path: String::new(),
                });
            }
            let aid = claim_attr_id(
                &format!("ad-{type_key}-{}", sanitize_attr_id_with_hash(attr_name)),
                &mut seen_attr_ids,
            );
            let (dt_ref, multi) = if kind == DatatypeKind::Enumeration {
                let dt_id = format!("dt-enum-{aid}");
                let mut dt_enum = DatatypeDefinition::new(DatatypeKind::Enumeration, &dt_id);
                dt_enum.long_name = attr_name.clone();
                let mut ev_map = BTreeMap::new();
                for (i, label) in stats.enum_values.iter().enumerate() {
                    let ev_id = format!("{dt_id}-ev-{}", i + 1);
                    // Intentionally omit EnumValue.key so OMG XSD xsd:integer is never violated.
                    dt_enum.specified_values.push(EnumValue {
                        identifier: ev_id.clone(),
                        long_name: label.clone(),
                        ..Default::default()
                    });
                    ev_map.insert(label.clone(), ev_id);
                }
                enum_val_id_map.insert(aid.clone(), ev_map);
                doc.content.datatypes.push(dt_enum);
                (dt_id, Some(true))
            } else {
                (dt_ref_for_kind(kind).to_string(), None)
            };
            let mut ad = AttributeDefinition::new(kind, &aid, &dt_ref);
            ad.long_name = attr_name.clone();
            ad.is_editable = Some(true);
            ad.multi_valued = multi;
            ad_map.insert(attr_name.clone(), ad.clone());
            st.spec_attributes.push(ad);
        }

        obj_attr_defs_map.insert(type_key.clone(), ad_map);
        doc.content.spec_types.push(st);
    }

    // Build SPEC-OBJECTS.
    for obj in &mapped.objects {
        let type_key = if obj.type_id.is_empty() {
            if obj.role_kind.is_empty() {
                "requirement".to_string()
            } else {
                obj.role_kind.as_str().to_string()
            }
        } else {
            obj.type_id.clone()
        };
        let role = obj_type_role
            .get(&type_key)
            .cloned()
            .unwrap_or_else(|| obj.role_kind.clone());
        let st_id = obj_type_id_map
            .get(&type_key)
            .cloned()
            .unwrap_or_else(|| format!("sot-{type_key}"));
        let ad_map = &obj_attr_defs_map[&type_key];
        let mut values = Vec::new();

        let title_attr = title_attr_name_for(&role);
        if !obj.title.is_empty() {
            let mut v = AttributeValue::new(DatatypeKind::String, &ad_map[title_attr].identifier);
            v.string_value = obj.title.clone();
            values.push(v);
        }
        if !obj.foreign_key.is_empty() {
            let mut v =
                AttributeValue::new(DatatypeKind::String, &ad_map["ReqIF.ForeignID"].identifier);
            v.string_value = obj.foreign_key.clone();
            values.push(v);
        }
        let xhtml_str = if let Some(body) = &obj.body_kdoc {
            let conv = kdoc_to_xhtml(
                body,
                KDocToXHTMLOptions {
                    assets: opts.assets,
                    resolve_asset: opts.resolve_asset,
                    mermaid_renders: opts.mermaid_renders,
                    drawings: opts.drawings,
                    rasterizer: opts.rasterizer,
                    rasterize_svg: opts.rasterize_svg,
                    strict_no_class: opts.strict_no_class,
                    used_media_paths: Some(&mut used_media_paths),
                },
            )?;
            media_files.extend(conv.media_files);
            warnings.extend(conv.warnings);
            conv.xhtml
        } else {
            obj.raw_xhtml.clone()
        };
        if !xhtml_str.is_empty() {
            let mut v = AttributeValue::new(DatatypeKind::Xhtml, &ad_map["ReqIF.Text"].identifier);
            v.xhtml_value = xhtml_str;
            values.push(v);
        }
        if !obj.created_by.is_empty() {
            let mut v = AttributeValue::new(
                DatatypeKind::String,
                &ad_map["ReqIF.ForeignCreatedBy"].identifier,
            );
            v.string_value = obj.created_by.clone();
            values.push(v);
        }
        if !obj.created_on.is_empty() {
            let mut v = AttributeValue::new(
                DatatypeKind::Date,
                &ad_map["ReqIF.ForeignCreatedOn"].identifier,
            );
            v.date_value = normalize_date_utc(&obj.created_on).unwrap_or_else(|_| obj.created_on.clone());
            values.push(v);
        }
        if !obj.modified_by.is_empty() {
            let mut v = AttributeValue::new(
                DatatypeKind::String,
                &ad_map["ReqIF.ForeignModifiedBy"].identifier,
            );
            v.string_value = obj.modified_by.clone();
            values.push(v);
        }
        if !obj.modified_on.is_empty() {
            let mut v = AttributeValue::new(
                DatatypeKind::Date,
                &ad_map["ReqIF.ForeignModifiedOn"].identifier,
            );
            v.date_value =
                normalize_date_utc(&obj.modified_on).unwrap_or_else(|_| obj.modified_on.clone());
            values.push(v);
        }
        for (k, raw_val) in &obj.attributes {
            if is_builtin_reqif_attr(k) {
                continue;
            }
            if let Some(ad) = ad_map.get(k) {
                let v = encode_custom_value(ad, raw_val, enum_val_id_map.get(&ad.identifier));
                values.push(v);
            }
        }

        doc.content.spec_objects.push(SpecObject {
            identifier: obj.id.clone(),
            long_name: obj.title.clone(),
            last_change: obj.last_change.clone(),
            type_ref: st_id,
            values,
            ..Default::default()
        });
    }

    // Prescan & build SPEC-RELATIONS and relation types.
    let mut rel_custom_stats: BTreeMap<String, BTreeMap<String, AttrTypeStats>> = BTreeMap::new();
    for rel in &mapped.relations {
        let rt_key = if rel.type_id.is_empty() {
            "satisfies".to_string()
        } else {
            rel.type_id.clone()
        };
        let stats_map = rel_custom_stats.entry(rt_key).or_default();
        for (k, v) in &rel.attributes {
            stats_map.entry(k.clone()).or_default().observe(v);
        }
    }
    let mut rel_attr_defs: BTreeMap<String, BTreeMap<String, AttributeDefinition>> = BTreeMap::new();
    for (rt_key, stats_map) in &rel_custom_stats {
        let rt_id = format!("srt-{rt_key}");
        let mut st = SpecType::new(SpecTypeKind::SpecRelation, &rt_id);
        st.long_name = rt_key.clone();
        let mut ad_map = BTreeMap::new();
        for (attr_name, stats) in stats_map {
            let (kind, widened) = stats.resolve_kind();
            if widened {
                warnings.push(ConversionWarning {
                    code: "attribute_type_widened_to_string".to_string(),
                    message: format!(
                        "custom relation attribute {attr_name:?} on type {rt_key:?} widened to STRING"
                    ),
                    block_id: String::new(),
                    path: String::new(),
                });
            }
            let aid = claim_attr_id(
                &format!("ad-rel-{rt_key}-{}", sanitize_attr_id_with_hash(attr_name)),
                &mut seen_attr_ids,
            );
            let mut ad = AttributeDefinition::new(kind, &aid, dt_ref_for_kind(kind));
            ad.long_name = attr_name.clone();
            ad.is_editable = Some(true);
            ad_map.insert(attr_name.clone(), ad.clone());
            st.spec_attributes.push(ad);
        }
        rel_attr_defs.insert(rt_key.clone(), ad_map);
        doc.content.spec_types.push(st);
    }
    for rel in &mapped.relations {
        let rt_key = if rel.type_id.is_empty() {
            "satisfies".to_string()
        } else {
            rel.type_id.clone()
        };
        let ad_map = &rel_attr_defs[&rt_key];
        let mut vals = Vec::new();
        for (k, raw) in &rel.attributes {
            if let Some(ad) = ad_map.get(k) {
                vals.push(encode_custom_value(ad, raw, None));
            }
        }
        doc.content.spec_relations.push(SpecRelation {
            identifier: rel.id.clone(),
            long_name: rel.type_name.clone(),
            type_ref: format!("srt-{rt_key}"),
            source_ref: rel.source_id.clone(),
            target_ref: rel.target_id.clone(),
            values: vals,
            ..Default::default()
        });
    }

    // Build SPECIFICATIONS and optional DF-SPEC-VIEW-MAP extension.
    let mut spec_view_kinds: BTreeMap<String, String> = BTreeMap::new();
    let mut spec_types_seen: BTreeSet<String> = BTreeSet::new();
    for spec in &mapped.specifications {
        let st_id = if spec.type_id.is_empty() {
            "st-specification".to_string()
        } else {
            spec.type_id.clone()
        };
        if spec_types_seen.insert(st_id.clone()) {
            let mut st = SpecType::new(SpecTypeKind::Specification, &st_id);
            st.long_name = if spec.spec_type_name.is_empty() {
                "Specification".to_string()
            } else {
                spec.spec_type_name.clone()
            };
            doc.content.spec_types.push(st);
        }
        if matches!(
            spec.view_kind.as_str(),
            "functional" | "logical" | "physical"
        ) {
            spec_view_kinds.insert(spec.id.clone(), spec.view_kind.clone());
        }
        doc.content.specifications.push(Specification {
            identifier: spec.id.clone(),
            long_name: spec.long_name.clone(),
            type_ref: st_id,
            children: spec.children.iter().map(build_hierarchy_node).collect(),
            ..Default::default()
        });
    }

    let mut rg_types_seen: BTreeSet<String> = BTreeSet::new();
    for rg in &mapped.relation_groups {
        let rgt_id = if rg.type_id.is_empty() {
            "rgt-default".to_string()
        } else {
            rg.type_id.clone()
        };
        if rg_types_seen.insert(rgt_id.clone()) {
            let mut st = SpecType::new(SpecTypeKind::RelationGroup, &rgt_id);
            st.long_name = "Relation Group".to_string();
            doc.content.spec_types.push(st);
        }
        doc.content.spec_relation_groups.push(RelationGroup {
            identifier: rg.id.clone(),
            long_name: rg.long_name.clone(),
            type_ref: rgt_id,
            source_specification_ref: rg.source_spec_id.clone(),
            target_specification_ref: rg.target_spec_id.clone(),
            spec_relation_refs: rg.relation_ids.clone(),
            ..Default::default()
        });
    }

    // Preserve unknown vendor tool extensions, always stripping stale DF-SPEC-VIEW-MAP.
    let mut has_readonly_ext = false;
    if profile.preserve_unknown_tool_extensions {
        for ext in &mapped.tool_extensions {
            if ext.inner_xml.contains("DF-SPEC-VIEW-MAP") {
                continue;
            }
            if ext.inner_xml.contains("READONLY-ATTRIBUTES") {
                has_readonly_ext = true;
            }
            doc.tool_extensions.push(ext.clone());
        }
    }
    if !spec_view_kinds.is_empty() {
        doc.tool_extensions
            .push(build_spec_view_map_extension(&spec_view_kinds));
    }
    if profile.emit_readonly_hints && !readonly_defs.is_empty() && !has_readonly_ext {
        doc.tool_extensions
            .push(build_readonly_attributes_extension(&readonly_defs));
    }

    Ok(BuildDocumentOutput {
        document: doc,
        media_files,
        warnings,
    })
}

fn build_hierarchy_node(n: &MappedHierarchyNode) -> SpecHierarchy {
    SpecHierarchy {
        identifier: n.id.clone(),
        long_name: n.instance_key.clone(),
        is_editable: n.is_editable,
        object_ref: n.object_id.clone(),
        children: n.children.iter().map(build_hierarchy_node).collect(),
        ..Default::default()
    }
}

fn encode_custom_value(
    ad: &AttributeDefinition,
    raw: &Value,
    enum_map: Option<&BTreeMap<String, String>>,
) -> AttributeValue {
    let mut v = AttributeValue::new(ad.kind, &ad.identifier);
    match ad.kind {
        DatatypeKind::Integer => {
            v.integer_value = raw.as_i64().or_else(|| raw.as_f64().map(|f| f as i64));
        }
        DatatypeKind::Real => {
            v.real_value = raw.as_f64().or_else(|| raw.as_i64().map(|i| i as f64));
        }
        DatatypeKind::Boolean => {
            v.boolean_value = raw.as_bool();
        }
        DatatypeKind::Date => {
            let s = raw.as_str().unwrap_or("");
            v.date_value = normalize_date_utc(s).unwrap_or_else(|_| s.to_string());
        }
        DatatypeKind::Enumeration => {
            if let Some(arr) = raw.as_array() {
                for item in arr {
                    if let Some(label) = item.as_str() {
                        let ev_ref = enum_map
                            .and_then(|m| m.get(label))
                            .cloned()
                            .unwrap_or_else(|| label.to_string());
                        v.enum_value_refs.push(ev_ref);
                    }
                }
            }
        }
        DatatypeKind::Xhtml => {
            v.xhtml_value = raw.as_str().unwrap_or("").to_string();
        }
        DatatypeKind::String => {
            v.string_value = match raw {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
        }
    }
    v
}

fn dt_ref_for_kind(kind: DatatypeKind) -> &'static str {
    match kind {
        DatatypeKind::String => "dt-string",
        DatatypeKind::Integer => "dt-integer",
        DatatypeKind::Real => "dt-real",
        DatatypeKind::Boolean => "dt-boolean",
        DatatypeKind::Date => "dt-date",
        DatatypeKind::Enumeration => "dt-string",
        DatatypeKind::Xhtml => "dt-xhtml",
    }
}

fn is_builtin_reqif_attr(name: &str) -> bool {
    matches!(
        name,
        "ReqIF.Name"
            | "ReqIF.ChapterName"
            | "ReqIF.Text"
            | "ReqIF.ForeignID"
            | "ReqIF.ForeignCreatedBy"
            | "ReqIF.ForeignCreatedOn"
            | "ReqIF.ForeignModifiedBy"
            | "ReqIF.ForeignModifiedOn"
    )
}

pub(crate) fn sanitize_attr_id_with_hash(name: &str) -> String {
    let mut prefix = String::new();
    let mut last_underscore = false;
    for ch in name.chars() {
        if prefix.len() >= 16 {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            prefix.push(ch);
            last_underscore = false;
        } else if !last_underscore && !prefix.is_empty() {
            prefix.push('_');
            last_underscore = true;
        }
    }
    let prefix = prefix.trim_matches('_');
    let hex8 = sha256_prefix_hex(name, 4);
    if prefix.is_empty() {
        format!("k_{hex8}")
    } else {
        format!("{prefix}_{hex8}")
    }
}

fn claim_attr_id(base: &str, seen: &mut HashSet<String>) -> String {
    if seen.insert(base.to_string()) {
        return base.to_string();
    }
    let mut i = 2usize;
    loop {
        let cand = format!("{base}_{i}");
        if seen.insert(cand.clone()) {
            return cand;
        }
        i += 1;
    }
}

fn default_spec_type_long_name(role: &RoleKind, type_key: &str) -> String {
    match role {
        RoleKind::Heading => "Heading".to_string(),
        RoleKind::Requirement => "Requirement".to_string(),
        RoleKind::InterfaceReq => "Interface Requirement".to_string(),
        RoleKind::DesignItem => "Design Item".to_string(),
        RoleKind::Information => "Information".to_string(),
        RoleKind::TestCase => "Test Case".to_string(),
        RoleKind::Risk => "Risk".to_string(),
        RoleKind::Issue => "Issue".to_string(),
        RoleKind::ChangeRequest => "Change Request".to_string(),
        RoleKind::Task => "Task".to_string(),
        RoleKind::Component => "Component".to_string(),
        RoleKind::Unset | RoleKind::Other(_) => type_key.to_string(),
    }
}

/// Convenience helper returning a minimal valid empty KDoc section paragraph.
pub(crate) fn empty_paragraph(id: String) -> Value {
    json!({
        "type": "paragraph",
        "id": id,
        "content": []
    })
}
