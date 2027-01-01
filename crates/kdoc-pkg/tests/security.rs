use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use kdoc_pkg::{
    AssetEntry, DEFAULT_MAX_ASSET_BYTES, DocumentBundle, DocumentKind, DocumentMetadata, ErrorCode,
    FileDocumentEntry, PackageContentMode, PackageInput, PackageKind, PackageScope, ReadOptions,
    SpaceMetadata, SpaceNode, SpaceNodeKind, SpaceSnapshot, StreamWriter, Variant, WriterConfig,
    open_archive_bytes, write_package_bytes,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn simple_doc(id: &str) -> Value {
    json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [{
            "type": "paragraph",
            "id": format!("{id}_p1"),
            "content": [{ "type": "text", "text": "hello world" }]
        }]
    })
}

fn build_base_space_pkg() -> (Vec<u8>, String) {
    let asset_bytes = b"0123456789abcdefghi".to_vec(); // 19 bytes
    let asset_sha = sha256_hex(&asset_bytes);
    let mut blobs = BTreeMap::new();
    blobs.insert(asset_sha.clone(), asset_bytes.clone());
    let mut input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Space,
            PackageScope::Full,
            PackageContentMode::WorkingCopy,
        ),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_sec".to_string(),
                name: "Sec".to_string(),
                slug: "sec".to_string(),
                description: String::new(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes: vec![SpaceNode {
                original_id: "doc_1".to_string(),
                kind: SpaceNodeKind::Document,
                document_kind: None,
                parent_original_id: None,
                position: 1,
                name: None,
                slug: None,
                labels: BTreeMap::new(),
                document_id: Some("doc_1".to_string()),
            }],
        }),
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_1".to_string(),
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
                title: "Sec Doc".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::WorkingCopy,
                source_revision_no: None,
                body: simple_doc("sec"),
            }],
        }],
        assets: vec![AssetEntry {
            original_id: "ast_1".to_string(),
            name: "a.bin".to_string(),
            media_type: "application/octet-stream".to_string(),
            byte_size: asset_bytes.len() as u64,
            sha256: asset_sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{asset_sha}"),
        }],
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    };
    let (bytes, _) = write_package_bytes(&mut input).unwrap();
    (bytes, asset_sha)
}

fn read_zip_entries(src: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zr = ZipArchive::new(Cursor::new(src)).unwrap();
    let mut out = Vec::with_capacity(zr.len());
    for i in 0..zr.len() {
        let mut zf = zr.by_index(i).unwrap();
        let name = zf.name().to_string();
        let mut data = Vec::new();
        zf.read_to_end(&mut data).unwrap();
        out.push((name, data));
    }
    out
}

fn pack_zip_entries(entries: Vec<(String, Vec<u8>, CompressionMethod, Option<u32>)>) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        for (name, data, method, mode) in entries {
            let mut opts = SimpleFileOptions::default().compression_method(method);
            if let Some(m) = mode {
                opts = opts.unix_permissions(m);
            }
            zw.start_file(&name, opts).unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

fn update_manifest_entry(entries: &mut [(String, Vec<u8>)], path: &str) {
    let (sha, len) = entries
        .iter()
        .find(|(n, _)| n == path)
        .map(|(_, d)| (sha256_hex(d), d.len() as u64))
        .unwrap();
    let (_, mbytes) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
    let mut m: Value = serde_json::from_slice(mbytes).unwrap();
    for f in m["files"].as_array_mut().unwrap() {
        if f["path"].as_str() == Some(path) {
            f["sha256"] = json!(sha);
            f["bytes"] = json!(len);
        }
    }
    *mbytes = serde_json::to_vec(&m).unwrap();
}

#[test]
fn tampering_missing_extra_and_stats_mismatch_rejected() {
    let (base, asset_sha) = build_base_space_pkg();
    let blob_path = format!("blobs/{asset_sha}");

    // Flip 1 bit on 5 targets.
    for target in [
        "space.json",
        "documents/doc_1/document.json",
        "documents/doc_1/variants/en-US.json",
        "resources/assets.json",
        blob_path.as_str(),
    ] {
        let mut entries = read_zip_entries(&base);
        for (n, d) in &mut entries {
            if n == target {
                let last = d.len() - 1;
                d[last] ^= 0x01;
            }
        }
        let tampered = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        let err = open_archive_bytes(tampered, None).err().expect(target);
        assert_eq!(err.code, ErrorCode::IntegrityFailed, "{target}");
    }

    // forged_manifest_bytes
    {
        let mut entries = read_zip_entries(&base);
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        let cur = mv["files"][0]["bytes"].as_u64().unwrap();
        mv["files"][0]["bytes"] = json!(cur + 1);
        *m = serde_json::to_vec(&mv).unwrap();
        let tampered = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(tampered, None).err().unwrap().code,
            ErrorCode::IntegrityFailed
        );
    }

    // forged_manifest_stats
    {
        let mut entries = read_zip_entries(&base);
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        mv["stats"]["documentCount"] = json!(99);
        *m = serde_json::to_vec(&mv).unwrap();
        let tampered = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(tampered, None).err().unwrap().code,
            ErrorCode::IntegrityFailed
        );
    }

    // missing_declared_file
    {
        let entries: Vec<_> = read_zip_entries(&base)
            .into_iter()
            .filter(|(n, _)| n != "resources/snippets.json")
            .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
            .collect();
        let tampered = pack_zip_entries(entries);
        assert_eq!(
            open_archive_bytes(tampered, None).err().unwrap().code,
            ErrorCode::IntegrityFailed
        );
    }

    // undeclared_extra_file
    {
        let mut entries: Vec<_> = read_zip_entries(&base)
            .into_iter()
            .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
            .collect();
        entries.push(("extra/rogue.txt".to_string(), b"x".to_vec(), CompressionMethod::Deflated, None));
        let tampered = pack_zip_entries(entries);
        assert_eq!(
            open_archive_bytes(tampered, None).err().unwrap().code,
            ErrorCode::IntegrityFailed
        );
    }
}

