//! OOXML XML part generators and unit conversion helpers mirroring `transfer/docx/styles.go`.

use std::collections::BTreeSet;

use crate::xml_dom::{xml_escape_attr, xml_escape_text};

pub const NS_WORDPROCESSING_ML: &str =
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const NS_RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_DRAWING_ML: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub const NS_DRAWING_MAIN: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_PICTURE: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
pub const NS_MATH: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
pub const NS_PACKAGE_RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub const NS_CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub const NS_CORE_PROPS: &str =
    "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
pub const NS_DC: &str = "http://purl.org/dc/elements/1.1/";
pub const NS_DC_TERMS: &str = "http://purl.org/dc/terms/";
pub const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
pub const NS_CUSTOM_PROPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties";
pub const NS_VTYPES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";

pub const REL_TYPE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
pub const REL_TYPE_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
pub const REL_TYPE_NUMBERING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
pub const REL_TYPE_SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
pub const REL_TYPE_IMAGE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub const REL_TYPE_HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
pub const REL_TYPE_CORE_PROPS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
pub const REL_TYPE_CUSTOM_PROPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties";

pub const CONTENT_TYPE_CORE_PROPS: &str =
    "application/vnd.openxmlformats-package.core-properties+xml";
pub const CONTENT_TYPE_CUSTOM_PROPS: &str =
    "application/vnd.openxmlformats-officedocument.custom-properties+xml";
pub const CUSTOM_PROPS_FMT_ID: &str = "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}";

/// Character style marking exported auto-numbered heading prefixes for reversible stripping.
pub const DF_HEADING_NUM_STYLE_XML: &str = r#"<w:style w:type="character" w:styleId="DFHeadingNum"><w:name w:val="DFHeadingNum"/><w:basedOn w:val="DefaultParagraphFont"/></w:style>"#;

pub const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
pub const MAX_CONTENT_WIDTH_TWIPS: i32 = 9028;
pub const MAX_CONTENT_WIDTH_EMU: i64 = 5_734_000;
pub const EMUS_PER_PIXEL: i64 = 9525;

