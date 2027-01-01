//! OMG ReqIF 1.2 data model and non-destructive validator mirroring
//! `transfer/reqif/model.go`.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::date::normalize_date_utc;

pub const REQIF_NAMESPACE: &str = "http://www.omg.org/spec/ReqIF/20110401/reqif.xsd";
pub const XHTML_NAMESPACE: &str = "http://www.w3.org/1999/xhtml";
pub const DOORS_REQIF_NAMESPACE: &str = "http://www.ibm.com/rdm/doors/REQIF/xmlns/1.0";
pub const POLARION_REQIF_NAMESPACE: &str = "http://www.siemens.com/polarion/REQIF/xmlns/1.0";

/// All seven OMG ReqIF 1.2 `DATATYPE-DEFINITION` kinds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DatatypeKind {
    #[default]
    #[serde(rename = "STRING")]
    String,
    #[serde(rename = "INTEGER")]
    Integer,
    #[serde(rename = "REAL")]
    Real,
    #[serde(rename = "BOOLEAN")]
    Boolean,
    #[serde(rename = "DATE")]
    Date,
    #[serde(rename = "ENUMERATION")]
    Enumeration,
    #[serde(rename = "XHTML")]
    Xhtml,
}

impl DatatypeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "STRING",
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Boolean => "BOOLEAN",
            Self::Date => "DATE",
            Self::Enumeration => "ENUMERATION",
            Self::Xhtml => "XHTML",
        }
    }
}

/// All four OMG ReqIF 1.2 `SPEC-TYPES` kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SpecTypeKind {
    #[serde(rename = "SPEC-OBJECT-TYPE")]
    SpecObject,
    #[serde(rename = "SPECIFICATION-TYPE")]
    Specification,
    #[serde(rename = "SPEC-RELATION-TYPE")]
    SpecRelation,
    #[serde(rename = "RELATION-GROUP-TYPE")]
    RelationGroup,
}

