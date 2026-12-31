use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};
use std::path::PathBuf;

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use kdoc_transfer::*;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root exists")
}

#[test]
fn filename_sanitization_and_deduplication() {
    let (name, altered) = sanitize_filename("a/b:c*d?e\"f<g>h|i", "fallback");
    assert_eq!(name, "a-b-c-d-e-f-g-h-i");
    assert!(altered);

    let (res, altered) = sanitize_filename("CON", "fallback");
    assert_eq!(res, "CON_");
    assert!(altered);

    let (res, altered) = sanitize_filename("lpt1", "fallback");
    assert_eq!(res, "lpt1_");
    assert!(altered);

    let (res, altered) = sanitize_filename("...", "fallback");
    assert_eq!(res, "fallback");
    assert!(altered);

    let long_cn: String = std::iter::repeat_n('文', 130).collect();
    let (trimmed, altered) = sanitize_filename(&long_cn, "fb");
    assert_eq!(trimmed.chars().count(), MAX_FILENAME_RUNES);
    assert!(altered);

    let (asset, _) = sanitize_asset_filename("../../secret/MyPic.PNG", "fb", ".jpg");
    assert_eq!(asset, "MyPic.png");

    let mut dedup = NameDeduplicator::new();
    assert_eq!(dedup.allocate("Guide"), ("Guide".to_string(), false));
    assert_eq!(dedup.allocate("guide"), ("guide (2)".to_string(), true));
    assert_eq!(dedup.allocate("Guide"), ("Guide (3)".to_string(), true));
    assert_eq!(dedup.allocate_with_ext("a.png"), ("a.png".to_string(), false));
    assert_eq!(dedup.allocate_with_ext("A.png"), ("A (2).png".to_string(), true));
}

#[test]
fn labels_and_heading_numbering() {
    assert_eq!(primary_language_subtag("zh-CN"), "zh");
    assert!(is_chinese_locale("zh_TW"));
    assert!(!is_chinese_locale("en-US"));
    assert_eq!(callout_label("info", ""), "说明");
    assert_eq!(callout_label("danger", "en-US"), "Important");
    assert_eq!(callout_label("tip", "xx-YY"), "Tip");
    assert!(is_known_callout_label("信息"));
    assert!(is_known_callout_label("Danger"));
    assert!(is_known_callout_label("Hinweis"));

    assert_eq!(format_ordered_marker(1, 0), "1.");
    assert_eq!(format_ordered_marker(3, 0), "3.");
    assert_eq!(format_ordered_marker(1, 1), "a.");
    assert_eq!(format_ordered_marker(27, 1), "aa.");
    assert_eq!(format_ordered_marker(1, 2), "i.");
    assert_eq!(format_ordered_marker(4, 2), "iv.");
    assert_eq!(format_ordered_marker(4000, 2), "4000.");
    assert_eq!(format_ordered_marker(2, 3), "2.");

    let blocks = vec![
        ResolvedBlock {
            block_type: "heading".to_string(),
            id: "h1".to_string(),
            attrs: json!({"level": 1, "numbering": true}).as_object().unwrap().clone(),
            ..Default::default()
        },
        ResolvedBlock {
            block_type: "codeBlock".to_string(),
            id: "c1".to_string(),
            content: vec![ResolvedBlock {
                block_type: "heading".to_string(),
                id: "ignored".to_string(),
                attrs: json!({"level": 2, "numbering": true}).as_object().unwrap().clone(),
                ..Default::default()
            }],
            ..Default::default()
        },
        ResolvedBlock {
            block_type: "heading".to_string(),
            id: "h2".to_string(),
            attrs: json!({"level": 3, "numbering": true, "numberingStart": 5}).as_object().unwrap().clone(),
            ..Default::default()
        },
        ResolvedBlock {
            block_type: "heading".to_string(),
            id: "h3".to_string(),
            attrs: json!({"level": 3, "numbering": true}).as_object().unwrap().clone(),
            ..Default::default()
        },
    ];
    let nums = compute_heading_numbers(&blocks);
    assert_eq!(nums.get("h1").map(String::as_str), Some("1"));
    assert!(!nums.contains_key("ignored"));
    assert_eq!(nums.get("h2").map(String::as_str), Some("1.1.5"));
    assert_eq!(nums.get("h3").map(String::as_str), Some("1.1.6"));
}

