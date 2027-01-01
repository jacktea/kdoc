use std::collections::{HashMap, HashSet};

use kdoc_reqif::ReqIFError;
use kdoc_reqif::xhtml_kdoc::{
    KDocToXHTMLOptions, MediaResource, WARNING_CODE_DEGRADED_BLOCK_TYPES,
    WARNING_CODE_EXTERNAL_MEDIA_BLOCKED, WARNING_CODE_XHTML_HEADING_FLATTENED, XHTMLToKDocOptions,
    kdoc_to_xhtml, xhtml_to_kdoc,
};
use kdoc_transfer::{
    DHashVersion, ImageRasterizer, RasterizedPng, RgbaImage, TransferError,
};
use serde_json::json;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

const SIMPLE_SVG: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#10b981"/></svg>"##;

struct MockRasterizer;

impl ImageRasterizer for MockRasterizer {
    fn svg_dhash_version(&self) -> DHashVersion {
        DHashVersion::V2Resvg
    }
    fn decode_image_to_rgba(&self, _data: &[u8], _mt: &str) -> Result<RgbaImage, TransferError> {
        Ok(RgbaImage {
            width: 1,
            height: 1,
            data: vec![0, 255, 0, 255],
        })
    }
    fn rasterize_svg_to_rgba(&self, _svg: &[u8]) -> Result<RgbaImage, TransferError> {
        Ok(RgbaImage {
            width: 16,
            height: 16,
            data: [16, 185, 129, 255].repeat(16 * 16),
        })
    }
    fn rasterize_svg_to_png(&self, _svg: &[u8]) -> Result<RasterizedPng, TransferError> {
        Ok(RasterizedPng {
            png_bytes: TINY_PNG.to_vec(),
            width: 16,
            height: 16,
        })
    }
}

