//! Deterministic EPUB 3.3 (+ EPUB 2 NCX) ZIP packager mirroring
//! `transfer/epub/writer.go`.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as FmtWrite;
use std::io::{Seek, Write};

use kdoc_transfer::{
    ContentMode, ExportBundle, ExportTreeItem, ExportWarningCode, TransferError,
    deterministic_zip_options, drawing_zip_svg_path, posix_path_base, posix_path_ext,
    sanitize_filename, sha256_prefix_hex, validate_drawing_svg,
};
use zip::{CompressionMethod, ZipWriter};

use crate::xhtml::{
    collect_direct_block_ids, doc_display_title, folder_display_title, render_chapter_xhtml,
    render_section_xhtml, valid_xml_id, wrap_xhtml_document, xml_escape_attr, xml_escape_text,
};
use crate::{DEFAULT_MODIFIED_UTC, EpubError, MEDIA_TYPE, Options};

const BOOK_CSS: &str = include_str!("book.css");

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

struct ManifestItem {
    id: String,
    href: String,
    media_type: String,
    properties: String,
    data: Vec<u8>,
}

struct TocNode {
    title: String,
    href: String,
    children: Vec<TocNode>,
}

pub(crate) fn export_space_to_writer<W: Write + Seek>(
    bundle: &mut ExportBundle,
    mut opts: Options<'_>,
    writer: W,
) -> Result<String, EpubError> {
    if bundle.document_count == 0 || bundle.ordered_docs.is_empty() {
        return Err(EpubError::Transfer(TransferError::EmptyScope));
    }

    let modified_iso = normalize_modified_utc(opts.modified_utc.as_deref());
    let modified_date = &modified_iso[..10];

    let include_cover = opts
        .epub_options
        .and_then(|o| o.include_cover)
        .unwrap_or(true);

    let lang = normalize_lang(&bundle.locale);
    let book_title = resolve_book_title(&opts, bundle);
    let subtitle = resolve_subtitle(&opts, bundle);
    let creator = if subtitle.is_empty() {
        "DocFabric"
    } else {
        subtitle.as_str()
    };
    let cover_footer = opts
        .epub_options
        .and_then(|o| o.cover_footer_text.get())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    // 1. Pre-index direct block IDs per document for internal and cross-doc links.
    let mut direct_blocks: HashMap<String, HashSet<String>> =
        HashMap::with_capacity(bundle.ordered_docs.len());
    for doc in &bundle.ordered_docs {
        let mut set = HashSet::new();
        collect_direct_block_ids(&doc.resolved_blocks, &mut set);
        direct_blocks.insert(doc.document_id.clone(), set);
    }

    // 2. Stage assets, cover media, Mermaid PNGs, and drawings in deterministic order.
    let mut asset_paths: HashMap<String, String> = HashMap::with_capacity(bundle.assets.len());
    let mut asset_manifest_idx: HashMap<String, usize> = HashMap::with_capacity(bundle.assets.len());
    let mut drawing_paths: HashMap<String, String> = HashMap::with_capacity(bundle.drawings.len());
    let mut mermaid_paths: HashMap<String, String> =
        HashMap::with_capacity(bundle.mermaid_renders.len());
    let mut media_manifest: Vec<ManifestItem> = Vec::new();
    let mut used_asset_hrefs: HashSet<String> = HashSet::new();

    let mut asset_seq = 0usize;
    for asset_id in &bundle.asset_order {
        let Some(asset) = bundle.assets.get(asset_id) else {
            continue;
        };
        let bytes = asset.load_bytes()?;
        if bytes.is_empty() {
            continue;
        }
        asset_seq += 1;
        let (rel, mt, data) =
            prepare_epub_asset(&asset.zip_path, &asset.media_type, bytes, &mut used_asset_hrefs);
        asset_paths.insert(asset_id.clone(), rel.clone());
        asset_manifest_idx.insert(asset_id.clone(), media_manifest.len());
        media_manifest.push(ManifestItem {
            id: format!("asset-{asset_seq:03}"),
            href: rel,
            media_type: mt,
            properties: String::new(),
            data,
        });
    }

    let mut cover_logo_href = String::new();
    let mut cover_image_href = String::new();
    let mut cover_image_manifest_id = String::new();
    if include_cover {
        if let Some(logo) = &opts.cover_logo_asset {
            let bytes = logo.load_bytes()?;
            if !bytes.is_empty() {
                if let Some(existing) = asset_paths.get(&logo.asset_id) {
                    cover_logo_href = existing.clone();
                } else {
                    let ext = ext_for_epub_asset(&logo.filename, &logo.media_type);
                    let (rel, mt, data) = prepare_epub_asset(
                        &format!("assets/cover-logo{ext}"),
                        &logo.media_type,
                        bytes,
                        &mut used_asset_hrefs,
                    );
                    cover_logo_href = rel.clone();
                    media_manifest.push(ManifestItem {
                        id: "cover-logo".to_string(),
                        href: rel,
                        media_type: mt,
                        properties: String::new(),
                        data,
                    });
                }
            }
        }
        if let Some(cover) = &opts.cover_image_asset {
            let bytes = cover.load_bytes()?;
            if !bytes.is_empty() {
                if let Some(&idx) = asset_manifest_idx.get(&cover.asset_id) {
                    media_manifest[idx].properties = "cover-image".to_string();
                    cover_image_manifest_id = media_manifest[idx].id.clone();
                    cover_image_href = media_manifest[idx].href.clone();
                } else {
                    let ext = ext_for_epub_asset(&cover.filename, &cover.media_type);
                    let (rel, mt, data) = prepare_epub_asset(
                        &format!("assets/cover-image{ext}"),
                        &cover.media_type,
                        bytes,
                        &mut used_asset_hrefs,
                    );
                    cover_image_manifest_id = "cover-image".to_string();
                    cover_image_href = rel.clone();
                    media_manifest.push(ManifestItem {
                        id: cover_image_manifest_id.clone(),
                        href: rel,
                        media_type: mt,
                        properties: "cover-image".to_string(),
                        data,
                    });
                }
            }
        }
    }

    let mut mermaid_seq = 0usize;
    for sha in &bundle.mermaid_render_order {
        let Some(mr) = bundle.mermaid_renders.get(sha) else {
            continue;
        };
        if mr.data.is_empty() {
            continue;
        }
        mermaid_seq += 1;
        let short = sha.get(..16).unwrap_or(sha.as_str());
        let rel = unique_asset_href(&format!("assets/mermaid-{short}.png"), &mut used_asset_hrefs);
        mermaid_paths.insert(sha.clone(), rel.clone());
        media_manifest.push(ManifestItem {
            id: format!("mermaid-{mermaid_seq:03}"),
            href: rel,
            media_type: "image/png".to_string(),
            properties: String::new(),
            data: mr.data.clone(),
        });
    }

    let mut drawing_seq = 0usize;
    for dr_key in &bundle.drawing_order {
        let Some(dr) = bundle.drawings.get(dr_key) else {
            continue;
        };
        let svg_path = if dr.zip_svg_path.is_empty() {
            drawing_zip_svg_path(&dr.drawing_id, dr.version)
        } else {
            dr.zip_svg_path.clone()
        };
        if !dr.svg_data.is_empty() && validate_drawing_svg(&dr.svg_data).is_ok() {
            drawing_seq += 1;
            let rel = unique_asset_href(&svg_path, &mut used_asset_hrefs);
            drawing_paths.insert(dr_key.clone(), rel.clone());
            media_manifest.push(ManifestItem {
                id: format!("drawing-{drawing_seq:03}"),
                href: rel,
                media_type: "image/svg+xml".to_string(),
                properties: String::new(),
                data: dr.svg_data.clone(),
            });
            continue;
        }
        if !dr.png_data.is_empty() {
            drawing_seq += 1;
            let png_path = match svg_path.strip_suffix(".svg") {
                Some(stem) => format!("{stem}.png"),
                None => format!("{svg_path}.png"),
            };
            let rel = unique_asset_href(&png_path, &mut used_asset_hrefs);
            drawing_paths.insert(dr_key.clone(), rel.clone());
            media_manifest.push(ManifestItem {
                id: format!("drawing-{drawing_seq:03}"),
                href: rel,
                media_type: "image/png".to_string(),
                properties: String::new(),
                data: dr.png_data.clone(),
            });
        }
    }

    // 3. Pre-assign deterministic chapter & section paths for cross-doc links.
    let mut chapter_files: HashMap<String, String> =
        HashMap::with_capacity(bundle.ordered_docs.len());
    let mut chapter_rel: HashMap<String, String> =
        HashMap::with_capacity(bundle.ordered_docs.len());
    let mut section_files: HashMap<String, String> = HashMap::new();
    let mut section_rel: HashMap<String, String> = HashMap::new();
    let mut doc_seq = 0usize;
    let mut sec_seq = 0usize;
    assign_paths(
        &bundle.tree,
        &bundle.ordered_docs,
        &mut doc_seq,
        &mut sec_seq,
        &mut chapter_files,
        &mut chapter_rel,
        &mut section_files,
        &mut section_rel,
    );

    // 4. Render every section/document XHTML page in reading order.
    let total_docs = bundle.ordered_docs.len();
    let mut rendered_docs = 0usize;
    let mut spine_items: Vec<ManifestItem> = Vec::new();
    let mut pending_warnings: Vec<(ExportWarningCode, String, String)> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn render_tree(
        nodes: &[ExportTreeItem],
        depth: usize,
        ordered_docs: &[kdoc_transfer::ExportNode],
        section_files: &HashMap<String, String>,
        section_rel: &HashMap<String, String>,
        chapter_files: &HashMap<String, String>,
        chapter_rel: &HashMap<String, String>,
        asset_paths: &HashMap<String, String>,
        drawing_paths: &HashMap<String, String>,
        mermaid_paths: &HashMap<String, String>,
        direct_blocks: &HashMap<String, HashSet<String>>,
        lang: &str,
        spine_items: &mut Vec<ManifestItem>,
        pending_warnings: &mut Vec<(ExportWarningCode, String, String)>,
        rendered_docs: &mut usize,
        total_docs: usize,
        on_progress: &mut Option<&mut crate::ProgressFn<'_>>,
    ) -> Vec<TocNode> {
        let mut toc_out = Vec::new();
        for item in nodes {
            match item {
                ExportTreeItem::Folder {
                    id,
                    title,
                    slug,
                    children,
                    ..
                } => {
                    let disp = folder_display_title(title, slug);
                    let sec_href = section_files.get(id).cloned().unwrap_or_default();
                    let sec_id = valid_xml_id(
                        posix_path_base(&sec_href)
                            .strip_suffix(".xhtml")
                            .unwrap_or(posix_path_base(&sec_href)),
                    );
                    let data = render_section_xhtml(
                        &disp,
                        lang,
                        children,
                        ordered_docs,
                        section_rel,
                        chapter_rel,
                    );
                    spine_items.push(ManifestItem {
                        id: sec_id,
                        href: sec_href.clone(),
                        media_type: "application/xhtml+xml".to_string(),
                        properties: String::new(),
                        data,
                    });
                    let child_toc = render_tree(
                        children,
                        depth + 1,
                        ordered_docs,
                        section_files,
                        section_rel,
                        chapter_files,
                        chapter_rel,
                        asset_paths,
                        drawing_paths,
                        mermaid_paths,
                        direct_blocks,
                        lang,
                        spine_items,
                        pending_warnings,
                        rendered_docs,
                        total_docs,
                        on_progress,
                    );
                    toc_out.push(TocNode {
                        title: disp,
                        href: sec_href,
                        children: child_toc,
                    });
                }
                ExportTreeItem::Document {
                    doc_index,
                    children,
                } => {
                    let Some(doc) = ordered_docs.get(*doc_index) else {
                        continue;
                    };
                    let disp = doc_display_title(doc);
                    let chap_href = chapter_files
                        .get(&doc.document_id)
                        .cloned()
                        .unwrap_or_default();
                    let chap_id = valid_xml_id(
                        posix_path_base(&chap_href)
                            .strip_suffix(".xhtml")
                            .unwrap_or(posix_path_base(&chap_href)),
                    );
                    let out = render_chapter_xhtml(
                        doc,
                        ordered_docs,
                        depth.saturating_sub(1),
                        chapter_rel,
                        asset_paths,
                        drawing_paths,
                        mermaid_paths,
                        direct_blocks,
                        lang,
                    );
                    let props = if out.used_mathml {
                        "mathml".to_string()
                    } else {
                        String::new()
                    };
                    pending_warnings.extend(out.warnings);
                    spine_items.push(ManifestItem {
                        id: chap_id,
                        href: chap_href.clone(),
                        media_type: "application/xhtml+xml".to_string(),
                        properties: props,
                        data: out.xhtml,
                    });
                    *rendered_docs += 1;
                    if let Some(cb) = on_progress.as_deref_mut() {
                        cb(*rendered_docs, total_docs);
                    }
                    let mut node_children: Vec<TocNode> = out
                        .headings
                        .into_iter()
                        .map(|h| TocNode {
                            title: h.title,
                            href: format!("{chap_href}#{}", h.id),
                            children: Vec::new(),
                        })
                        .collect();
                    let sub_toc = render_tree(
                        children,
                        depth + 1,
                        ordered_docs,
                        section_files,
                        section_rel,
                        chapter_files,
                        chapter_rel,
                        asset_paths,
                        drawing_paths,
                        mermaid_paths,
                        direct_blocks,
                        lang,
                        spine_items,
                        pending_warnings,
                        rendered_docs,
                        total_docs,
                        on_progress,
                    );
                    node_children.extend(sub_toc);
                    toc_out.push(TocNode {
                        title: disp,
                        href: chap_href,
                        children: node_children,
                    });
                }
            }
        }
        toc_out
    }

    let toc_tree = render_tree(
        &bundle.tree,
        1,
        &bundle.ordered_docs,
        &section_files,
        &section_rel,
        &chapter_files,
        &chapter_rel,
        &asset_paths,
        &drawing_paths,
        &mermaid_paths,
        &direct_blocks,
        &lang,
        &mut spine_items,
        &mut pending_warnings,
        &mut rendered_docs,
        total_docs,
        &mut opts.on_progress,
    );

    for (code, msg, doc_id) in pending_warnings {
        bundle.add_warning(code, &msg, &doc_id);
    }

    let book_id = build_book_identifier(bundle);
    let cover_bytes = if include_cover {
        Some(render_cover_xhtml(
            &book_title,
            &subtitle,
            &bundle.locale,
            modified_date,
            &lang,
            &cover_logo_href,
            &cover_image_href,
            &cover_footer,
        ))
    } else {
        None
    };
    let nav_bytes = render_nav_xhtml(&book_title, &lang, &toc_tree, include_cover);
    let ncx_bytes = render_toc_ncx(&book_id, &book_title, &toc_tree);
    let opf_bytes = render_content_opf(
        &book_id,
        &book_title,
        creator,
        &lang,
        &modified_iso,
        include_cover,
        &cover_image_manifest_id,
        &spine_items,
        &media_manifest,
    );

    // 5. Package into deterministic ZIP with uncompressed `mimetype` first.
    let mut zw = ZipWriter::new(writer);
    write_stored_entry(&mut zw, "mimetype", MEDIA_TYPE.as_bytes())?;
    write_deflated_entry(&mut zw, "META-INF/container.xml", CONTAINER_XML.as_bytes())?;
    write_deflated_entry(&mut zw, "OEBPS/content.opf", &opf_bytes)?;
    write_deflated_entry(&mut zw, "OEBPS/nav.xhtml", &nav_bytes)?;
    write_deflated_entry(&mut zw, "OEBPS/toc.ncx", &ncx_bytes)?;
    write_deflated_entry(&mut zw, "OEBPS/styles/book.css", BOOK_CSS.as_bytes())?;
    if let Some(bytes) = cover_bytes {
        write_deflated_entry(&mut zw, "OEBPS/cover.xhtml", &bytes)?;
    }
    for item in &spine_items {
        write_deflated_entry(&mut zw, &format!("OEBPS/{}", item.href), &item.data)?;
    }
    for item in &media_manifest {
        write_deflated_entry(&mut zw, &format!("OEBPS/{}", item.href), &item.data)?;
    }
    zw.finish()?;

    let (base_name, _) = sanitize_filename(&book_title, "space-export");
    let stem = base_name.strip_suffix(".epub").unwrap_or(&base_name);
    Ok(format!("{stem}.epub"))
}

