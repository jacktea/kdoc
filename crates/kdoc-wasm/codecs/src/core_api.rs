//! Pure-Rust JSON/bytes facade powering `kdoc-codecs-wasm` (fully unit-testable
//! on native targets without a JS runtime).

use std::collections::{BTreeMap, HashMap, HashSet};

use kdoc_core::permissions::{BlockPermissionConfig, ValidatePermissionOptions};
use kdoc_docx::parse::{ParseOptions as DocxParseOptions, parse_docx};
use kdoc_docx::roundtrip::{
    AnalyzeOptions, ApplyDecision, ApplyOptions, ExportMode, ExportRequest, ExportScopeFilter,
    ExportSnapshot, ImportReport, ScopeType, SectionMeta, SourceScope, analyze_roundtrip,
    build_and_validate_next_document, export_roundtrip,
};
use kdoc_docx::space::export_single_document as export_docx_single_doc;
use kdoc_docx::writer::RenderOptions as DocxRenderOptions;
use kdoc_epub::{Options as EpubExportOptions, export_single_document as export_epub_single_doc};
use kdoc_importers::confluence;
use kdoc_importers::notion;
use kdoc_importers::openapi;
use kdoc_pkg::{
    AssetEntry, DocumentBundle, DocumentMetadata, Manifest, PackageContentMode, PackageInput,
    PackageKind, PackageScope, SpaceSnapshot, Variant, WriterConfig, open_archive_bytes,
    write_package_bytes,
};
use kdoc_reqif::mapping::{MapOptions, map_document_with_options, omg_standard_profile};
use kdoc_reqif::package_zip::{ReadPackageOptions, read_package as read_reqif_package};
use kdoc_transfer::{
    DocumentContent, ExportAsset, ExportDrawing, ImageRasterizer, MemoryResolver,
    build_single_document_bundle, sha256_hex, sniff_import_image_media_type,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::b64;
use crate::rasterizer::{
    CachedHostRasterizer, PreRasterizedEntry, RasterTask, RasterTaskKind, looks_like_svg,
    make_raster_task,
};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetInput {
    pub asset_id: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub data_base64: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawingInput {
    pub drawing_id: String,
    pub version: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub width_px: i32,
    #[serde(default)]
    pub height_px: i32,
    #[serde(default)]
    pub svg_base64: String,
    #[serde(default)]
    pub png_base64: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentPayload {
    pub document_id: String,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub revision: Option<i64>,
    pub body: Value,
    #[serde(default)]
    pub assets: Vec<AssetInput>,
    #[serde(default)]
    pub drawings: Vec<DrawingInput>,
}

fn build_memory_resolver(
    assets: &[AssetInput],
    drawings: &[DrawingInput],
) -> Result<MemoryResolver, String> {
    let mut resolver = MemoryResolver::default();
    for a in assets {
        let data = b64::decode(&a.data_base64)?;
        let media_type = if a.media_type.is_empty() {
            sniff_import_image_media_type(&data, &a.filename)
                .unwrap_or("application/octet-stream")
                .to_string()
        } else {
            a.media_type.clone()
        };
        resolver.assets.insert(
            a.asset_id.clone(),
            ExportAsset {
                asset_id: a.asset_id.clone(),
                filename: if a.filename.is_empty() {
                    a.asset_id.clone()
                } else {
                    a.filename.clone()
                },
                media_type,
                byte_size: data.len() as i64,
                data,
                ..Default::default()
            },
        );
    }
    for d in drawings {
        let svg_data = b64::decode(&d.svg_base64)?;
        let png_data = b64::decode(&d.png_base64)?;
        resolver.drawings.insert(
            (d.drawing_id.clone(), d.version),
            ExportDrawing {
                drawing_id: d.drawing_id.clone(),
                version: d.version,
                title: d.title.clone(),
                width_px: d.width_px,
                height_px: d.height_px,
                svg_data,
                png_data,
                schema_data: Vec::new(),
                zip_svg_path: String::new(),
                metadata_only: false,
            },
        );
    }
    Ok(resolver)
}

fn doc_content_from_payload(p: &DocumentPayload) -> DocumentContent {
    DocumentContent {
        document_id: p.document_id.clone(),
        locale: if p.locale.is_empty() {
            "zh-CN".to_string()
        } else {
            p.locale.clone()
        },
        title: p.title.clone(),
        slug: if p.slug.is_empty() {
            p.document_id.clone()
        } else {
            p.slug.clone()
        },
        revision: p.revision,
        body: p.body.clone(),
    }
}

fn rasterizer_from_slice(entries: &[PreRasterizedEntry]) -> Result<Option<CachedHostRasterizer>, String> {
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(CachedHostRasterizer::from_entries(entries)?))
}

fn dedup_push_task(tasks: &mut Vec<RasterTask>, seen: &mut HashSet<String>, task: RasterTask) {
    let key = format!("{}:{:?}", task.sha256, task.kind);
    if seen.insert(key) {
        tasks.push(task);
    }
}

// ---------------------------------------------------------------------------
// .dfpkg pack & inspect
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DfpkgPackInput {
    #[serde(default)]
    pub format_version: u32,
    #[serde(default)]
    pub kind: Option<PackageKind>,
    #[serde(default)]
    pub scope: Option<PackageScope>,
    #[serde(default)]
    pub content_mode: Option<PackageContentMode>,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub space: Option<SpaceSnapshot>,
    #[serde(default)]
    pub documents: Vec<DfpkgDocInput>,
    #[serde(default)]
    pub assets: Vec<AssetInput>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DfpkgDocInput {
    pub document: DocumentMetadata,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DfpkgInspectResult {
    pub manifest: Manifest,
    pub space: Option<SpaceSnapshot>,
    pub document_count: usize,
    pub documents: Vec<DocumentBundle>,
    pub assets: Vec<AssetEntry>,
    pub blob_count: usize,
    pub blobs_base64: BTreeMap<String, String>,
}

pub fn pack_dfpkg_inner(input_json: &str) -> Result<Vec<u8>, String> {
    let req: DfpkgPackInput = serde_json::from_str(input_json).map_err(|e| e.to_string())?;
    let mut cfg = WriterConfig::new(
        req.kind.unwrap_or(PackageKind::Document),
        req.scope.unwrap_or(PackageScope::Document),
        req.content_mode.unwrap_or(PackageContentMode::WorkingCopy),
    );
    if !req.exported_at.is_empty() {
        cfg.exported_at = req.exported_at;
    }

    let mut blobs = BTreeMap::new();
    let mut asset_entries = Vec::with_capacity(req.assets.len());
    for a in req.assets {
        let bytes = b64::decode(&a.data_base64)?;
        let sha = sha256_hex(&bytes);
        let size = bytes.len() as u64;
        let media_type = if a.media_type.is_empty() {
            sniff_import_image_media_type(&bytes, &a.filename)
                .unwrap_or("application/octet-stream")
                .to_string()
        } else {
            a.media_type
        };
        let name = if a.filename.is_empty() {
            a.asset_id.clone()
        } else {
            a.filename
        };
        asset_entries.push(AssetEntry {
            original_id: a.asset_id,
            name,
            media_type,
            byte_size: size,
            sha256: sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{sha}"),
        });
        blobs.insert(sha, bytes);
    }

    let documents = req
        .documents
        .into_iter()
        .map(|d| DocumentBundle {
            document: d.document,
            variants: d.variants,
        })
        .collect();

    let mut pkg_input = PackageInput {
        config: cfg,
        space: req.space,
        documents,
        assets: asset_entries,
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    };
    let (bytes, _manifest) = write_package_bytes(&mut pkg_input).map_err(|e| e.to_string())?;
    Ok(bytes)
}

pub fn inspect_dfpkg_inner(dfpkg_bytes: &[u8]) -> Result<DfpkgInspectResult, String> {
    let mut arch = open_archive_bytes(dfpkg_bytes.to_vec(), None).map_err(|e| e.to_string())?;
    let mut blobs_base64 = BTreeMap::new();
    let shas: Vec<String> = arch.assets.iter().map(|a| a.sha256.clone()).collect();
    for sha in shas {
        if let Ok(bytes) = arch.read_blob_bytes(&sha) {
            blobs_base64.insert(sha, b64::encode(&bytes));
        }
    }
    Ok(DfpkgInspectResult {
        manifest: arch.manifest,
        space: arch.space,
        document_count: arch.documents.len(),
        documents: arch.documents,
        assets: arch.assets,
        blob_count: blobs_base64.len(),
        blobs_base64,
    })
}

// ---------------------------------------------------------------------------
// DOCX export / parse + media task collection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaTaskPayload {
    #[serde(default)]
    pub assets: Vec<AssetInput>,
    #[serde(default)]
    pub drawings: Vec<DrawingInput>,
}

pub fn collect_payload_raster_tasks_inner(payload_json: &str) -> Result<Vec<RasterTask>, String> {
    let p: MediaTaskPayload = serde_json::from_str(payload_json).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    let mut seen = HashSet::new();
    for a in &p.assets {
        let data = b64::decode(&a.data_base64)?;
        if data.is_empty() {
            continue;
        }
        let mt = if a.media_type.is_empty() {
            sniff_import_image_media_type(&data, &a.filename).unwrap_or("application/octet-stream")
        } else {
            &a.media_type
        };
        if looks_like_svg(mt, &data) {
            dedup_push_task(&mut tasks, &mut seen, make_raster_task(&data, "image/svg+xml", RasterTaskKind::SvgToPng));
            dedup_push_task(&mut tasks, &mut seen, make_raster_task(&data, "image/svg+xml", RasterTaskKind::SvgToRgba));
        } else {
            dedup_push_task(&mut tasks, &mut seen, make_raster_task(&data, mt, RasterTaskKind::DecodeRgba));
        }
    }
    for d in &p.drawings {
        let svg = b64::decode(&d.svg_base64)?;
        if !svg.is_empty() {
            dedup_push_task(&mut tasks, &mut seen, make_raster_task(&svg, "image/svg+xml", RasterTaskKind::SvgToPng));
            dedup_push_task(&mut tasks, &mut seen, make_raster_task(&svg, "image/svg+xml", RasterTaskKind::SvgToRgba));
        }
    }
    Ok(tasks)
}

pub fn export_docx_inner(
    payload_json: &str,
    raster_entries_json: Option<&str>,
) -> Result<Vec<u8>, String> {
    let p: DocumentPayload = serde_json::from_str(payload_json).map_err(|e| e.to_string())?;
    let doc = doc_content_from_payload(&p);
    let resolver = build_memory_resolver(&p.assets, &p.drawings)?;
    let raster_entries: Vec<PreRasterizedEntry> = match raster_entries_json {
        Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    let rasterizer = rasterizer_from_slice(&raster_entries)?;
    let svg_ref = rasterizer.as_ref().map(|r| r as &dyn ImageRasterizer);
    let mut bundle = build_single_document_bundle(&doc, &resolver).map_err(|e| e.to_string())?;
    let res = export_docx_single_doc(
        &mut bundle,
        &DocxRenderOptions {
            svg_rasterizer: svg_ref,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(res.data)
}

pub fn collect_docx_media_tasks_inner(docx_bytes: &[u8]) -> Result<Vec<RasterTask>, String> {
    let parsed = parse_docx(docx_bytes, &DocxParseOptions::default()).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    let mut seen = HashSet::new();
    for img in &parsed.images {
        let Some(bytes) = parsed.image_bytes.get(&img.placeholder_asset_id) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let mt = if img.media_type.is_empty() {
            sniff_import_image_media_type(bytes, &img.source_ref).unwrap_or("application/octet-stream")
        } else {
            &img.media_type
        };
        let kind = if looks_like_svg(mt, bytes) {
            RasterTaskKind::SvgToRgba
        } else {
            RasterTaskKind::DecodeRgba
        };
        dedup_push_task(&mut tasks, &mut seen, make_raster_task(bytes, mt, kind));
    }
    Ok(tasks)
}

pub fn parse_docx_inner(docx_bytes: &[u8]) -> Result<Value, String> {
    let parsed = parse_docx(docx_bytes, &DocxParseOptions::default()).map_err(|e| e.to_string())?;
    let image_bytes_base64: BTreeMap<String, String> = parsed
        .image_bytes
        .iter()
        .map(|(k, v)| (k.clone(), b64::encode(v)))
        .collect();
    Ok(json!({
        "suggestedTitle": parsed.suggested_title,
        "body": parsed.body,
        "images": parsed.images,
        "imageBytesBase64": image_bytes_base64,
        "warnings": parsed.warnings,
        "sourceSha256": parsed.source_sha256,
        "byteSize": parsed.byte_size,
    }))
}

// ---------------------------------------------------------------------------
// Word Round-Trip & <kdoc-diff> direct bridge
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundTripExportInput {
    pub export_id: String,
    #[serde(default)]
    pub mode: ExportMode,
    #[serde(default)]
    pub scope_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub base_revision: i32,
    #[serde(default)]
    pub created_at: String,
    pub document: Value,
    #[serde(default)]
    pub section_meta: HashMap<String, SectionMeta>,
    #[serde(default)]
    pub source_scopes: HashMap<String, SourceScope>,
    #[serde(default)]
    pub scope_filter: Option<ExportScopeFilter>,
    #[serde(default)]
    pub assets: Vec<AssetInput>,
    #[serde(default)]
    pub drawings: Vec<DrawingInput>,
}

pub fn export_docx_roundtrip_inner(
    req_json: &str,
    raster_entries_json: Option<&str>,
) -> Result<(Vec<u8>, ExportSnapshot, String), String> {
    let req: RoundTripExportInput = serde_json::from_str(req_json).map_err(|e| e.to_string())?;
    let resolver = build_memory_resolver(&req.assets, &req.drawings)?;
    let raster_entries: Vec<PreRasterizedEntry> = match raster_entries_json {
        Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    let rasterizer = rasterizer_from_slice(&raster_entries)?;
    let svg_ref = rasterizer.as_ref().map(|r| r as &dyn ImageRasterizer);
    let out = export_roundtrip(&ExportRequest {
        export_id: req.export_id,
        mode: req.mode,
        scope_type: ScopeType::Specification,
        is_composite: req.source_scopes.len() > 1,
        scope_id: req.scope_id,
        title: req.title,
        locale: if req.locale.is_empty() {
            "zh-CN".to_string()
        } else {
            req.locale
        },
        base_revision: req.base_revision,
        cut_tx_seq: 0,
        created_at: req.created_at,
        created_by: String::new(),
        document: req.document,
        section_meta: req.section_meta,
        source_scopes: req.source_scopes,
        compose_source_map: None,
        scope_filter: req.scope_filter,
        resolver: &resolver,
        embed_core_fallback: None,
        readonly_marker: String::new(),
        mark_heading_numbers: None,
        include_block_bookmarks: None,
        svg_rasterizer: svg_ref,
    })
    .map_err(|e| e.to_string())?;
    Ok((out.docx_bytes, out.snapshot, out.filename))
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundTripAnalyzeInput {
    #[serde(default)]
    pub snapshot: Option<ExportSnapshot>,
    #[serde(default)]
    pub scope_id: String,
    #[serde(default)]
    pub base_revision: Option<i32>,
    #[serde(default)]
    pub current_document: Option<Value>,
    #[serde(default)]
    pub current_revision: i32,
    #[serde(default)]
    pub current_section_meta: HashMap<String, SectionMeta>,
    #[serde(default)]
    pub existing_comment_hashes: HashSet<String>,
    #[serde(default)]
    pub live_policy: Option<BlockPermissionConfig>,
    #[serde(default)]
    pub pre_rasterized: Vec<PreRasterizedEntry>,
}

fn build_kdoc_diff_payload(
    report: &ImportReport,
    snapshot: Option<&ExportSnapshot>,
    current_doc: Option<&Value>,
    imported_fallback_body: &Value,
) -> Value {
    let base_blocks = snapshot
        .and_then(|s| s.base_document.as_ref())
        .and_then(|d| d.get("content"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let left_blocks = current_doc
        .and_then(|d| d.get("content"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| base_blocks.clone());

    let mut right_blocks = Vec::new();
    for item in &report.items {
        if let Some(ref sec) = item.imported_section {
            right_blocks.push(sec.clone());
        }
    }
    if right_blocks.is_empty()
        && let Some(arr) = imported_fallback_body.get("content").and_then(Value::as_array)
    {
        right_blocks = arr.clone();
    }

    let readonly_block_ids: Vec<String> = report
        .items
        .iter()
        .filter(|it| !it.permission_violations.is_empty())
        .filter(|it| !it.base_section_id.is_empty())
        .map(|it| it.base_section_id.clone())
        .collect();

    json!({
        "base": { "label": "Base", "blocks": base_blocks },
        "left": { "label": "Current", "blocks": left_blocks },
        "right": { "label": "Imported DOCX", "blocks": right_blocks },
        "readonlyBlockIds": readonly_block_ids,
    })
}

pub fn analyze_docx_roundtrip_inner(docx_bytes: &[u8], opts_json: &str) -> Result<Value, String> {
    let opts: RoundTripAnalyzeInput = serde_json::from_str(opts_json).map_err(|e| e.to_string())?;
    let rasterizer = rasterizer_from_slice(&opts.pre_rasterized)?;
    let svg_ref = rasterizer.as_ref().map(|r| r as &dyn ImageRasterizer);
    let report = analyze_roundtrip(
        docx_bytes,
        &AnalyzeOptions {
            snapshot: opts.snapshot.as_ref(),
            scope_id: opts.scope_id,
            base_revision: opts.base_revision,
            current_document: opts.current_document.as_ref(),
            current_revision: opts.current_revision,
            current_section_meta: opts.current_section_meta,
            extract_section_key: None,
            existing_comment_hashes: opts.existing_comment_hashes,
            live_policy: opts.live_policy.as_ref(),
            permission_options: ValidatePermissionOptions::default(),
            is_source_writable: None,
            svg_rasterizer: svg_ref,
        },
    )
    .map_err(|e| e.to_string())?;

    let fallback_parsed = parse_docx(docx_bytes, &DocxParseOptions::default())
        .map(|p| p.body)
        .unwrap_or(Value::Object(Map::new()));
    let kdoc_diff = build_kdoc_diff_payload(
        &report,
        opts.snapshot.as_ref(),
        opts.current_document.as_ref(),
        &fallback_parsed,
    );
    Ok(json!({
        "report": report,
        "kdocDiff": kdoc_diff,
    }))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoundTripApplyInput {
    pub report: ImportReport,
    #[serde(default)]
    pub snapshot: Option<ExportSnapshot>,
    pub current_document: Value,
    pub decisions: Vec<ApplyDecision>,
    #[serde(default)]
    pub live_policy: BlockPermissionConfig,
}

pub fn apply_docx_roundtrip_decisions_inner(input_json: &str) -> Result<Value, String> {
    let req: RoundTripApplyInput = serde_json::from_str(input_json).map_err(|e| e.to_string())?;
    let res = build_and_validate_next_document(
        &req.report,
        &req.current_document,
        &req.decisions,
        &ApplyOptions {
            snapshot: req.snapshot.as_ref(),
            live_policy: &req.live_policy,
            permission_options: ValidatePermissionOptions::default(),
        },
    )
    .map_err(|e| e.to_string())?;
    serde_json::to_value(res).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// EPUB export
// ---------------------------------------------------------------------------

pub fn export_epub_inner(payload_json: &str) -> Result<Vec<u8>, String> {
    let p: DocumentPayload = serde_json::from_str(payload_json).map_err(|e| e.to_string())?;
    let doc = doc_content_from_payload(&p);
    let resolver = build_memory_resolver(&p.assets, &p.drawings)?;
    let res = export_epub_single_doc(
        &doc,
        &resolver,
        EpubExportOptions {
            book_title: p.title,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(res.data)
}

// ---------------------------------------------------------------------------
// ReqIF / ReqIFZ import
// ---------------------------------------------------------------------------

pub fn collect_reqif_media_tasks_inner(reqif_bytes: &[u8]) -> Result<Vec<RasterTask>, String> {
    let pkg = read_reqif_package(reqif_bytes, ReadPackageOptions::default()).map_err(|e| e.to_string())?;
    let mut tasks = Vec::new();
    let mut seen = HashSet::new();
    for (name, data) in &pkg.files {
        if data.is_empty() {
            continue;
        }
        let mt = sniff_import_image_media_type(data, name).unwrap_or("application/octet-stream");
        let kind = if looks_like_svg(mt, data) {
            RasterTaskKind::SvgToRgba
        } else {
            RasterTaskKind::DecodeRgba
        };
        dedup_push_task(&mut tasks, &mut seen, make_raster_task(data, mt, kind));
    }
    Ok(tasks)
}

pub fn import_reqif_inner(
    reqif_bytes: &[u8],
    raster_entries_json: Option<&str>,
) -> Result<Value, String> {
    let pkg = read_reqif_package(reqif_bytes, ReadPackageOptions::default()).map_err(|e| e.to_string())?;
    let raster_entries: Vec<PreRasterizedEntry> = match raster_entries_json {
        Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
        _ => Vec::new(),
    };
    let rasterizer = rasterizer_from_slice(&raster_entries)?;
    let svg_ref = rasterizer.as_ref().map(|r| r as &dyn ImageRasterizer);
    let profile = omg_standard_profile();
    let mapped = map_document_with_options(
        &pkg.document,
        &profile,
        MapOptions {
            package_files: Some(&pkg.files),
            rasterizer: svg_ref,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let objects: Vec<Value> = mapped
        .objects
        .iter()
        .map(|o| {
            json!({
                "id": o.id,
                "typeId": o.type_id,
                "typeName": o.type_name,
                "roleKind": o.role_kind,
                "title": o.title,
                "foreignKey": o.foreign_key,
                "body": o.body_kdoc,
                "attributes": o.attributes,
            })
        })
        .collect();
    let specifications: Vec<Value> = mapped
        .specifications
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "longName": s.long_name,
                "typeId": s.type_id,
                "childrenCount": s.children.len(),
            })
        })
        .collect();
    Ok(json!({
        "preset": format!("{:?}", mapped.preset),
        "reqifName": pkg.reqif_name,
        "specifications": specifications,
        "objects": objects,
        "relationCount": mapped.relations.len(),
        "assetFingerprints": mapped.asset_fingerprints,
        "warnings": mapped.warnings,
    }))
}

// ---------------------------------------------------------------------------
// Confluence, Notion, and OpenAPI importers
// ---------------------------------------------------------------------------

pub fn import_confluence_inner(xhtml_bytes: &[u8], file_name: &str) -> Result<Value, String> {
    let parsed = confluence::parse(
        xhtml_bytes,
        &confluence::ParseOptions {
            file_name: file_name.to_string(),
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "suggestedTitle": parsed.suggested_title,
        "explicitTitle": parsed.explicit_title,
        "body": parsed.body,
        "images": parsed.images,
        "warnings": parsed.warnings,
        "sourceSha256": parsed.source_sha256,
        "byteSize": parsed.byte_size,
    }))
}

pub fn import_notion_markdown_inner(md_bytes: &[u8], file_name: &str) -> Result<Value, String> {
    let parsed = notion::parse_markdown(
        md_bytes,
        &notion::ParseOptions {
            file_name: file_name.to_string(),
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "suggestedTitle": parsed.suggested_title,
        "explicitTitle": parsed.explicit_title,
        "notionPageId": parsed.notion_page_id,
        "properties": parsed.properties,
        "body": parsed.body,
        "images": parsed.images,
        "warnings": parsed.warnings,
        "sourceSha256": parsed.source_sha256,
        "byteSize": parsed.byte_size,
    }))
}

pub fn import_notion_archive_inner(zip_bytes: &[u8]) -> Result<Value, String> {
    let parsed = notion::parse_archive(zip_bytes, &notion::ArchiveParseOptions::default())
        .map_err(|e| e.to_string())?;
    let docs: Vec<Value> = parsed
        .documents
        .iter()
        .map(|d| {
            json!({
                "entryPath": d.entry_path,
                "suggestedTitle": d.parsed.suggested_title,
                "body": d.parsed.body,
                "warnings": d.parsed.warnings,
            })
        })
        .collect();
    Ok(json!({
        "documents": docs,
        "warnings": parsed.warnings,
    }))
}

pub fn import_openapi_inner(spec_bytes: &[u8], api_definition_id: &str) -> Result<Value, String> {
    let spec = openapi::parse(spec_bytes, &openapi::ParseOptions::default())
        .map_err(|e| e.to_string())?;
    let body = openapi::generate_kdoc(
        &spec,
        &openapi::GenerateOptions {
            api_definition_id: api_definition_id.to_string(),
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "title": spec.title,
        "version": spec.version,
        "operationCount": spec.operations.len(),
        "body": body,
    }))
}