#[test]
fn roundtrip_rich_kdoc_no_img_and_fingerprint_restoration() {
    let mut assets = HashMap::new();
    assets.insert(
        "orig-img".to_string(),
        MediaResource {
            asset_id: "orig-img".to_string(),
            filename: "diagram.png".to_string(),
            media_type: "image/png".to_string(),
            alt_text: "Arch".to_string(),
            data: TINY_PNG.to_vec(),
        },
    );
    assets.insert(
        "orig-att".to_string(),
        MediaResource {
            asset_id: "orig-att".to_string(),
            filename: "spec.pdf".to_string(),
            media_type: "application/pdf".to_string(),
            data: b"%PDF-1.4".to_vec(),
            ..Default::default()
        },
    );

    let doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "p1",
                "content": [
                    { "type": "text", "text": "Hello ", "marks": [{ "type": "bold" }] },
                    { "type": "text", "text": "styled", "marks": [{ "type": "italic" }, { "type": "underline" }, { "type": "textStyle", "attrs": { "color": "#112233", "fontSize": 14 } }] },
                    { "type": "hardBreak" },
                    { "type": "text", "text": "link", "marks": [{ "type": "link", "attrs": { "href": "https://example.com" } }] }
                ]
            },
            {
                "type": "table",
                "id": "tb1",
                "content": [{
                    "type": "tableRow",
                    "id": "tr1",
                    "content": [{
                        "type": "tableHeader",
                        "id": "th1",
                        "attrs": { "colspan": 2 },
                        "content": [{ "type": "paragraph", "id": "thp", "content": [{ "type": "text", "text": "Col" }] }]
                    }]
                }]
            },
            { "type": "codeBlock", "id": "cb1", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "let x = 1;" }] },
            { "type": "divider", "id": "hr1" },
            { "type": "image", "id": "im1", "attrs": { "assetId": "orig-img", "altText": "Arch" } },
            { "type": "attachment", "id": "at1", "attrs": { "assetId": "orig-att" } }
        ]
    });

    let exported = kdoc_to_xhtml(
        &doc,
        KDocToXHTMLOptions {
            assets: Some(&assets),
            ..Default::default()
        },
    )
    .expect("export xhtml");
    assert!(!exported.xhtml.contains("<xhtml:img"));
    assert!(exported.xhtml.contains("<xhtml:object"));
    assert!(exported.xhtml.contains("<xhtml:ins>"));
    assert!(exported.xhtml.contains(r#"colspan="2""#));

    let reimported = xhtml_to_kdoc(
        &exported.xhtml,
        XHTMLToKDocOptions {
            package_files: Some(&exported.media_files),
            known_fingerprints: Some(&exported.asset_fingerprints),
            ..Default::default()
        },
    )
    .expect("import xhtml");
    assert_eq!(reimported.restored_count, 2);
    let body_str = reimported.body.to_string();
    assert!(body_str.contains("orig-img"));
    assert!(body_str.contains("orig-att"));
}

#[test]
fn heading_flatten_external_block_unsafe_path_and_svg_raster() {
    let h2 = xhtml_to_kdoc(
        "<xhtml:div><xhtml:h2>Title</xhtml:h2><xhtml:object data=\"https://evil.example/a.png\" type=\"image/png\">Ext</xhtml:object></xhtml:div>",
        XHTMLToKDocOptions::default(),
    )
    .expect("import");
    assert!(
        h2.warnings
            .iter()
            .any(|w| w.code == WARNING_CODE_XHTML_HEADING_FLATTENED)
    );
    assert!(
        h2.warnings
            .iter()
            .any(|w| w.code == WARNING_CODE_EXTERNAL_MEDIA_BLOCKED)
    );
    assert!(!h2.body.to_string().contains(r#""type":"heading""#));

    let traversal = xhtml_to_kdoc(
        r#"<xhtml:div><xhtml:object data="../secret.png" type="image/png"/></xhtml:div>"#,
        XHTMLToKDocOptions::default(),
    );
    assert!(matches!(traversal, Err(ReqIFError::UnsafeMediaPath(_))));

    let mut used = HashSet::new();
    let mut assets1 = HashMap::new();
    assets1.insert(
        "svg-1".to_string(),
        MediaResource {
            asset_id: "svg-1".to_string(),
            filename: "diagram.svg".to_string(),
            media_type: "image/svg+xml".to_string(),
            data: SIMPLE_SVG.to_vec(),
            ..Default::default()
        },
    );
    let mut assets2 = HashMap::new();
    assets2.insert(
        "png-2".to_string(),
        MediaResource {
            asset_id: "png-2".to_string(),
            filename: "diagram.png".to_string(),
            media_type: "image/png".to_string(),
            data: TINY_PNG.to_vec(),
            ..Default::default()
        },
    );
    let doc1 = json!({
        "schema": "kdoc", "version": 1, "type": "document",
        "content": [
            { "type": "callout", "id": "c1", "attrs": { "kind": "warning" }, "content": [{ "type": "paragraph", "id": "cp1", "content": [{ "type": "text", "text": "Warn" }] }] },
            { "type": "taskList", "id": "t1", "content": [{ "type": "taskItem", "id": "ti1", "attrs": { "checked": true }, "content": [{ "type": "paragraph", "id": "tip1", "content": [{ "type": "text", "text": "Done" }] }] }] },
            { "type": "image", "id": "im1", "attrs": { "assetId": "svg-1" } }
        ]
    });
    let r1 = kdoc_to_xhtml(
        &doc1,
        KDocToXHTMLOptions {
            assets: Some(&assets1),
            rasterizer: Some(&MockRasterizer),
            rasterize_svg: true,
            used_media_paths: Some(&mut used),
            ..Default::default()
        },
    )
    .expect("svg export");
    assert!(r1.media_files.contains_key("files/diagram.png"));
    assert!(
        r1.warnings
            .iter()
            .any(|w| w.code == WARNING_CODE_DEGRADED_BLOCK_TYPES)
    );

    let doc2 = json!({
        "schema": "kdoc", "version": 1, "type": "document",
        "content": [{ "type": "image", "id": "im2", "attrs": { "assetId": "png-2" } }]
    });
    let r2 = kdoc_to_xhtml(
        &doc2,
        KDocToXHTMLOptions {
            assets: Some(&assets2),
            used_media_paths: Some(&mut used),
            ..Default::default()
        },
    )
    .expect("collision export");
    assert!(r2.media_files.contains_key("files/diagram_2.png"));
}
