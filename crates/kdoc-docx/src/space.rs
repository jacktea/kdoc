//! Single-document, Space ZIP, and Space single-DOCX export orchestrators
//! mirroring `transfer/docx/zip.go` and `transfer/docx/space_single.go`.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Seek, Write};

use zip::ZipWriter;

use kdoc_transfer::{
    ExportBundle, ExportTreeItem, HeadingTracker, ResolvedBlock, TransferError, sanitize_filename,
    sha256_prefix_hex,
};

use crate::DocxError;
use crate::styles::{
    MAX_CONTENT_WIDTH_TWIPS, build_content_types_xml, build_document_rels_xml, build_document_xml,
    build_numbering_xml, build_root_rels_xml, build_settings_xml, build_styles_xml,
};
use crate::writer::blocks::write_blocks;
use crate::writer::{DocWriter, ProgressFn, RenderOptions, render_document};
use crate::xml_dom::{xml_escape_attr, xml_escape_text};
use crate::zip_pkg::write_zip_entry;

pub const MEDIA_TYPE_DOCX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
const MAX_BOOKMARK_LEN: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub data: Vec<u8>,
    pub media_type: String,
    pub filename: String,
    pub is_zip: bool,
}

/// Serializes the first document of `bundle` into a `.docx` file.
pub fn export_single_document(
    bundle: &mut ExportBundle,
    opts: &RenderOptions<'_>,
) -> Result<ExportResult, DocxError> {
    if bundle.ordered_docs.is_empty() {
        return Err(DocxError::Transfer(TransferError::EmptyScope));
    }
    let filename = format!("{}.docx", bundle.ordered_docs[0].sanitized_name);
    let data = render_document(bundle, 0, opts)?;
    Ok(ExportResult {
        data,
        media_type: MEDIA_TYPE_DOCX.to_string(),
        filename,
        is_zip: false,
    })
}

/// Serializes an entire pruned Space `ExportBundle` into a ZIP of `.docx` files.
pub fn export_space_zip(
    bundle: &mut ExportBundle,
    opts: &RenderOptions<'_>,
    on_progress: Option<&mut ProgressFn<'_>>,
) -> Result<ExportResult, DocxError> {
    let mut buf = Cursor::new(Vec::new());
    let (media_type, filename) = export_space_zip_to_writer(&mut buf, bundle, opts, on_progress)?;
    Ok(ExportResult {
        data: buf.into_inner(),
        media_type,
        filename,
        is_zip: true,
    })
}

/// Streams a Space `.docx` ZIP archive into `dst`.
pub fn export_space_zip_to_writer<W: Write + Seek>(
    dst: W,
    bundle: &mut ExportBundle,
    opts: &RenderOptions<'_>,
    mut on_progress: Option<&mut ProgressFn<'_>>,
) -> Result<(String, String), DocxError> {
    if bundle.ordered_docs.is_empty() {
        return Err(DocxError::Transfer(TransferError::EmptyScope));
    }
    let mut zw = ZipWriter::new(dst);
    let total = bundle.ordered_docs.len();
    for idx in 0..total {
        let entry_path = bundle.ordered_docs[idx]
            .file_path(".docx")
            .trim_start_matches('/')
            .to_string();
        if entry_path.is_empty() || entry_path.contains("..") {
            return Err(DocxError::InvalidDocx(format!(
                "unsafe zip entry path {entry_path:?}"
            )));
        }
        let docx_bytes = render_document(bundle, idx, opts)?;
        write_zip_entry(&mut zw, &entry_path, &docx_bytes)?;
        if let Some(cb) = on_progress.as_deref_mut() {
            cb(idx + 1, total);
        }
    }
    zw.finish()
        .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
    let (base_name, _) = sanitize_filename(&bundle.space_name, "space-export");
    Ok(("application/zip".to_string(), format!("{base_name}-docx.zip")))
}

/// Merges an entire pruned Space `ExportBundle` into one combined `.docx` file
/// with cover page, native Word TOC field, heading depth offset, and unique bookmarks.
pub fn export_space_single_document(
    bundle: &mut ExportBundle,
    opts: &RenderOptions<'_>,
    on_progress: Option<&mut ProgressFn<'_>>,
) -> Result<ExportResult, DocxError> {
    let mut buf = Cursor::new(Vec::new());
    let (media_type, filename) =
        export_space_single_document_to_writer(&mut buf, bundle, opts, on_progress)?;
    Ok(ExportResult {
        data: buf.into_inner(),
        media_type,
        filename,
        is_zip: false,
    })
}

