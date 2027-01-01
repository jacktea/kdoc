#![recursion_limit = "256"]

use std::collections::HashMap;
use std::io::{Cursor, Read};

use kdoc_epub::{
    EpubError, MEDIA_TYPE, Options, export_single_document, export_space,
    export_space_with_resolver, latex_to_mathml,
};
use kdoc_transfer::{
    ApiRefInfo, ContentMode, CoverImageMode, DocumentContent, DocumentRefContent, EpubOptions,
    ExportAsset, ExportDrawing, ExportWarningCode, MemoryResolver, MermaidRender,
    NodeKind, SnippetContent, SpaceBundleInput, TransferError, TreeNodeInput, TriState,
    build_space_bundle, mermaid_code_sha256,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::{Value, json};
use zip::{CompressionMethod, ZipArchive};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

const SIMPLE_SVG: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80"><rect x="4" y="4" width="112" height="72" fill="#3b82f6"/></svg>"##;

fn read_epub_entries(data: &[u8]) -> (Vec<String>, HashMap<String, Vec<u8>>, CompressionMethod) {
    let mut zr = ZipArchive::new(Cursor::new(data)).expect("valid zip");
    let mut names = Vec::with_capacity(zr.len());
    let mut map = HashMap::with_capacity(zr.len());
    let mut first_method = CompressionMethod::Deflated;
    for i in 0..zr.len() {
        let mut f = zr.by_index(i).expect("zip entry");
        if i == 0 {
            first_method = f.compression();
        }
        let name = f.name().to_string();
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).expect("read zip entry");
        names.push(name.clone());
        map.insert(name, buf);
    }
    (names, map, first_method)
}

fn assert_all_xml_valid(entries: &HashMap<String, Vec<u8>>) {
    for (name, bytes) in entries {
        if !(name.ends_with(".xml")
            || name.ends_with(".opf")
            || name.ends_with(".ncx")
            || name.ends_with(".xhtml"))
        {
            continue;
        }
        let mut reader = Reader::from_reader(bytes.as_slice());
        reader.config_mut().check_end_names = true;
        let mut buf = Vec::new();
        let mut depth = 0usize;
        loop {
            buf.clear();
            match reader.read_event_into(&mut buf) {
                Ok(Event::Start(_)) => depth += 1,
                Ok(Event::End(_)) => {
                    assert!(depth > 0, "unexpected end tag in {name}");
                    depth -= 1;
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(e) => panic!("invalid XML in {name}: {e}"),
            }
        }
        assert_eq!(depth, 0, "unclosed elements in {name}");
    }
}

fn has_warning(bundle: &kdoc_transfer::ExportBundle, code: ExportWarningCode) -> bool {
    bundle.warnings.iter().any(|w| w.code == code)
}

#[test]
fn rejects_empty_bundle() {
    let err = build_space_bundle(
        &SpaceBundleInput {
            space_id: "sp-1".to_string(),
            space_name: "Empty".to_string(),
            project_name: "Proj".to_string(),
            root_node_id: "root".to_string(),
            locale: "en-US".to_string(),
            content_mode: ContentMode::LatestDraft,
            roots: vec![],
            space_cover_image_asset_id: String::new(),
        },
        &kdoc_transfer::NoopResolver,
    )
    .unwrap_err();
    assert_eq!(err, TransferError::EmptyScope);

    // Also verify export_space refuses an emptied ExportBundle.
    let doc = DocumentContent {
        document_id: "d-tmp".to_string(),
        locale: "en-US".to_string(),
        title: "Tmp".to_string(),
        slug: "tmp".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [{ "type": "paragraph", "id": "p1", "content": [] }]
        }),
    };
    let mut bundle = kdoc_transfer::build_single_document_bundle(&doc, &kdoc_transfer::NoopResolver).unwrap();
    bundle.document_count = 0;
    bundle.ordered_docs.clear();
    let epub_err = export_space(&mut bundle, Options::default()).unwrap_err();
    assert_eq!(epub_err, EpubError::Transfer(TransferError::EmptyScope));
}

