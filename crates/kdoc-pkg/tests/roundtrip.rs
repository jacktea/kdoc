#![recursion_limit = "256"]

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Cursor, Read, Seek, Write};
use std::path::PathBuf;

use kdoc_core::{Validator, Verdict};
use kdoc_pkg::{
    AssetEntry, BoardDocumentEntry, DEFAULT_MAX_FILE_BYTES, DocumentBundle, DocumentKind,
    DocumentMetadata, DrawingEntry, ErrorCode, FORMAT_VERSION_V1, FORMAT_VERSION_V2,
    FileDocumentEntry, ManifestSource, PackageContentMode, PackageInput, PackageKind, PackageScope,
    SnippetEntry, SnippetVariant, SpaceMetadata, SpaceNode, SpaceNodeKind, SpaceSnapshot,
    StreamWriter, TemplateMeta, Variant, WriterConfig, canonical_json_sha256, open_archive_bytes,
    open_archive_file, write_package_bytes,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

fn minimal_kdoc(id_prefix: &str, text: &str) -> Value {
    json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": format!("{id_prefix}_p1"),
                "content": [{ "type": "text", "text": text }]
            }
        ]
    })
}

fn rich_23_blocks_kdoc() -> Value {
    let doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "b_h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Title" }] },
            { "type": "paragraph", "id": "b_p1", "content": [
                { "type": "text", "text": "Bold", "marks": [{ "type": "bold" }] },
                { "type": "text", "text": "Italic", "marks": [{ "type": "italic" }] },
                { "type": "text", "text": "Under", "marks": [{ "type": "underline" }] },
                { "type": "text", "text": "Strike", "marks": [{ "type": "strike" }] },
                { "type": "text", "text": "Code", "marks": [{ "type": "code" }] },
                { "type": "text", "text": "Hi", "marks": [{ "type": "highlight" }] },
                { "type": "text", "text": "Col", "marks": [{ "type": "textStyle", "attrs": { "color": "#112233" } }] },
                { "type": "text", "text": "Ext", "marks": [{ "type": "link", "attrs": { "href": "https://example.com" } }] },
                { "type": "text", "text": "DocL", "marks": [{ "type": "documentLink", "attrs": { "occurrenceId": "occ_101", "documentId": "doc_2", "blockId": "d2_p1" } }] },
                { "type": "hardBreak" },
                { "type": "mention", "attrs": { "userId": "u_1" } },
                { "type": "inlineMath", "attrs": { "latex": "x^2" } }
            ]},
            { "type": "blockquote", "id": "b_bq", "content": [{ "type": "paragraph", "id": "b_bq_p", "content": [{ "type": "text", "text": "Q" }] }] },
            { "type": "codeBlock", "id": "b_cb", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() {}" }] },
            { "type": "divider", "id": "b_div" },
            { "type": "bulletList", "id": "b_bl", "content": [{ "type": "listItem", "id": "b_li", "content": [{ "type": "paragraph", "id": "b_li_p", "content": [{ "type": "text", "text": "B" }] }] }] },
            { "type": "orderedList", "id": "b_ol", "attrs": { "start": 1 }, "content": [{ "type": "listItem", "id": "b_oli", "content": [{ "type": "paragraph", "id": "b_oli_p", "content": [{ "type": "text", "text": "O" }] }] }] },
            { "type": "taskList", "id": "b_tl", "content": [{ "type": "taskItem", "id": "b_ti", "attrs": { "checked": true }, "content": [{ "type": "paragraph", "id": "b_ti_p", "content": [{ "type": "text", "text": "T" }] }] }] },
            { "type": "image", "id": "b_img", "attrs": { "assetId": "asset_img_1", "altText": "diagram" } },
            { "type": "attachment", "id": "b_att", "attrs": { "assetId": "asset_att_1" } },
            { "type": "table", "id": "b_tbl", "content": [{ "type": "tableRow", "id": "b_tr", "content": [{ "type": "tableHeader", "id": "b_th", "content": [{ "type": "paragraph", "id": "b_th_p", "content": [{ "type": "text", "text": "H" }] }] }, { "type": "tableCell", "id": "b_tc", "content": [{ "type": "paragraph", "id": "b_tc_p", "content": [{ "type": "text", "text": "C" }] }] }] }] },
            { "type": "callout", "id": "b_co", "attrs": { "kind": "info" }, "content": [{ "type": "paragraph", "id": "b_co_p", "content": [{ "type": "text", "text": "Note" }] }] },
            { "type": "steps", "id": "b_st", "content": [{ "type": "step", "id": "b_stp", "content": [{ "type": "paragraph", "id": "b_stp_p", "content": [{ "type": "text", "text": "Do" }] }] }] },
            { "type": "tabs", "id": "b_tabs", "content": [{ "type": "tab", "id": "b_tab", "attrs": { "label": "T1" }, "content": [{ "type": "paragraph", "id": "b_tab_p", "content": [{ "type": "text", "text": "In tab" }] }] }] },
            { "type": "details", "id": "b_det", "attrs": { "summary": "More" }, "content": [{ "type": "paragraph", "id": "b_det_p", "content": [{ "type": "text", "text": "Hidden" }] }] },
            { "type": "snippetRef", "id": "b_sr", "attrs": { "snippetId": "snip_1", "revision": 1 } },
            { "type": "documentRef", "id": "b_dr", "attrs": { "documentId": "doc_2", "blockId": "d2_p1" } },
            { "type": "apiRef", "id": "b_api", "attrs": { "apiDefinitionId": "api_1", "operationId": "listItems" } },
            { "type": "embed", "id": "b_emb", "attrs": { "provider": "youtube", "resourceId": "dQw4w9WgXcQ" } },
            { "type": "mathBlock", "id": "b_mb", "attrs": { "latex": "E=mc^2" } },
            { "type": "mermaidBlock", "id": "b_mm", "attrs": { "code": "graph TD; A-->B;" } },
            { "type": "drawingBlock", "id": "b_db", "attrs": { "drawingId": "drw_1", "version": 1 } },
            { "type": "columns", "id": "b_cols", "content": [
                { "type": "column", "id": "b_c1", "content": [{ "type": "paragraph", "id": "b_c1_p", "content": [{ "type": "text", "text": "L" }] }] },
                { "type": "column", "id": "b_c2", "content": [{ "type": "paragraph", "id": "b_c2_p", "content": [{ "type": "text", "text": "R" }] }] }
            ]}
        ]
    });
    let res = Validator::formal().validate(&doc);
    assert_eq!(res.verdict, Verdict::Valid, "rich kdoc invalid: {:?}", res.issues);
    doc
}

