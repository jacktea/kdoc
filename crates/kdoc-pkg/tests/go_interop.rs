#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kdoc_pkg::{
    AssetEntry, BoardDocumentEntry, DocumentBundle, DocumentKind, DocumentMetadata, DrawingEntry,
    FORMAT_VERSION_V1, FORMAT_VERSION_V2, FileDocumentEntry, PackageContentMode, PackageInput,
    PackageKind, PackageScope, SnippetEntry, SnippetVariant, SpaceMetadata, SpaceNode,
    SpaceNodeKind, SpaceSnapshot, Variant, WriterConfig, open_archive_file, write_package_bytes,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root must exist")
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn run_kdoc_cli(args: &[&str]) -> Value {
    let out = Command::new("go")
        .args(["run", "./cmd/kdoc"])
        .args(args)
        .current_dir(repo_root())
        .env("GOTOOLCHAIN", "local")
        .env("CGO_ENABLED", "0")
        .output()
        .expect("execute go run ./cmd/kdoc");
    assert!(
        out.status.success(),
        "cmd/kdoc {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cmd/kdoc must emit valid JSON")
}

#[test]
fn rust_and_go_bidirectional_dfpkg_v1_and_v2_interop() {
    let tmp = std::env::temp_dir().join(format!("kdoc-pkg-go-interop-{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);

    // 1. V1 Space package with asset, drawing, and snippet.
    let asset_bytes = b"interop-asset-data".to_vec();
    let asset_sha = sha256_hex(&asset_bytes);
    let schema_bytes = br#"{"schemaVersion":1,"elements":[],"edges":[]}"#.to_vec();
    let schema_sha = sha256_hex(&schema_bytes);
    let svg_bytes = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"></svg>"#.to_vec();
    let svg_sha = sha256_hex(&svg_bytes);

    let mut v1_blobs = BTreeMap::new();
    v1_blobs.insert(asset_sha.clone(), asset_bytes.clone());
    v1_blobs.insert(schema_sha.clone(), schema_bytes.clone());
    v1_blobs.insert(svg_sha.clone(), svg_bytes.clone());

    let mut v1_input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Space,
            PackageScope::Full,
            PackageContentMode::WorkingCopy,
        ),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_v1".to_string(),
                name: "Interop V1".to_string(),
                slug: "interop-v1".to_string(),
                description: "Rust-Go V1".to_string(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: Some("ast_1".to_string()),
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes: vec![
                SpaceNode {
                    original_id: "fld_1".to_string(),
                    kind: SpaceNodeKind::Folder,
                    document_kind: None,
                    parent_original_id: None,
                    position: 1,
                    name: Some("Docs".to_string()),
                    slug: Some("docs".to_string()),
                    labels: BTreeMap::new(),
                    document_id: None,
                },
                SpaceNode {
                    original_id: "doc_1".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: None,
                    parent_original_id: Some("fld_1".to_string()),
                    position: 1,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_1".to_string()),
                },
            ],
        }),
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_1".to_string(),
                document_kind: None,
                description: "V1 doc".to_string(),
                slug: Some("doc-1".to_string()),
                review_date: None,
                expiration_date: None,
                owner_user_id: None,
                created_at: None,
                updated_at: None,
            },
            variants: vec![Variant {
                locale: "en-US".to_string(),
                title: "Doc One".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::WorkingCopy,
                source_revision_no: None,
                body: json!({
                    "schema": "kdoc",
                    "version": 1,
                    "type": "document",
                    "content": [
                        { "type": "paragraph", "id": "p_1", "content": [{ "type": "text", "text": "a < b & c > d" }] },
                        { "type": "image", "id": "i_1", "attrs": { "assetId": "ast_1" } },
                        { "type": "drawingBlock", "id": "d_1", "attrs": { "drawingId": "drw_1", "version": 1 } },
                        { "type": "snippetRef", "id": "s_1", "attrs": { "snippetId": "snp_1", "revision": 1 } }
                    ]
                }),
            }],
        }],
        assets: vec![AssetEntry {
            original_id: "ast_1".to_string(),
            name: "asset.bin".to_string(),
            media_type: "application/octet-stream".to_string(),
            byte_size: asset_bytes.len() as u64,
            sha256: asset_sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{asset_sha}"),
        }],
        drawings: vec![DrawingEntry {
            original_id: "drw_1".to_string(),
            version: 1,
            title: "Diagram".to_string(),
            width_px: 120,
            height_px: 80,
            extracted_text: None,
            schema_sha256: schema_sha.clone(),
            schema_bytes: schema_bytes.len() as u64,
            schema_blob_path: format!("blobs/{schema_sha}"),
            svg_sha256: svg_sha.clone(),
            svg_bytes: svg_bytes.len() as u64,
            svg_blob_path: format!("blobs/{svg_sha}"),
            png_sha256: None,
            png_bytes: None,
            png_blob_path: None,
        }],
        snippets: vec![SnippetEntry {
            original_id: "snp_1".to_string(),
            name: "Note".to_string(),
            revision: 1,
            variants: vec![SnippetVariant {
                locale: "en-US".to_string(),
                body_sha256: String::new(),
                body: json!({
                    "schema": "kdoc",
                    "version": 1,
                    "type": "document",
                    "content": [{ "type": "paragraph", "id": "sp_1", "content": [{ "type": "text", "text": "snippet" }] }]
                }),
            }],
        }],
        files: Vec::new(),
        boards: Vec::new(),
        blobs: v1_blobs,
        blob_streams: BTreeMap::new(),
    };

    let (v1_bytes, v1_manifest) = write_package_bytes(&mut v1_input).expect("write v1");
    assert_eq!(v1_manifest.format_version, FORMAT_VERSION_V1);
    let v1_rs_path = tmp.join("v1-rust.dfpkg");
    let v1_unpacked = tmp.join("v1-unpacked");
    let v1_go_path = tmp.join("v1-go.dfpkg");
    fs::write(&v1_rs_path, &v1_bytes).unwrap();

    let v1_verify = run_kdoc_cli(&["pkg", "verify", v1_rs_path.to_str().unwrap(), "--json"]);
    assert_eq!(v1_verify["ok"], true);
    assert_eq!(v1_verify["manifest"]["formatVersion"], 1);
    assert_eq!(v1_verify["files_count"], v1_manifest.files.len());

    run_kdoc_cli(&[
        "pkg",
        "unpack",
        v1_rs_path.to_str().unwrap(),
        "-o",
        v1_unpacked.to_str().unwrap(),
        "--json",
    ]);
    run_kdoc_cli(&[
        "pkg",
        "pack",
        v1_unpacked.to_str().unwrap(),
        "-o",
        v1_go_path.to_str().unwrap(),
        "--json",
    ]);
    let mut v1_go_arch = open_archive_file(&v1_go_path, None).expect("rust reads go-packed v1");
    assert_eq!(v1_go_arch.manifest.format_version, FORMAT_VERSION_V1);
    assert_eq!(v1_go_arch.documents[0].variants[0].body, v1_input.documents[0].variants[0].body);
    assert_eq!(v1_go_arch.read_blob_bytes(&asset_sha).unwrap(), asset_bytes);

    // 2. V2 mixed Space package (kdoc + file + board).
    let file_bytes = b"go-rust-v2-file-payload".to_vec();
    let file_sha = sha256_hex(&file_bytes);
    let mut v2_blobs = BTreeMap::new();
    v2_blobs.insert(file_sha.clone(), file_bytes.clone());
    v2_blobs.insert(schema_sha.clone(), schema_bytes.clone());
    v2_blobs.insert(svg_sha.clone(), svg_bytes.clone());

    let mut v2_input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Space,
            PackageScope::Full,
            PackageContentMode::WorkingCopy,
        ),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_v2".to_string(),
                name: "Interop V2".to_string(),
                slug: "interop-v2".to_string(),
                description: "Rust-Go V2".to_string(),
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
                    parent_original_id: None,
                    position: 2,
                    name: None,
                    slug: None,
                    labels: BTreeMap::new(),
                    document_id: Some("doc_f".to_string()),
                },
                SpaceNode {
                    original_id: "doc_b".to_string(),
                    kind: SpaceNodeKind::Document,
                    document_kind: Some(DocumentKind::Board),
                    parent_original_id: None,
                    position: 3,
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
                    title: "K".to_string(),
                    audience: "Internal".to_string(),
                    source_state: PackageContentMode::WorkingCopy,
                    source_revision_no: None,
                    body: json!({
                        "schema": "kdoc",
                        "version": 1,
                        "type": "document",
                        "content": [{ "type": "paragraph", "id": "kp_1", "content": [{ "type": "text", "text": "v2" }] }]
                    }),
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
            title: "File".to_string(),
            original_filename: "doc.txt".to_string(),
            extension: ".txt".to_string(),
            declared_media_type: "text/plain".to_string(),
            media_type: "text/plain".to_string(),
            byte_size: file_bytes.len() as u64,
            sha256: file_sha.clone(),
            note: None,
            blob_path: format!("blobs/{file_sha}"),
            source_state: PackageContentMode::WorkingCopy,
            source_version: 1,
        }],
        boards: vec![BoardDocumentEntry {
            document_id: "doc_b".to_string(),
            title: "Board".to_string(),
            source_state: PackageContentMode::WorkingCopy,
            source_version: Some(1),
            note: None,
            width_px: 120,
            height_px: 80,
            extracted_text: None,
            schema_sha256: schema_sha.clone(),
            schema_bytes: schema_bytes.len() as u64,
            schema_blob_path: format!("blobs/{schema_sha}"),
            svg_sha256: svg_sha.clone(),
            svg_bytes: svg_bytes.len() as u64,
            svg_blob_path: format!("blobs/{svg_sha}"),
            png_sha256: None,
            png_bytes: None,
            png_blob_path: None,
        }],
        blobs: v2_blobs,
        blob_streams: BTreeMap::new(),
    };

    let (v2_bytes, v2_manifest) = write_package_bytes(&mut v2_input).expect("write v2");
    assert_eq!(v2_manifest.format_version, FORMAT_VERSION_V2);
    let v2_rs_path = tmp.join("v2-rust.dfpkg");
    let v2_unpacked = tmp.join("v2-unpacked");
    let v2_go_path = tmp.join("v2-go.dfpkg");
    fs::write(&v2_rs_path, &v2_bytes).unwrap();

    let v2_verify = run_kdoc_cli(&["pkg", "verify", v2_rs_path.to_str().unwrap(), "--json"]);
    assert_eq!(v2_verify["ok"], true);
    assert_eq!(v2_verify["manifest"]["formatVersion"], 2);
    assert_eq!(v2_verify["manifest"]["stats"]["fileCount"], 1);
    assert_eq!(v2_verify["manifest"]["stats"]["boardCount"], 1);

    run_kdoc_cli(&[
        "pkg",
        "unpack",
        v2_rs_path.to_str().unwrap(),
        "-o",
        v2_unpacked.to_str().unwrap(),
        "--json",
    ]);
    run_kdoc_cli(&[
        "pkg",
        "pack",
        v2_unpacked.to_str().unwrap(),
        "-o",
        v2_go_path.to_str().unwrap(),
        "--json",
    ]);
    let mut v2_go_arch = open_archive_file(&v2_go_path, None).expect("rust reads go-packed v2");
    assert_eq!(v2_go_arch.manifest.format_version, FORMAT_VERSION_V2);
    assert_eq!(v2_go_arch.files, v2_input.files);
    assert_eq!(v2_go_arch.boards, v2_input.boards);
    let mut got_file = Vec::new();
    v2_go_arch.copy_blob(&mut got_file, &file_sha).unwrap();
    assert_eq!(got_file, file_bytes);

    let _ = fs::remove_dir_all(&tmp);
}
