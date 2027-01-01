//! Apples-to-apples benchmark mirroring `transfer/nativepkg/benchmark_test.go`.

use std::collections::BTreeMap;
use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use kdoc_pkg::{
    AssetEntry, DocumentBundle, DocumentMetadata, PackageContentMode, PackageInput, PackageKind,
    PackageScope, SpaceMetadata, SpaceNode, SpaceNodeKind, SpaceSnapshot, Variant, WriterConfig,
    open_archive_bytes, write_package_bytes,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn rewrite_native_ids(node: &mut Value, prefix: &str, seq: &mut usize) {
    match node {
        Value::Object(map) => {
            if let Some(id) = map.get("id").and_then(Value::as_str)
                && !id.is_empty()
            {
                *seq += 1;
                map.insert("id".to_string(), Value::String(format!("{prefix}_{seq}")));
            }
            for v in map.values_mut() {
                rewrite_native_ids(v, prefix, seq);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                rewrite_native_ids(item, prefix, seq);
            }
        }
        _ => {}
    }
}

fn build_space_multi_doc_input() -> PackageInput {
    let rich_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schema/kdoc/fixtures/rich-document.json");
    let rich_raw = fs::read_to_string(&rich_path).expect("read rich-document.json");
    let rich_base: Value = serde_json::from_str(&rich_raw).expect("parse rich-document.json");

    let mut cfg = WriterConfig::new(
        PackageKind::Space,
        PackageScope::Full,
        PackageContentMode::WorkingCopy,
    );
    cfg.exported_at = "2026-12-18T12:00:00Z".to_string();

    let mut nodes = Vec::new();
    let mut documents = Vec::new();
    let mut doc_seq = 0usize;

    for f_idx in 1..=4 {
        let fld_id = format!("fld_{f_idx:02}");
        nodes.push(SpaceNode {
            original_id: fld_id.clone(),
            kind: SpaceNodeKind::Folder,
            document_kind: None,
            parent_original_id: None,
            position: f_idx as i64,
            name: Some(format!("Section {f_idx}")),
            slug: Some(format!("section-{f_idx}")),
            labels: BTreeMap::new(),
            document_id: None,
        });
        for d_idx in 1..=5 {
            doc_seq += 1;
            let doc_id = format!("doc_{doc_seq:02}");
            nodes.push(SpaceNode {
                original_id: doc_id.clone(),
                kind: SpaceNodeKind::Document,
                document_kind: None,
                parent_original_id: Some(fld_id.clone()),
                position: d_idx as i64,
                name: None,
                slug: None,
                labels: BTreeMap::new(),
                document_id: Some(doc_id.clone()),
            });
            let mut body = rich_base.clone();
            let mut id_seq = 0usize;
            rewrite_native_ids(&mut body, &format!("d{doc_seq}"), &mut id_seq);
            documents.push(DocumentBundle {
                document: DocumentMetadata {
                    original_id: doc_id.clone(),
                    document_kind: None,
                    description: String::new(),
                    slug: Some(format!("doc-{doc_seq:02}")),
                    review_date: None,
                    expiration_date: None,
                    owner_user_id: None,
                    created_at: None,
                    updated_at: None,
                },
                variants: vec![Variant {
                    locale: "en-US".to_string(),
                    title: format!("Benchmark Document {doc_seq:02}"),
                    audience: "Internal".to_string(),
                    source_state: PackageContentMode::WorkingCopy,
                    source_revision_no: None,
                    body,
                }],
            });
        }
    }

    let mut blobs = BTreeMap::new();
    let mut assets = Vec::new();
    for i in 0..5 {
        let unit = format!("binary-asset-chunk-{i:02}-payload-");
        let payload = unit.repeat(128).into_bytes();
        let sha = sha256_hex(&payload);
        assets.push(AssetEntry {
            original_id: format!("ast_{:02}", i + 1),
            name: format!("asset-{:02}.bin", i + 1),
            media_type: "application/octet-stream".to_string(),
            byte_size: payload.len() as u64,
            sha256: sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{sha}"),
        });
        blobs.insert(sha, payload);
    }

    PackageInput {
        config: cfg,
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_bench".to_string(),
                name: "Benchmark Space".to_string(),
                slug: "benchmark-space".to_string(),
                description: "Bench".to_string(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes,
        }),
        documents,
        assets,
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    }
}

fn main() {
    let mut input = build_space_multi_doc_input();
    let (sample, _) = write_package_bytes(&mut input).expect("warmup write");
    let archive_len = sample.len();
    let warmup_arch = open_archive_bytes(sample.clone(), None).expect("warmup open");
    assert_eq!(warmup_arch.documents.len(), 20);

    let iters = 200usize;
    let start_w = Instant::now();
    for _ in 0..iters {
        let (bytes, _) = write_package_bytes(&mut input).expect("bench write");
        black_box(bytes.len());
    }
    let dur_w = start_w.elapsed();
    let ns_w = dur_w.as_nanos() as f64 / iters as f64;
    let mb_s_w = (archive_len as f64) / (ns_w / 1e9) / 1e6;

    let start_r = Instant::now();
    for _ in 0..iters {
        let arch = open_archive_bytes(sample.clone(), None).expect("bench open");
        black_box(arch.documents.len());
    }
    let dur_r = start_r.elapsed();
    let ns_r = dur_r.as_nanos() as f64 / iters as f64;
    let mb_s_r = (archive_len as f64) / (ns_r / 1e9) / 1e6;

    println!("archive_bytes={archive_len} iters={iters}");
    println!("WritePackage/SpaceMultiDoc: {ns_w:.1} ns/op ({mb_s_w:.2} MB/s)");
    println!("OpenArchiveBytes/SpaceMultiDoc: {ns_r:.1} ns/op ({mb_s_r:.2} MB/s)");
}
