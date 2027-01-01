//! Bidirectional KDoc V1 ↔ ReqIF XHTML 1.1 converter mirroring
//! `transfer/reqif/xhtml_kdoc.go`.
//!
//! Exports images and attachments exclusively as `<xhtml:object>` (never
//! `<xhtml:img>`), deterministically degrades non-XHTML KDoc extension blocks,
//! and supports host-injected `ImageRasterizer` for SVG rasterization and
//! versioned perceptual dHash asset restoration on import.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use kdoc_transfer::{
    BlockIdAllocator, ImageRasterizer, ImportImageKind, compute_asset_fingerprint,
    deterministic_placeholder_asset_id, drawing_key, is_safe_kdoc_link_href,
    is_valid_kdoc_code_language, is_valid_kdoc_hex6, match_asset_fingerprint_with_dim_delta,
    mermaid_code_sha256, normalize_kdoc_arrays, normalize_kdoc_nesting, posix_path_base,
    posix_path_ext, sniff_import_image_media_type, validate_kdoc_body,
};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde_json::{Map, Value, json};

use crate::ReqIFError;
use crate::AssetFingerprint;
use crate::model::ConversionWarning;
use crate::package_zip::{is_external_media_uri, resolve_media_path, sanitize_media_filename};
use crate::xml_decode::{DEFAULT_MAX_XML_DEPTH, DEFAULT_MAX_XML_TOKENS, local_name_of, resolve_strict_general_ref};
use crate::xml_encode::{xml_escape_attr, xml_escape_text};

pub const WARNING_CODE_XHTML_HEADING_FLATTENED: &str = "xhtml_heading_flattened";
pub const WARNING_CODE_DEGRADED_BLOCK_TYPES: &str = "degraded_block_types";
pub const WARNING_CODE_ORDERED_LIST_START_LOST: &str = "ordered_list_start_degraded";
pub const WARNING_CODE_CODE_CLASS_STRIPPED: &str = "xhtml_code_class_stripped";
pub const WARNING_CODE_EXTERNAL_MEDIA_BLOCKED: &str = "external_media_ref_blocked";
pub const WARNING_CODE_SUB_SUP_FLATTENED: &str = "xhtml_sub_sup_flattened";
pub const WARNING_CODE_IMG_CONVERTED: &str = "xhtml_img_converted";
pub const WARNING_CODE_MEDIA_MISSING: &str = "media_file_missing";

/// Binary media resource supplied to `kdoc_to_xhtml`.
#[derive(Debug, Clone, Default)]
pub struct MediaResource {
    pub asset_id: String,
    pub filename: String,
    pub media_type: String,
    pub alt_text: String,
    pub data: Vec<u8>,
}

/// Callback resolving an asset ID into binary media bytes and metadata.
pub type AssetResolverFn<'a> = dyn Fn(&str) -> Option<MediaResource> + 'a;

/// Controls KDoc V1 → ReqIF XHTML 1.1 conversion.
#[derive(Default)]
pub struct KDocToXHTMLOptions<'a> {
    pub assets: Option<&'a HashMap<String, MediaResource>>,
    pub resolve_asset: Option<&'a AssetResolverFn<'a>>,
    pub mermaid_renders: Option<&'a HashMap<String, MediaResource>>,
    pub drawings: Option<&'a HashMap<String, MediaResource>>,
    pub rasterizer: Option<&'a dyn ImageRasterizer>,
    pub rasterize_svg: bool,
    pub strict_no_class: bool,
    pub used_media_paths: Option<&'a mut HashSet<String>>,
}

/// Output of KDoc V1 → ReqIF XHTML 1.1 conversion.
#[derive(Debug, Clone, Default)]
pub struct XHTMLConversionResult {
    pub xhtml: String,
    pub media_files: HashMap<String, Vec<u8>>,
    pub asset_fingerprints: HashMap<String, AssetFingerprint>,
    pub degraded_block_ids: Vec<String>,
    pub degraded_block_types: Vec<String>,
    pub warnings: Vec<ConversionWarning>,
}

/// One resolved or newly discovered media asset extracted from XHTML.
#[derive(Debug, Clone, Default)]
pub struct ImportedMedia {
    pub asset_id: String,
    pub source_path: String,
    pub media_type: String,
    pub alt_text: String,
    pub data: Vec<u8>,
    pub restored: bool,
    pub fingerprint: AssetFingerprint,
}

/// Controls ReqIF XHTML 1.1 → KDoc V1 conversion.
#[derive(Default)]
pub struct XHTMLToKDocOptions<'a> {
    pub base_reqif_path: String,
    pub package_files: Option<&'a HashMap<String, Vec<u8>>>,
    pub known_fingerprints: Option<&'a HashMap<String, AssetFingerprint>>,
    pub rasterizer: Option<&'a dyn ImageRasterizer>,
    pub id_allocator: Option<&'a mut BlockIdAllocator>,
}

/// Output of ReqIF XHTML 1.1 → KDoc V1 conversion.
#[derive(Debug, Clone, Default)]
pub struct KDocConversionResult {
    pub body: Value,
    pub media: Vec<ImportedMedia>,
    pub warnings: Vec<ConversionWarning>,
    pub restored_count: usize,
}

/// Converts a KDoc V1 document (or fragment) into ReqIF XHTML 1.1 wrapped in `<xhtml:div>`.
pub fn kdoc_to_xhtml(
    doc: &Value,
    mut opts: KDocToXHTMLOptions<'_>,
) -> Result<XHTMLConversionResult, ReqIFError> {
    let mut local_used = HashSet::new();
    let used_paths = match opts.used_media_paths.take() {
        Some(ext) => ext,
        None => &mut local_used,
    };

    let mut conv = KDocToXhtmlConv {
        assets: opts.assets,
        resolve_asset: opts.resolve_asset,
        mermaid_renders: opts.mermaid_renders,
        drawings: opts.drawings,
        rasterizer: opts.rasterizer,
        rasterize_svg: opts.rasterize_svg,
        strict_no_class: opts.strict_no_class,
        used_paths,
        asset_to_path: HashMap::new(),
        media_seq: 0,
        degraded_type_seen: HashSet::new(),
        res: XHTMLConversionResult::default(),
    };

    let mut inner = String::new();
    if let Some(arr) = doc.get("content").and_then(Value::as_array) {
        conv.write_blocks(&mut inner, arr);
    }
    conv.res.xhtml = format!("<xhtml:div>{inner}</xhtml:div>");
    if !conv.res.degraded_block_types.is_empty() {
        conv.res.warnings.push(ConversionWarning {
            code: WARNING_CODE_DEGRADED_BLOCK_TYPES.to_string(),
            message: format!(
                "non-XHTML KDoc extension blocks deterministically degraded: {}",
                conv.res.degraded_block_types.join(", ")
            ),
            block_id: String::new(),
            path: String::new(),
        });
    }
    Ok(conv.res)
}

struct KDocToXhtmlConv<'a> {
    assets: Option<&'a HashMap<String, MediaResource>>,
    resolve_asset: Option<&'a AssetResolverFn<'a>>,
    mermaid_renders: Option<&'a HashMap<String, MediaResource>>,
    drawings: Option<&'a HashMap<String, MediaResource>>,
    rasterizer: Option<&'a dyn ImageRasterizer>,
    rasterize_svg: bool,
    strict_no_class: bool,
    used_paths: &'a mut HashSet<String>,
    asset_to_path: HashMap<String, String>,
    media_seq: usize,
    degraded_type_seen: HashSet<String>,
    res: XHTMLConversionResult,
}

impl<'a> KDocToXhtmlConv<'a> {
    fn mark_degraded(&mut self, blk_type: &str, blk_id: &str) {
        if !blk_id.is_empty() {
            self.res.degraded_block_ids.push(blk_id.to_string());
        }
        if self.degraded_type_seen.insert(blk_type.to_string()) {
            self.res.degraded_block_types.push(blk_type.to_string());
        }
    }

