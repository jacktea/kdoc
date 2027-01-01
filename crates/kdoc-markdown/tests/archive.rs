#![cfg(feature = "archive")]

use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use kdoc_markdown::{
    ArchiveParseOptions, RenderOptions, SpaceZipOptions, export_single_document, export_space_zip,
    parse_archive, parse_archive_reader, parse_archive_shared,
};
use kdoc_transfer::{
    ContentMode, DocumentContent, ExportAsset, ExportDrawing, ImportArchiveState,
    ImportBlockingCode, ImportWarningCode, MemoryResolver, NodeKind, NoopResolver,
    SpaceBundleInput, TreeNodeInput, build_single_document_bundle, build_space_bundle, sha256_hex,
};

fn sample_png() -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read(root.join("transfer/docxroundtrip/testdata/sample-asset.png"))
        .expect("sample-asset.png exists")
}

#[test]
fn single_document_export_plain_md_vs_zip_with_media() {
    let plain = DocumentContent {
        document_id: "d1".to_string(),
        locale: "en-US".to_string(),
        title: "Hello".to_string(),
        slug: "hello".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [{"type": "heading", "id": "h1", "attrs": {"level": 1}, "content": [{"type": "text", "text": "Hello"}]}]
        }),
    };
    let mut bundle = build_single_document_bundle(&plain, &NoopResolver).unwrap();
    let res = export_single_document(&mut bundle, &RenderOptions::default()).unwrap();
    assert!(!res.is_zip);
    assert_eq!(res.filename, "Hello.md");
    assert_eq!(res.media_type, "text/markdown; charset=utf-8");
    assert_eq!(String::from_utf8(res.data).unwrap(), "# Hello\n");

    let with_media = DocumentContent {
        document_id: "d2".to_string(),
        locale: "en-US".to_string(),
        title: "Visual".to_string(),
        slug: "visual".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                {"type": "image", "id": "img1", "attrs": {"assetId": "a1", "altText": "Diagram"}},
                {"type": "drawingBlock", "id": "drw1", "attrs": {"drawingId": "dr1", "version": 1, "title": "Flow"}}
            ]
        }),
    };
    let mut resolver = MemoryResolver::default();
    resolver.assets.insert(
        "a1".to_string(),
        ExportAsset {
            asset_id: "a1".to_string(),
            filename: "arch.png".to_string(),
            media_type: "image/png".to_string(),
            data: sample_png(),
            ..Default::default()
        },
    );
    resolver.drawings.insert(
        ("dr1".to_string(), 1),
        ExportDrawing {
            drawing_id: "dr1".to_string(),
            version: 1,
            title: "Flow".to_string(),
            svg_data: br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50"/></svg>"#.to_vec(),
            schema_data: br#"{"schemaVersion":1,"elements":[{"text":"Start"}],"edges":[]}"#.to_vec(),
            ..Default::default()
        },
    );
    let mut bundle = build_single_document_bundle(&with_media, &resolver).unwrap();
    let res = export_single_document(&mut bundle, &RenderOptions::default()).unwrap();
    assert!(res.is_zip);
    assert_eq!(res.filename, "Visual.zip");

    let mut za = ZipArchive::new(Cursor::new(res.data)).unwrap();
    let names: Vec<String> = (0..za.len())
        .map(|i| za.by_index(i).unwrap().name().to_string())
        .collect();
    assert!(names.contains(&"Visual.md".to_string()));
    assert!(names.contains(&"assets/arch.png".to_string()));
    assert!(names.contains(&"assets/drawings/dr1-v1.svg".to_string()));
    // Single-document export intentionally omits .drawing.json.
    assert!(!names.iter().any(|n| n.ends_with(".drawing.json")));
    let dt = za.by_name("Visual.md").unwrap().last_modified().unwrap();
    assert_eq!((dt.year(), dt.month(), dt.day()), (2026, 1, 1));
}