#[test]
fn path_traversal_symlink_and_duplicate_rejected() {
    let (base, _) = build_base_space_pkg();
    for bad in [
        "../evil.txt",
        "/etc/passwd",
        "dir\\file.txt",
        "documents/../manifest.json",
    ] {
        let mut entries: Vec<_> = read_zip_entries(&base)
            .into_iter()
            .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
            .collect();
        entries.push((bad.to_string(), b"x".to_vec(), CompressionMethod::Deflated, None));
        let z = pack_zip_entries(entries);
        assert_eq!(
            open_archive_bytes(z, None).err().unwrap().code,
            ErrorCode::InvalidStructure,
            "{bad}"
        );
    }

    // Symlink entry (use add_symlink because unix_permissions masks to 0o777).
    let mut sym_cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut sym_cursor);
        for (name, data) in read_zip_entries(&base) {
            zw.start_file(
                &name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.add_symlink(
            "resources/symlink.txt",
            "/etc/passwd",
            SimpleFileOptions::default(),
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let sym_err = open_archive_bytes(sym_cursor.into_inner(), None)
        .err()
        .unwrap();
    assert_eq!(sym_err.code, ErrorCode::InvalidStructure);
    assert!(sym_err.message.contains("symlink"), "{sym_err:?}");

    // Duplicate ZIP entry: ZipWriter 7.x forbids writing duplicate names directly,
    // so write a unique equal-length alias ("space.jsom") and patch its bytes to "space.json".
    let mut dup_entries: Vec<_> = read_zip_entries(&base)
        .into_iter()
        .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
        .collect();
    dup_entries.push(("space.jsom".to_string(), b"{}".to_vec(), CompressionMethod::Deflated, None));
    let mut dup_zip = pack_zip_entries(dup_entries);
    let needle = b"space.jsom";
    let replacement = b"space.json";
    let mut patched = 0usize;
    let mut pos = 0usize;
    while let Some(idx) = dup_zip[pos..]
        .windows(needle.len())
        .position(|w| w == needle)
    {
        let start = pos + idx;
        dup_zip[start..start + replacement.len()].copy_from_slice(replacement);
        patched += 1;
        pos = start + replacement.len();
    }
    assert_eq!(patched, 2, "expected local and central header occurrences");
    let dup_err = open_archive_bytes(dup_zip, None).err().unwrap();
    assert_eq!(dup_err.code, ErrorCode::InvalidStructure);
    assert!(dup_err.message.contains("duplicate"), "{dup_err:?}");
}

#[test]
fn version_gates_and_forward_unknown_fields() {
    let (base, _) = build_base_space_pkg();

    // formatVersion 3 -> UnsupportedVersion
    {
        let mut entries = read_zip_entries(&base);
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        mv["formatVersion"] = json!(3);
        *m = serde_json::to_vec(&mv).unwrap();
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(z, None).err().unwrap().code,
            ErrorCode::UnsupportedVersion
        );
    }

    // kdocSchemaVersion 2 -> UnsupportedVersion
    {
        let mut entries = read_zip_entries(&base);
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        mv["kdocSchemaVersion"] = json!(2);
        *m = serde_json::to_vec(&mv).unwrap();
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(z, None).err().unwrap().code,
            ErrorCode::UnsupportedVersion
        );
    }

    // Forward-compatible unknown fields accepted.
    {
        let mut entries = read_zip_entries(&base);
        for p in [
            "space.json",
            "documents/doc_1/document.json",
            "documents/doc_1/variants/en-US.json",
        ] {
            let (_, d) = entries.iter_mut().find(|(n, _)| n == p).unwrap();
            let mut v: Value = serde_json::from_slice(d).unwrap();
            v["futureOptionalField"] = json!("ok");
            *d = serde_json::to_vec(&v).unwrap();
            update_manifest_entry(&mut entries, p);
        }
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        mv["futureManifestFlag"] = json!(true);
        *m = serde_json::to_vec(&mv).unwrap();
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert!(open_archive_bytes(z, None).is_ok());
    }
}