#[test]
fn drawing_schema_text_dimensions_and_svg_security() {
    let valid_schema = r#"{"schemaVersion":1,"elements":[{"text":"Box A"},{"table":{"cells":[{"label":"Cell 1"}]}}],"edges":[{"labels":["connects","Box A"]}]}"#;
    let parsed = validate_drawing_schema(valid_schema).expect("valid v1 schema");
    assert_eq!(extract_drawing_text(&parsed), "Box A Cell 1 connects");
    assert!(validate_drawing_schema(r#"{"schemaVersion":2,"elements":[],"edges":[]}"#).is_err());
    assert!(validate_drawing_schema(r#"{"schemaVersion":1,"elements":[],"edges":[]} {}"#).is_err());

    assert_eq!(
        extract_svg_dimensions(br#"<svg width="240px" height="120px"></svg>"#),
        (240, 120)
    );
    assert_eq!(
        extract_svg_dimensions(br#"<svg viewBox="0 0 640 480" width="100%"></svg>"#),
        (640, 480)
    );
    assert_eq!(extract_svg_dimensions(br#"<svg></svg>"#), (800, 600));

    let valid_svg = b"\xef\xbb\xbf<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 100 50\"><style>.a { fill: #123456; }</style><rect class=\"a\" width=\"100\" height=\"50\"/></svg>";
    assert!(validate_drawing_svg(valid_svg).is_ok());
    assert!(is_well_formed_svg(valid_svg));

    let malicious_svgs: &[&[u8]] = &[
        br#"<svg><script>alert(1)</script></svg>"#,
        br#"<svg onclick="alert(1)"></svg>"#,
        br#"<svg on="x"></svg>"#,
        br#"<svg><a href="javascript:alert(1)"></a></svg>"#,
        br#"<svg><a href="vbscript:msgbox(1)"></a></svg>"#,
        br#"<svg><a href="data:text/html,<script>"></a></svg>"#,
        br#"<svg><foreignObject></foreignObject></svg>"#,
        br#"<svg></svg><svg></svg>"#,
        br#"noise<svg></svg>"#,
        br#"<svg></svg>noise"#,
        br#"<svg>"#,
        br#"<svg></svg><!DOCTYPE html>"#,
        br#"<svg></svg><?xml version="1.0"?>"#,
        br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg>&xxe;</svg>"#,
        br#"<svg><image href="https://evil.example/a.png"/></svg>"#,
        br#"<svg><image href="http://evil.example/a.png"/></svg>"#,
        b"<svg><style>@im\nport url(x);</style></svg>",
        br#"<svg><style>@import "evil.css";</style></svg>"#,
        br#"<svg><style>.a{background:url(http://evil.example/b)}</style></svg>"#,
        br#"<?xml-stylesheet href="http://evil.example/a.xsl"?><svg></svg>"#,
        br#"<?xml-stylesheet href="javascript:alert(1)"?><svg></svg>"#,
        br#"<svg><text>java script:alert(1)</text></svg>"#,
        br#"<svg style="@import 'x'"></svg>"#,
        br#"<rect/>"#,
    ];
    for (idx, payload) in malicious_svgs.iter().enumerate() {
        assert!(
            validate_drawing_svg(payload).is_err(),
            "malicious SVG #{idx} should have been rejected: {:?}",
            String::from_utf8_lossy(payload)
        );
    }
}

#[test]
fn bundle_permission_trimming_lifting_and_container_paths() {
    let simple_doc = |id: &str, text: &str| DocumentContent {
        document_id: id.to_string(),
        locale: "zh-CN".to_string(),
        title: format!("Doc {id}"),
        slug: id.to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [{"type": "paragraph", "id": format!("p_{id}"), "content": [{"type": "text", "text": text}]}]
        }),
    };

    let input = SpaceBundleInput {
        space_id: "sp1".to_string(),
        space_name: "Docs".to_string(),
        locale: "zh-CN".to_string(),
        content_mode: ContentMode::LatestDraft,
        roots: vec![
            TreeNodeInput {
                id: "empty-folder".to_string(),
                kind: NodeKind::Folder,
                title: "Empty".to_string(),
                position: 0,
                children: vec![TreeNodeInput {
                    id: "secret-only".to_string(),
                    kind: NodeKind::Document,
                    title: "Secret".to_string(),
                    document_id: "d-secret".to_string(),
                    readable: false,
                    content: Some(simple_doc("d-secret", "hidden")),
                    ..Default::default()
                }],
                ..Default::default()
            },
            TreeNodeInput {
                id: "parent-unreadable".to_string(),
                kind: NodeKind::Document,
                title: "HiddenParent".to_string(),
                document_id: "d-hidden".to_string(),
                readable: false,
                position: 1,
                children: vec![TreeNodeInput {
                    id: "lifted-child".to_string(),
                    kind: NodeKind::Document,
                    title: "Lifted".to_string(),
                    document_id: "d-lifted".to_string(),
                    readable: true,
                    content: Some(simple_doc("d-lifted", "visible")),
                    ..Default::default()
                }],
                ..Default::default()
            },
            TreeNodeInput {
                id: "guide".to_string(),
                kind: NodeKind::Document,
                title: "Guide".to_string(),
                document_id: "d-guide".to_string(),
                readable: true,
                position: 2,
                content: Some(DocumentContent {
                    document_id: "d-guide".to_string(),
                    locale: "zh-CN".to_string(),
                    title: "Guide".to_string(),
                    slug: "guide".to_string(),
                    revision: Some(1),
                    body: json!({
                        "schema": "kdoc",
                        "version": 1,
                        "type": "document",
                        "content": [
                            {"type": "snippetRef", "id": "sr1", "attrs": {"snippetId": "sn1", "revision": 1}},
                            {"type": "documentRef", "id": "dr1", "attrs": {"documentId": "d-secret", "blockId": "b1"}}
                        ]
                    }),
                }),
                children: vec![TreeNodeInput {
                    id: "setup".to_string(),
                    kind: NodeKind::Document,
                    title: "Setup".to_string(),
                    document_id: "d-setup".to_string(),
                    readable: true,
                    content: Some(simple_doc("d-setup", "setup")),
                    ..Default::default()
                }],
                ..Default::default()
            },
            TreeNodeInput {
                id: "board1".to_string(),
                kind: NodeKind::Document,
                title: "Board".to_string(),
                document_id: "d-board".to_string(),
                document_kind: "board".to_string(),
                readable: true,
                position: 3,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let mut resolver = MemoryResolver::default();
    // Self-recursive snippet should trigger cycle guard cleanly without panicking.
    resolver.snippets.insert(
        ("sn1".to_string(), 1),
        SnippetContent {
            snippet_id: "sn1".to_string(),
            revision: 1,
            locale: "zh-CN".to_string(),
            blocks: vec![json!({"type": "snippetRef", "id": "sr_inner", "attrs": {"snippetId": "sn1", "revision": 1}})],
        },
    );

    let bundle = build_space_bundle(&input, &resolver).expect("bundle builds");
    assert_eq!(bundle.document_count, 3);
    assert_eq!(bundle.skipped_non_kdoc_count, 1);
    assert!(!bundle.doc_index_by_id.contains_key("d-hidden"));
    assert!(!bundle.doc_index_by_id.contains_key("d-secret"));
    assert_eq!(
        bundle.document_by_id("d-lifted").unwrap().file_path(".md"),
        "Doc d-lifted.md"
    );
    assert_eq!(
        bundle.document_by_id("d-guide").unwrap().file_path(".md"),
        "Guide/Guide.md"
    );
    assert_eq!(
        bundle.document_by_id("d-setup").unwrap().file_path(".md"),
        "Guide/Doc d-setup.md"
    );
    let guide_blocks = &bundle.document_by_id("d-guide").unwrap().resolved_blocks;
    assert!(guide_blocks[0].snippet_blocks[0].unavailable);
    assert!(guide_blocks[1].unavailable);
    assert_eq!(guide_blocks[1].placeholder_text, "引用内容不可用");
    assert!(bundle.warning_codes().contains(&ExportWarningCode::NonKdocSkipped));
    assert!(bundle.warning_codes().contains(&ExportWarningCode::SnippetUnavailable));
    assert!(bundle.warning_codes().contains(&ExportWarningCode::DocumentRefUnavailable));
    // Verify no empty folder leaked into tree.
    assert!(!bundle.tree.iter().any(|item| matches!(item, ExportTreeItem::Folder { .. })));
}

#[test]
fn id_inherit_canonical_matrix_and_lis() {
    let fixture_raw = std::fs::read_to_string(
        repo_root().join("packages/kdoc-tiptap/fixtures/canonical-normalization-cases.json"),
    )
    .expect("read canonical normalization fixture");
    let fixture: Value = serde_json::from_str(&fixture_raw).expect("parse fixture");
    let cases = fixture["entries"].as_array().expect("entries array");
    for case in cases {
        let name = case["name"].as_str().unwrap_or("");
        let a = case["leftBlock"].as_object().expect("leftBlock object");
        let b = case["rightBlock"].as_object().expect("rightBlock object");
        let expect_equal = case["expectEqual"].as_bool().expect("expectEqual bool");
        let sig_a = canonical_block_signature(a);
        let sig_b = canonical_block_signature(b);
        assert_eq!(
            sig_a == sig_b,
            expect_equal,
            "canonical case {name:?} mismatch:\n  a={sig_a}\n  b={sig_b}"
        );
    }

    // Rich document blocks should produce non-empty stable signatures and survive self-inherit.
    let rich_raw =
        std::fs::read_to_string(repo_root().join("schema/kdoc/fixtures/rich-document.json"))
            .expect("read rich document");
    let rich: Value = serde_json::from_str(&rich_raw).expect("parse rich doc");
    let rich_clone = rich.clone();
    let inherited = inherit_block_ids(&rich, &rich_clone);
    assert_eq!(inherited, rich);
    for blk in rich["content"].as_array().unwrap() {
        let sig = canonical_block_signature(blk.as_object().unwrap());
        assert!(!sig.is_empty());
    }

    // Pinned + ExternalUsedIDs + PositionalFallback.
    let existing = json!({
        "schema": "kdoc", "version": 1,
        "content": [
            {"type": "paragraph", "id": "old-a", "content": [{"type": "text", "text": "alpha beta"}]},
            {"type": "paragraph", "id": "old-b", "content": [{"type": "text", "text": "gamma delta"}]}
        ]
    });
    let imported = json!({
        "schema": "kdoc", "version": 1,
        "content": [
            {"type": "paragraph", "id": "imp-1", "content": [{"type": "text", "text": "completely rewritten text"}]},
            {"type": "paragraph", "id": "imp-2", "content": [{"type": "text", "text": "brand new paragraph"}]}
        ]
    });
    let mut opts = InheritBlockIdOptions {
        positional_fallback: true,
        ..Default::default()
    };
    opts.pinned_right_to_left_id.insert(0, "old-b".to_string());
    opts.external_used_ids = HashSet::from(["b_imp_1".to_string()]);
    let res = inherit_block_ids_with_options(&existing, &imported, &opts);
    assert_eq!(res["content"][0]["id"], "old-b");
    // Skeleton anchor (1, 0) separates old-a (left=0) from imp-2 (right=1), so imp-2
    // receives a fresh ID skipping external_used_ids={"b_imp_1"}.
    assert_eq!(res["content"][1]["id"], "b_imp_2");
    assert_eq!(imported["content"][0]["id"], "imp-1", "input must stay immutable");

    // When pinned in-order (right=0 -> left=0), gap (0,0)-(nL,nR) pairs imp-2 with old-b.
    let mut opts_in_order = InheritBlockIdOptions {
        positional_fallback: true,
        ..Default::default()
    };
    opts_in_order.pinned_right_to_left_id.insert(0, "old-a".to_string());
    let res_in_order = inherit_block_ids_with_options(&existing, &imported, &opts_in_order);
    assert_eq!(res_in_order["content"][0]["id"], "old-a");
    assert_eq!(res_in_order["content"][1]["id"], "old-b");

    // Bigram Dice edge cases.
    assert_eq!(bigram_dice_similarity("", "   "), 1.0);
    assert_eq!(bigram_dice_similarity("a", "b"), 0.0);
    assert_eq!(bigram_dice_similarity("你好世界", "你好世界"), 1.0);
    assert!(bigram_dice_similarity("你好世界啊", "你好世界呀") > 0.45);

    // Random LIS parity against brute-force O(N^2) DP.
    let mut seed: u64 = 0x1234_5678_9abc_def0;
    let mut next_u = || -> usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 33) % 25) as usize
    };
    for _ in 0..30 {
        let pairs: Vec<IndexPair> = (0..20)
            .map(|_| IndexPair {
                left: next_u(),
                right: next_u(),
                score: 0.0,
                dist: 0,
            })
            .collect();
        let fast = longest_increasing_index_pairs(&pairs);
        let mut sorted = pairs.clone();
        sorted.sort_by(|a, b| a.left.cmp(&b.left).then_with(|| b.right.cmp(&a.right)));
        let mut dp = vec![1usize; sorted.len()];
        for i in 0..sorted.len() {
            for j in 0..i {
                if sorted[j].left < sorted[i].left && sorted[j].right < sorted[i].right {
                    dp[i] = dp[i].max(dp[j] + 1);
                }
            }
        }
        let expected_len = dp.into_iter().max().unwrap_or(0);
        assert_eq!(fast.len(), expected_len);
        for w in fast.windows(2) {
            assert!(w[0].left < w[1].left && w[0].right < w[1].right);
        }
    }
}

#[test]
fn imgfp_dhash_versions_and_sample_asset_parity() {
    assert!(within_decode_limits(16_384, 1));
    assert!(within_decode_limits(5_000, 5_000));
    assert!(!within_decode_limits(16_385, 1));
    assert!(!within_decode_limits(5_001, 5_000));

    let v1 = format_dhash(&DHashVersion::V1, 0x0000_0060_6060_0000);
    assert_eq!(v1, "0000006060600000");
    let v2r = format_dhash(&DHashVersion::V2Resvg, 0x2449_2723_2323_2449);
    assert_eq!(v2r, "v2:resvg:2449272323232449");
    let v2c = format_dhash(&DHashVersion::V2Canvas, 0x2449_2723_2323_2449);
    assert_eq!(v2c, "v2:canvas:2449272323232449");
    assert_eq!(parse_dhash(&v2r).unwrap().version, DHashVersion::V2Resvg);
    assert_eq!(dhash_hamming_distance(&v2r, "2449272323232449"), Some(0));

    #[cfg(feature = "raster-image")]
    {
        let png_bytes =
            std::fs::read(repo_root().join("transfer/docxroundtrip/testdata/sample-asset.png"))
                .expect("read sample-asset.png");
        assert_eq!(sniff_import_image_media_type(&png_bytes, "a.png"), Some("image/png"));
        let (w, h, dhash) =
            imgfp::raster::compute_raster_fingerprint_v1(&png_bytes, "image/png")
                .expect("compute sample asset dhash");
        assert_eq!((w, h), (240, 120));
        assert_eq!(dhash, "0000006060600000");
    }

    // Smoke-test straight RGBA premultiplication edge case (alpha=127 vs 255).
    let mut px = vec![0u8; 9 * 8 * 4];
    for y in 0..8 {
        for x in 0..9 {
            let off = (y * 9 + x) * 4;
            px[off] = (x as u8) * 28;
            px[off + 1] = (x as u8) * 28;
            px[off + 2] = (x as u8) * 28;
            px[off + 3] = if x % 2 == 0 { 127 } else { 255 };
        }
    }
    assert_eq!(compute_dhash_v1_straight_rgba(9, 8, &px).len(), 16);
}

#[cfg(feature = "zip")]
#[test]
fn zipbomb_guards_ratio_and_size_limits() {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("bomb.txt", opts).unwrap();
        zw.write_all(&vec![0u8; 4 << 20]).unwrap();
        zw.start_file("normal.bin", opts).unwrap();
        let pseudo: Vec<u8> = (0..(256 << 10)).map(|i| ((i * 31 + 17) % 251) as u8).collect();
        zw.write_all(&pseudo).unwrap();
        zw.finish().unwrap();
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();

    {
        let mut bomb = archive.by_name("bomb.txt").unwrap();
        let err = read_zip_entry_bounded(&mut bomb, 10 << 20, 20, ZIP_BOMB_RATIO_THRESHOLD)
            .expect_err("bomb should trip ratio cap");
        assert!(matches!(err, TransferError::ZipExpansionTooLarge { .. }));
    }
    {
        let mut normal = archive.by_name("normal.bin").unwrap();
        let err = read_zip_entry_bounded(&mut normal, 64 << 10, 20, ZIP_BOMB_RATIO_THRESHOLD)
            .expect_err("normal file should trip size cap");
        assert!(matches!(err, TransferError::ZipEntryTooLarge { .. }));
    }
    {
        let mut bomb = archive.by_name("bomb.txt").unwrap();
        let mut sink = std::io::sink();
        let err = copy_zip_entry_bounded(&mut sink, &mut bomb, None, 20, ZIP_BOMB_RATIO_THRESHOLD)
            .expect_err("unbounded copy should still trip ratio cap");
        assert!(matches!(err, TransferError::ZipExpansionTooLarge { .. }));
    }
}

#[test]
fn nesting_normalize_and_validator_smoke() {
    let mut doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "table",
                "id": "t1",
                "content": [{
                    "type": "tableRow", "id": "r1",
                    "content": [{
                        "type": "tableCell", "id": "c1",
                        "content": [{
                            "type": "table", "id": "t2",
                            "content": [{"type": "tableRow", "id": "r2", "content": [{"type": "tableCell", "id": "c2", "content": [{"type": "paragraph", "id": "p2", "content": [{"type": "text", "text": "inner"}]}]}]}]
                        }]
                    }]
                }]
            }
        ]
    });
    let mut ids = BlockIdAllocator::with_used(HashMap::<String, bool>::new().into_keys());
    let stats = normalize_kdoc_nesting(&mut doc, &mut ids);
    assert_eq!(stats.flattened_nested_tables, 1);
    normalize_kdoc_arrays(&mut doc);
    validate_kdoc_body(&doc).expect("normalized doc passes formal validation");
}
