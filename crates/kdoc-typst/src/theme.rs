//! Theme configuration, strict JSON/YAML decoding, custom template validation,
//! and Typst dictionary serialization mirroring `transfer/typst/theme.go`.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use yaml_rust2::parser::{Event as YamlEvent, Parser as YamlParser};
use yaml_rust2::{Yaml, YamlLoader};

use crate::TypstError;
use crate::escape::{posix_clean, typst_string};
use crate::generator::SourceFile;

const MAX_THEME_FONT_COUNT: usize = 8;
const MAX_THEME_FONT_LEN: usize = 100;
const MAX_COVER_META_ITEMS: usize = 12;
const MAX_TEMPLATE_ASSETS: usize = 32;
const MAX_TEMPLATE_SOURCE_LEN: usize = 512 << 10;
const MAX_TEMPLATE_ASSET_SIZE: usize = 4 << 20;

pub(crate) static HEX_COLOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#[0-9A-Fa-f]{6}$").expect("valid hex color regex"));
static TYPST_ENTRY_FUNC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_-]{0,63}$").expect("valid entry fn regex"));
static PAGE_NUM_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{page\}|\{total\}").expect("valid page token regex"));

/// One label/value entry on the cover page metadata grid.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoverMetaItem {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub value: String,
}

/// Brand styling variables injected safely as data into `template.typ`.
/// Matches Go's flat 26-field `Theme` struct 1:1.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Theme {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accent_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub muted_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub border_color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub link_color: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub body_fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heading_fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mono_fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub body_font_size_pt: f64,
    #[serde(default, rename = "marginTopMm", skip_serializing_if = "is_zero_f64")]
    pub margin_top_mm: f64,
    #[serde(default, rename = "marginBottomMm", skip_serializing_if = "is_zero_f64")]
    pub margin_bottom_mm: f64,
    #[serde(default, rename = "marginLeftMm", skip_serializing_if = "is_zero_f64")]
    pub margin_left_mm: f64,
    #[serde(default, rename = "marginRightMm", skip_serializing_if = "is_zero_f64")]
    pub margin_right_mm: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cover_style: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cover_background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cover_text_color: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cover_meta: Vec<CoverMetaItem>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub header_left: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub header_right: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub footer_left: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub footer_right: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_page_numbers: Option<bool>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub page_number_format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_header_rule: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_footer_rule: Option<bool>,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// Pluggable Typst wrapper template staged at `/template.typ`.
#[derive(Debug, Clone, Default)]
pub struct CustomTemplate {
    pub name: String,
    pub source: String,
    pub entry_function: String,
    pub assets: Vec<SourceFile>,
    pub default_theme: Option<Theme>,
}

/// Decodes and strictly validates a JSON theme configuration.
pub fn parse_theme_json(raw: &[u8]) -> Result<Theme, TypstError> {
    if raw.is_empty() {
        return Err(TypstError::InvalidTheme("empty JSON payload".to_string()));
    }
    let th: Theme = serde_json::from_slice(raw)
        .map_err(|e| TypstError::InvalidTheme(e.to_string()))?;
    th.validate()?;
    Ok(th)
}