#[test]
fn zip_bomb_and_resource_limits_enforced() {
    // 4 MiB all-zero Deflate bomb
    let bomb = vec![0u8; 4 << 20];
    let bomb_sha = sha256_hex(&bomb);
    let mut blobs = BTreeMap::new();
    blobs.insert(bomb_sha.clone(), bomb.clone());
    let mut bomb_input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
        space: None,
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_b".to_string(),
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
                title: "B".to_string(),
                audience: "Internal".to_string(),
                source_state: PackageContentMode::WorkingCopy,
                source_revision_no: None,
                body: simple_doc("b"),
            }],
        }],
        assets: vec![AssetEntry {
            original_id: "ast_bomb".to_string(),
            name: "bomb.bin".to_string(),
            media_type: "application/octet-stream".to_string(),
            byte_size: bomb.len() as u64,
            sha256: bomb_sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{bomb_sha}"),
        }],
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    };
    let (bomb_pkg, _) = write_package_bytes(&mut bomb_input).unwrap();
    assert_eq!(
        open_archive_bytes(bomb_pkg, None).err().unwrap().code,
        ErrorCode::TransferLimit
    );

    // 8 MiB + 1 asset write rejected
    let mut sw = StreamWriter::new(
        Cursor::new(Vec::new()),
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    assert_eq!(
        sw.write_blob_bytes(&vec![1u8; (DEFAULT_MAX_ASSET_BYTES as usize) + 1], 0)
            .unwrap_err()
            .code,
        ErrorCode::AssetTooLarge
    );

    // ReadOptions limits on base space package
    let (base, _) = build_base_space_pkg();
    assert_eq!(
        open_archive_bytes(
            base.clone(),
            Some(&ReadOptions {
                max_asset_bytes: 10,
                ..Default::default()
            })
        )
        .err()
        .unwrap()
        .code,
        ErrorCode::AssetTooLarge
    );
    assert_eq!(
        open_archive_bytes(
            base.clone(),
            Some(&ReadOptions {
                max_files: 3,
                ..Default::default()
            })
        )
        .err()
        .unwrap()
        .code,
        ErrorCode::TransferLimit
    );
    assert_eq!(
        open_archive_bytes(
            base.clone(),
            Some(&ReadOptions {
                max_metadata_bytes: 16,
                ..Default::default()
            })
        )
        .err()
        .unwrap()
        .code,
        ErrorCode::ValidationFailed
    );
    assert_eq!(
        open_archive_bytes(
            base,
            Some(&ReadOptions {
                max_kdoc_json_bytes: 128,
                ..Default::default()
            })
        )
        .err()
        .unwrap()
        .code,
        ErrorCode::ValidationFailed
    );

    // 11-level nested folder tree rejected
    let mut nodes = Vec::new();
    for depth in 1..=11 {
        let id = format!("fld_{depth}");
        let parent = if depth == 1 {
            None
        } else {
            Some(format!("fld_{}", depth - 1))
        };
        nodes.push(SpaceNode {
            original_id: id,
            kind: SpaceNodeKind::Folder,
            document_kind: None,
            parent_original_id: parent,
            position: 1,
            name: Some(format!("F{depth}")),
            slug: Some(format!("f-{depth}")),
            labels: BTreeMap::new(),
            document_id: None,
        });
    }
    let mut deep_input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Space,
            PackageScope::Full,
            PackageContentMode::WorkingCopy,
        ),
        space: Some(SpaceSnapshot {
            space: SpaceMetadata {
                original_id: "spc_deep".to_string(),
                name: "D".to_string(),
                slug: "d".to_string(),
                description: String::new(),
                default_audience: "Internal".to_string(),
                default_locale: Some("en-US".to_string()),
                cover_image_asset_id: None,
                owner_user_id: None,
                owner_team_id: None,
            },
            nodes,
        }),
        documents: Vec::new(),
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: Vec::new(),
        boards: Vec::new(),
        blobs: BTreeMap::new(),
        blob_streams: BTreeMap::new(),
    };
    assert_eq!(
        write_package_bytes(&mut deep_input).err().unwrap().code,
        ErrorCode::TransferLimit
    );
}