impl SpecTypeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SpecObject => "SPEC-OBJECT-TYPE",
            Self::Specification => "SPECIFICATION-TYPE",
            Self::SpecRelation => "SPEC-RELATION-TYPE",
            Self::RelationGroup => "RELATION-GROUP-TYPE",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    pub header: Header,
    pub content: Content,
    pub tool_extensions: Vec<RawXmlFragment>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub identifier: String,
    pub comment: String,
    pub creation_time: String,
    pub repository_id: String,
    pub reqif_tool_id: String,
    pub reqif_version: String,
    pub source_tool_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Content {
    pub datatypes: Vec<DatatypeDefinition>,
    pub spec_types: Vec<SpecType>,
    pub spec_objects: Vec<SpecObject>,
    pub spec_relations: Vec<SpecRelation>,
    pub specifications: Vec<Specification>,
    pub spec_relation_groups: Vec<RelationGroup>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DatatypeDefinition {
    pub kind: DatatypeKind,
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub max_length: Option<i64>,
    pub int_min: Option<i64>,
    pub int_max: Option<i64>,
    pub accuracy: Option<i32>,
    pub real_min: Option<f64>,
    pub real_max: Option<f64>,
    pub specified_values: Vec<EnumValue>,
}

impl DatatypeDefinition {
    pub fn new(kind: DatatypeKind, identifier: impl Into<String>) -> Self {
        Self {
            kind,
            identifier: identifier.into(),
            long_name: String::new(),
            desc: String::new(),
            last_change: String::new(),
            max_length: None,
            int_min: None,
            int_max: None,
            accuracy: None,
            real_min: None,
            real_max: None,
            specified_values: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnumValue {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub key: String,
    pub other_content: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpecType {
    pub kind: SpecTypeKind,
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub spec_attributes: Vec<AttributeDefinition>,
}

impl SpecType {
    pub fn new(kind: SpecTypeKind, identifier: impl Into<String>) -> Self {
        Self {
            kind,
            identifier: identifier.into(),
            long_name: String::new(),
            desc: String::new(),
            last_change: String::new(),
            spec_attributes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeDefinition {
    pub kind: DatatypeKind,
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub is_editable: Option<bool>,
    pub datatype_ref: String,
    pub multi_valued: Option<bool>,
    pub default_value: Option<Box<AttributeValue>>,
}

impl AttributeDefinition {
    pub fn new(
        kind: DatatypeKind,
        identifier: impl Into<String>,
        datatype_ref: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            identifier: identifier.into(),
            long_name: String::new(),
            desc: String::new(),
            last_change: String::new(),
            is_editable: None,
            datatype_ref: datatype_ref.into(),
            multi_valued: None,
            default_value: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeValue {
    pub kind: DatatypeKind,
    pub definition_ref: String,
    pub string_value: String,
    pub integer_value: Option<i64>,
    pub real_value: Option<f64>,
    pub boolean_value: Option<bool>,
    pub date_value: String,
    pub enum_value_refs: Vec<String>,
    pub xhtml_value: String,
    pub is_simplified: bool,
    pub simplified_value: String,
}

impl AttributeValue {
    pub fn new(kind: DatatypeKind, definition_ref: impl Into<String>) -> Self {
        Self {
            kind,
            definition_ref: definition_ref.into(),
            string_value: String::new(),
            integer_value: None,
            real_value: None,
            boolean_value: None,
            date_value: String::new(),
            enum_value_refs: Vec::new(),
            xhtml_value: String::new(),
            is_simplified: false,
            simplified_value: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecObject {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub type_ref: String,
    pub values: Vec<AttributeValue>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecRelation {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub type_ref: String,
    pub source_ref: String,
    pub target_ref: String,
    pub values: Vec<AttributeValue>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Specification {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub type_ref: String,
    pub values: Vec<AttributeValue>,
    pub children: Vec<SpecHierarchy>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecHierarchy {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub is_editable: Option<bool>,
    pub is_table_internal: Option<bool>,
    pub object_ref: String,
    pub editable_atts: Vec<String>,
    pub children: Vec<SpecHierarchy>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelationGroup {
    pub identifier: String,
    pub long_name: String,
    pub desc: String,
    pub last_change: String,
    pub type_ref: String,
    pub source_specification_ref: String,
    pub target_specification_ref: String,
    pub spec_relation_refs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawXmlFragment {
    pub inner_xml: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationWarning {
    pub code: String,
    pub message: String,
    pub element_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub attribute_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversionWarning {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub block_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

impl Document {
    pub fn datatype_by_id(&self, id: &str) -> Option<&DatatypeDefinition> {
        if id.is_empty() {
            return None;
        }
        self.content.datatypes.iter().find(|dt| dt.identifier == id)
    }

    pub fn spec_type_by_id(&self, id: &str) -> Option<&SpecType> {
        if id.is_empty() {
            return None;
        }
        self.content.spec_types.iter().find(|st| st.identifier == id)
    }

    pub fn attribute_def_by_id(&self, id: &str) -> Option<(&AttributeDefinition, &SpecType)> {
        if id.is_empty() {
            return None;
        }
        for st in &self.content.spec_types {
            for ad in &st.spec_attributes {
                if ad.identifier == id {
                    return Some((ad, st));
                }
            }
        }
        None
    }

    pub fn spec_object_by_id(&self, id: &str) -> Option<&SpecObject> {
        if id.is_empty() {
            return None;
        }
        self.content
            .spec_objects
            .iter()
            .find(|obj| obj.identifier == id)
    }

    /// Inspects datatype ranges, string max lengths, date formats, and enum
    /// references without mutating or truncating data.
    pub fn validate(&self) -> Vec<ValidationWarning> {
        let mut warnings = Vec::new();
        let datatypes: HashMap<&str, &DatatypeDefinition> = self
            .content
            .datatypes
            .iter()
            .map(|dt| (dt.identifier.as_str(), dt))
            .collect();
        let mut attr_defs: HashMap<&str, &AttributeDefinition> = HashMap::new();
        for st in &self.content.spec_types {
            for ad in &st.spec_attributes {
                attr_defs.insert(ad.identifier.as_str(), ad);
            }
        }

        let mut check_values = |owner_id: &str, vals: &[AttributeValue]| {
            for v in vals {
                let Some(ad) = attr_defs.get(v.definition_ref.as_str()).copied() else {
                    warnings.push(ValidationWarning {
                        code: "unknown_attribute_definition".to_string(),
                        message: format!(
                            "attribute value references unknown definition {:?}",
                            v.definition_ref
                        ),
                        element_id: owner_id.to_string(),
                        attribute_name: String::new(),
                    });
                    continue;
                };
                let Some(dt) = datatypes.get(ad.datatype_ref.as_str()).copied() else {
                    warnings.push(ValidationWarning {
                        code: "unknown_datatype_definition".to_string(),
                        message: format!(
                            "attribute {:?} references unknown datatype {:?}",
                            ad.long_name, ad.datatype_ref
                        ),
                        element_id: owner_id.to_string(),
                        attribute_name: ad.long_name.clone(),
                    });
                    continue;
                };
                match v.kind {
                    DatatypeKind::String => {
                        if let Some(max_len) = dt.max_length {
                            let len = v.string_value.chars().count() as i64;
                            if max_len >= 0 && len > max_len {
                                warnings.push(ValidationWarning {
                                    code: "string_max_length_exceeded".to_string(),
                                    message: format!(
                                        "attribute {:?} length {len} exceeds MAX-LENGTH {max_len}",
                                        ad.long_name
                                    ),
                                    element_id: owner_id.to_string(),
                                    attribute_name: ad.long_name.clone(),
                                });
                            }
                        }
                    }
                    DatatypeKind::Integer => {
                        if let Some(iv) = v.integer_value {
                            if let Some(min_v) = dt.int_min
                                && iv < min_v
                            {
                                warnings.push(ValidationWarning {
                                    code: "integer_below_min".to_string(),
                                    message: format!(
                                        "attribute {:?} value {iv} is below MIN {min_v}",
                                        ad.long_name
                                    ),
                                    element_id: owner_id.to_string(),
                                    attribute_name: ad.long_name.clone(),
                                });
                            }
                            if let Some(max_v) = dt.int_max
                                && iv > max_v
                            {
                                warnings.push(ValidationWarning {
                                    code: "integer_above_max".to_string(),
                                    message: format!(
                                        "attribute {:?} value {iv} exceeds MAX {max_v}",
                                        ad.long_name
                                    ),
                                    element_id: owner_id.to_string(),
                                    attribute_name: ad.long_name.clone(),
                                });
                            }
                        }
                    }
                    DatatypeKind::Real => {
                        if let Some(rv) = v.real_value {
                            if !rv.is_finite() {
                                warnings.push(ValidationWarning {
                                    code: "real_not_finite".to_string(),
                                    message: format!(
                                        "attribute {:?} value is not finite",
                                        ad.long_name
                                    ),
                                    element_id: owner_id.to_string(),
                                    attribute_name: ad.long_name.clone(),
                                });
                            } else {
                                if let Some(min_v) = dt.real_min
                                    && rv < min_v
                                {
                                    warnings.push(ValidationWarning {
                                        code: "real_below_min".to_string(),
                                        message: format!(
                                            "attribute {:?} value {rv} is below MIN {min_v}",
                                            ad.long_name
                                        ),
                                        element_id: owner_id.to_string(),
                                        attribute_name: ad.long_name.clone(),
                                    });
                                }
                                if let Some(max_v) = dt.real_max
                                    && rv > max_v
                                {
                                    warnings.push(ValidationWarning {
                                        code: "real_above_max".to_string(),
                                        message: format!(
                                            "attribute {:?} value {rv} exceeds MAX {max_v}",
                                            ad.long_name
                                        ),
                                        element_id: owner_id.to_string(),
                                        attribute_name: ad.long_name.clone(),
                                    });
                                }
                            }
                        }
                    }
                    DatatypeKind::Date => {
                        if !v.date_value.trim().is_empty()
                            && normalize_date_utc(&v.date_value).is_err()
                        {
                            warnings.push(ValidationWarning {
                                code: "invalid_date_format".to_string(),
                                message: format!(
                                    "attribute {:?} has invalid date {:?}",
                                    ad.long_name, v.date_value
                                ),
                                element_id: owner_id.to_string(),
                                attribute_name: ad.long_name.clone(),
                            });
                        }
                    }
                    DatatypeKind::Enumeration => {
                        let multi = ad.multi_valued.unwrap_or(false);
                        if !multi && v.enum_value_refs.len() > 1 {
                            warnings.push(ValidationWarning {
                                code: "enum_multi_value_violation".to_string(),
                                message: format!(
                                    "single-valued attribute {:?} has {} enum refs",
                                    ad.long_name,
                                    v.enum_value_refs.len()
                                ),
                                element_id: owner_id.to_string(),
                                attribute_name: ad.long_name.clone(),
                            });
                        }
                        let valid: HashSet<&str> = dt
                            .specified_values
                            .iter()
                            .map(|ev| ev.identifier.as_str())
                            .collect();
                        for r in &v.enum_value_refs {
                            if !valid.contains(r.as_str()) {
                                warnings.push(ValidationWarning {
                                    code: "unknown_enum_value_ref".to_string(),
                                    message: format!(
                                        "attribute {:?} references unknown enum value {r:?}",
                                        ad.long_name
                                    ),
                                    element_id: owner_id.to_string(),
                                    attribute_name: ad.long_name.clone(),
                                });
                            }
                        }
                    }
                    DatatypeKind::Boolean | DatatypeKind::Xhtml => {}
                }
            }
        };

        for obj in &self.content.spec_objects {
            check_values(&obj.identifier, &obj.values);
        }
        for rel in &self.content.spec_relations {
            check_values(&rel.identifier, &rel.values);
        }
        for spec in &self.content.specifications {
            check_values(&spec.identifier, &spec.values);
        }
        warnings
    }
}