#[test]
fn space_zip_roundtrip_folding_links_drawings_and_skip_image_bytes() {
    let png = sample_png();
    let png_for_stream = png.clone();
    let mut resolver = MemoryResolver::default();
    resolver.assets.insert(
        "a1".to_string(),
        ExportAsset {
            asset_id: "a1".to_string(),
            filename: "arch.png".to_string(),
            media_type: "image/png".to_string(),
            open_stream: Some(Arc::new(move || {
                Ok(Box::new(Cursor::new(png_for_stream.clone())))
            })),
            ..Default::default()
        },
    );
    resolver.drawings.insert(
        ("dr1".to_string(), 2),
        ExportDrawing {
            drawing_id: "dr1".to_string(),
            version: 2,
            title: "System | Map".to_string(),
            svg_data: br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80"/></svg>"#.to_vec(),
            schema_data: br#"{"schemaVersion":1,"elements":[{"text":"API"}],"edges":[]}"#.to_vec(),
            ..Default::default()
        },
    );

    let input = SpaceBundleInput {
        space_id: "sp1".to_string(),
        space_name: "Handbook".to_string(),
        locale: "zh-CN".to_string(),
        content_mode: ContentMode::LatestDraft,
        roots: vec![TreeNodeInput {
            id: "guide".to_string(),
            kind: NodeKind::Document,
            title: "Guide".to_string(),
            document_id: "doc-guide".to_string(),
            position: 0,
            content: Some(DocumentContent {
                document_id: "doc-guide".to_string(),
                locale: "zh-CN".to_string(),
                title: "Guide".to_string(),
                slug: "guide".to_string(),
                revision: Some(1),
                body: json!({
                    "schema": "kdoc",
                    "version": 1,
                    "type": "document",
                    "content": [
                        {"type": "heading", "id": "h1", "attrs": {"level": 1}, "content": [{"type": "text", "text": "Guide"}]},
                        {"type": "paragraph", "id": "p1", "content": [
                            {"type": "text", "text": "See "},
                            {"type": "text", "text": "Setup", "marks": [{"type": "documentLink", "attrs": {"occurrenceId": "occ_1", "documentId": "doc-setup", "blockId": "h-pre"}}]},
                            {"type": "text", "text": " and "},
                            {"type": "text", "text": "External", "marks": [{"type": "documentLink", "attrs": {"occurrenceId": "occ_2", "documentId": "doc-outside"}}]}
                        ]},
                        {"type": "image", "id": "img1", "attrs": {"assetId": "a1", "altText": "Arch"}},
                        {"type": "drawingBlock", "id": "drw1", "attrs": {"drawingId": "dr1", "version": 2, "title": "System | Map"}}
                    ]
                }),
            }),
            children: vec![TreeNodeInput {
                id: "setup".to_string(),
                kind: NodeKind::Document,
                title: "Setup".to_string(),
                document_id: "doc-setup".to_string(),
                position: 0,
                content: Some(DocumentContent {
                    document_id: "doc-setup".to_string(),
                    locale: "zh-CN".to_string(),
                    title: "Setup".to_string(),
                    slug: "setup".to_string(),
                    revision: Some(1),
                    body: json!({
                        "schema": "kdoc",
                        "version": 1,
                        "type": "document",
                        "content": [
                            {"type": "heading", "id": "h-pre", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Prerequisites"}]}
                        ]
                    }),
                }),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };

    let mut bundle = build_space_bundle(&input, &resolver).unwrap();
    let mut progress = Vec::new();
    let mut on_prog = |cur: usize, total: usize| progress.push((cur, total));
    let mut zip_opts = SpaceZipOptions {
        render: RenderOptions::default(),
        on_progress: Some(&mut on_prog),
    };
    let exported = export_space_zip(&mut bundle, &mut zip_opts).unwrap();
    assert_eq!(exported.filename, "Handbook-markdown.zip");
    assert_eq!(progress, vec![(1, 2), (2, 2)]);

    // Verify exported Guide/Guide.md rewrites cross-doc link and omits out-of-scope doc ID.
    let mut za = ZipArchive::new(Cursor::new(&exported.data)).unwrap();
    let mut guide_md = String::new();
    za.by_name("Guide/Guide.md")
        .unwrap()
        .read_to_string(&mut guide_md)
        .unwrap();
    assert!(guide_md.contains("[Setup](./Setup.md#prerequisites)"));
    assert!(!guide_md.contains("doc-outside"));
    assert!(guide_md.contains("../assets/arch.png"));
    assert!(guide_md.contains("<!-- docfabric:drawing "));
    assert!(za.by_name("assets/drawings/dr1-v2.drawing.json").is_ok());

    // Round-trip import with SkipImageBytes=true + lazy read_image_bytes.
    let parsed = parse_archive(
        &exported.data,
        &ArchiveParseOptions {
            skip_image_bytes: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(parsed.state, ImportArchiveState::Ready);
    assert_eq!(parsed.document_count, 2);
    assert_eq!(parsed.link_stats.relative_total, 1);
    assert_eq!(parsed.link_stats.resolved, 1);
    assert_eq!(parsed.tree.len(), 1);
    assert!(parsed.tree[0].directory_folded);
    assert_eq!(parsed.tree[0].children.len(), 1);
    assert_eq!(parsed.drawings.len(), 1);
    assert_eq!(parsed.image_count, 1);
    assert!(parsed.image_bytes.is_empty());
    let loaded_img = parsed
        .read_image_bytes(&parsed.images[0].placeholder_asset_id, 10 << 20)
        .unwrap();
    assert_eq!(loaded_img, png);

    let preview = parsed.to_archive_import_preview(Some("job-1"), Some("2026-12-31T00:00:00Z"));
    assert_eq!(preview.format, "archive_markdown");
    assert_eq!(preview.preview_job_id.as_deref(), Some("job-1"));
}

#[test]
fn archive_five_layer_defenses_order_preservation_and_malicious_svg() {
    // 1. Path traversal + system file ignored.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("../evil.md", opts).unwrap();
        zw.write_all(b"# evil").unwrap();
        zw.start_file("ok.md", opts).unwrap();
        zw.write_all(b"# ok").unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Blocked);
    assert!(
        res.blocking_errors
            .iter()
            .any(|e| e.code == ImportBlockingCode::ImportArchiveUnsafe)
    );

    // 2. Non-alphabetical ZIP order + README title fallback + system file ignored + empty dir warning.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("__MACOSX/._junk", opts).unwrap();
        zw.write_all(b"x").unwrap();
        zw.start_file("z-first.md", opts).unwrap();
        zw.write_all(b"# Z First\n").unwrap();
        zw.start_file("a-second.md", opts).unwrap();
        zw.write_all(b"# A Second\n").unwrap();
        zw.start_file("Chapter/README.md", opts).unwrap();
        zw.write_all(b"Body without heading\n").unwrap();
        zw.add_directory("EmptyDir/", opts).unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Ready);
    assert_eq!(res.ordered_docs[0].entry_path, "z-first.md");
    assert_eq!(res.ordered_docs[1].entry_path, "a-second.md");
    assert_eq!(res.tree[2].title, "Chapter");
    assert!(res.tree[2].directory_folded);
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::SystemFileIgnored)
    );
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::EmptyFolderSkipped)
    );

    // 3. Tree depth exceeded (11 levels).
    let deep_path = "d1/d2/d3/d4/d5/d6/d7/d8/d9/d10/leaf.md";
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        zw.start_file(deep_path, SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"# too deep").unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Blocked);
    assert!(
        res.blocking_errors
            .iter()
            .any(|e| e.code == ImportBlockingCode::ImportTreeDepthExceeded)
    );

    // 4. ZIP bomb ratio guard.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("bomb.md", opts).unwrap();
        zw.write_all(&vec![b'a'; 2 << 20]).unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Blocked);
    assert!(
        res.blocking_errors
            .iter()
            .any(|e| e.code == ImportBlockingCode::ImportArchiveUnsafe)
    );

    // 5. Malicious paired drawing SVG rejected & degraded with image_unavailable warning.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("doc.md", opts).unwrap();
        zw.write_all(b"![Bad](./assets/drawings/d1.svg)\n").unwrap();
        zw.start_file("assets/drawings/d1.svg", opts).unwrap();
        zw.write_all(br#"<svg><script>alert(1)</script></svg>"#)
            .unwrap();
        zw.start_file("assets/drawings/d1.drawing.json", opts)
            .unwrap();
        zw.write_all(br#"{"schemaVersion":1,"elements":[],"edges":[]}"#)
            .unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Ready);
    assert!(res.drawings.is_empty());
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::ImageUnavailable)
    );

    // 6. `.hidden/../evil.md` must be blocked as unsafe rather than silently ignored.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file(".hidden/../evil.md", opts).unwrap();
        zw.write_all(b"# evil").unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Blocked);
    assert!(
        res.blocking_errors
            .iter()
            .any(|e| e.code == ImportBlockingCode::ImportArchiveUnsafe)
    );

    // 7. Legitimate filenames containing consecutive dots (`a..b.md`) are accepted.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("a..b.md", opts).unwrap();
        zw.write_all(b"# Double Dot\n").unwrap();
        zw.finish().unwrap();
    }
    let res = parse_archive(buf.get_ref(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(res.state, ImportArchiveState::Ready);
    assert_eq!(res.ordered_docs.len(), 1);
    assert_eq!(res.ordered_docs[0].entry_path, "a..b.md");
}

struct CountingReader {
    inner: Cursor<Vec<u8>>,
    bytes_read: Arc<AtomicU64>,
}

impl Read for CountingReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.bytes_read.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl Seek for CountingReader {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

fn build_multi_image_zip(img1: &[u8], img2: &[u8]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        zw.start_file("doc.md", opts).unwrap();
        zw.write_all(b"# Gallery\n\n![One](./assets/one.png)\n\n![Two](./assets/two.png)\n")
            .unwrap();
        zw.start_file("assets/one.png", opts).unwrap();
        zw.write_all(img1).unwrap();
        zw.start_file("assets/two.png", opts).unwrap();
        zw.write_all(img2).unwrap();
        zw.finish().unwrap();
    }
    buf.into_inner()
}

#[test]
fn parse_archive_reader_streams_file_and_shared_arc_lazily() {
    let png1 = sample_png();
    let mut png2 = sample_png();
    png2.extend(vec![0u8; 4096]);
    let raw_zip = build_multi_image_zip(&png1, &png2);
    let tmp_path = std::env::temp_dir().join(format!(
        "kdoc-md-lazy-stream-{}.zip",
        std::process::id()
    ));
    std::fs::write(&tmp_path, &raw_zip).unwrap();

    let file = std::fs::File::open(&tmp_path).unwrap();
    let parsed = parse_archive_reader(
        file,
        raw_zip.len() as u64,
        None,
        &ArchiveParseOptions {
            skip_image_bytes: true,
            ..Default::default()
        },
    )
    .unwrap();
    let _ = std::fs::remove_file(&tmp_path);

    assert_eq!(parsed.state, ImportArchiveState::Ready);
    assert_eq!(parsed.image_count, 2);
    assert!(parsed.image_bytes.is_empty());
    assert_eq!(parsed.source_sha256, sha256_hex(&raw_zip));

    // Verify cloning ParsedArchive shares the streaming ZIP handle cleanly and reads O(1).
    let cloned = parsed.clone();
    let id1 = &parsed.images[0].placeholder_asset_id;
    let id2 = &parsed.images[1].placeholder_asset_id;
    assert_eq!(parsed.read_image_bytes(id1, 1 << 20).unwrap(), png1);
    assert_eq!(cloned.read_image_bytes(id2, 1 << 20).unwrap(), png2);
    assert!(parsed.read_image_bytes(id2, 128).is_err());

    // Zero-copy Arc<[u8]> entry point.
    let shared = parse_archive_shared(
        Arc::<[u8]>::from(raw_zip.as_slice()),
        &ArchiveParseOptions {
            skip_image_bytes: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(shared.state, ImportArchiveState::Ready);
    assert!(shared.image_bytes.is_empty());
    assert_eq!(shared.read_image_bytes(id1, 1 << 20).unwrap(), png1);
    assert_eq!(shared.read_image_bytes(id2, 1 << 20).unwrap(), png2);
}

#[test]
fn parse_archive_reader_does_not_buffer_full_zip_in_memory() {
    let mut big_png1 = sample_png();
    big_png1.extend(vec![0x5Au8; 128 << 10]);
    let mut big_png2 = sample_png();
    big_png2.extend(vec![0xA5u8; 128 << 10]);
    let raw_zip = build_multi_image_zip(&big_png1, &big_png2);
    let zip_len = raw_zip.len() as u64;
    let sha = sha256_hex(&raw_zip);

    let counter = Arc::new(AtomicU64::new(0));
    let reader = CountingReader {
        inner: Cursor::new(raw_zip),
        bytes_read: Arc::clone(&counter),
    };
    let parsed = parse_archive_reader(
        reader,
        zip_len,
        Some(&sha),
        &ArchiveParseOptions {
            skip_image_bytes: true,
            ..Default::default()
        },
    )
    .unwrap();

    // Old implementation did an extra full `read_to_end` pass before opening ZipArchive
    // (causing >2x zip_len reads). Streaming reads only ~1x during validation/sniffing.
    let read_during_parse = counter.load(Ordering::Relaxed);
    assert!(
        read_during_parse < (zip_len * 3) / 2,
        "expected streaming parse without full-zip buffering, read {read_during_parse} bytes for {zip_len}-byte zip"
    );
    assert_eq!(parsed.state, ImportArchiveState::Ready);
    assert!(parsed.image_bytes.is_empty());
    let id1 = &parsed.images[0].placeholder_asset_id;
    assert_eq!(parsed.read_image_bytes(id1, 1 << 20).unwrap(), big_png1);
}