/// Decodes and strictly validates a YAML theme configuration (rejects unknown
/// fields, duplicate keys, non-mapping roots, and mismatched scalar/seq types).
pub fn parse_theme_yaml(raw: &[u8]) -> Result<Theme, TypstError> {
    if raw.is_empty() {
        return Err(TypstError::InvalidTheme("empty YAML payload".to_string()));
    }
    let text = std::str::from_utf8(raw)
        .map_err(|e| TypstError::InvalidTheme(format!("invalid UTF-8: {e}")))?;
    reject_duplicate_yaml_keys(text)?;

    let docs = YamlLoader::load_from_str(text)
        .map_err(|e| TypstError::InvalidTheme(e.to_string()))?;
    if docs.len() != 1 {
        return Err(TypstError::InvalidTheme(
            "YAML theme must contain exactly one document".to_string(),
        ));
    }
    let Yaml::Hash(map) = &docs[0] else {
        return Err(TypstError::InvalidTheme(
            "YAML theme root must be a mapping".to_string(),
        ));
    };

    let mut th = Theme::default();
    for (k, v) in map {
        let Some(key) = k.as_str() else {
            return Err(TypstError::InvalidTheme(
                "YAML theme key must be a string".to_string(),
            ));
        };
        match key {
            "accentColor" => th.accent_color = yaml_string(key, v)?,
            "textColor" => th.text_color = yaml_string(key, v)?,
            "mutedColor" => th.muted_color = yaml_string(key, v)?,
            "surfaceColor" => th.surface_color = yaml_string(key, v)?,
            "borderColor" => th.border_color = yaml_string(key, v)?,
            "linkColor" => th.link_color = yaml_string(key, v)?,
            "bodyFonts" => th.body_fonts = yaml_string_vec(key, v)?,
            "headingFonts" => th.heading_fonts = yaml_string_vec(key, v)?,
            "monoFonts" => th.mono_fonts = yaml_string_vec(key, v)?,
            "bodyFontSizePt" => th.body_font_size_pt = yaml_f64(key, v)?,
            "marginTopMm" => th.margin_top_mm = yaml_f64(key, v)?,
            "marginBottomMm" => th.margin_bottom_mm = yaml_f64(key, v)?,
            "marginLeftMm" => th.margin_left_mm = yaml_f64(key, v)?,
            "marginRightMm" => th.margin_right_mm = yaml_f64(key, v)?,
            "coverStyle" => th.cover_style = yaml_string(key, v)?,
            "coverBackground" => th.cover_background = yaml_string(key, v)?,
            "coverTextColor" => th.cover_text_color = yaml_string(key, v)?,
            "coverMeta" => th.cover_meta = yaml_cover_meta(v)?,
            "headerLeft" => th.header_left = yaml_string(key, v)?,
            "headerRight" => th.header_right = yaml_string(key, v)?,
            "footerLeft" => th.footer_left = yaml_string(key, v)?,
            "footerRight" => th.footer_right = yaml_string(key, v)?,
            "showPageNumbers" => th.show_page_numbers = yaml_opt_bool(key, v)?,
            "pageNumberFormat" => th.page_number_format = yaml_string(key, v)?,
            "showHeaderRule" => th.show_header_rule = yaml_opt_bool(key, v)?,
            "showFooterRule" => th.show_footer_rule = yaml_opt_bool(key, v)?,
            other => {
                return Err(TypstError::InvalidTheme(format!(
                    "unknown theme field {other:?}"
                )));
            }
        }
    }
    th.validate()?;
    Ok(th)
}

