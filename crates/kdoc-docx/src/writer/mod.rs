//! KDoc -> DOCX OOXML writer mirroring `transfer/docx/writer.go`.

pub mod blocks;
pub mod inlines;
pub mod table;

use std::collections::{BTreeSet, HashMap};
use std::io::Cursor;

use zip::ZipWriter;

use kdoc_transfer::{
    ExportAsset, ExportBundle, ExportNode, HeadingTracker, ImageRasterizer, ResolvedBlock,
    TransferError,
};

use crate::DocxError;
use crate::styles::{
    CoreProperties, CustomProperty, DF_HEADING_NUM_STYLE_XML, DocProperties, DocRelationship,
    MAX_CONTENT_WIDTH_EMU, MAX_CONTENT_WIDTH_TWIPS, OrderedListInstance, REL_TYPE_IMAGE,
    build_content_types_xml, build_core_props_xml, build_custom_props_xml,
    build_document_rels_xml, build_document_xml, build_numbering_xml, build_root_rels_xml,
    build_styles_xml, default_media_content_type,
};
use crate::xml_dom::xml_escape_attr;
use crate::zip_pkg::write_zip_entry;

pub type SectionDecoratorFn<'a> = dyn Fn(&ResolvedBlock) -> SectionDecoration + 'a;
pub type ProgressFn<'a> = dyn FnMut(usize, usize) + 'a;

/// Customizes rendering of a top-level `section` container during round-trip export.
#[derive(Debug, Clone, Default)]
pub struct SectionDecoration {
    pub prefix_xml: String,
    pub extra_indent_twips: i32,
    pub suppress_heading_numbering: bool,
}

/// Opt-in hooks consumed by `crate::roundtrip::export`.
#[derive(Default)]
pub struct RoundTripRenderOptions<'a> {
    pub extra_styles_xml: String,
    pub mark_heading_numbers: bool,
    pub section_bookmarks: HashMap<String, String>,
    pub block_bookmarks: HashMap<String, String>,
    pub section_decorator: Option<&'a SectionDecoratorFn<'a>>,
}

/// Rendering options for single-document and Space `.docx` exports.
#[derive(Default)]
pub struct RenderOptions<'a> {
    pub prepend_title_if_missing: bool,
    pub doc_props: Option<DocProperties>,
    pub round_trip: Option<RoundTripRenderOptions<'a>>,
    /// Optional host-supplied SVG rasterizer (zero MPL-2.0 dependency).
    pub svg_rasterizer: Option<&'a dyn ImageRasterizer>,
    /// Deterministic ISO date (`YYYY-MM-DD`) injected into Space single-DOCX cover page.
    pub export_date: Option<String>,
}

pub(crate) struct MediaEntry {
    pub zip_path: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy)]
pub(crate) struct AssetMediaRef {
    pub r_id_idx: usize,
    pub width_px: i32,
    pub height_px: i32,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct WriteCtx {
    pub in_table_cell: bool,
    pub is_first: bool,
    pub is_last: bool,
}

pub(crate) struct DocWriter<'a> {
    pub bundle: &'a mut ExportBundle,
    pub doc_index: usize,
    pub opts: &'a RenderOptions<'a>,
    pub rels: Vec<DocRelationship>,
    pub rel_ids: Vec<String>,
    pub media_exts: BTreeSet<String>,
    pub asset_media: HashMap<String, AssetMediaRef>,
    pub media_files: Vec<MediaEntry>,
    pub ordered_lists: Vec<OrderedListInstance>,
    pub used_default_ord: bool,
    pub heading_tracker: HeadingTracker,
    pub next_rel_seq: usize,
    pub next_num_id: i32,
    pub next_book_id: i32,
    pub next_img_seq: i32,

    pub multi_doc: bool,
    pub heading_offset: i32,
    pub suppress_heading_numbering: bool,
    pub doc_bookmarks: HashMap<String, String>,
    pub block_bookmarks: HashMap<String, HashMap<String, String>>,
}