fn resolve_book_title(opts: &Options<'_>, bundle: &ExportBundle) -> String {
    let from_opts = opts.book_title.trim();
    if !from_opts.is_empty() {
        return from_opts.to_string();
    }
    if let Some(cover_title) = opts
        .epub_options
        .and_then(|o| o.cover_title.get())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return cover_title.to_string();
    }
    if !bundle.space_name.trim().is_empty() {
        return bundle.space_name.trim().to_string();
    }
    "DocFabric Book".to_string()
}

fn resolve_subtitle(opts: &Options<'_>, bundle: &ExportBundle) -> String {
    let from_opts = opts.subtitle.trim();
    if !from_opts.is_empty() {
        return from_opts.to_string();
    }
    if let Some(eo) = opts.epub_options
        && eo.cover_subtitle.is_specified()
    {
        return eo
            .cover_subtitle
            .get()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
    }
    bundle.project_name.trim().to_string()
}

fn normalize_modified_utc(raw: Option<&str>) -> String {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return DEFAULT_MODIFIED_UTC.to_string();
    };
    let b = s.as_bytes();
    if b.len() >= 19
        && b[4] == b'-'
        && b[7] == b'-'
        && (b[10] == b'T' || b[10] == b' ')
        && b[13] == b':'
        && b[16] == b':'
        && let (Some(year), Some(month), Some(day), Some(hour), Some(min), Some(sec)) = (
            parse_ascii_i64(&b[0..4]),
            parse_ascii_i64(&b[5..7]),
            parse_ascii_i64(&b[8..10]),
            parse_ascii_i64(&b[11..13]),
            parse_ascii_i64(&b[14..16]),
            parse_ascii_i64(&b[17..19]),
        )
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour <= 23
        && min <= 59
        && sec <= 59
    {
        let mut pos = 19usize;
        if pos < b.len() && b[pos] == b'.' {
            pos += 1;
            while pos < b.len() && b[pos].is_ascii_digit() {
                pos += 1;
            }
        }
        let offset_secs: Option<i64> = if pos == b.len() || (b[pos] == b'Z' && pos + 1 == b.len()) {
            Some(0)
        } else if (b[pos] == b'+' || b[pos] == b'-') && pos + 1 < b.len() {
            let sign = if b[pos] == b'+' { 1i64 } else { -1i64 };
            let rest = &b[pos + 1..];
            let pair = if rest.len() == 5 && rest[2] == b':' {
                parse_ascii_i64(&rest[0..2]).zip(parse_ascii_i64(&rest[3..5]))
            } else if rest.len() == 4 {
                parse_ascii_i64(&rest[0..2]).zip(parse_ascii_i64(&rest[2..4]))
            } else {
                None
            };
            pair.filter(|&(oh, om)| oh <= 23 && om <= 59)
                .map(|(oh, om)| sign * (oh * 3600 + om * 60))
        } else {
            None
        };
        if let Some(off) = offset_secs {
            let epoch_days = days_from_civil(year, month as u32, day as u32);
            let total_secs =
                epoch_days * 86_400 + hour * 3600 + min * 60 + sec - off;
            let utc_days = total_secs.div_euclid(86_400);
            let day_secs = total_secs.rem_euclid(86_400) as u32;
            let (uy, um, ud) = civil_from_days(utc_days);
            return format!(
                "{uy:04}-{um:02}-{ud:02}T{:02}:{:02}:{:02}Z",
                day_secs / 3600,
                (day_secs % 3600) / 60,
                day_secs % 60
            );
        }
    }
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
    {
        return format!("{s}T00:00:00Z");
    }
    DEFAULT_MODIFIED_UTC.to_string()
}