#[test]
fn full_structure_all_blocks_security_and_warnings() {
    let mermaid_ok = "graph TD\nA-->B";
    let mermaid_sha = mermaid_code_sha256(mermaid_ok);

    let mut resolver = MemoryResolver::default();
    resolver.assets.insert(
        "img-1".to_string(),
        ExportAsset {
            asset_id: "img-1".to_string(),
            filename: "diagram.png".to_string(),
            media_type: "image/png".to_string(),
            byte_size: TINY_PNG.len() as i64,
            data: TINY_PNG.to_vec(),
            ..Default::default()
        },
    );
    resolver.assets.insert(
        "att-1".to_string(),
        ExportAsset {
            asset_id: "att-1".to_string(),
            filename: "spec.pdf".to_string(),
            media_type: "application/pdf".to_string(),
            byte_size: 2048,
            data: b"%PDF-1.4".to_vec(),
            ..Default::default()
        },
    );
    resolver.mermaids.insert(
        mermaid_sha.clone(),
        MermaidRender {
            code_sha256: mermaid_sha,
            media_type: "image/png".to_string(),
            byte_size: TINY_PNG.len() as i64,
            width_px: 100,
            height_px: 60,
            data: TINY_PNG.to_vec(),
        },
    );
    resolver.snippets.insert(
        ("snip-1".to_string(), 2),
        SnippetContent {
            snippet_id: "snip-1".to_string(),
            revision: 2,
            locale: "en-US".to_string(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "snip-p1",
                "content": [{ "type": "text", "text": "Shared snippet text" }]
            })],
        },
    );
    resolver.document_refs.insert(
        ("doc-2".to_string(), "h-api".to_string()),
        DocumentRefContent {
            document_id: "doc-2".to_string(),
            document_title: "API Guide".to_string(),
            block_id: "h-api".to_string(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "ref-p1",
                "content": [{ "type": "text", "text": "Excerpted content" }]
            })],
        },
    );
    resolver.apis.insert(
        ("api-1".to_string(), "getOrder".to_string()),
        ApiRefInfo {
            api_definition_id: "api-1".to_string(),
            title: "Orders API".to_string(),
            operation_id: "getOrder".to_string(),
            method: "GET".to_string(),
            path: "/orders/{id}".to_string(),
            summary: "Fetch order".to_string(),
            ..Default::default()
        },
    );
    resolver.users.insert("u1".to_string(), "Alice".to_string());

    let doc1_body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "h-intro", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Getting Started" }] },
            {
                "type": "paragraph",
                "id": "p-rich",
                "attrs": { "align": "left", "indent": 1 },
                "content": [
                    { "type": "text", "text": "<script>alert(1)</script> " },
                    { "type": "text", "text": "bold", "marks": [{ "type": "bold" }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "code", "marks": [{ "type": "code" }, { "type": "bold" }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "API", "marks": [{ "type": "documentLink", "attrs": { "occurrenceId": "occ-1", "documentId": "doc-2", "blockId": "h-api" } }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "outside", "marks": [{ "type": "documentLink", "attrs": { "occurrenceId": "occ-2", "documentId": "doc-secret" } }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "safe-link", "marks": [{ "type": "link", "attrs": { "href": "https://example.com" } }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "jump", "marks": [{ "type": "link", "attrs": { "href": "#p-rich" } }] },
                    { "type": "hardBreak" },
                    { "type": "mention", "attrs": { "userId": "u1" } },
                    { "type": "text", "text": " " },
                    { "type": "inlineMath", "attrs": { "latex": "\\frac{a}{b}" } }
                ]
            },
            { "type": "blockquote", "id": "bq-1", "content": [{ "type": "paragraph", "id": "bq-p", "content": [{ "type": "text", "text": "Quoted" }] }] },
            { "type": "codeBlock", "id": "cb-1", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "fn main() {}" }] },
            { "type": "divider", "id": "hr-1" },
            { "type": "bulletList", "id": "bl-1", "content": [{ "type": "listItem", "id": "li-1", "content": [{ "type": "paragraph", "id": "lip-1", "content": [{ "type": "text", "text": "item" }] }] }] },
            { "type": "orderedList", "id": "ol-1", "attrs": { "start": 3 }, "content": [{ "type": "listItem", "id": "oli-1", "content": [{ "type": "paragraph", "id": "olip-1", "content": [{ "type": "text", "text": "third" }] }] }] },
            { "type": "taskList", "id": "tl-1", "content": [{ "type": "taskItem", "id": "ti-1", "attrs": { "checked": true }, "content": [{ "type": "paragraph", "id": "tip-1", "content": [{ "type": "text", "text": "done" }] }] }] },
            { "type": "image", "id": "im-1", "attrs": { "assetId": "img-1", "altText": "Arch", "width": 320, "height": 200 } },
            { "type": "attachment", "id": "at-1", "attrs": { "assetId": "att-1" } },
            { "type": "table", "id": "tb-1", "attrs": { "borderStyle": "solid", "borderWidth": 1, "borderColor": "#94A3B8" }, "content": [
                { "type": "tableRow", "id": "tr-1", "content": [
                    { "type": "tableHeader", "id": "th-1", "attrs": { "colspan": 2 }, "content": [{ "type": "paragraph", "id": "thp-1", "content": [{ "type": "text", "text": "Header" }] }] }
                ]},
                { "type": "tableRow", "id": "tr-2", "content": [
                    { "type": "tableCell", "id": "tc-1", "attrs": { "backgroundColor": "#FEF3C7", "align": "center" }, "content": [{ "type": "paragraph", "id": "tcp-1", "content": [{ "type": "text", "text": "Cell A" }] }] },
                    { "type": "tableCell", "id": "tc-2", "content": [{ "type": "paragraph", "id": "tcp-2", "content": [] }] }
                ]}
            ]},
            { "type": "callout", "id": "co-1", "attrs": { "kind": "tip" }, "content": [{ "type": "paragraph", "id": "cop-1", "content": [{ "type": "text", "text": "Tip body" }] }] },
            { "type": "steps", "id": "st-1", "content": [{ "type": "step", "id": "sp-s1", "content": [{ "type": "paragraph", "id": "spp-1", "content": [{ "type": "text", "text": "Do step 1" }] }] }] },
            { "type": "tabs", "id": "tbs-1", "content": [{ "type": "tab", "id": "tab-1", "attrs": { "label": "Linux" }, "content": [{ "type": "paragraph", "id": "tbp-1", "content": [{ "type": "text", "text": "apt" }] }] }] },
            { "type": "details", "id": "dt-1", "attrs": { "summary": "More" }, "content": [{ "type": "paragraph", "id": "dtp-1", "content": [{ "type": "text", "text": "Hidden" }] }] },
            { "type": "snippetRef", "id": "sr-1", "attrs": { "snippetId": "snip-1", "revision": 2 } },
            { "type": "documentRef", "id": "dr-1", "attrs": { "documentId": "doc-2", "blockId": "h-api" } },
            { "type": "documentRef", "id": "dr-missing", "attrs": { "documentId": "doc-secret", "blockId": "b-secret" } },
            { "type": "apiRef", "id": "ar-1", "attrs": { "apiDefinitionId": "api-1", "operationId": "getOrder" } },
            { "type": "embed", "id": "em-1", "attrs": { "provider": "figma", "resourceId": "file/abcdef123456" } },
            { "type": "mathBlock", "id": "mb-ok", "attrs": { "latex": "E = mc^2", "align": "left" } },
            { "type": "mathBlock", "id": "mb-bad", "attrs": { "latex": "\\begin{matrix}1&2\\end{matrix}" } },
            { "type": "mermaidBlock", "id": "mm-ok", "attrs": { "code": mermaid_ok } },
            { "type": "mermaidBlock", "id": "mm-bad", "attrs": { "code": "sequenceDiagram\nA->>B: hi" } }
        ]
    });

    let doc2_body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "h-api", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "Orders API" }] },
            { "type": "paragraph", "id": "p-api", "content": [{ "type": "text", "text": "Endpoint docs" }] }
        ]
    });

    let mut bundle = build_space_bundle(
        &SpaceBundleInput {
            space_id: "sp-epub".to_string(),
            space_name: "Handbook".to_string(),
            project_name: "DocFabric".to_string(),
            root_node_id: "root".to_string(),
            locale: "en-US".to_string(),
            content_mode: ContentMode::Approved,
            space_cover_image_asset_id: String::new(),
            roots: vec![
                TreeNodeInput {
                    id: "f-1".to_string(),
                    kind: NodeKind::Folder,
                    title: "Guides".to_string(),
                    slug: "guides".to_string(),
                    readable: true,
                    children: vec![
                        TreeNodeInput {
                            id: "n-1".to_string(),
                            kind: NodeKind::Document,
                            title: "Getting Started".to_string(),
                            slug: "getting-started".to_string(),
                            document_id: "doc-1".to_string(),
                            document_kind: "kdoc".to_string(),
                            readable: true,
                            content: Some(DocumentContent {
                                document_id: "doc-1".to_string(),
                                locale: "en-US".to_string(),
                                title: "Getting Started".to_string(),
                                slug: "getting-started".to_string(),
                                revision: Some(1),
                                body: doc1_body,
                            }),
                            ..Default::default()
                        },
                        TreeNodeInput {
                            id: "n-secret".to_string(),
                            kind: NodeKind::Document,
                            title: "TOP_SECRET_DOC".to_string(),
                            slug: "secret".to_string(),
                            document_id: "doc-secret".to_string(),
                            document_kind: "kdoc".to_string(),
                            readable: false,
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
                TreeNodeInput {
                    id: "n-2".to_string(),
                    kind: NodeKind::Document,
                    title: "API Guide".to_string(),
                    slug: "api-guide".to_string(),
                    document_id: "doc-2".to_string(),
                    document_kind: "kdoc".to_string(),
                    readable: true,
                    content: Some(DocumentContent {
                        document_id: "doc-2".to_string(),
                        locale: "en-US".to_string(),
                        title: "API Guide".to_string(),
                        slug: "api-guide".to_string(),
                        revision: Some(1),
                        body: doc2_body,
                    }),
                    ..Default::default()
                },
            ],
        },
        &resolver,
    )
    .expect("bundle builds");

    // Inject an unsafe javascript: link mark post-validation to verify EPUB writer defense-in-depth.
    if let Some(para) = bundle.ordered_docs[0].resolved_blocks.get_mut(1) {
        let mut attrs = serde_json::Map::new();
        attrs.insert("href".to_string(), json!("javascript:alert(1)"));
        para.inlines.push(kdoc_transfer::ResolvedInline {
            inline_type: "text".to_string(),
            text: "bad".to_string(),
            marks: vec![kdoc_transfer::ResolvedMark {
                mark_type: "link".to_string(),
                attrs,
            }],
            ..Default::default()
        });
    }

    let mut progress_calls = Vec::new();
    let mut cb = |cur: usize, total: usize| progress_calls.push((cur, total));
    let res1 = export_space(
        &mut bundle,
        Options {
            on_progress: Some(&mut cb),
            ..Default::default()
        },
    )
    .expect("epub export");
    assert_eq!(res1.media_type, MEDIA_TYPE);
    assert_eq!(res1.filename, "Handbook.epub");
    assert_eq!(progress_calls, vec![(1, 2), (2, 2)]);

    let (names, entries, first_method) = read_epub_entries(&res1.data);
    assert_eq!(names[0], "mimetype");
    assert_eq!(first_method, CompressionMethod::Stored);
    assert_eq!(entries["mimetype"], MEDIA_TYPE.as_bytes());
    assert_all_xml_valid(&entries);

    let opf = String::from_utf8(entries["OEBPS/content.opf"].clone()).unwrap();
    assert!(opf.contains(r#"properties="nav""#));
    assert!(opf.contains(r#"properties="mathml""#));
    assert!(opf.contains("urn:docfabric:space:sp-epub:"));

    let doc1_html = String::from_utf8(entries["OEBPS/chapters/doc-001.xhtml"].clone()).unwrap();
    assert!(doc1_html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!doc1_html.contains("<script>"));
    assert!(!doc1_html.contains("javascript:"));
    assert!(!doc1_html.contains("TOP_SECRET_DOC"));
    assert!(doc1_html.contains(r#"href="doc-002.xhtml#blk-h-api""#));
    assert!(doc1_html.contains(r##"href="#blk-p-rich""##));
    assert!(doc1_html.contains(r#"https://www.figma.com/file/abcdef123456"#));
    assert!(doc1_html.contains("df-math-left"));
    assert!(doc1_html.contains("LaTeX Formula Source"));
    assert!(doc1_html.contains("Mermaid Diagram Source"));
    assert!(doc1_html.contains("@Alice"));
    assert!(doc1_html.contains(r#"start="3""#));

    assert!(has_warning(&bundle, ExportWarningCode::LinkTargetOutsideScope));
    assert!(has_warning(&bundle, ExportWarningCode::DocumentRefUnavailable));
    assert!(has_warning(&bundle, ExportWarningCode::MathDegraded));
    assert!(has_warning(&bundle, ExportWarningCode::MermaidDegraded));

    // Deterministic output across runs.
    let res2 = export_space(&mut bundle, Options::default()).expect("second export");
    assert_eq!(res1.data, res2.data);
}

#[test]
fn rich_fixture_and_container_hierarchy() {
    let raw = include_str!("../../../schema/kdoc/fixtures/rich-document.json");
    let rich_body: Value = serde_json::from_str(raw).expect("rich fixture json");
    let mut bundle = build_space_bundle(
        &SpaceBundleInput {
            space_id: "sp-rich".to_string(),
            space_name: "Rich".to_string(),
            project_name: "KDoc".to_string(),
            root_node_id: "root".to_string(),
            locale: "zh-CN".to_string(),
            content_mode: ContentMode::LatestDraft,
            space_cover_image_asset_id: String::new(),
            roots: vec![TreeNodeInput {
                id: "n-parent".to_string(),
                kind: NodeKind::Document,
                title: "Parent Doc".to_string(),
                slug: "parent".to_string(),
                document_id: "doc-parent".to_string(),
                document_kind: "kdoc".to_string(),
                readable: true,
                content: Some(DocumentContent {
                    document_id: "doc-parent".to_string(),
                    locale: "zh-CN".to_string(),
                    title: "Parent Doc".to_string(),
                    slug: "parent".to_string(),
                    revision: Some(1),
                    body: rich_body,
                }),
                children: vec![TreeNodeInput {
                    id: "n-child".to_string(),
                    kind: NodeKind::Document,
                    title: "Child Doc".to_string(),
                    slug: "child".to_string(),
                    document_id: "doc-child".to_string(),
                    document_kind: "kdoc".to_string(),
                    readable: true,
                    content: Some(DocumentContent {
                        document_id: "doc-child".to_string(),
                        locale: "zh-CN".to_string(),
                        title: "Child Doc".to_string(),
                        slug: "child".to_string(),
                        revision: Some(1),
                        body: json!({
                            "schema": "kdoc",
                            "version": 1,
                            "type": "document",
                            "content": [{ "type": "paragraph", "id": "cp1", "content": [{ "type": "text", "text": "Child body" }] }]
                        }),
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        },
        &kdoc_transfer::NoopResolver,
    )
    .expect("bundle");

    let res = export_space(&mut bundle, Options::default()).expect("export rich");
    let (_, entries, _) = read_epub_entries(&res.data);
    assert_all_xml_valid(&entries);
    let ncx = String::from_utf8(entries["OEBPS/toc.ncx"].clone()).unwrap();
    assert!(ncx.contains("Parent Doc"));
    assert!(ncx.contains("Child Doc"));
}

#[test]
fn cover_modes_reuse_and_subtitle_null_suppression() {
    let mut resolver = MemoryResolver::default();
    for id in ["cov-space", "cov-custom", "logo-1", "body-img"] {
        resolver.assets.insert(
            id.to_string(),
            ExportAsset {
                asset_id: id.to_string(),
                filename: format!("{id}.png"),
                media_type: "image/png".to_string(),
                byte_size: TINY_PNG.len() as i64,
                data: TINY_PNG.to_vec(),
                ..Default::default()
            },
        );
    }

    let make_bundle = || {
        build_space_bundle(
            &SpaceBundleInput {
                space_id: "sp-cov".to_string(),
                space_name: "Space Title".to_string(),
                project_name: "Default Project Subtitle".to_string(),
                root_node_id: "root".to_string(),
                locale: "zh-CN".to_string(),
                content_mode: ContentMode::LatestDraft,
                space_cover_image_asset_id: "cov-space".to_string(),
                roots: vec![TreeNodeInput {
                    id: "n-1".to_string(),
                    kind: NodeKind::Document,
                    title: "Ch1".to_string(),
                    slug: "ch1".to_string(),
                    document_id: "d1".to_string(),
                    document_kind: "kdoc".to_string(),
                    readable: true,
                    content: Some(DocumentContent {
                        document_id: "d1".to_string(),
                        locale: "zh-CN".to_string(),
                        title: "Ch1".to_string(),
                        slug: "ch1".to_string(),
                        revision: Some(1),
                        body: json!({
                            "schema": "kdoc",
                            "version": 1,
                            "type": "document",
                            "content": [{ "type": "image", "id": "im-b", "attrs": { "assetId": "body-img" } }]
                        }),
                    }),
                    ..Default::default()
                }],
            },
            &resolver,
        )
        .unwrap()
    };

    // 1. Default inherits space cover image.
    let mut b1 = make_bundle();
    let r1 = export_space_with_resolver(&mut b1, Options::default(), &resolver).unwrap();
    let (_, e1, _) = read_epub_entries(&r1.data);
    assert!(e1.contains_key("OEBPS/cover.xhtml"));
    let opf1 = String::from_utf8(e1["OEBPS/content.opf"].clone()).unwrap();
    assert!(opf1.contains(r#"properties="cover-image""#));
    assert!(opf1.contains(r#"<meta name="cover" content="cover-image"/>"#));
    let cov1 = String::from_utf8(e1["OEBPS/cover.xhtml"].clone()).unwrap();
    assert!(cov1.contains("Default Project Subtitle"));

    // 2. Custom override with explicit null subtitle suppressing project_name fallback.
    let mut b2 = make_bundle();
    let eo2 = EpubOptions {
        cover_title: TriState::Value("Custom Book".to_string()),
        cover_subtitle: TriState::Null,
        cover_footer_text: TriState::Value("Footer Line".to_string()),
        cover_logo_asset_id: TriState::Value("logo-1".to_string()),
        cover_image_mode: Some(CoverImageMode::Custom),
        cover_image_asset_id: TriState::Value("body-img".to_string()),
        include_cover: Some(true),
    };
    let r2 = export_space_with_resolver(
        &mut b2,
        Options {
            epub_options: Some(&eo2),
            ..Default::default()
        },
        &resolver,
    )
    .unwrap();
    let (_, e2, _) = read_epub_entries(&r2.data);
    let opf2 = String::from_utf8(e2["OEBPS/content.opf"].clone()).unwrap();
    // Reuses existing body asset ID (`asset-001`) instead of adding duplicate `cover-image`.
    assert!(opf2.contains(r#"<meta name="cover" content="asset-001"/>"#));
    let cov2 = String::from_utf8(e2["OEBPS/cover.xhtml"].clone()).unwrap();
    assert!(cov2.contains("Custom Book"));
    assert!(cov2.contains("Footer Line"));
    assert!(!cov2.contains("Default Project Subtitle"));
    assert!(cov2.contains("cover-logo"));

    // 3. CoverImageMode::None keeps cover.xhtml without image.
    let mut b3 = make_bundle();
    let eo3 = EpubOptions {
        cover_image_mode: Some(CoverImageMode::None),
        include_cover: Some(true),
        ..Default::default()
    };
    let r3 = export_space_with_resolver(
        &mut b3,
        Options {
            epub_options: Some(&eo3),
            ..Default::default()
        },
        &resolver,
    )
    .unwrap();
    let (_, e3, _) = read_epub_entries(&r3.data);
    let cov3 = String::from_utf8(e3["OEBPS/cover.xhtml"].clone()).unwrap();
    assert!(!cov3.contains("df-cover-image"));

    // 4. include_cover = false omits cover.xhtml completely.
    let mut b4 = make_bundle();
    let eo4 = EpubOptions {
        include_cover: Some(false),
        ..Default::default()
    };
    let r4 = export_space_with_resolver(
        &mut b4,
        Options {
            epub_options: Some(&eo4),
            ..Default::default()
        },
        &resolver,
    )
    .unwrap();
    let (_, e4, _) = read_epub_entries(&r4.data);
    assert!(!e4.contains_key("OEBPS/cover.xhtml"));
    let opf4 = String::from_utf8(e4["OEBPS/content.opf"].clone()).unwrap();
    assert!(!opf4.contains("cover.xhtml"));
}

#[test]
fn callout_labels_and_drawing_svg_png_fallback() {
    for (locale, expected_tip) in [("zh-CN", "提示"), ("en-US", "Tip"), ("fr-FR", "Astuce")] {
        let doc = DocumentContent {
            document_id: "d-co".to_string(),
            locale: locale.to_string(),
            title: "Callouts".to_string(),
            slug: "callouts".to_string(),
            revision: Some(1),
            body: json!({
                "schema": "kdoc",
                "version": 1,
                "type": "document",
                "content": [
                    { "type": "callout", "id": "c1", "attrs": { "kind": "tip" }, "content": [{ "type": "paragraph", "id": "cp1", "content": [{ "type": "text", "text": "body" }] }] }
                ]
            }),
        };
        let res = export_single_document(&doc, &kdoc_transfer::NoopResolver, Options::default()).unwrap();
        let (_, entries, _) = read_epub_entries(&res.data);
        let html = String::from_utf8(entries["OEBPS/chapters/doc-001.xhtml"].clone()).unwrap();
        assert!(html.contains(expected_tip), "expected {expected_tip} for {locale}");
    }

    let mut resolver = MemoryResolver::default();
    resolver.drawings.insert(
        ("drw_epub_1".to_string(), 2),
        ExportDrawing {
            drawing_id: "drw_epub_1".to_string(),
            version: 2,
            title: "Flow SVG".to_string(),
            svg_data: SIMPLE_SVG.to_vec(),
            ..Default::default()
        },
    );
    resolver.drawings.insert(
        ("drw_epub_2".to_string(), 1),
        ExportDrawing {
            drawing_id: "drw_epub_2".to_string(),
            version: 1,
            title: "Fallback PNG".to_string(),
            png_data: TINY_PNG.to_vec(),
            ..Default::default()
        },
    );
    let doc = DocumentContent {
        document_id: "d-drw".to_string(),
        locale: "en-US".to_string(),
        title: "Drawings".to_string(),
        slug: "drawings".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                { "type": "drawingBlock", "id": "db1", "attrs": { "drawingId": "drw_epub_1", "version": 2, "width": 300 } },
                { "type": "drawingBlock", "id": "db2", "attrs": { "drawingId": "drw_epub_2", "version": 1 } },
                { "type": "drawingBlock", "id": "db3", "attrs": { "drawingId": "drw_missing", "version": 1, "title": "Gone" } }
            ]
        }),
    };
    let mut bundle = kdoc_transfer::build_single_document_bundle(&doc, &resolver).unwrap();
    let res = export_space(&mut bundle, Options::default()).unwrap();
    let (_, entries, _) = read_epub_entries(&res.data);
    assert_all_xml_valid(&entries);
    assert!(entries.contains_key("OEBPS/assets/drawings/drw_epub_1-v2.svg"));
    assert!(entries.contains_key("OEBPS/assets/drawings/drw_epub_2-v1.png"));
    assert!(has_warning(&bundle, ExportWarningCode::ImageUnavailable));
}

#[test]
fn nested_matrix_numbering_columns_and_css() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "h-top", "attrs": { "level": 1, "numbering": true }, "content": [{ "type": "text", "text": "Manual" }] },
            { "type": "heading", "id": "h-sub", "attrs": { "level": 2, "numbering": true, "numberingStart": 3 }, "content": [{ "type": "text", "text": "Section" }] },
            {
                "type": "columns",
                "id": "cols-1",
                "attrs": { "gap": 20 },
                "content": [
                    { "type": "column", "id": "col-a", "attrs": { "width": 35 }, "content": [{ "type": "paragraph", "id": "pa", "content": [{ "type": "text", "text": "Left" }] }] },
                    { "type": "column", "id": "col-b", "attrs": { "width": 65 }, "content": [{ "type": "paragraph", "id": "pb", "content": [{ "type": "text", "text": "Right" }] }] }
                ]
            },
            {
                "type": "table",
                "id": "tbl-n",
                "content": [
                    {
                        "type": "tableRow",
                        "id": "tr-n",
                        "content": [{
                            "type": "tableCell",
                            "id": "tc-n",
                            "content": [
                                { "type": "heading", "id": "h-cell", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "CELL_HIDDEN_HEADING" }] },
                                { "type": "callout", "id": "co-in-cell", "attrs": { "kind": "info" }, "content": [{ "type": "paragraph", "id": "cp-cell", "content": [{ "type": "text", "text": "In cell" }] }] }
                            ]
                        }]
                    }
                ]
            }
        ]
    });
    let doc = DocumentContent {
        document_id: "d-num".to_string(),
        locale: "en-US".to_string(),
        title: "Manual".to_string(),
        slug: "manual".to_string(),
        revision: Some(1),
        body,
    };
    let res = export_single_document(&doc, &kdoc_transfer::NoopResolver, Options::default()).unwrap();
    let (_, entries, _) = read_epub_entries(&res.data);
    assert_all_xml_valid(&entries);

    let html = String::from_utf8(entries["OEBPS/chapters/doc-001.xhtml"].clone()).unwrap();
    assert!(html.contains(r#"<span class="df-heading-number">1</span> Manual"#));
    assert!(html.contains(r#"<span class="df-heading-number">1.3</span> Section"#));
    assert!(html.contains("grid-template-columns:minmax(0, 35fr) minmax(0, 65fr);gap:20px"));
    assert!(html.contains(r#"<p class="df-cell-heading df-cell-h2""#));

    let nav = String::from_utf8(entries["OEBPS/nav.xhtml"].clone()).unwrap();
    let ncx = String::from_utf8(entries["OEBPS/toc.ncx"].clone()).unwrap();
    assert!(nav.contains("1.3 Section"));
    assert!(!nav.contains("CELL_HIDDEN_HEADING"));
    assert!(!ncx.contains("CELL_HIDDEN_HEADING"));

    let css = String::from_utf8(entries["OEBPS/styles/book.css"].clone()).unwrap();
    assert!(css.contains("@media (max-width: 720px)"));
    assert!(css.contains("lower-roman"));
    assert!(css.contains("div.df-math-left math[display=\"block\"]"));
}

#[test]
fn latex_to_mathml_subset_and_errors() {
    let frac = latex_to_mathml(r"\sqrt[3]{\frac{\alpha + \beta}{2}}", true).unwrap();
    assert!(frac.contains(r#"display="block""#));
    assert!(frac.contains("<mroot>"));
    assert!(frac.contains("<mfrac>"));
    assert!(frac.contains("α"));

    let sum = latex_to_mathml(r"\sum_{i=1}^{n} \left( x_i \right.", false).unwrap();
    assert!(sum.contains("<munderover>"));
    assert!(sum.contains("<mo>(</mo>"));

    let txt = latex_to_mathml(r"\text{hello world} \mathbf{v}", false).unwrap();
    assert!(txt.contains("<mtext>hello world</mtext>"));
    assert!(txt.contains(r#"<mi mathvariant="bold">v</mi>"#));

    let ctrl = latex_to_mathml("x\u{0007}+y", false).unwrap();
    assert!(!ctrl.contains('\u{0007}'));

    for bad in [
        "",
        r"x\",
        r"a \\ b",
        r"\begin{matrix}1&2\end{matrix}",
        r"\unknownmacro{x}",
        r"x_1_2",
        r"\left(x",
        r"x}",
    ] {
        assert_eq!(
            latex_to_mathml(bad, true),
            Err(EpubError::UnsupportedLaTeX),
            "expected UnsupportedLaTeX for {bad:?}"
        );
    }
}