fn collect_coverage(node: &Value, blocks: &mut HashSet<String>, inlines: &mut HashSet<String>, marks: &mut HashSet<String>) {
    if let Some(arr) = node.as_array() {
        for x in arr {
            collect_coverage(x, blocks, inlines, marks);
        }
        return;
    }
    if let Some(obj) = node.as_object() {
        if let Some(t) = obj.get("type").and_then(Value::as_str) {
            if matches!(t, "text" | "hardBreak" | "mention" | "inlineMath") {
                inlines.insert(t.to_string());
            } else if !matches!(
                t,
                "document" | "listItem" | "taskItem" | "tableRow" | "tableHeader" | "tableCell" | "step" | "tab" | "column"
            ) {
                blocks.insert(t.to_string());
            }
        }
        if let Some(ms) = obj.get("marks").and_then(Value::as_array) {
            for m in ms {
                if let Some(mt) = m.get("type").and_then(Value::as_str) {
                    marks.insert(mt.to_string());
                }
            }
        }
        if let Some(c) = obj.get("content") {
            collect_coverage(c, blocks, inlines, marks);
        }
    }
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kdoc-pkg-rt-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    dir.join(name)
}

#[test]
fn space_roundtrip_all_23_blocks_4_inlines_9_marks_and_dedup() {
    let img_bytes = b"shared-image-bytes".to_vec();
    let img_sha = sha256_hex(&img_bytes);
    let att_bytes = b"attachment-payload".to_vec();
    let att_sha = sha256_hex(&att_bytes);
    let drw_schema = br#"{"schemaVersion":1,"elements":[],"edges":[]}"#.to_vec();
    let drw_schema_sha = sha256_hex(&drw_schema);
    let drw_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80"></svg>"#.to_vec();
    let drw_svg_sha = sha256_hex(&drw_svg);
    let drw_png = b"\x89PNG\r\n\x1a\nfake-png".to_vec();
    let drw_png_sha = sha256_hex(&drw_png);

    let mut blobs = BTreeMap::new();
    blobs.insert(img_sha.clone(), img_bytes.clone());
    blobs.insert(att_sha.clone(), att_bytes.clone());
    blobs.insert(drw_schema_sha.clone(), drw_schema.clone());
    blobs.insert(drw_svg_sha.clone(), drw_svg.clone());
    blobs.insert(drw_png_sha.clone(), drw_png.clone());

    let snippet_body = minimal_kdoc("sn1", "Reusable snippet");
    let rich_doc = rich_23_blocks_kdoc();
    let mut blocks = HashSet::new();
    let mut inlines = HashSet::new();
    let mut marks = HashSet::new();
    collect_coverage(&rich_doc, &mut blocks, &mut inlines, &mut marks);
    assert_eq!(blocks.len(), 23, "blocks: {blocks:?}");
    assert_eq!(inlines.len(), 4, "inlines: {inlines:?}");
    assert_eq!(marks.len(), 9, "marks: {marks:?}");

    let mut input = PackageInput {
        config: WriterConfig::new(PackageKind::Space, PackageScope::Full, PackageContentMode::WorkingCopy),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_1".to_string(),
                name: "Main Space".to_string(),
                slug: "main-space".to_string(),
                description: "Desc".to_string(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: Some("asset_cover_1".to_string()),
                owner_user_id: Some("u_1".to_string()),
                owner_team_id: Some("t_1".to_string()),
            },
            nodes: vec![
                SpaceNode {
                    original_id: "fld_1".to_string(),
                    kind: SpaceNodeKind::Folder,
                    document_kind: None,
                    parent_original_id: None,
                    position: 1,
                    name: Some("Folder 1".to_string()),
                    slug: Some("folder-1".to_string()),
                    labels: BTreeMap::from([("zh-CN".to_string(), "文件夹".to_string())]),
                    document_id: None,
                },
                SpaceNode {
                    original_id: "doc_1".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: Some(DocumentKind::Kdoc),
                    parent_original_id: Some("fld_1".to_string()),
                    position: 1,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_1".to_string()),
                },
                SpaceNode {
                    original_id: "doc_2".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: None,
                    parent_original_id: Some("doc_1".to_string()),
                    position: 1,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_2".to_string()),
                },
            ],
        }),
        documents: vec![
            DocumentBundle {
                document: DocumentMetadata {
                    original_id: "doc_1".to_string(),
                    document_kind: None,
                    description: "Root rich doc".to_string(),
                    slug: Some("doc-1".to_string()),
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: Some("u_1".to_string()),
                    created_at: Some("2026-01-01T00:00:00Z".to_string()),
                    updated_at: Some("2026-01-02T00:00:00Z".to_string()),
                },
                variants: vec![Variant {
                    locale: "en-US".to_string(),
                    title: "Rich Doc".to_string(),
                    audience: "Internal".to_string(),
                    source_state: PackageContentMode::WorkingCopy,
                    source_revision_no: None,
                    body: rich_doc.clone(),
                }],
            },
            DocumentBundle {
                document: DocumentMetadata {
                    original_id: "doc_2".to_string(),
                    document_kind: Some(DocumentKind::Kdoc),
                    description: String::new(),
                    slug: Some("doc-2".to_string()),
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: None,
                    created_at: None,
                    updated_at: None,
                },
                variants: vec![Variant {
                    locale: "en-US".to_string(),
                    title: "Child Doc".to_string(),
                    audience: "Public".to_string(),
                    source_state: PackageContentMode::WorkingCopy,
                    source_revision_no: None,
                    body: minimal_kdoc("d2", "Child"),
                }],
            },
        ],
        assets: vec![
            AssetEntry {
                original_id: "asset_img_1".to_string(),
                name: "img.bin".to_string(),
                media_type: "application/octet-stream".to_string(),
                byte_size: img_bytes.len() as u64,
                sha256: img_sha.clone(),
                default_alt_text: Some("alt".to_string()),
                folder_name: None,
                blob_path: format!("blobs/{img_sha}"),
            },
            AssetEntry {
                original_id: "asset_cover_1".to_string(),
                name: "cover.bin".to_string(),
                media_type: "application/octet-stream".to_string(),
                byte_size: img_bytes.len() as u64,
                sha256: img_sha.clone(),
                default_alt_text: None,
                folder_name: None,
                blob_path: format!("blobs/{img_sha}"),
            },
            AssetEntry {
                original_id: "asset_att_1".to_string(),
                name: "spec.txt".to_string(),
                media_type: "text/plain".to_string(),
                byte_size: att_bytes.len() as u64,
                sha256: att_sha.clone(),
                default_alt_text: None,
                folder_name: None,
                blob_path: format!("blobs/{att_sha}"),
            },
        ],
        drawings: vec![
            DrawingEntry {
                original_id: "drw_1".to_string(),
                version: 1,
                title: "Arch".to_string(),
                width_px: 100,
                height_px: 80,
                extracted_text: Some("A B".to_string()),
                schema_sha256: drw_schema_sha.clone(),
                schema_bytes: drw_schema.len() as u64,
                schema_blob_path: format!("blobs/{drw_schema_sha}"),
                svg_sha256: drw_svg_sha.clone(),
                svg_bytes: drw_svg.len() as u64,
                svg_blob_path: format!("blobs/{drw_svg_sha}"),
                png_sha256: Some(drw_png_sha.clone()),
                png_bytes: Some(drw_png.len() as u64),
                png_blob_path: Some(format!("blobs/{drw_png_sha}")),
            },
            DrawingEntry {
                original_id: "drw_2".to_string(),
                version: 1,
                title: "Shared".to_string(),
                width_px: 100,
                height_px: 80,
                extracted_text: None,
                schema_sha256: drw_schema_sha.clone(),
                schema_bytes: drw_schema.len() as u64,
                schema_blob_path: format!("blobs/{drw_schema_sha}"),
                svg_sha256: drw_svg_sha.clone(),
                svg_bytes: drw_svg.len() as u64,
                svg_blob_path: format!("blobs/{drw_svg_sha}"),
                png_sha256: None,
                png_bytes: None,
                png_blob_path: None,
            },
        ],
        snippets: vec![SnippetEntry {
            original_id: "snip_1".to_string(),
            name: "Boilerplate".to_string(),
            revision: 1,
            variants: vec![SnippetVariant {
                locale: "en-US".to_string(),
                body_sha256: String::new(),
                body: snippet_body.clone(),
            }],
        }],
        files: Vec::new(),
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    };

    let (bytes, manifest) = write_package_bytes(&mut input).expect("write v1 space");
    assert_eq!(manifest.format_version, FORMAT_VERSION_V1);
    assert_eq!(manifest.stats.blob_count, 5, "deduplicated blobs");
    assert!(manifest.files.iter().all(|f| f.path != "resources/files.json" && f.path != "resources/boards.json"));

    let path = temp_path("rich-v1.dfpkg");
    fs::write(&path, &bytes).unwrap();
    let mut arch = open_archive_file(&path, None).expect("open_archive_file");
    let _ = fs::remove_file(&path);

    assert_eq!(arch.manifest, manifest);
    assert_eq!(arch.documents.len(), 2);
    assert_eq!(arch.document_by_id("doc_1").unwrap().variants[0].body, rich_doc);
    assert_eq!(
        arch.snippets[0].variants[0].body_sha256,
        canonical_json_sha256(&snippet_body).unwrap()
    );
    let mut out_img = Vec::new();
    assert_eq!(arch.copy_blob(&mut out_img, &img_sha).unwrap(), img_bytes.len() as u64);
    assert_eq!(out_img, img_bytes);
    assert_eq!(arch.read_blob_bytes(&drw_png_sha).unwrap(), drw_png);
}