#[derive(Debug, Clone, Default)]
pub struct CoreProperties {
    pub title: String,
    pub creator: String,
    pub description: String,
    pub created: String,
    pub modified: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomProperty {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct DocProperties {
    pub core: Option<CoreProperties>,
    pub custom: Vec<CustomProperty>,
}

#[derive(Debug, Clone)]
pub struct DocRelationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub target_mode: String,
}

#[derive(Debug, Clone, Copy)]
pub struct OrderedListInstance {
    pub num_id: i32,
    pub start: i32,
    pub level: i32,
}

pub fn default_media_content_type(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

pub fn build_content_types_xml(
    media_exts: &BTreeSet<String>,
    include_settings: bool,
    include_core_props: bool,
    include_custom_props: bool,
) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<Types xmlns="{NS_CONTENT_TYPES}">"#));
    b.push_str(r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#);
    b.push_str(r#"<Default Extension="xml" ContentType="application/xml"/>"#);
    for ext in media_exts {
        if let Some(ct) = default_media_content_type(ext) {
            b.push_str(&format!(
                r#"<Default Extension="{}" ContentType="{ct}"/>"#,
                xml_escape_attr(ext)
            ));
        }
    }
    b.push_str(r#"<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#);
    b.push_str(r#"<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#);
    b.push_str(r#"<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/>"#);
    if include_settings {
        b.push_str(r#"<Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/>"#);
    }
    if include_core_props {
        b.push_str(&format!(
            r#"<Override PartName="/docProps/core.xml" ContentType="{CONTENT_TYPE_CORE_PROPS}"/>"#
        ));
    }
    if include_custom_props {
        b.push_str(&format!(
            r#"<Override PartName="/docProps/custom.xml" ContentType="{CONTENT_TYPE_CUSTOM_PROPS}"/>"#
        ));
    }
    b.push_str("</Types>");
    b.into_bytes()
}

pub fn build_settings_xml(update_fields: bool) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<w:settings xmlns:w="{NS_WORDPROCESSING_ML}">"#));
    if update_fields {
        b.push_str(r#"<w:updateFields w:val="true"/>"#);
    }
    b.push_str("</w:settings>");
    b.into_bytes()
}

pub fn build_root_rels_xml(include_core_props: bool, include_custom_props: bool) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<Relationships xmlns="{NS_PACKAGE_RELS}">"#));
    b.push_str(&format!(
        r#"<Relationship Id="rId1" Type="{REL_TYPE_DOCUMENT}" Target="word/document.xml"/>"#
    ));
    let mut next_id = 2;
    if include_core_props {
        b.push_str(&format!(
            r#"<Relationship Id="rId{next_id}" Type="{REL_TYPE_CORE_PROPS}" Target="docProps/core.xml"/>"#
        ));
        next_id += 1;
    }
    if include_custom_props {
        b.push_str(&format!(
            r#"<Relationship Id="rId{next_id}" Type="{REL_TYPE_CUSTOM_PROPS}" Target="docProps/custom.xml"/>"#
        ));
    }
    b.push_str("</Relationships>");
    b.into_bytes()
}

pub fn build_core_props_xml(core: &CoreProperties) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(
        r#"<cp:coreProperties xmlns:cp="{NS_CORE_PROPS}" xmlns:dc="{NS_DC}" xmlns:dcterms="{NS_DC_TERMS}" xmlns:xsi="{NS_XSI}">"#
    ));
    if !core.title.is_empty() {
        b.push_str(&format!("<dc:title>{}</dc:title>", xml_escape_text(&core.title)));
    }
    if !core.creator.is_empty() {
        b.push_str(&format!(
            "<dc:creator>{}</dc:creator>",
            xml_escape_text(&core.creator)
        ));
    }
    if !core.description.is_empty() {
        b.push_str(&format!(
            "<dc:description>{}</dc:description>",
            xml_escape_text(&core.description)
        ));
    }
    if !core.created.is_empty() {
        b.push_str(&format!(
            r#"<dcterms:created xsi:type="dcterms:W3CDTF">{}</dcterms:created>"#,
            xml_escape_text(&core.created)
        ));
    }
    if !core.modified.is_empty() {
        b.push_str(&format!(
            r#"<dcterms:modified xsi:type="dcterms:W3CDTF">{}</dcterms:modified>"#,
            xml_escape_text(&core.modified)
        ));
    }
    b.push_str("</cp:coreProperties>");
    b.into_bytes()
}

pub fn build_custom_props_xml(props: &[CustomProperty]) -> Vec<u8> {
    let mut sorted: Vec<&CustomProperty> = props.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(
        r#"<Properties xmlns="{NS_CUSTOM_PROPS}" xmlns:vt="{NS_VTYPES}">"#
    ));
    let mut pid = 2;
    for prop in sorted {
        if prop.name.trim().is_empty() {
            continue;
        }
        b.push_str(&format!(
            r#"<property fmtid="{CUSTOM_PROPS_FMT_ID}" pid="{pid}" name="{}"><vt:lpwstr>{}</vt:lpwstr></property>"#,
            xml_escape_attr(&prop.name),
            xml_escape_text(&prop.value)
        ));
        pid += 1;
    }
    b.push_str("</Properties>");
    b.into_bytes()
}

pub fn build_document_rels_xml(rels: &[DocRelationship], include_settings: bool) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<Relationships xmlns="{NS_PACKAGE_RELS}">"#));
    b.push_str(&format!(
        r#"<Relationship Id="rIdStyles" Type="{REL_TYPE_STYLES}" Target="styles.xml"/>"#
    ));
    b.push_str(&format!(
        r#"<Relationship Id="rIdNumbering" Type="{REL_TYPE_NUMBERING}" Target="numbering.xml"/>"#
    ));
    if include_settings {
        b.push_str(&format!(
            r#"<Relationship Id="rIdSettings" Type="{REL_TYPE_SETTINGS}" Target="settings.xml"/>"#
        ));
    }
    for r in rels {
        if !r.target_mode.is_empty() {
            b.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="{}" TargetMode="{}"/>"#,
                xml_escape_attr(&r.id),
                xml_escape_attr(&r.rel_type),
                xml_escape_attr(&r.target),
                xml_escape_attr(&r.target_mode)
            ));
        } else {
            b.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="{}"/>"#,
                xml_escape_attr(&r.id),
                xml_escape_attr(&r.rel_type),
                xml_escape_attr(&r.target)
            ));
        }
    }
    b.push_str("</Relationships>");
    b.into_bytes()
}