fn parse_ascii_i64(bytes: &[u8]) -> Option<i64> {
    let mut val = 0i64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        val = val * 10 + i64::from(b - b'0');
    }
    Some(val)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(m);
    let d = u64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

#[allow(clippy::too_many_arguments)]
fn assign_paths(
    nodes: &[ExportTreeItem],
    ordered_docs: &[kdoc_transfer::ExportNode],
    doc_seq: &mut usize,
    sec_seq: &mut usize,
    chapter_files: &mut HashMap<String, String>,
    chapter_rel: &mut HashMap<String, String>,
    section_files: &mut HashMap<String, String>,
    section_rel: &mut HashMap<String, String>,
) {
    for item in nodes {
        match item {
            ExportTreeItem::Folder { id, children, .. } => {
                *sec_seq += 1;
                let name = format!("sec-{:03}.xhtml", *sec_seq);
                section_files.insert(id.clone(), format!("chapters/{name}"));
                section_rel.insert(id.clone(), name);
                assign_paths(
                    children,
                    ordered_docs,
                    doc_seq,
                    sec_seq,
                    chapter_files,
                    chapter_rel,
                    section_files,
                    section_rel,
                );
            }
            ExportTreeItem::Document {
                doc_index,
                children,
            } => {
                if let Some(doc) = ordered_docs.get(*doc_index) {
                    *doc_seq += 1;
                    let name = format!("doc-{:03}.xhtml", *doc_seq);
                    chapter_files.insert(doc.document_id.clone(), format!("chapters/{name}"));
                    chapter_rel.insert(doc.document_id.clone(), name);
                }
                assign_paths(
                    children,
                    ordered_docs,
                    doc_seq,
                    sec_seq,
                    chapter_files,
                    chapter_rel,
                    section_files,
                    section_rel,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_cover_xhtml(
    title: &str,
    subtitle: &str,
    locale: &str,
    modified_date: &str,
    lang: &str,
    logo_href: &str,
    image_href: &str,
    footer_text: &str,
) -> Vec<u8> {
    let mut body = String::new();
    body.push_str("<section class=\"df-cover\">\n");
    if !logo_href.is_empty() {
        let _ = writeln!(
            body,
            r#"  <div class="df-cover-logo-wrap"><img class="df-cover-logo" src="{}" alt="Logo"/></div>"#,
            xml_escape_attr(logo_href)
        );
    }
    if !subtitle.is_empty() {
        let _ = writeln!(
            body,
            r#"  <p class="df-cover-kicker">{}</p>"#,
            xml_escape_text(subtitle)
        );
    }
    let _ = writeln!(
        body,
        r#"  <h1 class="df-cover-title">{}</h1>"#,
        xml_escape_text(title)
    );
    if !image_href.is_empty() {
        let _ = writeln!(
            body,
            r#"  <div class="df-cover-image-wrap"><img class="df-cover-image" src="{}" alt="{}"/></div>"#,
            xml_escape_attr(image_href),
            xml_escape_attr(title)
        );
    }
    if lang.trim().to_ascii_lowercase().starts_with("zh") {
        let _ = writeln!(
            body,
            r#"  <p class="df-cover-meta">语言：{} · 导出日期：{}</p>"#,
            xml_escape_text(locale),
            xml_escape_text(modified_date)
        );
    } else {
        let _ = writeln!(
            body,
            r#"  <p class="df-cover-meta">Language: {} · Exported: {}</p>"#,
            xml_escape_text(locale),
            xml_escape_text(modified_date)
        );
    }
    if !footer_text.is_empty() {
        let _ = writeln!(
            body,
            r#"  <p class="df-cover-footer">{}</p>"#,
            xml_escape_text(footer_text)
        );
    }
    body.push_str("</section>\n");
    wrap_xhtml_document(title, lang, "styles/book.css", &body).into_bytes()
}

fn render_nav_xhtml(book_title: &str, lang: &str, toc: &[TocNode], include_cover: bool) -> Vec<u8> {
    let is_zh = lang.trim().to_ascii_lowercase().starts_with("zh");
    let toc_label = if is_zh { "目录" } else { "Table of Contents" };
    let cover_label = if is_zh { "封面" } else { "Cover" };
    let landmarks_label = if is_zh { "导航" } else { "Landmarks" };
    let bodymatter_label = if is_zh { "开始阅读" } else { "Start Reading" };

    let mut body = String::new();
    let _ = writeln!(
        body,
        "<nav epub:type=\"toc\" id=\"toc\">\n  <h1>{}</h1>",
        xml_escape_text(toc_label)
    );
    write_nav_list(&mut body, toc, "  ");
    body.push_str("</nav>\n");
    let _ = writeln!(
        body,
        "<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"hidden\">\n  <h2>{}</h2>\n  <ol>",
        xml_escape_text(landmarks_label)
    );
    if include_cover {
        let _ = writeln!(
            body,
            r#"    <li><a epub:type="cover" href="cover.xhtml">{}</a></li>"#,
            xml_escape_text(cover_label)
        );
    }
    let _ = writeln!(
        body,
        r#"    <li><a epub:type="toc" href="nav.xhtml">{}</a></li>"#,
        xml_escape_text(toc_label)
    );
    if let Some(first) = toc.iter().find(|n| !n.href.is_empty()) {
        let _ = writeln!(
            body,
            r#"    <li><a epub:type="bodymatter" href="{}">{}</a></li>"#,
            xml_escape_attr(&first.href),
            xml_escape_text(bodymatter_label)
        );
    }
    body.push_str("  </ol>\n</nav>\n");
    wrap_xhtml_document(&format!("{book_title} — {toc_label}"), lang, "styles/book.css", &body)
        .into_bytes()
}

fn write_nav_list(b: &mut String, nodes: &[TocNode], indent: &str) {
    if nodes.is_empty() {
        return;
    }
    let _ = writeln!(b, "{indent}<ol>");
    for n in nodes {
        let _ = writeln!(
            b,
            "{indent}  <li>\n{indent}    <a href=\"{}\">{}</a>",
            xml_escape_attr(&n.href),
            xml_escape_text(&n.title)
        );
        if !n.children.is_empty() {
            write_nav_list(b, &n.children, &format!("{indent}    "));
        }
        let _ = writeln!(b, "{indent}  </li>");
    }
    let _ = writeln!(b, "{indent}</ol>");
}

fn render_toc_ncx(book_id: &str, book_title: &str, toc: &[TocNode]) -> Vec<u8> {
    let mut b = String::new();
    b.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    b.push_str("<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n");
    b.push_str("  <head>\n");
    let _ = writeln!(
        b,
        r#"    <meta name="dtb:uid" content="{}"/>"#,
        xml_escape_attr(book_id)
    );
    let _ = writeln!(
        b,
        r#"    <meta name="dtb:depth" content="{}"/>"#,
        max_toc_depth(toc).max(1)
    );
    b.push_str("    <meta name=\"dtb:totalPageCount\" content=\"0\"/>\n");
    b.push_str("    <meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n");
    b.push_str("  </head>\n");
    let _ = writeln!(
        b,
        "  <docTitle><text>{}</text></docTitle>",
        xml_escape_text(book_title)
    );
    b.push_str("  <navMap>\n");

    let mut play_order = 0usize;
    fn write_points(b: &mut String, nodes: &[TocNode], indent: &str, play_order: &mut usize) {
        for n in nodes {
            if n.href.is_empty() {
                continue;
            }
            *play_order += 1;
            let _ = writeln!(
                b,
                r#"{indent}<navPoint id="navpoint-{play_order}" playOrder="{play_order}">"#
            );
            let _ = writeln!(
                b,
                "{indent}  <navLabel><text>{}</text></navLabel>",
                xml_escape_text(&n.title)
            );
            let _ = writeln!(
                b,
                r#"{indent}  <content src="{}"/>"#,
                xml_escape_attr(&n.href)
            );
            if !n.children.is_empty() {
                write_points(b, &n.children, &format!("{indent}  "), play_order);
            }
            let _ = writeln!(b, "{indent}</navPoint>");
        }
    }
    write_points(&mut b, toc, "    ", &mut play_order);
    b.push_str("  </navMap>\n</ncx>\n");
    b.into_bytes()
}

fn max_toc_depth(nodes: &[TocNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + max_toc_depth(&n.children))
        .max()
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn render_content_opf(
    book_id: &str,
    title: &str,
    creator: &str,
    lang: &str,
    modified_iso: &str,
    include_cover: bool,
    cover_image_manifest_id: &str,
    spine_items: &[ManifestItem],
    media_manifest: &[ManifestItem],
) -> Vec<u8> {
    let mut b = String::new();
    b.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        b,
        r#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid" xml:lang="{}">"#,
        xml_escape_attr(lang)
    );
    b.push_str("  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    let _ = writeln!(
        b,
        r#"    <dc:identifier id="bookid">{}</dc:identifier>"#,
        xml_escape_text(book_id)
    );
    let _ = writeln!(b, "    <dc:title>{}</dc:title>", xml_escape_text(title));
    let _ = writeln!(
        b,
        "    <dc:creator>{}</dc:creator>",
        xml_escape_text(creator)
    );
    let _ = writeln!(
        b,
        "    <dc:language>{}</dc:language>",
        xml_escape_text(lang)
    );
    let _ = writeln!(
        b,
        r#"    <meta property="dcterms:modified">{modified_iso}</meta>"#
    );
    if include_cover && !cover_image_manifest_id.is_empty() {
        let _ = writeln!(
            b,
            r#"    <meta name="cover" content="{}"/>"#,
            xml_escape_attr(cover_image_manifest_id)
        );
    }
    b.push_str("  </metadata>\n  <manifest>\n");
    b.push_str(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n",
    );
    b.push_str(
        "    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n",
    );
    b.push_str("    <item id=\"css\" href=\"styles/book.css\" media-type=\"text/css\"/>\n");
    if include_cover {
        b.push_str(
            "    <item id=\"cover\" href=\"cover.xhtml\" media-type=\"application/xhtml+xml\"/>\n",
        );
    }
    for item in spine_items.iter().chain(media_manifest.iter()) {
        if !item.properties.is_empty() {
            let _ = writeln!(
                b,
                r#"    <item id="{}" href="{}" media-type="{}" properties="{}"/>"#,
                xml_escape_attr(&item.id),
                xml_escape_attr(&item.href),
                xml_escape_attr(&item.media_type),
                xml_escape_attr(&item.properties)
            );
        } else {
            let _ = writeln!(
                b,
                r#"    <item id="{}" href="{}" media-type="{}"/>"#,
                xml_escape_attr(&item.id),
                xml_escape_attr(&item.href),
                xml_escape_attr(&item.media_type)
            );
        }
    }
    b.push_str("  </manifest>\n  <spine toc=\"ncx\">\n");
    if include_cover {
        b.push_str("    <itemref idref=\"cover\"/>\n");
    }
    b.push_str("    <itemref idref=\"nav\"/>\n");
    for item in spine_items {
        let _ = writeln!(
            b,
            r#"    <itemref idref="{}"/>"#,
            xml_escape_attr(&item.id)
        );
    }
    b.push_str("  </spine>\n</package>\n");
    b.into_bytes()
}

fn ext_for_epub_asset(filename: &str, media_type: &str) -> &'static str {
    let ext = posix_path_ext(filename).to_ascii_lowercase();
    match ext.as_str() {
        ".png" => return ".png",
        ".jpg" => return ".jpg",
        ".jpeg" => return ".jpeg",
        ".gif" => return ".gif",
        ".svg" => return ".svg",
        ".webp" => return ".webp",
        _ => {}
    }
    match media_type.trim().to_ascii_lowercase().as_str() {
        "image/png" | "image/webp" => ".png",
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/gif" => ".gif",
        "image/svg+xml" => ".svg",
        _ => ".png",
    }
}

fn prepare_epub_asset(
    zip_path: &str,
    media_type: &str,
    data: Vec<u8>,
    used: &mut HashSet<String>,
) -> (String, String, Vec<u8>) {
    let mut clean = clean_posix_path(zip_path.trim_start_matches('/'));
    if clean.is_empty() || clean == "." || clean.starts_with("..") || !clean.starts_with("assets/")
    {
        let base = posix_path_base(&clean);
        clean = if base.is_empty() || base == "." {
            "assets/asset".to_string()
        } else {
            format!("assets/{base}")
        };
    }
    let ext = posix_path_ext(&clean).to_ascii_lowercase();
    let mut mt = media_type.trim().to_ascii_lowercase();
    if mt.is_empty() {
        mt = media_type_from_ext(&ext).to_string();
    }
    #[cfg(feature = "webp-transcode")]
    if (ext == ".webp" || mt == "image/webp")
        && let Ok(raster) = kdoc_transfer::imgfp::raster::transcode_webp_to_png(&data)
    {
        let stem = clean.strip_suffix(&ext).unwrap_or(&clean);
        let next = format!("{stem}.png");
        return (
            unique_asset_href(&next, used),
            "image/png".to_string(),
            raster.png_bytes,
        );
    }
    (unique_asset_href(&clean, used), mt, data)
}

fn unique_asset_href(candidate: &str, used: &mut HashSet<String>) -> String {
    if used.insert(candidate.to_string()) {
        return candidate.to_string();
    }
    let (dir, base_name) = match candidate.rsplit_once('/') {
        Some((d, b)) => (d, b),
        None => ("", candidate),
    };
    let ext = posix_path_ext(base_name);
    let stem = base_name.strip_suffix(ext).unwrap_or(base_name);
    let mut i = 2usize;
    loop {
        let leaf = format!("{stem}-{i}{ext}");
        let next = if dir.is_empty() {
            leaf
        } else {
            format!("{dir}/{leaf}")
        };
        if used.insert(next.clone()) {
            return next;
        }
        i += 1;
    }
}

fn clean_posix_path(raw: &str) -> String {
    let normalized = raw.replace('\\', "/");
    let mut segs: Vec<&str> = Vec::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if !segs.is_empty() && segs.last() != Some(&"..") {
                    segs.pop();
                } else {
                    segs.push("..");
                }
            }
            other => segs.push(other),
        }
    }
    segs.join("/")
}

fn media_type_from_ext(ext: &str) -> &'static str {
    match ext {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".svg" => "image/svg+xml",
        ".webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

fn normalize_lang(locale: &str) -> String {
    let trimmed = locale.trim();
    if trimmed.is_empty() {
        "en".to_string()
    } else {
        trimmed.to_string()
    }
}

fn build_book_identifier(bundle: &ExportBundle) -> String {
    let mode_str = match bundle.content_mode {
        ContentMode::Approved => "approved",
        ContentMode::LatestDraft => "latest_draft",
    };
    let mut key = format!("{}|{}|{}", bundle.space_id, bundle.locale, mode_str);
    for doc in &bundle.ordered_docs {
        key.push('|');
        key.push_str(&doc.document_id);
    }
    // `sha256_prefix_hex` takes byte length -> 8 bytes == 16 lowercase hex chars.
    let hex16 = sha256_prefix_hex(&key, 8);
    let space_part = if bundle.space_id.is_empty() {
        "book"
    } else {
        bundle.space_id.as_str()
    };
    format!("urn:docfabric:space:{space_part}:{hex16}")
}

fn write_stored_entry<W: Write + Seek>(
    zw: &mut ZipWriter<W>,
    name: &str,
    data: &[u8],
) -> Result<(), EpubError> {
    let opts = deterministic_zip_options().compression_method(CompressionMethod::Stored);
    zw.start_file(name, opts)?;
    zw.write_all(data)?;
    Ok(())
}

fn write_deflated_entry<W: Write + Seek>(
    zw: &mut ZipWriter<W>,
    name: &str,
    data: &[u8],
) -> Result<(), EpubError> {
    let clean = clean_posix_path(name.trim_start_matches('/'));
    if clean.is_empty() || clean == "." || clean.starts_with("..") {
        return Err(EpubError::UnsafeZipPath(name.to_string()));
    }
    zw.start_file(clean, deterministic_zip_options())?;
    zw.write_all(data)?;
    Ok(())
}