fn reject_duplicate_yaml_keys(text: &str) -> Result<(), TypstError> {
    #[derive(Clone)]
    enum Container {
        Map { expect_key: bool, seen: HashSet<String> },
        Seq,
    }
    let mut stack: Vec<Container> = Vec::new();
    let mut parser = YamlParser::new_from_str(text);
    loop {
        let (ev, _marker) = parser
            .next_token()
            .map_err(|e| TypstError::InvalidTheme(e.to_string()))?;
        match ev {
            YamlEvent::StreamEnd => break,
            YamlEvent::MappingStart(..) => {
                if let Some(Container::Map { expect_key, .. }) = stack.last_mut() {
                    if *expect_key {
                        return Err(TypstError::InvalidTheme(
                            "non-scalar YAML mapping key".to_string(),
                        ));
                    }
                    *expect_key = true;
                }
                stack.push(Container::Map {
                    expect_key: true,
                    seen: HashSet::new(),
                });
            }
            YamlEvent::SequenceStart(..) => {
                if let Some(Container::Map { expect_key, .. }) = stack.last_mut() {
                    if *expect_key {
                        return Err(TypstError::InvalidTheme(
                            "non-scalar YAML mapping key".to_string(),
                        ));
                    }
                    *expect_key = true;
                }
                stack.push(Container::Seq);
            }
            YamlEvent::MappingEnd | YamlEvent::SequenceEnd => {
                stack.pop();
            }
            YamlEvent::Scalar(key, ..) => {
                if let Some(Container::Map { expect_key, seen }) = stack.last_mut() {
                    if *expect_key {
                        if !seen.insert(key.clone()) {
                            return Err(TypstError::InvalidTheme(format!(
                                "duplicate YAML key {key:?}"
                            )));
                        }
                        *expect_key = false;
                    } else {
                        *expect_key = true;
                    }
                }
            }
            YamlEvent::Alias(..) => {
                if let Some(Container::Map { expect_key, .. }) = stack.last_mut() {
                    if *expect_key {
                        return Err(TypstError::InvalidTheme(
                            "alias key unsupported".to_string(),
                        ));
                    }
                    *expect_key = true;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn yaml_string(field: &str, v: &Yaml) -> Result<String, TypstError> {
    match v {
        Yaml::String(s) => Ok(s.clone()),
        Yaml::Null => Ok(String::new()),
        _ => Err(TypstError::InvalidTheme(format!(
            "field {field:?} must be a string"
        ))),
    }
}

fn yaml_string_vec(field: &str, v: &Yaml) -> Result<Vec<String>, TypstError> {
    match v {
        Yaml::Null => Ok(Vec::new()),
        Yaml::Array(arr) => arr
            .iter()
            .map(|item| match item {
                Yaml::String(s) => Ok(s.clone()),
                _ => Err(TypstError::InvalidTheme(format!(
                    "field {field:?} entries must be strings"
                ))),
            })
            .collect(),
        _ => Err(TypstError::InvalidTheme(format!(
            "field {field:?} must be a list of strings"
        ))),
    }
}

fn yaml_f64(field: &str, v: &Yaml) -> Result<f64, TypstError> {
    match v {
        Yaml::Integer(i) => Ok(*i as f64),
        Yaml::Real(s) => s
            .parse::<f64>()
            .map_err(|_| TypstError::InvalidTheme(format!("field {field:?} must be a number"))),
        Yaml::Null => Ok(0.0),
        _ => Err(TypstError::InvalidTheme(format!(
            "field {field:?} must be a number"
        ))),
    }
}

fn yaml_opt_bool(field: &str, v: &Yaml) -> Result<Option<bool>, TypstError> {
    match v {
        Yaml::Boolean(b) => Ok(Some(*b)),
        Yaml::Null => Ok(None),
        _ => Err(TypstError::InvalidTheme(format!(
            "field {field:?} must be a boolean"
        ))),
    }
}

fn yaml_cover_meta(v: &Yaml) -> Result<Vec<CoverMetaItem>, TypstError> {
    match v {
        Yaml::Null => Ok(Vec::new()),
        Yaml::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Yaml::Hash(m) = item else {
                    return Err(TypstError::InvalidTheme(
                        "coverMeta entries must be mappings".to_string(),
                    ));
                };
                let mut entry = CoverMetaItem::default();
                for (mk, mv) in m {
                    let Some(ks) = mk.as_str() else {
                        return Err(TypstError::InvalidTheme(
                            "coverMeta key must be a string".to_string(),
                        ));
                    };
                    match ks {
                        "label" => entry.label = yaml_string("coverMeta.label", mv)?,
                        "value" => entry.value = yaml_string("coverMeta.value", mv)?,
                        other => {
                            return Err(TypstError::InvalidTheme(format!(
                                "unknown coverMeta field {other:?}"
                            )));
                        }
                    }
                }
                out.push(entry);
            }
            Ok(out)
        }
        _ => Err(TypstError::InvalidTheme(
            "field \"coverMeta\" must be a list".to_string(),
        )),
    }
}

impl Theme {
    /// Checks every color, font stack, numeric range, cover style, and list cap.
    pub fn validate(&self) -> Result<(), TypstError> {
        let check_color = |field: &str, val: &str| -> Result<(), TypstError> {
            let v = val.trim();
            if v.is_empty() {
                return Ok(());
            }
            if !HEX_COLOR_RE.is_match(v) {
                return Err(TypstError::InvalidTheme(format!(
                    "{field} must be 6-digit hex color (#RRGGBB), got {val:?}"
                )));
            }
            Ok(())
        };
        for (field, val) in [
            ("accentColor", &self.accent_color),
            ("textColor", &self.text_color),
            ("mutedColor", &self.muted_color),
            ("surfaceColor", &self.surface_color),
            ("borderColor", &self.border_color),
            ("linkColor", &self.link_color),
            ("coverBackground", &self.cover_background),
            ("coverTextColor", &self.cover_text_color),
        ] {
            check_color(field, val)?;
        }

        let check_fonts = |field: &str, fonts: &[String]| -> Result<(), TypstError> {
            if fonts.len() > MAX_THEME_FONT_COUNT {
                return Err(TypstError::InvalidTheme(format!(
                    "{field} supports at most {MAX_THEME_FONT_COUNT} fonts"
                )));
            }
            for f in fonts {
                let trimmed = f.trim();
                let char_len = trimmed.chars().count();
                if trimmed.is_empty() || char_len > MAX_THEME_FONT_LEN {
                    return Err(TypstError::InvalidTheme(format!(
                        "{field} entry must be 1..{MAX_THEME_FONT_LEN} chars"
                    )));
                }
                if trimmed.chars().any(char::is_control) {
                    return Err(TypstError::InvalidTheme(format!(
                        "{field} contains control character"
                    )));
                }
            }
            Ok(())
        };
        check_fonts("bodyFonts", &self.body_fonts)?;
        check_fonts("headingFonts", &self.heading_fonts)?;
        check_fonts("monoFonts", &self.mono_fonts)?;

        if self.body_font_size_pt != 0.0
            && !(8.0..=14.0).contains(&self.body_font_size_pt)
        {
            return Err(TypstError::InvalidTheme(
                "bodyFontSizePt must be in [8, 14]".to_string(),
            ));
        }
        for (name, val) in [
            ("marginTopMm", self.margin_top_mm),
            ("marginBottomMm", self.margin_bottom_mm),
            ("marginLeftMm", self.margin_left_mm),
            ("marginRightMm", self.margin_right_mm),
        ] {
            if val != 0.0 && !(10.0..=40.0).contains(&val) {
                return Err(TypstError::InvalidTheme(format!(
                    "{name} must be in [10, 40]"
                )));
            }
        }
        match self.cover_style.trim() {
            "" | "default" | "centered" | "banner" | "minimal" => {}
            other => {
                return Err(TypstError::InvalidTheme(format!(
                    "unsupported coverStyle {other:?}"
                )));
            }
        }
        if self.cover_meta.len() > MAX_COVER_META_ITEMS {
            return Err(TypstError::InvalidTheme(format!(
                "coverMeta supports at most {MAX_COVER_META_ITEMS} items"
            )));
        }
        Ok(())
    }

    /// Overlays non-zero fields of `override_theme` on top of `base`.
    pub fn merge_opt(base: Option<&Theme>, override_theme: Option<&Theme>) -> Option<Theme> {
        if base.is_none() && override_theme.is_none() {
            return None;
        }
        let mut out = base.cloned().unwrap_or_default();
        let Some(ov) = override_theme else {
            return Some(out);
        };
        if !ov.accent_color.trim().is_empty() {
            out.accent_color = ov.accent_color.trim().to_string();
        }
        if !ov.text_color.trim().is_empty() {
            out.text_color = ov.text_color.trim().to_string();
        }
        if !ov.muted_color.trim().is_empty() {
            out.muted_color = ov.muted_color.trim().to_string();
        }
        if !ov.surface_color.trim().is_empty() {
            out.surface_color = ov.surface_color.trim().to_string();
        }
        if !ov.border_color.trim().is_empty() {
            out.border_color = ov.border_color.trim().to_string();
        }
        if !ov.link_color.trim().is_empty() {
            out.link_color = ov.link_color.trim().to_string();
        }
        if !ov.body_fonts.is_empty() {
            out.body_fonts = ov.body_fonts.clone();
        }
        if !ov.heading_fonts.is_empty() {
            out.heading_fonts = ov.heading_fonts.clone();
        }
        if !ov.mono_fonts.is_empty() {
            out.mono_fonts = ov.mono_fonts.clone();
        }
        if ov.body_font_size_pt != 0.0 {
            out.body_font_size_pt = ov.body_font_size_pt;
        }
        if ov.margin_top_mm != 0.0 {
            out.margin_top_mm = ov.margin_top_mm;
        }
        if ov.margin_bottom_mm != 0.0 {
            out.margin_bottom_mm = ov.margin_bottom_mm;
        }
        if ov.margin_left_mm != 0.0 {
            out.margin_left_mm = ov.margin_left_mm;
        }
        if ov.margin_right_mm != 0.0 {
            out.margin_right_mm = ov.margin_right_mm;
        }
        if !ov.cover_style.trim().is_empty() {
            out.cover_style = ov.cover_style.trim().to_string();
        }
        if !ov.cover_background.trim().is_empty() {
            out.cover_background = ov.cover_background.trim().to_string();
        }
        if !ov.cover_text_color.trim().is_empty() {
            out.cover_text_color = ov.cover_text_color.trim().to_string();
        }
        if !ov.cover_meta.is_empty() {
            out.cover_meta = ov.cover_meta.clone();
        }
        if !ov.header_left.is_empty() {
            out.header_left = ov.header_left.clone();
        }
        if !ov.header_right.is_empty() {
            out.header_right = ov.header_right.clone();
        }
        if !ov.footer_left.is_empty() {
            out.footer_left = ov.footer_left.clone();
        }
        if !ov.footer_right.is_empty() {
            out.footer_right = ov.footer_right.clone();
        }
        if ov.show_page_numbers.is_some() {
            out.show_page_numbers = ov.show_page_numbers;
        }
        if !ov.page_number_format.is_empty() {
            out.page_number_format = ov.page_number_format.clone();
        }
        if ov.show_header_rule.is_some() {
            out.show_header_rule = ov.show_header_rule;
        }
        if ov.show_footer_rule.is_some() {
            out.show_footer_rule = ov.show_footer_rule;
        }
        Some(out)
    }

    /// Overlays non-zero fields of `override_theme` on top of `self`.
    pub fn merge(&self, override_theme: Option<&Theme>) -> Theme {
        Self::merge_opt(Some(self), override_theme).unwrap()
    }
}

impl CustomTemplate {
    /// Checks custom template source, entry function, default theme, and asset paths.
    pub fn validate(&self) -> Result<(), TypstError> {
        if self.source.trim().is_empty() {
            return Err(TypstError::InvalidTemplate("empty template source".to_string()));
        }
        if self.source.len() > MAX_TEMPLATE_SOURCE_LEN {
            return Err(TypstError::InvalidTemplate(format!(
                "template source exceeds {MAX_TEMPLATE_SOURCE_LEN} bytes"
            )));
        }
        let entry = self.entry_function.trim();
        if !entry.is_empty() && !TYPST_ENTRY_FUNC_RE.is_match(entry) {
            return Err(TypstError::InvalidTemplate(format!(
                "invalid entry function {:?}",
                self.entry_function
            )));
        }
        if let Some(ref th) = self.default_theme {
            th.validate()
                .map_err(|e| TypstError::InvalidTemplate(format!("default theme: {e}")))?;
        }
        if self.assets.len() > MAX_TEMPLATE_ASSETS {
            return Err(TypstError::InvalidTemplate(format!(
                "too many template assets (max {MAX_TEMPLATE_ASSETS})"
            )));
        }
        let mut seen: HashSet<String> = HashSet::with_capacity(self.assets.len());
        for asset in &self.assets {
            let rel = asset.rel_path.trim();
            if rel.is_empty()
                || rel.contains('\0')
                || rel.starts_with('/')
                || rel.starts_with('\\')
            {
                return Err(TypstError::InvalidTemplate(format!(
                    "unsafe asset path {:?}",
                    asset.rel_path
                )));
            }
            let slashed = rel.replace('\\', "/");
            if slashed
                .split('/')
                .any(|seg| seg.is_empty() || seg == "." || seg == "..")
            {
                return Err(TypstError::InvalidTemplate(format!(
                    "unsafe asset path {:?}",
                    asset.rel_path
                )));
            }
            let clean = posix_clean(&slashed);
            let lower = clean.to_ascii_lowercase();
            if lower == "main.typ"
                || lower == "template.typ"
                || lower == "template-base.typ"
                || lower.starts_with("docs/")
            {
                return Err(TypstError::InvalidTemplate(format!(
                    "asset path {:?} conflicts with reserved sandbox path",
                    asset.rel_path
                )));
            }
            if !seen.insert(lower) {
                return Err(TypstError::InvalidTemplate(format!(
                    "duplicate asset path {:?}",
                    asset.rel_path
                )));
            }
            if asset.data.len() > MAX_TEMPLATE_ASSET_SIZE {
                return Err(TypstError::InvalidTemplate(format!(
                    "asset {:?} exceeds {MAX_TEMPLATE_ASSET_SIZE} bytes",
                    asset.rel_path
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn effective_entry_function(&self) -> &str {
        let trimmed = self.entry_function.trim();
        if trimmed.is_empty() {
            "docfabric-handbook"
        } else {
            trimmed
        }
    }
}

enum PageNumPart {
    Text(String),
    Page,
    Total,
}

fn split_page_number_format(fmt_str: &str) -> Vec<PageNumPart> {
    if fmt_str.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut last = 0usize;
    for m in PAGE_NUM_TOKEN_RE.find_iter(fmt_str) {
        if m.start() > last {
            parts.push(PageNumPart::Text(fmt_str[last..m.start()].to_string()));
        }
        if m.as_str() == "{page}" {
            parts.push(PageNumPart::Page);
        } else {
            parts.push(PageNumPart::Total);
        }
        last = m.end();
    }
    if last < fmt_str.len() {
        parts.push(PageNumPart::Text(fmt_str[last..].to_string()));
    }
    parts
}

fn typst_string_array(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| typst_string(s.trim())).collect();
    if parts.len() == 1 {
        format!("({},)", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

/// Serializes validated theme data as a pure Typst dictionary literal.
/// Note: `accentColor` is intentionally promoted to the top-level `accent-color`
/// parameter by `build_main_typst` and excluded from `theme: (...)`.
pub fn render_theme_dict(th: Option<&Theme>) -> String {
    let Some(th) = th else {
        return "(:)".to_string();
    };
    let mut entries: Vec<String> = Vec::new();
    let add_str = |entries: &mut Vec<String>, key: &str, val: &str| {
        if !val.is_empty() {
            entries.push(format!("{key}: {}", typst_string(val)));
        }
    };
    let add_hex = |entries: &mut Vec<String>, key: &str, val: &str| {
        let v = val.trim().to_ascii_uppercase();
        if !v.is_empty() && HEX_COLOR_RE.is_match(&v) {
            entries.push(format!("{key}: {}", typst_string(&v)));
        }
    };
    add_hex(&mut entries, "text-color", &th.text_color);
    add_hex(&mut entries, "muted-color", &th.muted_color);
    add_hex(&mut entries, "surface-color", &th.surface_color);
    add_hex(&mut entries, "border-color", &th.border_color);
    add_hex(&mut entries, "link-color", &th.link_color);
    if !th.body_fonts.is_empty() {
        entries.push(format!("body-fonts: {}", typst_string_array(&th.body_fonts)));
    }
    if !th.heading_fonts.is_empty() {
        entries.push(format!(
            "heading-fonts: {}",
            typst_string_array(&th.heading_fonts)
        ));
    }
    if !th.mono_fonts.is_empty() {
        entries.push(format!("mono-fonts: {}", typst_string_array(&th.mono_fonts)));
    }
    if (8.0..=14.0).contains(&th.body_font_size_pt) {
        entries.push(format!("body-size: {:.2}pt", th.body_font_size_pt));
    }
    if (10.0..=40.0).contains(&th.margin_top_mm) {
        entries.push(format!("margin-top: {:.2}mm", th.margin_top_mm));
    }
    if (10.0..=40.0).contains(&th.margin_bottom_mm) {
        entries.push(format!("margin-bottom: {:.2}mm", th.margin_bottom_mm));
    }
    if (10.0..=40.0).contains(&th.margin_left_mm) {
        entries.push(format!("margin-left: {:.2}mm", th.margin_left_mm));
    }
    if (10.0..=40.0).contains(&th.margin_right_mm) {
        entries.push(format!("margin-right: {:.2}mm", th.margin_right_mm));
    }
    add_str(&mut entries, "cover-style", th.cover_style.trim());
    add_hex(&mut entries, "cover-bg", &th.cover_background);
    add_hex(&mut entries, "cover-text", &th.cover_text_color);
    if !th.cover_meta.is_empty() {
        let items: Vec<String> = th
            .cover_meta
            .iter()
            .map(|it| {
                format!(
                    "(label: {}, value: {})",
                    typst_string(&it.label),
                    typst_string(&it.value)
                )
            })
            .collect();
        if items.len() == 1 {
            entries.push(format!("cover-meta: ({},)", items[0]));
        } else {
            entries.push(format!("cover-meta: ({})", items.join(", ")));
        }
    }
    add_str(&mut entries, "header-left", &th.header_left);
    add_str(&mut entries, "header-right", &th.header_right);
    add_str(&mut entries, "footer-left", &th.footer_left);
    add_str(&mut entries, "footer-right", &th.footer_right);
    if let Some(show) = th.show_page_numbers {
        entries.push(format!("show-page-numbers: {show}"));
    }
    if !th.page_number_format.is_empty() {
        let parts = split_page_number_format(&th.page_number_format);
        let encoded: Vec<String> = parts
            .into_iter()
            .map(|p| match p {
                PageNumPart::Text(v) => format!("(kind: \"text\", value: {})", typst_string(&v)),
                PageNumPart::Page => "(kind: \"page\", value: \"\")".to_string(),
                PageNumPart::Total => "(kind: \"total\", value: \"\")".to_string(),
            })
            .collect();
        if encoded.len() == 1 {
            entries.push(format!("page-number-parts: ({},)", encoded[0]));
        } else {
            entries.push(format!("page-number-parts: ({})", encoded.join(", ")));
        }
    }
    if let Some(show) = th.show_header_rule {
        entries.push(format!("show-header-rule: {show}"));
    }
    if let Some(show) = th.show_footer_rule {
        entries.push(format!("show-footer-rule: {show}"));
    }
    if entries.is_empty() {
        "(:)".to_string()
    } else {
        format!("({})", entries.join(", "))
    }
}