/// Streams a combined Space single-`.docx` package into `dst`.
pub fn export_space_single_document_to_writer<W: Write + Seek>(
    dst: W,
    bundle: &mut ExportBundle,
    opts: &RenderOptions<'_>,
    mut on_progress: Option<&mut ProgressFn<'_>>,
) -> Result<(String, String), DocxError> {
    if bundle.ordered_docs.is_empty() {
        return Err(DocxError::Transfer(TransferError::EmptyScope));
    }

    let tree = bundle.tree.clone();
    let space_name = bundle.space_name.trim().to_string();
    let project_name = bundle.project_name.trim().to_string();
    let locale = bundle.locale.clone();
    let total_docs = bundle.ordered_docs.len();
    let doc_meta: Vec<(String, String, String, Vec<ResolvedBlock>)> = bundle
        .ordered_docs
        .iter()
        .map(|d| {
            (
                d.document_id.clone(),
                d.title.clone(),
                d.slug.clone(),
                d.resolved_blocks.clone(),
            )
        })
        .collect();

    let mut used_bookmarks: HashSet<String> = HashSet::new();
    let mut claim_bookmark = |prefix: &str, raw: &str| -> String {
        let candidate = scoped_bookmark_name(prefix, raw);
        if used_bookmarks.insert(candidate.clone()) {
            return candidate;
        }
        let hash = sha256_prefix_hex(&format!("{prefix}:{raw}"), 6);
        let base = format!("b_{hash}");
        if used_bookmarks.insert(base.clone()) {
            return base;
        }
        for i in 2.. {
            let mut alt = format!("b_{}_{i}", &hash[..hash.len().min(10)]);
            if alt.len() > MAX_BOOKMARK_LEN {
                alt.truncate(MAX_BOOKMARK_LEN);
            }
            if used_bookmarks.insert(alt.clone()) {
                return alt;
            }
        }
        unreachable!()
    };

    let mut folder_bookmarks: HashMap<String, String> = HashMap::new();
    fn index_folders(
        items: &[ExportTreeItem],
        out: &mut HashMap<String, String>,
        claim: &mut impl FnMut(&str, &str) -> String,
    ) {
        for item in items {
            match item {
                ExportTreeItem::Folder { id, children, .. } => {
                    out.insert(id.clone(), claim("fld", id));
                    index_folders(children, out, claim);
                }
                ExportTreeItem::Document { children, .. } => {
                    index_folders(children, out, claim);
                }
            }
        }
    }
    index_folders(&tree, &mut folder_bookmarks, &mut claim_bookmark);

    let mut doc_bookmarks = HashMap::with_capacity(doc_meta.len());
    let mut block_bookmarks: HashMap<String, HashMap<String, String>> =
        HashMap::with_capacity(doc_meta.len());
    fn collect_block_ids(
        blocks: &[ResolvedBlock],
        prefix: &str,
        by_block: &mut HashMap<String, String>,
        claim: &mut impl FnMut(&str, &str) -> String,
    ) {
        for blk in blocks {
            if !blk.id.is_empty() && !by_block.contains_key(&blk.id) {
                by_block.insert(blk.id.clone(), claim(prefix, &blk.id));
            }
            collect_block_ids(&blk.content, prefix, by_block, claim);
            collect_block_ids(&blk.snippet_blocks, prefix, by_block, claim);
            collect_block_ids(&blk.document_ref_blocks, prefix, by_block, claim);
        }
    }
    for (idx, (doc_id, _, _, blocks)) in doc_meta.iter().enumerate() {
        let prefix = format!("d{}", idx + 1);
        doc_bookmarks.insert(doc_id.clone(), claim_bookmark(&prefix, "title"));
        let mut by_block = HashMap::new();
        collect_block_ids(blocks, &prefix, &mut by_block, &mut claim_bookmark);
        block_bookmarks.insert(doc_id.clone(), by_block);
    }

    let mut w = DocWriter::new(bundle, 0, opts, true);
    w.doc_bookmarks = doc_bookmarks;
    w.block_bookmarks = block_bookmarks;

    let mut body_xml = String::new();
    let book_title = if space_name.is_empty() {
        "Knowledge Space Export"
    } else {
        space_name.as_str()
    };
    let export_date = opts.export_date.as_deref().unwrap_or("");
    write_space_cover(&mut body_xml, book_title, &project_name, &locale, export_date);
    write_page_break(&mut body_xml);
    write_space_toc(&mut body_xml, &locale);
    write_page_break(&mut body_xml);

    let mut has_emitted_doc = false;
    let mut in_fresh_folder_group = false;
    let mut rendered_docs = 0usize;

    #[allow(clippy::too_many_arguments)]
    fn write_tree(
        w: &mut DocWriter<'_>,
        body_xml: &mut String,
        items: &[ExportTreeItem],
        depth: i32,
        doc_meta: &[(String, String, String, Vec<ResolvedBlock>)],
        folder_bookmarks: &HashMap<String, String>,
        has_emitted_doc: &mut bool,
        in_fresh_folder_group: &mut bool,
        rendered_docs: &mut usize,
        total_docs: usize,
        on_progress: &mut Option<&mut ProgressFn<'_>>,
    ) {
        for item in items {
            match item {
                ExportTreeItem::Folder {
                    id,
                    title,
                    slug,
                    children,
                    ..
                } => {
                    if *has_emitted_doc && !*in_fresh_folder_group {
                        write_page_break(body_xml);
                    }
                    let heading = first_non_empty(&[title, slug, "Section"]);
                    let bm = folder_bookmarks.get(id).map(String::as_str).unwrap_or("");
                    write_bookmarked_heading(body_xml, w.alloc_bookmark_id(), depth.clamp(1, 6), heading, bm);
                    *in_fresh_folder_group = true;
                    write_tree(
                        w,
                        body_xml,
                        children,
                        depth + 1,
                        doc_meta,
                        folder_bookmarks,
                        has_emitted_doc,
                        in_fresh_folder_group,
                        rendered_docs,
                        total_docs,
                        on_progress,
                    );
                }
                ExportTreeItem::Document {
                    doc_index,
                    children,
                } => {
                    if *has_emitted_doc && !*in_fresh_folder_group {
                        write_page_break(body_xml);
                    }
                    let (ref doc_id, ref title, ref slug, ref blocks) = doc_meta[*doc_index];
                    let heading = first_non_empty(&[title, slug, doc_id]);
                    let bm = w.doc_bookmarks.get(doc_id).cloned().unwrap_or_default();
                    write_bookmarked_heading(
                        body_xml,
                        w.alloc_bookmark_id(),
                        depth.clamp(1, 6),
                        heading,
                        &bm,
                    );
                    w.doc_index = *doc_index;
                    w.heading_offset = depth;
                    w.heading_tracker = HeadingTracker::new();
                    write_blocks(w, body_xml, blocks, 0, MAX_CONTENT_WIDTH_TWIPS);

                    *has_emitted_doc = true;
                    *in_fresh_folder_group = false;
                    *rendered_docs += 1;
                    if let Some(cb) = on_progress.as_deref_mut() {
                        cb(*rendered_docs, total_docs);
                    }
                    if !children.is_empty() {
                        write_tree(
                            w,
                            body_xml,
                            children,
                            depth + 1,
                            doc_meta,
                            folder_bookmarks,
                            has_emitted_doc,
                            in_fresh_folder_group,
                            rendered_docs,
                            total_docs,
                            on_progress,
                        );
                    }
                }
            }
        }
    }

    if !tree.is_empty() {
        write_tree(
            &mut w,
            &mut body_xml,
            &tree,
            1,
            &doc_meta,
            &folder_bookmarks,
            &mut has_emitted_doc,
            &mut in_fresh_folder_group,
            &mut rendered_docs,
            total_docs,
            &mut on_progress,
        );
    } else {
        for (idx, (doc_id, title, slug, blocks)) in doc_meta.iter().enumerate() {
            if has_emitted_doc {
                write_page_break(&mut body_xml);
            }
            let heading = first_non_empty(&[title, slug, doc_id]);
            let bm = w.doc_bookmarks.get(doc_id).cloned().unwrap_or_default();
            write_bookmarked_heading(&mut body_xml, w.alloc_bookmark_id(), 1, heading, &bm);
            w.doc_index = idx;
            w.heading_offset = 1;
            w.heading_tracker = HeadingTracker::new();
            write_blocks(&mut w, &mut body_xml, blocks, 0, MAX_CONTENT_WIDTH_TWIPS);
            has_emitted_doc = true;
            rendered_docs += 1;
            if let Some(cb) = on_progress.as_deref_mut() {
                cb(rendered_docs, total_docs);
            }
        }
    }

    body_xml.push_str(
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#,
    );

    let document_xml = build_document_xml(&body_xml);
    let styles_xml = build_styles_xml("");
    let numbering_xml = build_numbering_xml(&w.ordered_lists);
    let settings_xml = build_settings_xml(true);
    let doc_rels_xml = build_document_rels_xml(&w.rels, true);
    let content_types_xml = build_content_types_xml(&w.media_exts, true, false, false);
    let root_rels_xml = build_root_rels_xml(false, false);

    let mut zw = ZipWriter::new(dst);
    write_zip_entry(&mut zw, "[Content_Types].xml", &content_types_xml)?;
    write_zip_entry(&mut zw, "_rels/.rels", &root_rels_xml)?;
    write_zip_entry(&mut zw, "word/document.xml", &document_xml)?;
    write_zip_entry(&mut zw, "word/styles.xml", &styles_xml)?;
    write_zip_entry(&mut zw, "word/numbering.xml", &numbering_xml)?;
    write_zip_entry(&mut zw, "word/settings.xml", &settings_xml)?;
    write_zip_entry(&mut zw, "word/_rels/document.xml.rels", &doc_rels_xml)?;
    for m in &w.media_files {
        write_zip_entry(&mut zw, &m.zip_path, &m.data)?;
    }
    zw.finish()
        .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;

    let (base_name, _) = sanitize_filename(&space_name, "space-export");
    Ok((MEDIA_TYPE_DOCX.to_string(), format!("{base_name}.docx")))
}