#[test]
fn v2_security_tamper_asset_limit_and_zip_bomb() {
    let payload = vec![b'A'; 2 << 20]; // 2 MiB highly compressible
    let sha = sha256_hex(&payload);
    let mut blobs = BTreeMap::new();
    blobs.insert(sha.clone(), payload.clone());
    let mut input = PackageInput {
        config: WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
        space: None,
        documents: vec![DocumentBundle {
            document: DocumentMetadata {
                original_id: "doc_v2".to_string(),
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
        }],
        assets: Vec::new(),
        drawings: Vec::new(),
        snippets: Vec::new(),
        files: vec![FileDocumentEntry {
            document_id: "doc_v2".to_string(),
            title: "File".to_string(),
            original_filename: "f.bin".to_string(),
            extension: ".bin".to_string(),
            declared_media_type: "application/octet-stream".to_string(),
            media_type: "application/octet-stream".to_string(),
            byte_size: payload.len() as u64,
            sha256: sha.clone(),
            note: None,
            blob_path: format!("blobs/{sha}"),
            source_state: PackageContentMode::WorkingCopy,
            source_version: 1,
        }],
        boards: Vec::new(),
        blobs,
        blob_streams: BTreeMap::new(),
    };
    let (v2_bytes, _) = write_package_bytes(&mut input).unwrap();
    assert!(open_archive_bytes(v2_bytes.clone(), None).is_ok());

    // V1 declaring resources/files.json rejected.
    {
        let mut entries = read_zip_entries(&v2_bytes);
        let (_, m) = entries.iter_mut().find(|(n, _)| n == "manifest.json").unwrap();
        let mut mv: Value = serde_json::from_slice(m).unwrap();
        mv["formatVersion"] = json!(1);
        mv["locales"] = json!(["en-US"]);
        *m = serde_json::to_vec(&mv).unwrap();
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Stored, None))
                .collect(),
        );
        let code = open_archive_bytes(z, None).err().unwrap().code;
        assert!(matches!(code, ErrorCode::ValidationFailed | ErrorCode::InvalidStructure));
    }

    // Tampered V2 file blob -> IntegrityFailed.
    {
        let blob_path = format!("blobs/{sha}");
        let mut entries = read_zip_entries(&v2_bytes);
        for (n, d) in &mut entries {
            if n == &blob_path {
                d[0] = b'B';
            }
        }
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Stored, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(z, None).err().unwrap().code,
            ErrorCode::IntegrityFailed
        );
    }

    // Deflated 2 MiB repeated 'A' V2 file blob -> zip bomb TransferLimit.
    {
        let entries = read_zip_entries(&v2_bytes);
        let z = pack_zip_entries(
            entries
                .into_iter()
                .map(|(n, d)| (n, d, CompressionMethod::Deflated, None))
                .collect(),
        );
        assert_eq!(
            open_archive_bytes(z, None).err().unwrap().code,
            ErrorCode::TransferLimit
        );
    }

    // V2 still enforces 8 MiB limit for KDoc assets.
    let big_asset = vec![b'X'; (DEFAULT_MAX_ASSET_BYTES as usize) + 1];
    let big_sha = sha256_hex(&big_asset);
    let mut sw = StreamWriter::new(
        Cursor::new(Vec::new()),
        WriterConfig::new(
            PackageKind::Document,
            PackageScope::Document,
            PackageContentMode::WorkingCopy,
        ),
    )
    .unwrap();
    sw.write_stored_blob(&big_sha, Cursor::new(big_asset.as_slice()), 0)
        .expect("stored file blob allowed up to 100 MiB");
    let asset_err = sw
        .write_assets(&[AssetEntry {
            original_id: "ast_big".to_string(),
            name: "big.bin".to_string(),
            media_type: "application/octet-stream".to_string(),
            byte_size: big_asset.len() as u64,
            sha256: big_sha.clone(),
            default_alt_text: None,
            folder_name: None,
            blob_path: format!("blobs/{big_sha}"),
        }])
        .unwrap_err();
    assert_eq!(asset_err.code, ErrorCode::AssetTooLarge);
}