    fn resolve_asset(&self, asset_id: &str) -> Option<MediaResource> {
        if asset_id.is_empty() {
            return None;
        }
        if let Some(map) = self.assets
            && let Some(m) = map.get(asset_id)
        {
            let mut copy = m.clone();
            if copy.asset_id.is_empty() {
                copy.asset_id = asset_id.to_string();
            }
            return Some(copy);
        }
        if let Some(resolver) = self.resolve_asset
            && let Some(mut copy) = resolver(asset_id)
        {
            if copy.asset_id.is_empty() {
                copy.asset_id = asset_id.to_string();
            }
            return Some(copy);
        }
        None
    }

    fn store_media(
        &mut self,
        cache_key: &str,
        res: MediaResource,
        fallback_stem: &str,
        fallback_ext: &str,
        force_rasterize_svg: bool,
    ) -> Option<(String, AssetFingerprint)> {
        if res.data.is_empty() {
            return None;
        }
        let mut data = res.data;
        let mut mime = res.media_type.trim().to_ascii_lowercase();
        if mime.is_empty() {
            mime = sniff_import_image_media_type(&data, &res.filename)
                .unwrap_or("application/octet-stream")
                .to_string();
        }
        let mut ext = posix_path_ext(&res.filename).to_string();
        if ext.is_empty() {
            ext = extension_for_mime(&mime, fallback_ext).to_string();
        }

        if (force_rasterize_svg || self.rasterize_svg)
            && (mime == "image/svg+xml" || ext.eq_ignore_ascii_case(".svg"))
            && let Some(r) = self.rasterizer
            && let Ok(raster) = r.rasterize_svg_to_png(&data)
        {
            data = raster.png_bytes;
            mime = "image/png".to_string();
            ext = ".png".to_string();
        }

        if !cache_key.is_empty()
            && let Some(existing) = self.asset_to_path.get(cache_key)
        {
            let fp = self
                .res
                .asset_fingerprints
                .get(cache_key)
                .cloned()
                .unwrap_or_default();
            return Some((existing.clone(), fp));
        }

        self.media_seq += 1;
        let seq_stem = format!("{fallback_stem}_{:03}", self.media_seq);
        let raw_name = if res.filename.is_empty() {
            format!("{seq_stem}{ext}")
        } else {
            res.filename
        };
        let mut safe_name = sanitize_media_filename(&raw_name, &seq_stem, &ext);
        if !ext.is_empty() && posix_path_ext(&safe_name).is_empty() {
            safe_name.push_str(&ext.to_ascii_lowercase());
        }
        if mime == "image/png" && !posix_path_ext(&safe_name).eq_ignore_ascii_case(".png") {
            let cur_ext = posix_path_ext(&safe_name);
            let stem = safe_name.strip_suffix(cur_ext).unwrap_or(&safe_name);
            safe_name = format!("{stem}.png");
        }

        let mut candidate = format!("files/{safe_name}");
        if self.used_paths.contains(&candidate) {
            let cur_ext = posix_path_ext(&safe_name);
            let stem = safe_name.strip_suffix(cur_ext).unwrap_or(&safe_name);
            let mut idx = 2usize;
            loop {
                let alt = format!("files/{stem}_{idx}{cur_ext}");
                if !self.used_paths.contains(&alt) {
                    candidate = alt;
                    break;
                }
                idx += 1;
            }
        }
        self.used_paths.insert(candidate.clone());
        let fp = compute_asset_fingerprint(&data, &mime, self.rasterizer);
        self.res.media_files.insert(candidate.clone(), data);
        if !cache_key.is_empty() {
            self.asset_to_path
                .insert(cache_key.to_string(), candidate.clone());
            self.res
                .asset_fingerprints
                .insert(cache_key.to_string(), fp.clone());
        }
        Some((candidate, fp))
    }

    fn write_blocks(&mut self, b: &mut String, blocks: &[Value]) {
        for raw in blocks {
            if let Some(obj) = raw.as_object() {
                self.write_block(b, obj);
            }
        }
    }