#[test]
fn single_doc_approved_subtree_and_folder_under_doc_rejected() {
    let mut cfg = WriterConfig::new(
        PackageKind::Document,
        PackageScope::Document,
        PackageContentMode::Approved,
    );
    cfg.template_meta = Some(TemplateMeta {
        name: "ADR".to_string(),
        description: "Template".to_string(),
        category: "arch".to_string(),
        title_pattern: "ADR-{seq}".to_string(),
    });
    cfg.source = ManifestSource {
        organization_id: Some("org_1".to_string()),
        project_id: Some("prj_1".to_string()),
        space_id: None,
        root_node_id: None,
        root_document_id: Some("doc_single".to_string()),
    };
    let mut single_input = PackageInput {
        config: cfg,
        space: None,
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_single".to_string(),
                document_kind: None,
                description: String::new(),
                slug: Some("doc-single".to_string()),
                review_date: None,
                expiration_date: None,
                owner_user_id: None,
                created_at: None,
                updated_at: None,
            },
            variants: vec![Variant {
                locale: "zh-CN".to_string(),
                title: "单文档".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::Approved,
                source_revision_no: Some(4),
                body: minimal_kdoc("s1", "Approved"),
            }],
        }],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs: BTreeMap::new(),
        blob_streams: BTreeMap::new(),
    };
    let (bytes, manifest) = write_package_bytes(&mut single_input).expect("single doc write");
    assert_eq!(manifest.format_version, FORMAT_VERSION_V1);
    let arch = open_archive_bytes(bytes, None).expect("single doc read");
    assert!(arch.space.is_none());
    assert_eq!(arch.documents.len(), 1);
    assert_eq!(arch.manifest.template_meta.as_ref().unwrap().name, "ADR");

    // Approved subtree with empty folder and defaultLocale: null
    let mut sub_cfg = WriterConfig::new(
        PackageKind::Space,
        PackageScope::Subtree,
        PackageContentMode::Approved,
    );
    sub_cfg.skipped_unapproved_count = 2;
    let mut sub_input = PackageInput {
        config: sub_cfg,
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_sub".to_string(),
                name: "Sub".to_string(),
                slug: "sub".to_string(),
                description: String::new(),
                default_audience: "Internal".to_string(),
                default_locale: None,
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes: vec![
                SpaceNode {
                    original_id: "fld_empty".to_string(),
                    kind: SpaceNodeKind::Folder,
                    document_kind: None,
                    parent_original_id: None,
                    position: 1,
                    name: Some("Empty".to_string()),
                    slug: Some("empty".to_string()),
                    labels: BTreeMap::new(),
                    document_id: None,
                },
                SpaceNode {
                    original_id: "doc_ok".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: None,
                    parent_original_id: None,
                    position: 2,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_ok".to_string()),
                },
            ],
        }),
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_ok".to_string(),
                document_kind: None,
                description: String::new(),
                slug: None,
                review_date: None,
                expiration_date: None,
                owner_user_id: None,
                created_at: None,
                updated_at: None,
            },
            variants: vec![Variant {
                locale: "en-US".to_string(),
                title: "OK".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::Approved,
                source_revision_no: Some(1),
                body: minimal_kdoc("ok", "ok"),
            }],
        }],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs: BTreeMap::new(),
        blob_streams: BTreeMap::new(),
    };
    let (sub_bytes, sub_manifest) = write_package_bytes(&mut sub_input).expect("subtree write");
    assert_eq!(sub_manifest.stats.folder_count, 1);
    assert_eq!(sub_manifest.stats.skipped_unapproved_count, 2);
    // Verify space.json explicitly serializes defaultLocale: null and parentOriginalId: null, and omits empty labels.
    let mut z = zip::ZipArchive::new(Cursor::new(&sub_bytes)).unwrap();
    let mut sp_str = String::new();
    z.by_name("space.json").unwrap().read_to_string(&mut sp_str).unwrap();
    assert!(sp_str.contains("\"defaultLocale\":null"), "{sp_str}");
    assert!(sp_str.contains("\"parentOriginalId\":null"), "{sp_str}");
    assert!(!sp_str.contains("\"labels\""), "{sp_str}");
    let sub_arch = open_archive_bytes(sub_bytes, None).expect("subtree read");
    assert_eq!(sub_arch.space.unwrap().space.default_locale, None);

    // Folder under document must be rejected.
    sub_input.space.as_mut().unwrap().nodes.push(SpaceNode {
        original_id: "fld_bad".to_string(),
        kind: SpaceNodeKind::Folder,
        document_kind: None,
        parent_original_id: Some("doc_ok".to_string()),
        position: 1,
        name: Some("Bad".to_string()),
        slug: Some("bad".to_string()),
        labels: BTreeMap::new(),
        document_id: None,
    });
    let err = write_package_bytes(&mut sub_input).unwrap_err();
    assert_eq!(err.code, ErrorCode::ValidationFailed);
}