impl<'a> DocWriter<'a> {
    pub(crate) fn new(
        bundle: &'a mut ExportBundle,
        doc_index: usize,
        opts: &'a RenderOptions<'a>,
        multi_doc: bool,
    ) -> Self {
        Self {
            bundle,
            doc_index,
            opts,
            rels: Vec::new(),
            rel_ids: Vec::new(),
            media_exts: BTreeSet::new(),
            asset_media: HashMap::new(),
            media_files: Vec::new(),
            ordered_lists: Vec::new(),
            used_default_ord: false,
            heading_tracker: HeadingTracker::new(),
            next_rel_seq: 1,
            next_num_id: 3,
            next_book_id: 1,
            next_img_seq: 1,
            multi_doc,
            heading_offset: 0,
            suppress_heading_numbering: false,
            doc_bookmarks: HashMap::new(),
            block_bookmarks: HashMap::new(),
        }
    }

    pub(crate) fn current_doc(&self) -> &ExportNode {
        &self.bundle.ordered_docs[self.doc_index]
    }

    pub(crate) fn current_doc_id(&self) -> String {
        self.bundle.ordered_docs[self.doc_index].document_id.clone()
    }

    pub(crate) fn alloc_rel_id(&mut self) -> String {
        let id = format!("rIdDoc{}", self.next_rel_seq);
        self.next_rel_seq += 1;
        id
    }

    pub(crate) fn alloc_num_id(&mut self, start: i32, level: i32) -> i32 {
        if level == 0 && start <= 1 && !self.used_default_ord {
            self.used_default_ord = true;
            return 2;
        }
        let id = self.next_num_id;
        self.next_num_id += 1;
        self.ordered_lists.push(OrderedListInstance {
            num_id: id,
            start: start.max(1),
            level,
        });
        id
    }

    pub(crate) fn alloc_bookmark_id(&mut self) -> i32 {
        let id = self.next_book_id;
        self.next_book_id += 1;
        id
    }

    pub(crate) fn locale(&self) -> &str {
        let doc_locale = self.bundle.ordered_docs[self.doc_index].locale.trim();
        if !doc_locale.is_empty() {
            return doc_locale;
        }
        let bundle_locale = self.bundle.locale.trim();
        if !bundle_locale.is_empty() {
            return bundle_locale;
        }
        "zh-CN"
    }

    pub(crate) fn is_zh(&self) -> bool {
        kdoc_transfer::is_chinese_locale(self.locale())
    }

    pub(crate) fn t<'b>(&self, zh: &'b str, en: &'b str) -> &'b str {
        if self.is_zh() { zh } else { en }
    }

    pub(crate) fn register_external_link(&mut self, href: &str) -> String {
        let r_id = self.alloc_rel_id();
        self.rels.push(DocRelationship {
            id: r_id.clone(),
            rel_type: crate::styles::REL_TYPE_HYPERLINK.to_string(),
            target: href.to_string(),
            target_mode: "External".to_string(),
        });
        self.rel_ids.push(r_id.clone());
        r_id
    }

    pub(crate) fn resolve_doc_bookmark(&self, doc_id: &str) -> String {
        if self.multi_doc
            && let Some(bm) = self.doc_bookmarks.get(doc_id)
            && !bm.is_empty()
        {
            return bm.clone();
        }
        bookmark_name("doc-title")
    }

    pub(crate) fn resolve_block_bookmark(&self, doc_id: &str, block_id: &str) -> String {
        if block_id.is_empty() {
            return String::new();
        }
        if self.multi_doc
            && let Some(by_block) = self.block_bookmarks.get(doc_id)
            && let Some(bm) = by_block.get(block_id)
            && !bm.is_empty()
        {
            return bm.clone();
        }
        bookmark_name(block_id)
    }