pub fn build_document_xml(body_inner: &str) -> Vec<u8> {
    let mut b = String::with_capacity(body_inner.len() + 512);
    // Intentionally NO trailing newline after the XML declaration to match Go writer.go byte-for-byte.
    b.push_str(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#);
    b.push_str(&format!(
        r#"<w:document xmlns:w="{NS_WORDPROCESSING_ML}" xmlns:r="{NS_RELATIONSHIPS}" xmlns:wp="{NS_DRAWING_ML}" xmlns:a="{NS_DRAWING_MAIN}" xmlns:pic="{NS_PICTURE}" xmlns:m="{NS_MATH}">"#
    ));
    b.push_str("<w:body>");
    b.push_str(body_inner);
    b.push_str("</w:body></w:document>");
    b.into_bytes()
}

pub fn build_styles_xml(extra_styles_xml: &str) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<w:styles xmlns:w="{NS_WORDPROCESSING_ML}">"#));
    b.push_str(r#"<w:docDefaults><w:rPrDefault><w:rPr>"#);
    b.push_str(r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Noto Sans CJK SC" w:cs="Calibri"/>"#);
    b.push_str(r#"<w:sz w:val="22"/><w:szCs w:val="22"/><w:color w:val="1F2937"/>"#);
    b.push_str(r#"</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>"#);

    b.push_str(r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#);
    b.push_str(r#"<w:style w:type="paragraph" w:styleId="Caption"><w:name w:val="caption"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="40" w:after="140"/></w:pPr><w:rPr><w:color w:val="64748B"/><w:sz w:val="19"/><w:szCs w:val="19"/></w:rPr></w:style>"#);

    let headings = [
        (1, 44, 320, 140, "111827"),
        (2, 36, 260, 120, "111827"),
        (3, 30, 220, 100, "1F2937"),
        (4, 26, 180, 80, "1F2937"),
        (5, 24, 140, 60, "374151"),
        (6, 22, 120, 60, "4B5563"),
    ];
    for (level, sz, before, after, color) in headings {
        b.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="{before}" w:after="{after}"/><w:outlineLvl w:val="{}"/></w:pPr><w:rPr><w:b/><w:color w:val="{color}"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr></w:style>"#,
            level - 1
        ));
    }

    b.push_str(r#"<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:color w:val="2563EB"/><w:u w:val="single"/></w:rPr></w:style>"#);
    b.push_str(r#"<w:style w:type="character" w:styleId="DefaultParagraphFont" w:default="1"><w:name w:val="Default Paragraph Font"/></w:style>"#);
    b.push_str(r#"<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="240" w:after="160"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="52"/><w:szCs w:val="52"/></w:rPr></w:style>"#);
    b.push_str(r#"<w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:before="0" w:after="120"/></w:pPr><w:rPr><w:color w:val="475569"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:style>"#);
    b.push_str(r#"<w:style w:type="paragraph" w:styleId="TOCHeading"><w:name w:val="TOC Heading"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="120" w:after="160"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="34"/><w:szCs w:val="34"/></w:rPr></w:style>"#);
    b.push_str(r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/></w:style>"#);
    b.push_str(r#"<w:style w:type="table" w:styleId="DocFabricTable"><w:name w:val="DocFabric Table"/><w:basedOn w:val="TableNormal"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:left w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:right w:val="single" w:sz="6" w:space="0" w:color="CBD5E1"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="E2E8F0"/></w:tblBorders><w:tblCellMar><w:top w:w="100" w:type="dxa"/><w:left w:w="140" w:type="dxa"/><w:bottom w:w="100" w:type="dxa"/><w:right w:w="140" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/></w:tcPr></w:tblStylePr></w:style>"#);
    b.push_str(extra_styles_xml);
    b.push_str("</w:styles>");
    b.into_bytes()
}

pub fn build_numbering_xml(ordered_instances: &[OrderedListInstance]) -> Vec<u8> {
    let mut b = String::new();
    b.push_str(XML_HEADER);
    b.push_str(&format!(r#"<w:numbering xmlns:w="{NS_WORDPROCESSING_ML}">"#));

    let bullets = ["●", "○", "■", "●", "○", "■", "●", "○", "■"];
    let bullet_sizes = [22, 22, 18, 22, 22, 18, 22, 22, 18];
    b.push_str(r#"<w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="multilevel"/>"#);
    for lvl in 0..9 {
        let indent = (lvl + 1) * 360;
        let sz = bullet_sizes[lvl];
        let glyph = bullets[lvl];
        b.push_str(&format!(
            r#"<w:lvl w:ilvl="{lvl}"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="{glyph}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{indent}" w:hanging="240"/></w:pPr><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="Arial" w:cs="Arial" w:hint="default"/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr></w:lvl>"#
        ));
    }
    b.push_str("</w:abstractNum>");

    let num_fmts = [
        "decimal",
        "lowerLetter",
        "lowerRoman",
        "decimal",
        "lowerLetter",
        "lowerRoman",
        "decimal",
        "lowerLetter",
        "lowerRoman",
    ];
    b.push_str(r#"<w:abstractNum w:abstractNumId="2"><w:multiLevelType w:val="multilevel"/>"#);
    for (lvl, fmt) in num_fmts.iter().enumerate() {
        let indent = (lvl + 1) * 360;
        b.push_str(&format!(
            r#"<w:lvl w:ilvl="{lvl}"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="%{}."/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{indent}" w:hanging="240"/></w:pPr></w:lvl>"#,
            lvl + 1
        ));
    }
    b.push_str("</w:abstractNum>");

    b.push_str(r#"<w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>"#);
    b.push_str(r#"<w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>"#);

    for inst in ordered_instances {
        if inst.num_id <= 2 {
            continue;
        }
        let start = inst.start.max(1);
        let lvl = inst.level.clamp(0, 8);
        b.push_str(&format!(
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="2"/><w:lvlOverride w:ilvl="{lvl}"><w:startOverride w:val="{start}"/></w:lvlOverride></w:num>"#,
            inst.num_id
        ));
    }
    b.push_str("</w:numbering>");
    b.into_bytes()
}

/// Composites `#RRGGBB` at `opacity_pct` (1..=100) over white (`#FFFFFF`) and
/// returns uppercase 6-char hex without `#`.
pub fn blend_hex_on_white(hex_color: &str, opacity_pct: i32) -> String {
    let clean = hex_color.trim().trim_start_matches('#');
    if clean.len() != 6 {
        return "FFFFFF".to_string();
    }
    let (Ok(r), Ok(g), Ok(b)) = (
        i64::from_str_radix(&clean[0..2], 16),
        i64::from_str_radix(&clean[2..4], 16),
        i64::from_str_radix(&clean[4..6], 16),
    ) else {
        return "FFFFFF".to_string();
    };
    let op = if opacity_pct <= 0 {
        100
    } else {
        opacity_pct.min(100)
    };
    let alpha = f64::from(op) / 100.0;
    let blend = |ch: i64| -> i32 {
        (((ch as f64) * alpha + 255.0 * (1.0 - alpha)).round() as i32).clamp(0, 255)
    };
    format!("{:02X}{:02X}{:02X}", blend(r), blend(g), blend(b))
}

pub fn px_to_twips(px: i32) -> i32 {
    px * 15
}

pub fn px_to_half_points(px: i32) -> i32 {
    ((f64::from(px) * 1.5).round() as i32).max(12)
}

pub fn px_to_border_eighth_points(px: i32) -> i32 {
    if px <= 0 { 4 } else { (px * 6).clamp(4, 96) }
}

pub fn border_style_to_ooxml(style: &str) -> &'static str {
    match style {
        "none" => "none",
        "dashed" => "dashed",
        "dotted" => "dotted",
        _ => "single",
    }
}