#[test]
fn v2_mixed_space_and_100mib_streaming_boundary() {
    let file_data = b"hello file v2 payload".to_vec();
    let file_sha = sha256_hex(&file_data);
    let b_schema = br#"{"schemaVersion":1,"elements":[],"edges":[]}"#.to_vec();
    let b_schema_sha = sha256_hex(&b_schema);
    let b_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"></svg>"#.to_vec();
    let b_svg_sha = sha256_hex(&b_svg);

    let mut blobs = BTreeMap::new();
    blobs.insert(file_sha.clone(), file_data.clone());
    blobs.insert(b_schema_sha.clone(), b_schema.clone());
    blobs.insert(b_svg_sha.clone(), b_svg.clone());

    let mut input = PackageInput {
        config: WriterConfig::new(PackageKind::Space, PackageScope::Full, PackageContentMode::WorkingCopy),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_v2".to_string(),
                name: "Mixed".to_string(),
                slug: "mixed".to_string(),
                description: String::new(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes: vec![
                SpaceNode {
                    original_id: "doc_k".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: Some(DocumentKind::Kdoc),
                    parent_original_id: None,
                    position: 1,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_k".to_string()),
                },
                SpaceNode {
                    original_id: "doc_f".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: Some(DocumentKind::File),
                    parent_original_id: Some("doc_k".to_string()),
                    position: 1,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_f".to_string()),
                },
                SpaceNode {
                    original_id: "doc_b".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: Some(DocumentKind::Board),
                    parent_original_id: Some("doc_k".to_string()),
                    position: 2,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_b".to_string()),
                },
            ],
        }),
        documents: vec![
            DocumentBundle {
                document: DocumentMetadata {
                    original_id: "doc_k".to_string(),
                    document_kind: Some(DocumentKind::Kdoc),
                    description: String::new(),
                    slug: None,
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: None,
                    created_at: None,
                    updated_at: None,
                },
                variants: vec![Variant {
                    locale: "en-US".to_string(),
                    title: "KDoc".to_string(),
                    audience: "Internal".to_string(),
                    source_state: PackageContentMode::WorkingCopy,
                    source_revision_no: None,
                    body: minimal_kdoc("k1", "kdoc"),
                }],
            },
            DocumentBundle {
                document: DocumentMetadata {
                    original_id: "doc_f".to_string(),
                    document_kind: Some(DocumentKind::File),
                    description: String::new(),
                    slug: None,
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: None,
                    created_at: None,
                    updated_at: None,
                },
                variants: Vec::new(),
            },
            DocumentBundle {
                document: DocumentMetadata {
                    original_id: "doc_b".to_string(),
                    document_kind: Some(DocumentKind::Board),
                    description: String::new(),
                    slug: None,
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: None,
                    created_at: None,
                    updated_at: None,
                },
                variants: Vec::new(),
            },
        ],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: vec![FileDocumentEntry {
            document_id: "doc_f".to_string(),
            title: "Spec PDF".to_string(),
            original_filename: "spec.txt".to_string(),
            extension: ".txt".to_string(),
            declared_media_type: "text/plain".to_string(),
            media_type: "text/plain".to_string(),
            byte_size: file_data.len() as u64,
            sha256: file_sha.clone(),
            note: Some("v2 file".to_string()),
            blob_path: format!("blobs/{file_sha}"),
            source_state: PackageContentMode::WorkingCopy,
            source_version: 1,
        }],
        boards: vec![BoardDocumentEntry {
            document_id: "doc_b".to_string(),
            title: "Flow".to_string(),
            source_state: PackageContentMode::WorkingCopy,
            source_version: Some(1),
            note: None,
            width_px: 50,
            height_px: 50,
            extracted_text: None,
            schema_sha256: b_schema_sha.clone(),
            schema_bytes: b_schema.len() as u64,
            schema_blob_path: format!("blobs/{b_schema_sha}"),
            svg_sha256: b_svg_sha.clone(),
            svg_bytes: b_svg.len() as u64,
            svg_blob_path: format!("blobs/{b_svg_sha}"),
            png_sha256: None,
            png_bytes: None,
            png_blob_path: None,
        }],
        blobs,
        blob_streams: BTreeMap::new(),
    };
    let (bytes, manifest) = write_package_bytes(&mut input).expect("v2 mixed write");
    assert_eq!(manifest.format_version, FORMAT_VERSION_V2);
    assert_eq!(manifest.stats.document_count, 3);
    assert_eq!(manifest.stats.file_count, 1);
    assert_eq!(manifest.stats.board_count, 1);

    let mut arch = open_archive_bytes(bytes, None).expect("v2 mixed read");
    assert!(arch.document_by_id("doc_k").is_some());
    assert!(arch.file_for_document("doc_f").is_some());
    assert!(arch.board_for_document("doc_b").is_some());
    let mut got_file = Vec::new();
    assert_eq!(arch.copy_blob(&mut got_file, &file_sha).unwrap(), file_data.len() as u64);
    assert_eq!(got_file, file_data);

    // Exact 100 MiB streaming V2 single file boundary via temp file.
    struct RepeatReader {
        byte: u8,
        remaining: u64,
    }
    impl Read for RepeatReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.remaining == 0 {
                return Ok(0);
            }
            let n = (buf.len() as u64).min(self.remaining) as usize;
            buf[..n].fill(self.byte);
            self.remaining -= n as u64;
            Ok(n)
        }
    }

    let size_100m = DEFAULT_MAX_FILE_BYTES;
    let mut h = Sha256::new();
    let chunk = vec![b'Z'; 64 * 1024];
    let mut rem = size_100m;
    while rem > 0 {
        let n = (chunk.len() as u64).min(rem) as usize;
        h.update(&chunk[..n]);
        rem -= n as u64;
    }
    let digest = h.finalize();
    let sha_100m: String = digest.iter().map(|b| format!("{b:02x}")).collect();

    let path_100m = temp_path("file-100m-v2.dfpkg");
    let f = fs::File::create(&path_100m).unwrap();
    let mut sw = StreamWriter::new(
        f,
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    sw.write_stored_blob(
        &sha_100m,
        RepeatReader {
            byte: b'Z',
            remaining: size_100m,
        },
        size_100m,
    )
    .expect("write 100 MiB stored blob");
    sw.write_document(&DocumentMetadata {
        original_id: "doc_100m".to_string(),
        document_kind: Some(DocumentKind::File),
        description: String::new(),
        slug: None,
        review_date: None,
        expiration_date: None,
        owner_user_id: None,
        created_at: None,
        updated_at: None,
    })
    .unwrap();
    sw.write_files(&[FileDocumentEntry {
        document_id: "doc_100m".to_string(),
        title: "Large".to_string(),
        original_filename: "large.bin".to_string(),
        extension: ".bin".to_string(),
        declared_media_type: "application/octet-stream".to_string(),
        media_type: "application/octet-stream".to_string(),
        byte_size: size_100m,
        sha256: sha_100m.clone(),
        note: None,
        blob_path: format!("blobs/{sha_100m}"),
        source_state: PackageContentMode::WorkingCopy,
        source_version: 1,
    }])
    .unwrap();
    let (_, m100) = sw.close().expect("close 100 MiB package");
    assert_eq!(m100.format_version, FORMAT_VERSION_V2);
    assert!(m100.locales.is_empty());

    let mut arch_100 = open_archive_file(&path_100m, None).expect("open 100 MiB file");
    let copied = arch_100.copy_blob(&mut io::sink(), &sha_100m).expect("stream copy 100 MiB");
    assert_eq!(copied, size_100m);
    let err = arch_100.read_blob_bytes(&sha_100m).unwrap_err();
    assert_eq!(err.code, ErrorCode::AssetTooLarge);
    drop(arch_100);
    let _ = fs::remove_file(&path_100m);

    // 100 MiB + 1 must fail at write time.
    let mut sw = StreamWriter::new(
        Cursor::new(Vec::new()),
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    sw.write_document(&DocumentMetadata {
        original_id: "doc_empty_v2".to_string(),
        document_kind: None,
        description: String::new(),
        slug: None,
        review_date: None,
        expiration_date: None,
        owner_user_id: None,
        created_at: None,
        updated_at: None,
    })
    .unwrap();
    sw.write_variant(
        "doc_empty_v2",
        &Variant {
            locale: "en-US".to_string(),
            title: "Empty V2 Lists".to_string(),
            audience: "Internal".to_string(),
            source_state: PackageContentMode::WorkingCopy,
            source_revision_no: None,
            body: minimal_kdoc("ev2", "still v1"),
        },
    )
    .unwrap();
    sw.write_files(&[]).expect("empty files slice skipped");
    sw.write_boards(&[]).expect("empty boards slice skipped");
    let (empty_cur, empty_m) = sw.close().expect("close v1 after empty files/boards");
    assert_eq!(empty_m.format_version, FORMAT_VERSION_V1);
    assert!(empty_m
        .files
        .iter()
        .all(|f| f.path != "resources/files.json" && f.path != "resources/boards.json"));
    assert!(open_archive_bytes(empty_cur.into_inner(), None).is_ok());

    let mut sw_over = StreamWriter::new(
        Cursor::new(Vec::new()),
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    let over_err = sw_over
        .write_stored_blob(
            &sha_100m,
            RepeatReader {
                byte: b'Z',
                remaining: size_100m + 1,
            },
            size_100m,
        )
        .unwrap_err();
    assert_eq!(over_err.code, ErrorCode::AssetTooLarge);
}

#[test]
fn single_pass_strict_decode_manifest_codes_and_close_flush_error() {
    fn build_raw_zip(entries: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                zw.start_file(name, opts).unwrap();
                zw.write_all(&data).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    // manifest path issue codes upgrade to InvalidStructure.
    for (bad_path, expect_code) in [
        ("../evil.json", "unsafe_path"),
        ("manifest.json", "reserved_path"),
    ] {
        let m = json!({
            "format": "docfabric.package",
            "formatVersion": 1,
            "kind": "document",
            "scope": "document",
            "kdocSchemaVersion": 1,
            "exportedAt": "2026-01-01T00:00:00Z",
            "contentMode": "working_copy",
            "locales": ["en-US"],
            "source": {},
            "stats": {
                "documentCount": 0, "variantCount": 0, "folderCount": 0,
                "assetCount": 0, "drawingCount": 0, "snippetCount": 0,
                "blobCount": 0, "skippedUnapprovedCount": 0
            },
            "files": [{ "path": bad_path, "sha256": "0".repeat(64), "bytes": 0 }]
        });
        let z = build_raw_zip(vec![("manifest.json", serde_json::to_vec(&m).unwrap())]);
        let err = open_archive_bytes(z, None).err().expect("must fail");
        assert_eq!(err.code, ErrorCode::InvalidStructure, "{bad_path}");
        assert!(err.issues.iter().any(|i| i.code == expect_code), "{:?}", err.issues);
    }

    // duplicate_path in manifest.files[] -> InvalidStructure.
    let m_dup = json!({
        "format": "docfabric.package",
        "formatVersion": 1,
        "kind": "space",
        "scope": "full",
        "kdocSchemaVersion": 1,
        "exportedAt": "2026-01-01T00:00:00Z",
        "contentMode": "working_copy",
        "locales": ["en-US"],
        "source": {},
        "stats": {
            "documentCount": 0, "variantCount": 0, "folderCount": 0,
            "assetCount": 0, "drawingCount": 0, "snippetCount": 0,
            "blobCount": 0, "skippedUnapprovedCount": 0
        },
        "files": [
            { "path": "space.json", "sha256": "0".repeat(64), "bytes": 0 },
            { "path": "space.json", "sha256": "0".repeat(64), "bytes": 0 }
        ]
    });
    let z_dup = build_raw_zip(vec![("manifest.json", serde_json::to_vec(&m_dup).unwrap())]);
    let err_dup = open_archive_bytes(z_dup, None).err().expect("dup must fail");
    assert_eq!(err_dup.code, ErrorCode::InvalidStructure);
    assert!(err_dup.issues.iter().any(|i| i.code == "duplicate_path"));

    // Malformed templateMeta -> InvalidStructure.
    let mut base_in = PackageInput {
        config: WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
        space: None,
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_tm".to_string(),
                document_kind: None,
                description: String::new(),
                slug: None,
                review_date: None,
                expiration_date: None,
                owner_user_id: None,
                created_at: None,
                updated_at: None,
            },
            variants: vec![Variant {
                locale: "en-US".to_string(),
                title: "T".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::WorkingCopy,
                source_revision_no: None,
                body: minimal_kdoc("tm", "hi"),
            }],
        }],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs: BTreeMap::new(),
        blob_streams: BTreeMap::new(),
    };
    let (pkg_bytes, _) = write_package_bytes(&mut base_in).unwrap();
    let tampered_tm = rewrite_zip_json(&pkg_bytes, "manifest.json", |v| {
        v["templateMeta"] = json!("not-an-object");
    });
    let err_tm = open_archive_bytes(tampered_tm, None).err().expect("bad templateMeta");
    assert_eq!(err_tm.code, ErrorCode::InvalidStructure);

    // Non-string label on document node -> InvalidStructure.
    let mut sp_in = PackageInput {
        config: WriterConfig::new(
            PackageKind::Space,
            PackageScope::Full,
            PackageContentMode::WorkingCopy,
        ),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_lbl".to_string(),
                name: "S".to_string(),
                slug: "s".to_string(),
                description: String::new(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes: vec![SpaceNode {
                original_id: "doc_l".to_string(),
                kind: SpaceNodeKind::Document,
                document_kind: None,
                parent_original_id: None,
                position: 1,
                name: None,
                slug: None,
                labels: BTreeMap::new(),
                document_id: Some("doc_l".to_string()),
            }],
        }),
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_l".to_string(),
                document_kind: None,
                description: String::new(),
                slug: None,
                review_date: None,
                expiration_date: None,
                owner_user_id: None,
                created_at: None,
                updated_at: None,
            },
            variants: vec![Variant {
                locale: "en-US".to_string(),
                title: "L".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::WorkingCopy,
                source_revision_no: None,
                body: minimal_kdoc("lbl", "hi"),
            }],
        }],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs: BTreeMap::new(),
        blob_streams: BTreeMap::new(),
    };
    let (sp_bytes, _) = write_package_bytes(&mut sp_in).unwrap();
    let tampered_sp = rewrite_zip_json_with_manifest(&sp_bytes, "space.json", |v| {
        v["nodes"][0]["labels"] = json!({ "bad": 42 });
    });
    let err_sp = open_archive_bytes(tampered_sp, None).err().expect("bad doc label");
    assert_eq!(err_sp.code, ErrorCode::InvalidStructure);

    // Underlying write/flush error propagated on close().
    struct FailOnFlushWriter {
        armed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }
    impl Write for FailOnFlushWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.armed.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "disk full"));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.armed.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "disk full"));
            }
            Ok(())
        }
    }
    impl Seek for FailOnFlushWriter {
        fn seek(&mut self, _pos: io::SeekFrom) -> io::Result<u64> {
            Ok(0)
        }
    }
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut sw = StreamWriter::new(
        FailOnFlushWriter {
            armed: std::sync::Arc::clone(&armed),
        },
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    sw.write_document(&DocumentMetadata {
        original_id: "doc_f".to_string(),
        document_kind: None,
        description: String::new(),
        slug: None,
        review_date: None,
        expiration_date: None,
        owner_user_id: None,
        created_at: None,
        updated_at: None,
    })
    .unwrap();
    sw.write_variant(
        "doc_f",
        &Variant {
            locale: "en-US".to_string(),
            title: "T".to_string(),
            audience: "Internal".to_string(),
            source_state: PackageContentMode::WorkingCopy,
            source_revision_no: None,
            body: minimal_kdoc("fw", "hi"),
        },
    )
    .unwrap();
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let close_err = sw.close().err().expect("close must surface flush error");
    assert_eq!(close_err.code, ErrorCode::Io);
}