    pub(crate) fn ensure_embedded_image(
        &mut self,
        asset: &ExportAsset,
        req_w: i32,
        req_h: i32,
        max_width_emu: i64,
    ) -> Option<(String, i64, i64)> {
        let key = format!("asset:{}", asset.asset_id);
        if let Some(&existing) = self.asset_media.get(&key) {
            let (cx, cy) = scale_emu(existing.width_px, existing.height_px, req_w, req_h, max_width_emu);
            return Some((self.rel_ids[existing.r_id_idx].clone(), cx, cy));
        }
        let data = if !asset.data.is_empty() {
            asset.data.clone()
        } else if asset.open_stream.is_some() {
            asset.load_bytes().ok().filter(|d| !d.is_empty())?
        } else {
            return None;
        };
        let ext = kdoc_transfer::posix_path_ext(&asset.zip_path)
            .trim_start_matches('.')
            .to_ascii_lowercase();
        self.ensure_embedded_bytes(&key, &data, &ext, &asset.media_type, req_w, req_h, max_width_emu)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ensure_embedded_bytes(
        &mut self,
        cache_key: &str,
        raw_data: &[u8],
        ext_in: &str,
        media_type: &str,
        req_w: i32,
        req_h: i32,
        max_width_emu: i64,
    ) -> Option<(String, i64, i64)> {
        if let Some(&existing) = self.asset_media.get(cache_key) {
            let (cx, cy) = scale_emu(existing.width_px, existing.height_px, req_w, req_h, max_width_emu);
            return Some((self.rel_ids[existing.r_id_idx].clone(), cx, cy));
        }

        let (data, ext, px_w, px_h) = if ext_in == "svg" || media_type.eq_ignore_ascii_case("image/svg+xml") {
            let rasterizer = self.opts.svg_rasterizer?;
            let png = rasterizer.rasterize_svg_to_png(raw_data).ok()?;
            (png.png_bytes, "png".to_string(), png.width as i32, png.height as i32)
        } else {
            let size = imagesize::blob_size(raw_data).ok()?;
            let mut ext = ext_in.to_ascii_lowercase();
            if ext.is_empty() || default_media_content_type(&ext).is_none() {
                ext = match imagesize::image_type(raw_data).ok()? {
                    imagesize::ImageType::Png => "png",
                    imagesize::ImageType::Jpeg => "jpg",
                    imagesize::ImageType::Gif => "gif",
                    imagesize::ImageType::Webp => "webp",
                    _ => return None,
                }
                .to_string();
            }
            (raw_data.to_vec(), ext, size.width as i32, size.height as i32)
        };

        default_media_content_type(&ext)?;
        self.media_exts.insert(ext.clone());
        let file_idx = self.media_files.len() + 1;
        let media_rel_target = format!("media/image{file_idx}.{ext}");
        let zip_path = format!("word/{media_rel_target}");
        let r_id = self.alloc_rel_id();
        let r_id_idx = self.rel_ids.len();
        self.rel_ids.push(r_id.clone());
        self.rels.push(DocRelationship {
            id: r_id.clone(),
            rel_type: REL_TYPE_IMAGE.to_string(),
            target: media_rel_target,
            target_mode: String::new(),
        });
        self.asset_media.insert(
            cache_key.to_string(),
            AssetMediaRef {
                r_id_idx,
                width_px: px_w,
                height_px: px_h,
            },
        );
        self.media_files.push(MediaEntry { zip_path, data });
        let (cx, cy) = scale_emu(px_w, px_h, req_w, req_h, max_width_emu);
        Some((r_id, cx, cy))
    }
}

/// Serializes one document inside `bundle` into a valid OOXML `.docx` package.
pub fn render_document(
    bundle: &mut ExportBundle,
    doc_index: usize,
    opts: &RenderOptions<'_>,
) -> Result<Vec<u8>, DocxError> {
    if doc_index >= bundle.ordered_docs.len() {
        return Err(DocxError::Transfer(TransferError::EmptyScope));
    }
    let blocks = bundle.ordered_docs[doc_index].resolved_blocks.clone();
    let title = bundle.ordered_docs[doc_index].title.clone();

    let mut w = DocWriter::new(bundle, doc_index, opts, false);
    let mut body_xml = String::new();
    if opts.prepend_title_if_missing && !title.is_empty() && !starts_with_h1(&blocks) {
        body_xml.push_str(&w.render_simple_heading(1, &title, "doc-title"));
    }
    blocks::write_blocks(&mut w, &mut body_xml, &blocks, 0, MAX_CONTENT_WIDTH_TWIPS);
    body_xml.push_str(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#,
    );

    let include_core = opts.doc_props.as_ref().is_some_and(|p| p.core.is_some());
    let include_custom = opts.doc_props.as_ref().is_some_and(|p| !p.custom.is_empty());
    let mut extra_styles = String::new();
    if let Some(rt) = &opts.round_trip {
        if rt.mark_heading_numbers {
            extra_styles.push_str(DF_HEADING_NUM_STYLE_XML);
        }
        extra_styles.push_str(&rt.extra_styles_xml);
    }

    let document_xml = build_document_xml(&body_xml);
    let styles_xml = build_styles_xml(&extra_styles);
    let numbering_xml = build_numbering_xml(&w.ordered_lists);
    let doc_rels_xml = build_document_rels_xml(&w.rels, false);
    let content_types_xml =
        build_content_types_xml(&w.media_exts, false, include_core, include_custom);
    let root_rels_xml = build_root_rels_xml(include_core, include_custom);

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        write_zip_entry(&mut zw, "[Content_Types].xml", &content_types_xml)?;
        write_zip_entry(&mut zw, "_rels/.rels", &root_rels_xml)?;
        write_zip_entry(&mut zw, "word/document.xml", &document_xml)?;
        write_zip_entry(&mut zw, "word/styles.xml", &styles_xml)?;
        write_zip_entry(&mut zw, "word/numbering.xml", &numbering_xml)?;
        write_zip_entry(&mut zw, "word/_rels/document.xml.rels", &doc_rels_xml)?;
        if include_core {
            let core: &CoreProperties = opts.doc_props.as_ref().unwrap().core.as_ref().unwrap();
            write_zip_entry(&mut zw, "docProps/core.xml", &build_core_props_xml(core))?;
        }
        if include_custom {
            let custom: &[CustomProperty] = &opts.doc_props.as_ref().unwrap().custom;
            write_zip_entry(&mut zw, "docProps/custom.xml", &build_custom_props_xml(custom))?;
        }
        for m in &w.media_files {
            write_zip_entry(&mut zw, &m.zip_path, &m.data)?;
        }
        zw.finish()
            .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
    }
    Ok(buf.into_inner())
}

