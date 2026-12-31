//! Deterministic single-document & Space Markdown ZIP archive exporter
//! mirroring `transfer/markdown/zip.go`.

use std::io::{Cursor, Seek, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use kdoc_transfer::{ExportAsset, ExportBundle, sanitize_filename};

use crate::render::RenderOptions;
use crate::render_bundle::render_document;
use crate::types::MarkdownError;

/// Serialized bytes and delivery metadata for a Markdown export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub data: Vec<u8>,
    pub media_type: String,
    pub filename: String,
    pub is_zip: bool,
}

/// Optional progress callback wrapper for Space ZIP exports.
#[derive(Default)]
pub struct SpaceZipOptions<'a> {
    pub render: RenderOptions,
    pub on_progress: Option<&'a mut dyn FnMut(usize, usize)>,
}

fn deterministic_zip_options() -> SimpleFileOptions {
    let dt = DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).expect("valid DOS datetime");
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(dt)
}

/// Serializes a single-document `ExportBundle`. Returns raw UTF-8 `.md` when
/// no assets or drawings are referenced; otherwise returns a deterministic `.zip`.
pub fn export_single_document(
    bundle: &mut ExportBundle,
    opts: &RenderOptions,
) -> Result<ExportResult, MarkdownError> {
    if bundle.ordered_docs.is_empty() {
        return Err(MarkdownError::EmptyScope);
    }
    let has_media = !bundle.ordered_docs[0].referenced_assets.is_empty()
        || !bundle.ordered_docs[0].referenced_drawings.is_empty();
    let doc_name = bundle.ordered_docs[0].sanitized_name.clone();
    let doc_path = bundle.ordered_docs[0].file_path(".md");
    let md = render_document(bundle, 0, opts);
    if !has_media {
        return Ok(ExportResult {
            data: md.into_bytes(),
            media_type: "text/markdown; charset=utf-8".to_string(),
            filename: format!("{doc_name}.md"),
            is_zip: false,
        });
    }

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        write_zip_file(&mut zw, &doc_path, md.as_bytes())?;
        for asset_id in &bundle.asset_order {
            if let Some(asset) = bundle.assets.get(asset_id) {
                write_zip_file(&mut zw, &asset.zip_path, &asset.data)?;
            }
        }
        for dr_key in &bundle.drawing_order {
            if let Some(dr) = bundle.drawings.get(dr_key)
                && !dr.svg_data.is_empty()
            {
                write_zip_file(&mut zw, &dr.zip_svg_path, &dr.svg_data)?;
            }
        }
        zw.finish()
            .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
    }
    Ok(ExportResult {
        data: buf.into_inner(),
        media_type: "application/zip".to_string(),
        filename: format!("{doc_name}.zip"),
        is_zip: true,
    })
}

/// Serializes an entire pruned Space/subtree `ExportBundle` into a deterministic
/// symmetric Markdown ZIP archive (with paired `.svg` + `.drawing.json`).
pub fn export_space_zip(
    bundle: &mut ExportBundle,
    opts: &mut SpaceZipOptions<'_>,
) -> Result<ExportResult, MarkdownError> {
    let mut buf = Cursor::new(Vec::new());
    let (media_type, filename) = export_space_zip_to_writer(&mut buf, bundle, opts)?;
    Ok(ExportResult {
        data: buf.into_inner(),
        media_type,
        filename,
        is_zip: true,
    })
}

/// Streams a deterministic Space/subtree Markdown ZIP archive into `dst`.
pub fn export_space_zip_to_writer<W: Write + Seek>(
    dst: W,
    bundle: &mut ExportBundle,
    opts: &mut SpaceZipOptions<'_>,
) -> Result<(String, String), MarkdownError> {
    if bundle.ordered_docs.is_empty() {
        return Err(MarkdownError::EmptyScope);
    }
    let mut space_render_opts = opts.render.clone();
    space_render_opts.include_drawing_metadata = true;

    let mut zw = ZipWriter::new(dst);
    let total_docs = bundle.ordered_docs.len();
    for idx in 0..total_docs {
        let doc_path = bundle.ordered_docs[idx].file_path(".md");
        let md = render_document(bundle, idx, &space_render_opts);
        write_zip_file(&mut zw, &doc_path, md.as_bytes())?;
        if let Some(cb) = opts.on_progress.as_deref_mut() {
            cb(idx + 1, total_docs);
        }
    }

    for asset_id in &bundle.asset_order {
        if let Some(asset) = bundle.assets.get(asset_id) {
            write_zip_asset(&mut zw, asset)?;
        }
    }
    for dr_key in &bundle.drawing_order {
        if let Some(dr) = bundle.drawings.get(dr_key) {
            if !dr.svg_data.is_empty() {
                write_zip_file(&mut zw, &dr.zip_svg_path, &dr.svg_data)?;
            }
            if !dr.schema_data.is_empty() {
                write_zip_file(&mut zw, &dr.zip_schema_path(), &dr.schema_data)?;
            }
        }
    }
    zw.finish()
        .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;

    let (base_name, _) = sanitize_filename(&bundle.space_name, "space-export");
    Ok((
        "application/zip".to_string(),
        format!("{base_name}-markdown.zip"),
    ))
}

fn sanitize_export_zip_path(name: &str) -> Result<&str, MarkdownError> {
    let clean = name.trim_start_matches('/');
    if clean.is_empty() || clean.contains("..") {
        return Err(MarkdownError::InvalidArchive(format!(
            "unsafe zip entry path {name:?}"
        )));
    }
    Ok(clean)
}

fn write_zip_asset<W: Write + Seek>(
    zw: &mut ZipWriter<W>,
    asset: &ExportAsset,
) -> Result<(), MarkdownError> {
    let clean = sanitize_export_zip_path(&asset.zip_path)?;
    if asset.data.is_empty()
        && let Some(opener) = &asset.open_stream
    {
        let mut reader = opener().map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
        zw.start_file(clean, deterministic_zip_options())
            .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
        std::io::copy(&mut reader, zw)
            .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
        return Ok(());
    }
    write_zip_file(zw, clean, &asset.data)
}

fn write_zip_file<W: Write + Seek>(
    zw: &mut ZipWriter<W>,
    name: &str,
    data: &[u8],
) -> Result<(), MarkdownError> {
    let clean = sanitize_export_zip_path(name)?;
    zw.start_file(clean, deterministic_zip_options())
        .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
    zw.write_all(data)
        .map_err(|e| MarkdownError::InvalidArchive(e.to_string()))?;
    Ok(())
}