fn write_page_break(b: &mut String) {
    b.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#);
}

fn write_bookmarked_heading(b: &mut String, bm_id: i32, level: i32, text: &str, bm_name: &str) {
    b.push_str(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading{}"/></w:pPr>"#,
        level.clamp(1, 6)
    ));
    if !bm_name.is_empty() {
        b.push_str(&format!(
            r#"<w:bookmarkStart w:id="{bm_id}" w:name="{}"/>"#,
            xml_escape_attr(bm_name)
        ));
    }
    b.push_str(&format!(
        r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
        xml_escape_text(text)
    ));
    if !bm_name.is_empty() {
        b.push_str(&format!(r#"<w:bookmarkEnd w:id="{bm_id}"/>"#));
    }
    b.push_str("</w:p>");
}

fn write_space_cover(b: &mut String, title: &str, subtitle: &str, locale: &str, export_date: &str) {
    b.push_str(r#"<w:p><w:pPr><w:spacing w:before="2800" w:after="200"/></w:pPr></w:p>"#);
    b.push_str(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Title"/><w:pBdr><w:bottom w:val="single" w:sz="18" w:space="12" w:color="1D4ED8"/></w:pBdr></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        xml_escape_text(title)
    ));
    if !subtitle.is_empty() {
        b.push_str(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Subtitle"/><w:spacing w:before="240" w:after="160"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape_text(subtitle)
        ));
    }
    let meta = if locale.to_ascii_lowercase().starts_with("zh") {
        match (!locale.is_empty(), !export_date.is_empty()) {
            (true, true) => format!("导出语言：{locale}  ·  导出日期：{export_date}"),
            (true, false) => format!("导出语言：{locale}"),
            (false, true) => format!("导出日期：{export_date}"),
            (false, false) => String::new(),
        }
    } else {
        match (!locale.is_empty(), !export_date.is_empty()) {
            (true, true) => format!("Locale: {locale}  ·  Exported: {export_date}"),
            (true, false) => format!("Locale: {locale}"),
            (false, true) => format!("Exported: {export_date}"),
            (false, false) => String::new(),
        }
    };
    if !meta.is_empty() {
        b.push_str(&format!(
            r#"<w:p><w:pPr><w:spacing w:before="160" w:after="120"/></w:pPr><w:r><w:rPr><w:color w:val="64748B"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            xml_escape_text(&meta)
        ));
    }
}

fn write_space_toc(b: &mut String, locale: &str) {
    let is_zh = locale.to_ascii_lowercase().starts_with("zh");
    let (heading, hint) = if is_zh {
        ("目录", "在 Word 中打开后，右键点击此处并选择“更新域”以刷新目录与页码。")
    } else {
        (
            "Table of Contents",
            "Right-click and update field in Word to refresh page numbers.",
        )
    };
    b.push_str(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="TOCHeading"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:i/><w:color w:val="64748B"/><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        xml_escape_text(heading),
        xml_escape_text(hint)
    ));
}

fn scoped_bookmark_name(prefix: &str, raw: &str) -> String {
    let mut out = format!("{prefix}_");
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= MAX_BOOKMARK_LEN {
            break;
        }
    }
    out
}

fn first_non_empty<'a>(values: &[&'a str]) -> &'a str {
    for v in values {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    ""
}