fn rewrite_zip_json(src: &[u8], target: &str, mut mutate: impl FnMut(&mut Value)) -> Vec<u8> {
    let mut zr = zip::ZipArchive::new(Cursor::new(src)).unwrap();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for i in 0..zr.len() {
            let mut zf = zr.by_index(i).unwrap();
            let name = zf.name().to_string();
            let mut data = Vec::new();
            zf.read_to_end(&mut data).unwrap();
            if name == target {
                let mut v: Value = serde_json::from_slice(&data).unwrap();
                mutate(&mut v);
                data = serde_json::to_vec(&v).unwrap();
            }
            zw.start_file(&name, opts).unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

fn rewrite_zip_json_with_manifest(
    src: &[u8],
    target: &str,
    mut mutate: impl FnMut(&mut Value),
) -> Vec<u8> {
    let mut zr = zip::ZipArchive::new(Cursor::new(src)).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..zr.len() {
        let mut zf = zr.by_index(i).unwrap();
        let name = zf.name().to_string();
        let mut data = Vec::new();
        zf.read_to_end(&mut data).unwrap();
        entries.push((name, data));
    }
    let mut new_sha = String::new();
    let mut new_len = 0u64;
    for (name, data) in &mut entries {
        if name == target {
            let mut v: Value = serde_json::from_slice(data).unwrap();
            mutate(&mut v);
            *data = serde_json::to_vec(&v).unwrap();
            new_sha = sha256_hex(data);
            new_len = data.len() as u64;
        }
    }
    for (name, data) in &mut entries {
        if name == "manifest.json" {
            let mut m: Value = serde_json::from_slice(data).unwrap();
            for f in m["files"].as_array_mut().unwrap() {
                if f["path"].as_str() == Some(target) {
                    f["sha256"] = json!(new_sha);
                    f["bytes"] = json!(new_len);
                }
            }
            *data = serde_json::to_vec(&m).unwrap();
        }
    }
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            zw.start_file(&name, opts).unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}