pub(crate) fn bookmark_name(id: &str) -> String {
    if id.is_empty() {
        return String::new();
    }
    let mut out = String::from("blk_");
    for ch in id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 40 {
            break;
        }
    }
    out
}

pub(crate) fn starts_with_h1(blocks: &[ResolvedBlock]) -> bool {
    let Some(first) = blocks.first() else {
        return false;
    };
    if first.block_type == "section" {
        return starts_with_h1(&first.content);
    }
    first.block_type == "heading" && int_attr(&first.attrs, "level", 2) == 1
}

pub(crate) fn inject_bookmark_wrap(xml_str: &str, bm_id: i32, bm_name: &str) -> String {
    if xml_str.is_empty() || bm_name.is_empty() {
        return xml_str.to_string();
    }
    let start_tag = format!(
        r#"<w:bookmarkStart w:id="{bm_id}" w:name="{}"/>"#,
        xml_escape_attr(bm_name)
    );
    let end_tag = format!(r#"<w:bookmarkEnd w:id="{bm_id}"/>"#);

    let mut start_pos = 0usize;
    if (xml_str.starts_with("<w:p>") || xml_str.starts_with("<w:p "))
        && let Some(gt) = xml_str.find('>')
        && xml_str.as_bytes()[gt - 1] != b'/'
    {
        let mut insert_at = gt + 1;
        if let Some(rel_close) = xml_str[insert_at..].find("</w:p>") {
            let para_inner = &xml_str[insert_at..insert_at + rel_close];
            if para_inner.starts_with("<w:pPr>")
                && let Some(ppr_end) = para_inner.find("</w:pPr>")
            {
                insert_at += ppr_end + "</w:pPr>".len();
            }
        }
        start_pos = insert_at;
    }

    let mut out = String::with_capacity(xml_str.len() + start_tag.len() + end_tag.len());
    out.push_str(&xml_str[..start_pos]);
    out.push_str(&start_tag);
    out.push_str(&xml_str[start_pos..]);
    if let Some(cut) = out.len().checked_sub("</w:p>".len())
        && out.ends_with("</w:p>")
    {
        out.insert_str(cut, &end_tag);
        out
    } else {
        out.push_str(&end_tag);
        out
    }
}

pub(crate) fn scale_emu(
    nat_w: i32,
    nat_h: i32,
    req_w: i32,
    req_h: i32,
    max_width_emu: i64,
) -> (i64, i64) {
    let max_emu = if max_width_emu <= 0 || max_width_emu > MAX_CONTENT_WIDTH_EMU {
        MAX_CONTENT_WIDTH_EMU
    } else {
        max_width_emu
    };
    let nat_w = if nat_w <= 0 { 400 } else { nat_w } as i64;
    let nat_h = if nat_h <= 0 { 300 } else { nat_h } as i64;
    let (tw, th) = if req_w > 0 && req_h > 0 {
        (req_w as i64, req_h as i64)
    } else if req_w > 0 {
        let rw = req_w as i64;
        (rw, (nat_h * rw / nat_w).max(1))
    } else if req_h > 0 {
        let rh = req_h as i64;
        ((nat_w * rh / nat_h).max(1), rh)
    } else {
        (nat_w, nat_h)
    };
    let mut cx = tw * crate::styles::EMUS_PER_PIXEL;
    let mut cy = th * crate::styles::EMUS_PER_PIXEL;
    if cx > max_emu {
        cy = cy * max_emu / cx;
        cx = max_emu;
    }
    if cy < crate::styles::EMUS_PER_PIXEL {
        cy = crate::styles::EMUS_PER_PIXEL;
    }
    (cx, cy)
}

pub(crate) fn shrink_avail_width(avail_twips: i32, delta: i32) -> i32 {
    if avail_twips <= 0 {
        return 240;
    }
    let rem = avail_twips - delta;
    if rem < 240 {
        avail_twips.min(240)
    } else {
        rem
    }
}

pub(crate) fn clamp_avail_width(avail_twips: i32) -> i32 {
    if avail_twips <= 0 { 240 } else { avail_twips }
}

pub(crate) fn twips_to_max_emu(avail_twips: i32) -> i64 {
    if avail_twips >= MAX_CONTENT_WIDTH_TWIPS {
        MAX_CONTENT_WIDTH_EMU
    } else if avail_twips <= 0 {
        240 * 635
    } else {
        i64::from(avail_twips) * 635
    }
}

pub(crate) fn ensure_cell_ends_with_paragraph(cell_inner_xml: &str) -> String {
    let trimmed = cell_inner_xml.trim();
    if trimmed.is_empty() {
        return "<w:p/>".to_string();
    }
    if trimmed.ends_with("</w:p>") || trimmed.ends_with("<w:p/>") {
        cell_inner_xml.to_string()
    } else {
        format!("{cell_inner_xml}<w:p/>")
    }
}

pub(crate) fn int_from_value(val: Option<&serde_json::Value>) -> i32 {
    let Some(v) = val else { return 0 };
    if let Some(i) = v.as_i64() {
        i as i32
    } else if let Some(u) = v.as_u64() {
        u as i32
    } else if let Some(f) = v.as_f64() {
        f as i32
    } else {
        0
    }
}

pub(crate) fn int_attr(attrs: &serde_json::Map<String, serde_json::Value>, key: &str, def: i32) -> i32 {
    let v = int_from_value(attrs.get(key));
    if v != 0 { v } else { def }
}

pub(crate) fn str_attr<'a>(
    attrs: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
    def: &'a str,
) -> &'a str {
    attrs
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(def)
}

pub(crate) fn align_to_ooxml(align: &str) -> &'static str {
    match align {
        "left" => "left",
        "center" => "center",
        "right" => "right",
        "justify" => "both",
        _ => "",
    }
}