    fn write_block(&mut self, b: &mut String, blk: &Map<String, Value>) {
        let typ = blk.get("type").and_then(Value::as_str).unwrap_or("");
        let id = blk.get("id").and_then(Value::as_str).unwrap_or("");
        let attrs = blk.get("attrs").and_then(Value::as_object);
        let children = blk.get("content").and_then(Value::as_array);

        match typ {
            "section" => {
                if let Some(ch) = children {
                    self.write_blocks(b, ch);
                }
            }
            "heading" => {
                self.res.warnings.push(ConversionWarning {
                    code: WARNING_CODE_XHTML_HEADING_FLATTENED.to_string(),
                    message: "heading flattened to bold paragraph in ReqIF XHTML".to_string(),
                    block_id: id.to_string(),
                    path: String::new(),
                });
                b.push_str("<xhtml:p><xhtml:strong>");
                if let Some(ch) = children {
                    self.write_inlines(b, ch);
                }
                b.push_str("</xhtml:strong></xhtml:p>");
            }
            "paragraph" => {
                b.push_str("<xhtml:p>");
                if let Some(ch) = children {
                    self.write_inlines(b, ch);
                }
                b.push_str("</xhtml:p>");
            }
            "bulletList" => {
                b.push_str("<xhtml:ul>");
                if let Some(ch) = children {
                    for li in ch {
                        if let Some(li_obj) = li.as_object() {
                            b.push_str("<xhtml:li>");
                            if let Some(inner) = li_obj.get("content").and_then(Value::as_array) {
                                self.write_blocks(b, inner);
                            }
                            b.push_str("</xhtml:li>");
                        }
                    }
                }
                b.push_str("</xhtml:ul>");
            }
            "orderedList" => {
                let start = attrs.and_then(|a| int_from_map(a, "start")).unwrap_or(1);
                if start > 1 {
                    self.res.warnings.push(ConversionWarning {
                        code: WARNING_CODE_ORDERED_LIST_START_LOST.to_string(),
                        message: format!("orderedList start={start} degraded to 1 in ReqIF XHTML"),
                        block_id: id.to_string(),
                        path: String::new(),
                    });
                }
                b.push_str("<xhtml:ol>");
                if let Some(ch) = children {
                    for li in ch {
                        if let Some(li_obj) = li.as_object() {
                            b.push_str("<xhtml:li>");
                            if let Some(inner) = li_obj.get("content").and_then(Value::as_array) {
                                self.write_blocks(b, inner);
                            }
                            b.push_str("</xhtml:li>");
                        }
                    }
                }
                b.push_str("</xhtml:ol>");
            }
            "blockquote" => {
                b.push_str("<xhtml:blockquote>");
                if let Some(ch) = children {
                    self.write_blocks(b, ch);
                }
                b.push_str("</xhtml:blockquote>");
            }
            "table" => {
                b.push_str("<xhtml:table><xhtml:tbody>");
                if let Some(rows) = children {
                    for row in rows {
                        let Some(row_obj) = row.as_object() else {
                            continue;
                        };
                        b.push_str("<xhtml:tr>");
                        if let Some(cells) = row_obj.get("content").and_then(Value::as_array) {
                            for cell in cells {
                                let Some(cell_obj) = cell.as_object() else {
                                    continue;
                                };
                                let tag = if cell_obj.get("type").and_then(Value::as_str)
                                    == Some("tableHeader")
                                {
                                    "xhtml:th"
                                } else {
                                    "xhtml:td"
                                };
                                let _ = write!(b, "<{tag}");
                                if let Some(ca) = cell_obj.get("attrs").and_then(Value::as_object) {
                                    if let Some(cs) = int_from_map(ca, "colspan")
                                        && cs > 1
                                    {
                                        let _ = write!(b, r#" colspan="{cs}""#);
                                    }
                                    if let Some(rs) = int_from_map(ca, "rowspan")
                                        && rs > 1
                                    {
                                        let _ = write!(b, r#" rowspan="{rs}""#);
                                    }
                                }
                                b.push('>');
                                if let Some(inner) =
                                    cell_obj.get("content").and_then(Value::as_array)
                                {
                                    self.write_blocks(b, inner);
                                }
                                let _ = write!(b, "</{tag}>");
                            }
                        }
                        b.push_str("</xhtml:tr>");
                    }
                }
                b.push_str("</xhtml:tbody></xhtml:table>");
            }
            "codeBlock" => {
                let lang = attrs
                    .and_then(|a| a.get("language"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let code_text = children
                    .map(|arr| {
                        let mut s = String::new();
                        for n in arr {
                            if let Some(t) = n.get("text").and_then(Value::as_str) {
                                s.push_str(t);
                            }
                        }
                        s
                    })
                    .unwrap_or_default();
                b.push_str("<xhtml:pre><xhtml:code");
                if !lang.is_empty() {
                    if self.strict_no_class {
                        self.res.warnings.push(ConversionWarning {
                            code: WARNING_CODE_CODE_CLASS_STRIPPED.to_string(),
                            message: format!(
                                "stripped language-{lang} class under strict XHTML mode"
                            ),
                            block_id: id.to_string(),
                            path: String::new(),
                        });
                    } else if is_valid_kdoc_code_language(lang) {
                        let _ = write!(b, r#" class="language-{}""#, xml_escape_attr(lang));
                    }
                }
                let _ = write!(b, ">{}</xhtml:code></xhtml:pre>", xml_escape_text(&code_text));
            }
            "divider" => {
                b.push_str("<xhtml:hr/>");
            }
            "image" => {
                let asset_id = attrs
                    .and_then(|a| a.get("assetId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let alt = attrs
                    .and_then(|a| a.get("altText"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let Some(res) = self.resolve_asset(asset_id) else {
                    let label = if alt.is_empty() { asset_id } else { alt };
                    let _ = write!(
                        b,
                        "<xhtml:p>[Image unavailable: {}]</xhtml:p>",
                        xml_escape_text(label)
                    );
                    return;
                };
                let eff_alt = if !alt.is_empty() {
                    alt.to_string()
                } else {
                    res.alt_text.clone()
                };
                let Some((zip_path, fp)) =
                    self.store_media(asset_id, res, "img", ".png", false)
                else {
                    let _ = write!(
                        b,
                        "<xhtml:p>[Image unavailable: {}]</xhtml:p>",
                        xml_escape_text(asset_id)
                    );
                    return;
                };
                let w = attrs
                    .and_then(|a| int_from_map(a, "width"))
                    .filter(|v| *v > 0)
                    .unwrap_or(fp.width as i64);
                let h = attrs
                    .and_then(|a| int_from_map(a, "height"))
                    .filter(|v| *v > 0)
                    .unwrap_or(fp.height as i64);
                write_xhtml_object(b, &zip_path, &fp.mime_type, w, h, &eff_alt);
            }
            "attachment" => {
                let asset_id = attrs
                    .and_then(|a| a.get("assetId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let Some(res) = self.resolve_asset(asset_id) else {
                    let _ = write!(
                        b,
                        "<xhtml:p>[Attachment unavailable: {}]</xhtml:p>",
                        xml_escape_text(asset_id)
                    );
                    return;
                };
                let fname = res.filename.clone();
                let Some((zip_path, fp)) =
                    self.store_media(asset_id, res, "att", ".bin", false)
                else {
                    let _ = write!(
                        b,
                        "<xhtml:p>[Attachment unavailable: {}]</xhtml:p>",
                        xml_escape_text(asset_id)
                    );
                    return;
                };
                let label = if fname.is_empty() {
                    posix_path_base(&zip_path).to_string()
                } else {
                    fname
                };
                write_xhtml_object(b, &zip_path, &fp.mime_type, 0, 0, &label);
            }
            "callout" => {
                self.mark_degraded(typ, id);
                let kind = attrs
                    .and_then(|a| a.get("kind"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("info")
                    .to_ascii_uppercase();
                let _ = write!(
                    b,
                    "<xhtml:blockquote><xhtml:p><xhtml:strong>[{}]</xhtml:strong></xhtml:p>",
                    xml_escape_text(&kind)
                );
                if let Some(ch) = children {
                    self.write_blocks(b, ch);
                }
                b.push_str("</xhtml:blockquote>");
            }
            "taskList" => {
                self.mark_degraded(typ, id);
                b.push_str("<xhtml:ul>");
                if let Some(ch) = children {
                    for ti in ch {
                        let Some(ti_obj) = ti.as_object() else {
                            continue;
                        };
                        let checked = ti_obj
                            .get("attrs")
                            .and_then(|a| a.get("checked"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let prefix = if checked { "[x] " } else { "[ ] " };
                        b.push_str("<xhtml:li>");
                        if let Some(inner) = ti_obj.get("content").and_then(Value::as_array)
                            && let Some((first, rest)) = inner.split_first()
                        {
                            if first.get("type").and_then(Value::as_str) == Some("paragraph") {
                                b.push_str("<xhtml:p>");
                                b.push_str(prefix);
                                if let Some(inlines) =
                                    first.get("content").and_then(Value::as_array)
                                {
                                    self.write_inlines(b, inlines);
                                }
                                b.push_str("</xhtml:p>");
                                self.write_blocks(b, rest);
                            } else {
                                let _ = write!(b, "<xhtml:p>{prefix}</xhtml:p>");
                                self.write_blocks(b, inner);
                            }
                        } else {
                            let _ = write!(b, "<xhtml:p>{prefix}</xhtml:p>");
                        }
                        b.push_str("</xhtml:li>");
                    }
                }
                b.push_str("</xhtml:ul>");
            }
            "steps" => {
                self.mark_degraded(typ, id);
                b.push_str("<xhtml:ol>");
                if let Some(ch) = children {
                    for st in ch {
                        if let Some(st_obj) = st.as_object() {
                            b.push_str("<xhtml:li>");
                            if let Some(inner) = st_obj.get("content").and_then(Value::as_array) {
                                self.write_blocks(b, inner);
                            }
                            b.push_str("</xhtml:li>");
                        }
                    }
                }
                b.push_str("</xhtml:ol>");
            }
            "tabs" => {
                self.mark_degraded(typ, id);
                if let Some(ch) = children {
                    for tab in ch {
                        if let Some(tab_obj) = tab.as_object() {
                            let label = tab_obj
                                .get("attrs")
                                .and_then(|a| a.get("label"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Tab");
                            let _ = write!(
                                b,
                                "<xhtml:p><xhtml:strong>[Tab: {}]</xhtml:strong></xhtml:p>",
                                xml_escape_text(label)
                            );
                            if let Some(inner) = tab_obj.get("content").and_then(Value::as_array) {
                                self.write_blocks(b, inner);
                            }
                        }
                    }
                }
            }
            "details" => {
                self.mark_degraded(typ, id);
                let summary = attrs
                    .and_then(|a| a.get("summary"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Details");
                let _ = write!(
                    b,
                    "<xhtml:blockquote><xhtml:p><xhtml:strong>{}</xhtml:strong></xhtml:p>",
                    xml_escape_text(summary)
                );
                if let Some(ch) = children {
                    self.write_blocks(b, ch);
                }
                b.push_str("</xhtml:blockquote>");
            }
            "mathBlock" => {
                self.mark_degraded(typ, id);
                let latex = attrs
                    .and_then(|a| a.get("latex"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let _ = write!(
                    b,
                    "<xhtml:pre><xhtml:code>{}</xhtml:code></xhtml:pre>",
                    xml_escape_text(latex)
                );
            }
            "mermaidBlock" => {
                self.mark_degraded(typ, id);
                let code = attrs
                    .and_then(|a| a.get("code"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let sha = mermaid_code_sha256(code);
                if let Some(mr) = self.mermaid_renders.and_then(|m| m.get(&sha)).cloned()
                    && let Some((zip_path, fp)) =
                        self.store_media(&format!("mermaid:{sha}"), mr, "mermaid", ".png", true)
                {
                    write_xhtml_object(
                        b,
                        &zip_path,
                        &fp.mime_type,
                        fp.width as i64,
                        fp.height as i64,
                        "Mermaid diagram",
                    );
                } else {
                    let _ = write!(
                        b,
                        "<xhtml:pre><xhtml:code>{}</xhtml:code></xhtml:pre>",
                        xml_escape_text(code)
                    );
                }
            }
            "drawingBlock" => {
                self.mark_degraded(typ, id);
                let dr_id = attrs
                    .and_then(|a| a.get("drawingId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let version = attrs
                    .and_then(|a| int_from_map(a, "version"))
                    .unwrap_or(1);
                let title = attrs
                    .and_then(|a| a.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let key = drawing_key(dr_id, version);
                if let Some(dr) = self.drawings.and_then(|m| m.get(&key)).cloned() {
                    let alt = if !title.is_empty() {
                        title.to_string()
                    } else if !dr.alt_text.is_empty() {
                        dr.alt_text.clone()
                    } else {
                        "Drawing".to_string()
                    };
                    if let Some((zip_path, fp)) =
                        self.store_media(&format!("drawing:{key}"), dr, "drawing", ".png", true)
                    {
                        write_xhtml_object(
                            b,
                            &zip_path,
                            &fp.mime_type,
                            fp.width as i64,
                            fp.height as i64,
                            &alt,
                        );
                        return;
                    }
                }
                let label = if title.is_empty() { dr_id } else { title };
                let _ = write!(
                    b,
                    "<xhtml:p>[Drawing: {}]</xhtml:p>",
                    xml_escape_text(label)
                );
            }
            "columns" => {
                self.mark_degraded(typ, id);
                if let Some(cols) = children {
                    for col in cols {
                        if let Some(inner) = col.get("content").and_then(Value::as_array) {
                            self.write_blocks(b, inner);
                        }
                    }
                }
            }
            "documentRef" => {
                self.mark_degraded(typ, id);
                let doc_id = attrs
                    .and_then(|a| a.get("documentId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let blk_id = attrs
                    .and_then(|a| a.get("blockId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if blk_id.is_empty() {
                    let _ = write!(
                        b,
                        "<xhtml:p>[Document reference: {}]</xhtml:p>",
                        xml_escape_text(doc_id)
                    );
                } else {
                    let _ = write!(
                        b,
                        "<xhtml:p>[Document reference: {}#{}]</xhtml:p>",
                        xml_escape_text(doc_id),
                        xml_escape_text(blk_id)
                    );
                }
            }
            "documentInclude" => {
                self.mark_degraded(typ, id);
                let doc_id = attrs
                    .and_then(|a| a.get("documentId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let _ = write!(
                    b,
                    "<xhtml:p>[Document include: {}]</xhtml:p>",
                    xml_escape_text(doc_id)
                );
            }
            "snippetRef" => {
                self.mark_degraded(typ, id);
                let sid = attrs
                    .and_then(|a| a.get("snippetId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let rev = attrs
                    .and_then(|a| int_from_map(a, "revision"))
                    .unwrap_or(1);
                let _ = write!(
                    b,
                    "<xhtml:p>[Snippet reference: {}@{rev}]</xhtml:p>",
                    xml_escape_text(sid)
                );
            }
            "apiRef" => {
                self.mark_degraded(typ, id);
                let api_id = attrs
                    .and_then(|a| a.get("apiDefinitionId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let op_id = attrs
                    .and_then(|a| a.get("operationId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if op_id.is_empty() {
                    let _ = write!(
                        b,
                        "<xhtml:p>[API reference: {}]</xhtml:p>",
                        xml_escape_text(api_id)
                    );
                } else {
                    let _ = write!(
                        b,
                        "<xhtml:p>[API reference: {}#{}]</xhtml:p>",
                        xml_escape_text(api_id),
                        xml_escape_text(op_id)
                    );
                }
            }
            "embed" => {
                self.mark_degraded(typ, id);
                let provider = attrs
                    .and_then(|a| a.get("provider"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let rid = attrs
                    .and_then(|a| a.get("resourceId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let _ = write!(
                    b,
                    "<xhtml:p>[Embed {}: {}]</xhtml:p>",
                    xml_escape_text(provider),
                    xml_escape_text(rid)
                );
            }
            _ => {
                if let Some(ch) = children
                    && !ch.is_empty()
                {
                    self.mark_degraded(typ, id);
                    self.write_blocks(b, ch);
                }
            }
        }
    }

    fn write_inlines(&mut self, b: &mut String, inlines: &[Value]) {
        for raw in inlines {
            let Some(obj) = raw.as_object() else {
                continue;
            };
            let typ = obj.get("type").and_then(Value::as_str).unwrap_or("");
            match typ {
                "hardBreak" => b.push_str("<xhtml:br/>"),
                "inlineMath" => {
                    let latex = obj
                        .get("attrs")
                        .and_then(|a| a.get("latex"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let _ = write!(b, "<xhtml:code>{}</xhtml:code>", xml_escape_text(latex));
                }
                "mention" => {
                    let uid = obj
                        .get("attrs")
                        .and_then(|a| a.get("userId"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let _ = write!(b, "<xhtml:span>@{}</xhtml:span>", xml_escape_text(uid));
                }
                "text" => {
                    let text = obj.get("text").and_then(Value::as_str).unwrap_or("");
                    if text.is_empty() {
                        continue;
                    }
                    let marks = obj.get("marks").and_then(Value::as_array);
                    write_marked_text(b, text, marks.map(Vec::as_slice).unwrap_or(&[]));
                }
                _ => {}
            }
        }
    }
}

fn write_xhtml_object(
    b: &mut String,
    zip_path: &str,
    mime_type: &str,
    width: i64,
    height: i64,
    alt_text: &str,
) {
    let _ = write!(
        b,
        r#"<xhtml:object data="{}" type="{}""#,
        xml_escape_attr(zip_path),
        xml_escape_attr(mime_type)
    );
    if width > 0 {
        let _ = write!(b, r#" width="{width}""#);
    }
    if height > 0 {
        let _ = write!(b, r#" height="{height}""#);
    }
    if alt_text.is_empty() {
        b.push_str("/>");
    } else {
        let _ = write!(
            b,
            "><xhtml:span>{}</xhtml:span></xhtml:object>",
            xml_escape_text(alt_text)
        );
    }
}

fn write_marked_text(b: &mut String, text: &str, marks: &[Value]) {
    let mut bold = false;
    let mut italic = false;
    let mut underline = false;
    let mut strike = false;
    let mut code = false;
    let mut link_href: Option<String> = None;
    let mut styles: Vec<String> = Vec::new();

    for m in marks {
        let mtype = m.get("type").and_then(Value::as_str).unwrap_or("");
        let attrs = m.get("attrs").and_then(Value::as_object);
        match mtype {
            "bold" | "strong" => bold = true,
            "italic" | "em" => italic = true,
            "underline" => underline = true,
            "strike" => strike = true,
            "code" => code = true,
            "link" => {
                if let Some(href) = attrs.and_then(|a| a.get("href")).and_then(Value::as_str)
                    && is_safe_kdoc_link_href(href)
                {
                    link_href = Some(href.to_string());
                }
            }
            "textStyle" => {
                if let Some(color) = attrs.and_then(|a| a.get("color")).and_then(Value::as_str) {
                    let c = color.to_ascii_lowercase();
                    if is_valid_kdoc_hex6(&c) {
                        styles.push(format!("color: {c}"));
                    }
                }
                if let Some(sz) = attrs.and_then(|a| int_from_map(a, "fontSize"))
                    && (10..=72).contains(&sz)
                {
                    styles.push(format!("font-size: {sz}px"));
                }
            }
            "highlight" => {
                if let Some(color) = attrs.and_then(|a| a.get("color")).and_then(Value::as_str) {
                    let c = color.to_ascii_lowercase();
                    if is_valid_kdoc_hex6(&c) {
                        styles.push(format!("background-color: {c}"));
                    }
                }
            }
            _ => {}
        }
    }

    let mut close_tags: Vec<&'static str> = Vec::new();
    if let Some(href) = link_href {
        let _ = write!(b, r#"<xhtml:a href="{}">"#, xml_escape_attr(&href));
        close_tags.push("</xhtml:a>");
    }
    if !styles.is_empty() {
        let _ = write!(
            b,
            r#"<xhtml:span style="{}">"#,
            xml_escape_attr(&styles.join("; "))
        );
        close_tags.push("</xhtml:span>");
    }
    if code {
        b.push_str("<xhtml:code>");
        close_tags.push("</xhtml:code>");
    }
    if strike {
        b.push_str("<xhtml:del>");
        close_tags.push("</xhtml:del>");
    }
    if underline {
        b.push_str("<xhtml:ins>");
        close_tags.push("</xhtml:ins>");
    }
    if italic {
        b.push_str("<xhtml:em>");
        close_tags.push("</xhtml:em>");
    }
    if bold {
        b.push_str("<xhtml:strong>");
        close_tags.push("</xhtml:strong>");
    }
    b.push_str(&xml_escape_text(text));
    for tag in close_tags.into_iter().rev() {
        b.push_str(tag);
    }
}

/// Converts a ReqIF XHTML 1.1 fragment into a validated KDoc V1 document.
pub fn xhtml_to_kdoc(
    xhtml: &str,
    opts: XHTMLToKDocOptions<'_>,
) -> Result<KDocConversionResult, ReqIFError> {
    let stripped = xhtml.trim_start_matches('\u{FEFF}').trim();
    if stripped.is_empty() {
        return Ok(KDocConversionResult {
            body: json!({
                "schema": "kdoc",
                "version": 1,
                "type": "document",
                "content": []
            }),
            ..Default::default()
        });
    }
    let lower = stripped.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err(ReqIFError::UnsafeXml(
            "DOCTYPE/ENTITY forbidden in ReqIF XHTML".to_string(),
        ));
    }
    let body_src = strip_xml_decl(stripped);
    let wrapped = format!(r#"<__reqif_root xmlns:xhtml="http://www.w3.org/1999/xhtml">{body_src}</__reqif_root>"#);
    let root = parse_xhtml_tree(wrapped.as_bytes())?;

    let mut local_alloc = BlockIdAllocator::new();
    let alloc = match opts.id_allocator {
        Some(a) => a,
        None => &mut local_alloc,
    };
    let mut conv = XhtmlToKDocConv {
        base_reqif_path: &opts.base_reqif_path,
        package_files: opts.package_files,
        known_fingerprints: opts.known_fingerprints,
        rasterizer: opts.rasterizer,
        alloc,
        media: Vec::new(),
        seen_media_ids: HashSet::new(),
        warnings: Vec::new(),
        restored_count: 0,
    };

    let mut blocks = Vec::new();
    let mut pending_inlines = Vec::new();
    conv.convert_block_children(&root.children, &mut blocks, &mut pending_inlines)?;
    conv.flush_pending(&mut blocks, &mut pending_inlines);

    let mut body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": blocks
    });
    let _ = normalize_kdoc_nesting(&mut body, conv.alloc);
    normalize_kdoc_arrays(&mut body);
    validate_kdoc_body(&body)?;

    Ok(KDocConversionResult {
        body,
        media: conv.media,
        warnings: conv.warnings,
        restored_count: conv.restored_count,
    })
}

fn strip_xml_decl(s: &str) -> &str {
    let trimmed = s.trim_start();
    if trimmed.starts_with("<?xml")
        && let Some(end) = trimmed.find("?>")
    {
        return trimmed[end + 2..].trim_start();
    }
    trimmed
}

#[derive(Debug, Clone)]
enum XNode {
    Elem(XElem),
    Text(String),
}

#[derive(Debug, Clone)]
struct XElem {
    local: String,
    attrs: BTreeMap<String, String>,
    children: Vec<XNode>,
}

impl XElem {
    fn attr(&self, name: &str) -> &str {
        self.attrs.get(name).map(String::as_str).unwrap_or("")
    }

    fn plain_text(&self) -> String {
        let mut out = String::new();
        for ch in &self.children {
            match ch {
                XNode::Text(t) => out.push_str(t),
                XNode::Elem(e) => out.push_str(&e.plain_text()),
            }
        }
        out
    }
}

fn parse_xhtml_tree(bytes: &[u8]) -> Result<XElem, ReqIFError> {
    let mut reader = Reader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;
    reader.config_mut().expand_empty_elements = false;

    let mut stack: Vec<XElem> = Vec::new();
    let mut root: Option<XElem> = None;
    let mut tokens = 0usize;
    let mut buf = Vec::new();

    loop {
        buf.clear();
        let ev = reader
            .read_event_into(&mut buf)
            .map_err(|e| ReqIFError::InvalidReqIF(format!("XHTML parse error: {e}")))?;
        if matches!(ev, Event::Eof) {
            break;
        }
        tokens += 1;
        if tokens > DEFAULT_MAX_XML_TOKENS {
            return Err(ReqIFError::UnsafeXml(
                "XHTML token count exceeds limit".to_string(),
            ));
        }
        match ev {
            Event::DocType(_) => {
                return Err(ReqIFError::UnsafeXml(
                    "DOCTYPE forbidden in XHTML".to_string(),
                ));
            }
            Event::Start(e) => {
                if stack.len() >= DEFAULT_MAX_XML_DEPTH {
                    return Err(ReqIFError::UnsafeXml(
                        "XHTML nesting depth exceeds limit".to_string(),
                    ));
                }
                stack.push(build_xelem(&e)?);
            }
            Event::Empty(e) => {
                if stack.len() >= DEFAULT_MAX_XML_DEPTH {
                    return Err(ReqIFError::UnsafeXml(
                        "XHTML nesting depth exceeds limit".to_string(),
                    ));
                }
                let el = build_xelem(&e)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XNode::Elem(el));
                } else {
                    root = Some(el);
                }
            }
            Event::End(_) => {
                if let Some(el) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(XNode::Elem(el));
                    } else {
                        root = Some(el);
                    }
                }
            }
            Event::Text(t) => {
                if let Some(parent) = stack.last_mut() {
                    let s = t
                        .decode()
                        .map_err(|e| ReqIFError::InvalidReqIF(format!("invalid UTF-8: {e}")))?;
                    parent.children.push(XNode::Text(s.into_owned()));
                }
            }
            Event::CData(cd) => {
                if let Some(parent) = stack.last_mut() {
                    let s = cd
                        .decode()
                        .map_err(|e| ReqIFError::InvalidReqIF(format!("invalid UTF-8: {e}")))?;
                    parent.children.push(XNode::Text(s.into_owned()));
                }
            }
            Event::GeneralRef(gr) => {
                let s = resolve_strict_general_ref(&gr)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XNode::Text(s));
                }
            }
            _ => {}
        }
    }
    root.ok_or_else(|| ReqIFError::InvalidReqIF("missing XHTML root".to_string()))
}

fn build_xelem(e: &BytesStart<'_>) -> Result<XElem, ReqIFError> {
    let local = local_name_of(e.name().as_ref()).to_ascii_lowercase();
    let mut attrs = BTreeMap::new();
    for attr_res in e.attributes() {
        let attr = attr_res
            .map_err(|err| ReqIFError::InvalidReqIF(format!("XHTML attr error: {err}")))?;
        let key_bytes = attr.key.as_ref();
        if key_bytes == b"xmlns" || key_bytes.starts_with(b"xmlns:") {
            continue;
        }
        let k = local_name_of(key_bytes).to_ascii_lowercase();
        let v = attr
            .normalized_value(XmlVersion::Explicit1_0)
            .map_err(|err| ReqIFError::InvalidReqIF(format!("XHTML attr decode: {err}")))?
            .into_owned();
        attrs.entry(k).or_insert(v);
    }
    Ok(XElem {
        local,
        attrs,
        children: Vec::new(),
    })
}

#[derive(Clone, Default)]
struct InlineState {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    color: Option<String>,
    bg_color: Option<String>,
    font_size: Option<i64>,
    link_href: Option<String>,
}

struct XhtmlToKDocConv<'a> {
    base_reqif_path: &'a str,
    package_files: Option<&'a HashMap<String, Vec<u8>>>,
    known_fingerprints: Option<&'a HashMap<String, AssetFingerprint>>,
    rasterizer: Option<&'a dyn ImageRasterizer>,
    alloc: &'a mut BlockIdAllocator,
    media: Vec<ImportedMedia>,
    seen_media_ids: HashSet<String>,
    warnings: Vec<ConversionWarning>,
    restored_count: usize,
}

impl<'a> XhtmlToKDocConv<'a> {
    fn flush_pending(&mut self, blocks: &mut Vec<Value>, pending: &mut Vec<Value>) {
        if pending.is_empty() {
            return;
        }
        let coalesced = coalesce_inlines(std::mem::take(pending));
        if coalesced.is_empty() {
            return;
        }
        // Skip whitespace-only orphan text outside explicit <p>.
        let only_ws = coalesced.iter().all(|n| {
            n.get("type").and_then(Value::as_str) == Some("text")
                && n.get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.trim().is_empty())
        });
        if only_ws {
            return;
        }
        blocks.push(json!({
            "type": "paragraph",
            "id": self.alloc.next_block_id(),
            "content": coalesced
        }));
    }

    fn convert_block_children(
        &mut self,
        children: &[XNode],
        blocks: &mut Vec<Value>,
        pending: &mut Vec<Value>,
    ) -> Result<(), ReqIFError> {
        for ch in children {
            match ch {
                XNode::Text(t) => {
                    if !t.trim().is_empty() || !pending.is_empty() {
                        pending.push(json!({ "type": "text", "text": t }));
                    }
                }
                XNode::Elem(e) => match e.local.as_str() {
                    "div" => {
                        self.flush_pending(blocks, pending);
                        self.convert_block_children(&e.children, blocks, pending)?;
                        self.flush_pending(blocks, pending);
                    }
                    "p" => {
                        self.flush_pending(blocks, pending);
                        self.convert_mixed_paragraph(e, InlineState::default(), blocks)?;
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        self.flush_pending(blocks, pending);
                        self.warnings.push(ConversionWarning {
                            code: WARNING_CODE_XHTML_HEADING_FLATTENED.to_string(),
                            message: format!(
                                "XHTML <{}> flattened to bold paragraph",
                                e.local
                            ),
                            block_id: String::new(),
                            path: String::new(),
                        });
                        let st = InlineState {
                            bold: true,
                            ..Default::default()
                        };
                        self.convert_mixed_paragraph(e, st, blocks)?;
                    }
                    "ul" | "ol" => {
                        self.flush_pending(blocks, pending);
                        let is_ol = e.local == "ol";
                        let mut items = Vec::new();
                        for child in &e.children {
                            if let XNode::Elem(li) = child
                                && li.local == "li"
                            {
                                let mut li_blocks = Vec::new();
                                let mut li_pending = Vec::new();
                                self.convert_block_children(
                                    &li.children,
                                    &mut li_blocks,
                                    &mut li_pending,
                                )?;
                                self.flush_pending(&mut li_blocks, &mut li_pending);
                                if li_blocks.is_empty() {
                                    li_blocks.push(self.empty_paragraph());
                                }
                                items.push(json!({
                                    "type": "listItem",
                                    "id": self.alloc.next_block_id(),
                                    "content": li_blocks
                                }));
                            }
                        }
                        if !items.is_empty() {
                            if is_ol {
                                blocks.push(json!({
                                    "type": "orderedList",
                                    "id": self.alloc.next_block_id(),
                                    "attrs": { "start": 1 },
                                    "content": items
                                }));
                            } else {
                                blocks.push(json!({
                                    "type": "bulletList",
                                    "id": self.alloc.next_block_id(),
                                    "content": items
                                }));
                            }
                        }
                    }
                    "blockquote" => {
                        self.flush_pending(blocks, pending);
                        let mut bq_blocks = Vec::new();
                        let mut bq_pending = Vec::new();
                        self.convert_block_children(&e.children, &mut bq_blocks, &mut bq_pending)?;
                        self.flush_pending(&mut bq_blocks, &mut bq_pending);
                        if bq_blocks.is_empty() {
                            bq_blocks.push(self.empty_paragraph());
                        }
                        blocks.push(json!({
                            "type": "blockquote",
                            "id": self.alloc.next_block_id(),
                            "content": bq_blocks
                        }));
                    }
                    "table" => {
                        self.flush_pending(blocks, pending);
                        let mut rows = Vec::new();
                        self.collect_table_rows(e, &mut rows)?;
                        if !rows.is_empty() {
                            blocks.push(json!({
                                "type": "table",
                                "id": self.alloc.next_block_id(),
                                "content": rows
                            }));
                        }
                    }
                    "pre" => {
                        self.flush_pending(blocks, pending);
                        let mut lang = String::new();
                        for child in &e.children {
                            if let XNode::Elem(ce) = child
                                && ce.local == "code"
                            {
                                for cls in ce.attr("class").split_whitespace() {
                                    if let Some(l) = cls.strip_prefix("language-")
                                        && is_valid_kdoc_code_language(l)
                                    {
                                        lang = l.to_string();
                                        break;
                                    }
                                }
                            }
                        }
                        let text = e.plain_text();
                        let mut attrs = Map::new();
                        if !lang.is_empty() {
                            attrs.insert("language".to_string(), Value::String(lang));
                        }
                        let content = if text.is_empty() {
                            vec![]
                        } else {
                            vec![json!({ "type": "text", "text": text })]
                        };
                        blocks.push(json!({
                            "type": "codeBlock",
                            "id": self.alloc.next_block_id(),
                            "attrs": attrs,
                            "content": content
                        }));
                    }
                    "hr" => {
                        self.flush_pending(blocks, pending);
                        blocks.push(json!({
                            "type": "divider",
                            "id": self.alloc.next_block_id()
                        }));
                    }
                    "object" => {
                        self.flush_pending(blocks, pending);
                        let blk = self.resolve_media_block(
                            e.attr("data"),
                            e.attr("type"),
                            &e.plain_text(),
                            e.attr("width"),
                            e.attr("height"),
                        )?;
                        blocks.push(blk);
                    }
                    "img" => {
                        self.flush_pending(blocks, pending);
                        self.warnings.push(ConversionWarning {
                            code: WARNING_CODE_IMG_CONVERTED.to_string(),
                            message: "non-standard <xhtml:img> converted to KDoc image block"
                                .to_string(),
                            block_id: String::new(),
                            path: String::new(),
                        });
                        let blk = self.resolve_media_block(
                            e.attr("src"),
                            "image/",
                            e.attr("alt"),
                            e.attr("width"),
                            e.attr("height"),
                        )?;
                        blocks.push(blk);
                    }
                    _ => {
                        self.collect_inlines_elem(e, &InlineState::default(), pending, blocks)?;
                    }
                },
            }
        }
        Ok(())
    }

    fn convert_mixed_paragraph(
        &mut self,
        elem: &XElem,
        base_state: InlineState,
        blocks: &mut Vec<Value>,
    ) -> Result<(), ReqIFError> {
        let mut st = base_state;
        apply_inline_style(elem.attr("style"), &mut st);
        let mut inlines = Vec::new();
        let mut produced_any = false;
        for ch in &elem.children {
            match ch {
                XNode::Text(t) => {
                    if !t.is_empty() {
                        inlines.push(build_text_node(t, &st));
                    }
                }
                XNode::Elem(e) => match e.local.as_str() {
                    "object" => {
                        if !inlines.is_empty() {
                            let c = coalesce_inlines(std::mem::take(&mut inlines));
                            if !c.is_empty() {
                                blocks.push(json!({
                                    "type": "paragraph",
                                    "id": self.alloc.next_block_id(),
                                    "content": c
                                }));
                            }
                        }
                        let blk = self.resolve_media_block(
                            e.attr("data"),
                            e.attr("type"),
                            &e.plain_text(),
                            e.attr("width"),
                            e.attr("height"),
                        )?;
                        blocks.push(blk);
                        produced_any = true;
                    }
                    "img" => {
                        if !inlines.is_empty() {
                            let c = coalesce_inlines(std::mem::take(&mut inlines));
                            if !c.is_empty() {
                                blocks.push(json!({
                                    "type": "paragraph",
                                    "id": self.alloc.next_block_id(),
                                    "content": c
                                }));
                            }
                        }
                        self.warnings.push(ConversionWarning {
                            code: WARNING_CODE_IMG_CONVERTED.to_string(),
                            message: "non-standard <xhtml:img> converted to KDoc image block"
                                .to_string(),
                            block_id: String::new(),
                            path: String::new(),
                        });
                        let blk = self.resolve_media_block(
                            e.attr("src"),
                            "image/",
                            e.attr("alt"),
                            e.attr("width"),
                            e.attr("height"),
                        )?;
                        blocks.push(blk);
                        produced_any = true;
                    }
                    _ => {
                        self.collect_inlines_elem(e, &st, &mut inlines, blocks)?;
                    }
                },
            }
        }
        let coalesced = coalesce_inlines(inlines);
        if !coalesced.is_empty() || !produced_any {
            blocks.push(json!({
                "type": "paragraph",
                "id": self.alloc.next_block_id(),
                "content": coalesced
            }));
        }
        Ok(())
    }

    fn collect_inlines_elem(
        &mut self,
        e: &XElem,
        parent: &InlineState,
        inlines: &mut Vec<Value>,
        blocks: &mut Vec<Value>,
    ) -> Result<(), ReqIFError> {
        let mut st = parent.clone();
        match e.local.as_str() {
            "br" => {
                inlines.push(json!({ "type": "hardBreak" }));
                return Ok(());
            }
            "b" | "strong" => st.bold = true,
            "i" | "em" => st.italic = true,
            "ins" | "u" => st.underline = true,
            "del" | "s" | "strike" => st.strike = true,
            "code" => st.code = true,
            "sub" | "sup" => {
                self.warnings.push(ConversionWarning {
                    code: WARNING_CODE_SUB_SUP_FLATTENED.to_string(),
                    message: format!("<{}> flattened to plain text", e.local),
                    block_id: String::new(),
                    path: String::new(),
                });
            }
            "a" => {
                let href = e.attr("href");
                if is_safe_kdoc_link_href(href) {
                    st.link_href = Some(href.to_string());
                }
            }
            "object" => {
                if !inlines.is_empty() {
                    let c = coalesce_inlines(std::mem::take(inlines));
                    if !c.is_empty() {
                        blocks.push(json!({
                            "type": "paragraph",
                            "id": self.alloc.next_block_id(),
                            "content": c
                        }));
                    }
                }
                let blk = self.resolve_media_block(
                    e.attr("data"),
                    e.attr("type"),
                    &e.plain_text(),
                    e.attr("width"),
                    e.attr("height"),
                )?;
                blocks.push(blk);
                return Ok(());
            }
            "img" => {
                self.warnings.push(ConversionWarning {
                    code: WARNING_CODE_IMG_CONVERTED.to_string(),
                    message: "non-standard <xhtml:img> converted to KDoc image block".to_string(),
                    block_id: String::new(),
                    path: String::new(),
                });
                if !inlines.is_empty() {
                    let c = coalesce_inlines(std::mem::take(inlines));
                    if !c.is_empty() {
                        blocks.push(json!({
                            "type": "paragraph",
                            "id": self.alloc.next_block_id(),
                            "content": c
                        }));
                    }
                }
                let blk = self.resolve_media_block(
                    e.attr("src"),
                    "image/",
                    e.attr("alt"),
                    e.attr("width"),
                    e.attr("height"),
                )?;
                blocks.push(blk);
                return Ok(());
            }
            _ => {}
        }
        apply_inline_style(e.attr("style"), &mut st);
        for ch in &e.children {
            match ch {
                XNode::Text(t) => {
                    if !t.is_empty() {
                        inlines.push(build_text_node(t, &st));
                    }
                }
                XNode::Elem(child_el) => {
                    self.collect_inlines_elem(child_el, &st, inlines, blocks)?;
                }
            }
        }
        Ok(())
    }

    fn collect_table_rows(&mut self, e: &XElem, rows: &mut Vec<Value>) -> Result<(), ReqIFError> {
        for ch in &e.children {
            if let XNode::Elem(el) = ch {
                match el.local.as_str() {
                    "thead" | "tbody" | "tfoot" => {
                        self.collect_table_rows(el, rows)?;
                    }
                    "tr" => {
                        let mut cells = Vec::new();
                        for cell_node in &el.children {
                            if let XNode::Elem(ce) = cell_node
                                && matches!(ce.local.as_str(), "th" | "td")
                            {
                                let mut c_blocks = Vec::new();
                                let mut c_pending = Vec::new();
                                self.convert_block_children(
                                    &ce.children,
                                    &mut c_blocks,
                                    &mut c_pending,
                                )?;
                                self.flush_pending(&mut c_blocks, &mut c_pending);
                                if c_blocks.is_empty() {
                                    c_blocks.push(self.empty_paragraph());
                                }
                                let mut attrs = Map::new();
                                if let Ok(cs) = ce.attr("colspan").trim().parse::<i64>()
                                    && (2..=1000).contains(&cs)
                                {
                                    attrs.insert("colspan".to_string(), json!(cs));
                                }
                                if let Ok(rs) = ce.attr("rowspan").trim().parse::<i64>()
                                    && (2..=1000).contains(&rs)
                                {
                                    attrs.insert("rowspan".to_string(), json!(rs));
                                }
                                let cell_type = if ce.local == "th" {
                                    "tableHeader"
                                } else {
                                    "tableCell"
                                };
                                let mut cell = json!({
                                    "type": cell_type,
                                    "id": self.alloc.next_block_id(),
                                    "content": c_blocks
                                });
                                if !attrs.is_empty() {
                                    cell.as_object_mut()
                                        .expect("object")
                                        .insert("attrs".to_string(), Value::Object(attrs));
                                }
                                cells.push(cell);
                            }
                        }
                        if !cells.is_empty() {
                            rows.push(json!({
                                "type": "tableRow",
                                "id": self.alloc.next_block_id(),
                                "content": cells
                            }));
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn resolve_media_block(
        &mut self,
        raw_ref: &str,
        raw_mime: &str,
        alt_text: &str,
        width_str: &str,
        height_str: &str,
    ) -> Result<Value, ReqIFError> {
        let trimmed = raw_ref.trim();
        let alt = alt_text.trim();
        if is_external_media_uri(trimmed) {
            self.warnings.push(ConversionWarning {
                code: WARNING_CODE_EXTERNAL_MEDIA_BLOCKED.to_string(),
                message: format!("external media URI blocked: {trimmed}"),
                block_id: String::new(),
                path: trimmed.to_string(),
            });
            let label = if alt.is_empty() { trimmed } else { alt };
            return Ok(json!({
                "type": "paragraph",
                "id": self.alloc.next_block_id(),
                "content": [{ "type": "text", "text": format!("[External media blocked: {label}]") }]
            }));
        }
        let resolved = resolve_media_path(self.base_reqif_path, trimmed)?;
        let bytes = self.package_files.and_then(|f| f.get(&resolved));
        let Some(data) = bytes.filter(|d| !d.is_empty()) else {
            self.warnings.push(ConversionWarning {
                code: WARNING_CODE_MEDIA_MISSING.to_string(),
                message: format!("media file missing from package: {resolved}"),
                block_id: String::new(),
                path: resolved.clone(),
            });
            let label = if alt.is_empty() {
                resolved.as_str()
            } else {
                alt
            };
            return Ok(json!({
                "type": "paragraph",
                "id": self.alloc.next_block_id(),
                "content": [{ "type": "text", "text": format!("[Media unavailable: {label}]") }]
            }));
        };

        let mut mime = raw_mime.trim().to_ascii_lowercase();
        if mime.is_empty() || mime == "image/" || mime == "application/octet-stream" {
            mime = sniff_import_image_media_type(data, &resolved)
                .unwrap_or("application/octet-stream")
                .to_string();
        }
        let fp = compute_asset_fingerprint(data, &mime, self.rasterizer);
        let mut restored = false;
        let asset_id = if let Some(known) = self.known_fingerprints
            && let Some((matched_id, _tier)) =
                match_asset_fingerprint_with_dim_delta(data, &mime, known, self.rasterizer, 0)
        {
            restored = true;
            self.restored_count += 1;
            matched_id
        } else {
            deterministic_placeholder_asset_id(ImportImageKind::Embedded, &resolved)
        };

        if self.seen_media_ids.insert(asset_id.clone()) {
            self.media.push(ImportedMedia {
                asset_id: asset_id.clone(),
                source_path: resolved,
                media_type: mime.clone(),
                alt_text: alt.to_string(),
                data: data.clone(),
                restored,
                fingerprint: fp,
            });
        }

        if mime.starts_with("image/") {
            let mut attrs = Map::new();
            attrs.insert("assetId".to_string(), Value::String(asset_id));
            if !alt.is_empty() {
                attrs.insert("altText".to_string(), Value::String(alt.to_string()));
            }
            if let Ok(w) = width_str.trim().parse::<i64>()
                && (1..=2000).contains(&w)
            {
                attrs.insert("width".to_string(), json!(w));
            }
            if let Ok(h) = height_str.trim().parse::<i64>()
                && (1..=2000).contains(&h)
            {
                attrs.insert("height".to_string(), json!(h));
            }
            Ok(json!({
                "type": "image",
                "id": self.alloc.next_block_id(),
                "attrs": attrs
            }))
        } else {
            Ok(json!({
                "type": "attachment",
                "id": self.alloc.next_block_id(),
                "attrs": { "assetId": asset_id }
            }))
        }
    }

    fn empty_paragraph(&mut self) -> Value {
        json!({
            "type": "paragraph",
            "id": self.alloc.next_block_id(),
            "content": []
        })
    }
}

fn build_text_node(text: &str, st: &InlineState) -> Value {
    let mut marks = Vec::new();
    if st.code {
        marks.push(json!({ "type": "code" }));
    }
    if st.bold {
        marks.push(json!({ "type": "bold" }));
    }
    if st.italic {
        marks.push(json!({ "type": "italic" }));
    }
    if st.underline {
        marks.push(json!({ "type": "underline" }));
    }
    if st.strike {
        marks.push(json!({ "type": "strike" }));
    }
    if let Some(bg) = &st.bg_color {
        marks.push(json!({ "type": "highlight", "attrs": { "color": bg } }));
    }
    if st.color.is_some() || st.font_size.is_some() {
        let mut attrs = Map::new();
        if let Some(col) = &st.color {
            attrs.insert("color".to_string(), Value::String(col.clone()));
        }
        if let Some(sz) = st.font_size {
            attrs.insert("fontSize".to_string(), json!(sz));
        }
        marks.push(json!({ "type": "textStyle", "attrs": attrs }));
    }
    if let Some(href) = &st.link_href {
        marks.push(json!({ "type": "link", "attrs": { "href": href } }));
    }
    if marks.is_empty() {
        json!({ "type": "text", "text": text })
    } else {
        json!({ "type": "text", "text": text, "marks": marks })
    }
}

fn coalesce_inlines(inlines: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(inlines.len());
    for node in inlines {
        if node.get("type").and_then(Value::as_str) == Some("text") {
            let text = node.get("text").and_then(Value::as_str).unwrap_or("");
            if text.is_empty() {
                continue;
            }
            if let Some(last) = out.last_mut()
                && last.get("type").and_then(Value::as_str) == Some("text")
                && last.get("marks") == node.get("marks")
            {
                let mut merged = last
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                merged.push_str(text);
                last.as_object_mut()
                    .expect("object")
                    .insert("text".to_string(), Value::String(merged));
                continue;
            }
        }
        out.push(node);
    }
    out
}

fn apply_inline_style(raw: &str, st: &mut InlineState) {
    for decl in raw.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        let prop = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match prop.as_str() {
            "color" => {
                if let Some(hex) = normalize_hex6(val) {
                    st.color = Some(hex);
                }
            }
            "background-color" => {
                if let Some(hex) = normalize_hex6(val) {
                    st.bg_color = Some(hex);
                }
            }
            "font-size" => {
                if let Some(num) = val.to_ascii_lowercase().strip_suffix("px")
                    && let Ok(f) = num.trim().parse::<f64>()
                {
                    let px = f.round() as i64;
                    if (10..=72).contains(&px) {
                        st.font_size = Some(px);
                    }
                }
            }
            "text-decoration" => {
                let lower = val.to_ascii_lowercase();
                if lower.contains("underline") {
                    st.underline = true;
                }
                if lower.contains("line-through") {
                    st.strike = true;
                }
            }
            "font-weight" => {
                let lower = val.to_ascii_lowercase();
                if matches!(lower.as_str(), "bold" | "700" | "800" | "900") {
                    st.bold = true;
                }
            }
            "font-style" => {
                if val.eq_ignore_ascii_case("italic") {
                    st.italic = true;
                }
            }
            _ => {}
        }
    }
}

fn normalize_hex6(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let hex = trimmed.strip_prefix('#')?;
    let expanded = if hex.len() == 3 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let b = hex.as_bytes();
        format!(
            "#{}{}{}{}{}{}",
            b[0] as char, b[0] as char, b[1] as char, b[1] as char, b[2] as char, b[2] as char
        )
    } else {
        format!("#{hex}")
    };
    is_valid_kdoc_hex6(&expanded).then_some(expanded)
}

fn extension_for_mime(mime: &str, fallback: &str) -> &'static str {
    match mime {
        "image/png" => ".png",
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        "application/pdf" => ".pdf",
        _ => match fallback {
            ".png" => ".png",
            ".jpg" => ".jpg",
            ".svg" => ".svg",
            ".pdf" => ".pdf",
            _ => ".bin",
        },
    }
}

fn int_from_map(map: &Map<String, Value>, key: &str) -> Option<i64> {
    let v = map.get(key)?;
    if let Some(i) = v.as_i64() {
        Some(i)
    } else if let Some(u) = v.as_u64() {
        Some(u as i64)
    } else {
        v.as_f64().map(|f| f as i64)
    }
}
