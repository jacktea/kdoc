use std::io::{Cursor, Write};
use std::path::PathBuf;

use kdoc_docx::omml::{extract_omml, latex_to_omml};
use kdoc_docx::parse::{ParseOptions, parse_docx};
use kdoc_docx::space::{export_single_document, export_space_single_document, export_space_zip};
use kdoc_docx::styles::{CoreProperties, CustomProperty, DocProperties};
use kdoc_docx::writer::RenderOptions;
use kdoc_docx::xml_dom::parse_xml_tree;
use kdoc_docx::{DocxError};
use kdoc_transfer::{
    DocumentContent, MemoryResolver, NodeKind, SpaceBundleInput, TreeNodeInput,
    build_single_document_bundle, build_space_bundle,
};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load_fixture_json(rel: &str) -> Value {
    let data = std::fs::read_to_string(repo_root().join(rel)).expect("read fixture");
    serde_json::from_str(&data).expect("parse fixture json")
}

fn make_zip(entries: &[(&str, &[u8], Option<u32>, CompressionMethod)]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        for &(name, data, mode, method) in entries {
            let mut opts = SimpleFileOptions::default().compression_method(method);
            if let Some(m) = mode {
                opts = opts.unix_permissions(m);
            }
            zw.start_file(name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf.into_inner()
}

fn read_zip_entry_str(zip_bytes: &[u8], name: &str) -> Option<String> {
    let mut zr = ZipArchive::new(Cursor::new(zip_bytes)).ok()?;
    let mut f = zr.by_name(name).ok()?;
    let mut s = String::new();
    std::io::Read::read_to_string(&mut f, &mut s).ok()?;
    Some(s)
}

#[test]
fn rich_document_deterministic_export_and_parse_roundtrip() {
    let body = load_fixture_json("schema/kdoc/fixtures/rich-document.json");
    let png_bytes =
        std::fs::read(repo_root().join("transfer/docxroundtrip/testdata/sample-asset.png"))
            .expect("read sample png");

    let mut resolver = MemoryResolver::default();
    for asset_id in ["img-1", "asset-1", "asset-png", "sample-asset-png", "att-1"] {
        resolver.assets.insert(
            asset_id.to_string(),
            kdoc_transfer::ExportAsset {
                asset_id: asset_id.to_string(),
                filename: format!("{asset_id}.png"),
                media_type: "image/png".to_string(),
                byte_size: png_bytes.len() as i64,
                data: png_bytes.clone(),
                ..Default::default()
            },
        );
    }

    let doc = DocumentContent {
        document_id: "doc-rich".to_string(),
        locale: "zh-CN".to_string(),
        title: "富文档测试".to_string(),
        slug: "rich".to_string(),
        revision: Some(3),
        body,
    };

    let mut b1 = build_single_document_bundle(&doc, &resolver).expect("bundle 1");
    let mut b2 = build_single_document_bundle(&doc, &resolver).expect("bundle 2");
    let opts = RenderOptions::default();
    let e1 = export_single_document(&mut b1, &opts).expect("export 1");
    let e2 = export_single_document(&mut b2, &opts).expect("export 2");

    // Deterministic ZIP output.
    assert_eq!(e1.data, e2.data, "DOCX export must be byte-deterministic");

    // Zero-option exports must omit unnecessary docProps and settings.xml.
    assert!(read_zip_entry_str(&e1.data, "docProps/core.xml").is_none());
    assert!(read_zip_entry_str(&e1.data, "docProps/custom.xml").is_none());
    assert!(read_zip_entry_str(&e1.data, "word/settings.xml").is_none());

    // word/document.xml starts with XML declaration without trailing newline before root element.
    let doc_xml = read_zip_entry_str(&e1.data, "word/document.xml").expect("document.xml");
    assert!(
        doc_xml.starts_with(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document"#)
    );

    let parsed = parse_docx(
        &e1.data,
        &ParseOptions {
            file_name: e1.filename.clone(),
            ..ParseOptions::default()
        },
    )
    .expect("parse exported docx");
    assert_eq!(parsed.body.get("schema").and_then(Value::as_str), Some("kdoc"));
    assert_eq!(parsed.body.get("type").and_then(Value::as_str), Some("document"));
    let blocks = parsed.body.get("content").and_then(Value::as_array).unwrap();
    assert!(!blocks.is_empty());
    assert!(blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("heading")));
    assert!(blocks.iter().any(|b| b.get("type").and_then(Value::as_str) == Some("table")));
}

#[test]
fn omml_roundtrip_and_unsupported_error() {
    let frac = latex_to_omml(r"\frac{a+b}{c}", false).expect("frac");
    assert!(frac.contains("<m:f>"));
    let node = parse_xml_tree(frac.as_bytes()).unwrap().unwrap();
    let (back, degraded) = extract_omml(&node);
    assert!(!degraded);
    assert!(back.contains(r"\frac"));

    let rad = latex_to_omml(r"\sqrt[3]{x}", false).expect("sqrt");
    assert!(rad.contains("<m:rad>"));

    let delim = latex_to_omml(r"\left(x^2\right)", true).expect("delim");
    assert!(delim.contains("<m:oMathPara>"));
    assert!(delim.contains("<m:d>"));

    let err = latex_to_omml(r"\unknowncustommacro{x}", false).unwrap_err();
    assert!(matches!(err, DocxError::UnsupportedLaTeX));
}

#[test]
fn space_zip_and_single_docx_with_doc_props() {
    let d1 = DocumentContent {
        document_id: "d1".to_string(),
        locale: "zh-CN".to_string(),
        title: "Overview".to_string(),
        slug: "overview".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                { "type": "heading", "id": "b1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Overview" }] },
                { "type": "paragraph", "id": "b2", "content": [{ "type": "text", "text": "Hello space" }] }
            ]
        }),
    };
    let d2 = DocumentContent {
        document_id: "d2".to_string(),
        locale: "zh-CN".to_string(),
        title: "Details".to_string(),
        slug: "details".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                { "type": "paragraph", "id": "b3", "content": [{ "type": "text", "text": "Detail text" }] }
            ]
        }),
    };
    let resolver = MemoryResolver::default();
    let input = SpaceBundleInput {
        space_id: "space-demo".to_string(),
        project_name: "Demo Space".to_string(),
        roots: vec![
            TreeNodeInput {
                id: "n1".to_string(),
                kind: NodeKind::Document,
                title: "Overview".to_string(),
                slug: "overview".to_string(),
                document_id: "d1".to_string(),
                content: Some(d1),
                ..Default::default()
            },
            TreeNodeInput {
                id: "n2".to_string(),
                kind: NodeKind::Document,
                title: "Details".to_string(),
                slug: "details".to_string(),
                document_id: "d2".to_string(),
                content: Some(d2),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let mut bundle = build_space_bundle(&input, &resolver).expect("space bundle");
    let zip_res = export_space_zip(&mut bundle, &RenderOptions::default(), None).expect("space zip");
    assert!(zip_res.filename.ends_with(".zip"));
    let zr = ZipArchive::new(Cursor::new(&zip_res.data)).unwrap();
    assert_eq!(zr.len(), 2);

    let single_opts = RenderOptions {
        export_date: Some("2026-01-01".to_string()),
        ..RenderOptions::default()
    };
    let single = export_space_single_document(&mut bundle, &single_opts, None).expect("single docx");
    assert!(single.filename.ends_with(".docx"));
    // Space single DOCX mirrors Go space_single.go (no docProps emitted).
    assert!(read_zip_entry_str(&single.data, "docProps/core.xml").is_none());
    let parsed = parse_docx(&single.data, &ParseOptions::default()).expect("parse merged");
    let txt = serde_json::to_string(&parsed.body).unwrap();
    assert!(txt.contains("Overview"));
    assert!(txt.contains("Detail text"));

    // Verify single-document export DOES emit docProps/core.xml and docProps/custom.xml when requested.
    let doc_props_opts = RenderOptions {
        doc_props: Some(DocProperties {
            core: Some(CoreProperties {
                title: "Demo Space".to_string(),
                creator: "Tester".to_string(),
                description: "Desc".to_string(),
                created: "2026-01-01T00:00:00Z".to_string(),
                modified: "2026-01-01T00:00:00Z".to_string(),
            }),
            custom: vec![CustomProperty {
                name: "df_test".to_string(),
                value: "ok".to_string(),
            }],
        }),
        ..RenderOptions::default()
    };
    let with_props = export_single_document(&mut bundle, &doc_props_opts).expect("single with props");
    assert!(read_zip_entry_str(&with_props.data, "docProps/core.xml").is_some());
    assert!(read_zip_entry_str(&with_props.data, "docProps/custom.xml").is_some());
}

#[test]
fn parse_rejects_path_traversal_symlink_and_zip_bomb() {
    let traversal = make_zip(&[("../evil.xml", b"<x/>", None, CompressionMethod::Stored)]);
    assert!(parse_docx(&traversal, &ParseOptions::default()).is_err());

    let symlink = make_zip(&[
        ("word/document.xml", b"/etc/passwd", Some(0o120777), CompressionMethod::Stored),
    ]);
    assert!(parse_docx(&symlink, &ParseOptions::default()).is_err());

    // Highly compressible payload (> 20x expansion ratio above threshold).
    let zeros = vec![0u8; 2 * 1024 * 1024];
    let bomb = make_zip(&[("word/document.xml", &zeros, None, CompressionMethod::Deflated)]);
    let err = parse_docx(
        &bomb,
        &ParseOptions {
            max_expansion_ratio: 20,
            ..ParseOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.to_string().contains("expansion ratio"));
}

#[test]
fn parse_handles_complex_field_hyperlink_unsafe_url_and_mc_choice() {
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
  <w:body>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "https://example.com/a b" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>Safe Link</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:r><w:instrText xml:space="preserve"> HYPERLINK "javascript:alert(1)" </w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>Bad Link</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <mc:AlternateContent>
        <mc:Choice Requires="wps"><w:r><w:t>CHOICE_ONLY</w:t></w:r></mc:Choice>
        <mc:Fallback><w:r><w:t>FALLBACK_DUPE</w:t></w:r></mc:Fallback>
      </mc:AlternateContent>
    </w:p>
  </w:body>
</w:document>"#;
    let docx = make_zip(&[(
        "word/document.xml",
        doc_xml.as_bytes(),
        None,
        CompressionMethod::Deflated,
    )]);
    let parsed = parse_docx(&docx, &ParseOptions::default()).expect("parse xml");
    let raw = serde_json::to_string(&parsed.body).unwrap();
    assert!(raw.contains("https://example.com/a%20b"));
    assert!(!raw.contains("javascript:"));
    assert!(raw.contains("Bad Link"));
    assert!(raw.contains("CHOICE_ONLY"));
    assert!(!raw.contains("FALLBACK_DUPE"));
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.code.as_str() == "link_target_unresolved")
    );
}
