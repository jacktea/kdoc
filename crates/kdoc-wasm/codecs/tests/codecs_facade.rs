use kdoc_codecs_wasm::b64;
use kdoc_codecs_wasm::core_api::{
    analyze_docx_roundtrip_inner, apply_docx_roundtrip_decisions_inner,
    collect_payload_raster_tasks_inner, export_docx_inner, export_docx_roundtrip_inner,
    export_epub_inner, import_confluence_inner, import_notion_markdown_inner, import_openapi_inner,
    import_reqif_inner, inspect_dfpkg_inner, pack_dfpkg_inner, parse_docx_inner,
};
use kdoc_transfer::{sha256_hex};
use serde_json::{Value, json};

fn sample_png() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../transfer/docxroundtrip/testdata/sample-asset.png"
    ))
    .expect("read sample png")
}

fn sample_doc() -> Value {
    json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "section",
                "id": "sec-1",
                "content": [
                    { "type": "heading", "id": "h-1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "WASM 编解码测试" }] },
                    { "type": "paragraph", "id": "p-1", "content": [{ "type": "text", "text": "Offline browser workflow" }] }
                ]
            }
        ]
    })
}

#[test]
fn dfpkg_pack_and_inspect_roundtrip() {
    let png = sample_png();
    let payload = json!({
        "formatVersion": 2,
        "kind": "document",
        "scope": "document",
        "contentMode": "working_copy",
        "documents": [{
            "document": {
                "originalId": "doc-1",
                "slug": "doc-1",
                "kind": "kdoc",
                "defaultLocale": "zh-CN"
            },
            "variants": [{
                "locale": "zh-CN",
                "title": "Doc 1",
                "audience": "Internal",
                "sourceState": "working_copy",
                "body": sample_doc()
            }]
        }],
        "assets": [{
            "assetId": "a-1",
            "filename": "sample.png",
            "mediaType": "image/png",
            "dataBase64": b64::encode(&png)
        }]
    });
    let dfpkg = pack_dfpkg_inner(&payload.to_string()).expect("pack dfpkg");
    assert!(dfpkg.starts_with(b"PK"));
    let inspected = inspect_dfpkg_inner(&dfpkg).expect("inspect dfpkg");
    assert_eq!(inspected.document_count, 1);
    assert_eq!(inspected.blob_count, 1);
    assert_eq!(inspected.assets[0].original_id, "a-1");
}

#[test]
fn docx_roundtrip_host_rasterizer_v2_canvas_and_kdoc_diff_bridge() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#2563eb"/></svg>"##;
    let svg_sha = sha256_hex(svg);
    let png = sample_png();
    let doc_with_svg = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "section",
                "id": "sec-rt",
                "content": [
                    { "type": "heading", "id": "h-rt", "attrs": { "level": 2 }, "content": [{ "type": "text", "text": "REQ-001" }] },
                    { "type": "paragraph", "id": "p-rt", "content": [{ "type": "text", "text": "Must support offline WASM diff." }] },
                    { "type": "image", "id": "img-svg", "attrs": { "assetId": "svg-1", "altText": "badge" } }
                ]
            }
        ]
    });

    // Verify media task collector surfaces the SVG for browser OffscreenCanvas rasterization.
    let export_req = json!({
        "exportId": "exp-wasm-1",
        "mode": "collaboration",
        "scopeId": "spec-1",
        "title": "Spec",
        "locale": "zh-CN",
        "baseRevision": 1,
        "createdAt": "2026-01-01T00:00:00Z",
        "document": doc_with_svg,
        "sectionMeta": {
            "sec-rt": {
                "sectionId": "sec-rt",
                "objectId": "obj-1",
                "roleKind": "requirement",
                "sourceSpecId": "spec-1",
                "foreignKey": "REQ-001"
            }
        },
        "assets": [{
            "assetId": "svg-1",
            "filename": "badge.svg",
            "mediaType": "image/svg+xml",
            "dataBase64": b64::encode(svg)
        }]
    });
    let tasks = collect_payload_raster_tasks_inner(&export_req.to_string()).unwrap();
    assert!(tasks.iter().any(|t| t.sha256 == svg_sha && t.media_type == "image/svg+xml"));

    // Simulate browser OffscreenCanvas premultiplied 16x16 RGBA + PNG output.
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for _ in 0..(16 * 16) {
        rgba.extend_from_slice(&[0x25, 0x63, 0xeb, 0xff]);
    }
    let pre_raster = json!([{
        "sha256": svg_sha,
        "width": 16,
        "height": 16,
        "rgbaBase64": b64::encode(&rgba),
        "pngBase64": b64::encode(&png)
    }]);

    let (docx_bytes, snapshot, _filename) =
        export_docx_roundtrip_inner(&export_req.to_string(), Some(&pre_raster.to_string()))
            .expect("export roundtrip docx");
    assert!(docx_bytes.starts_with(b"PK"));
    assert!(
        snapshot
            .asset_fingerprints
            .values()
            .any(|fp| fp.d_hash.starts_with("v2:canvas:")),
        "expected v2:canvas: dHash prefix, got {:?}",
        snapshot.asset_fingerprints
    );

    let analyze_opts = json!({
        "snapshot": snapshot,
        "scopeId": "spec-1",
        "currentDocument": doc_with_svg,
        "currentRevision": 1,
        "preRasterized": pre_raster
    });
    let analyzed =
        analyze_docx_roundtrip_inner(&docx_bytes, &analyze_opts.to_string()).expect("analyze");
    assert!(analyzed["report"].is_object());
    assert!(analyzed["kdocDiff"]["base"]["blocks"].is_array());
    assert!(analyzed["kdocDiff"]["left"]["blocks"].is_array());
    assert!(analyzed["kdocDiff"]["right"]["blocks"].is_array());

    // Apply empty decisions cleanly produces a validated result object.
    let applied = apply_docx_roundtrip_decisions_inner(
        &json!({
            "report": analyzed["report"],
            "snapshot": snapshot,
            "currentDocument": doc_with_svg,
            "decisions": []
        })
        .to_string(),
    )
    .expect("apply decisions");
    assert!(applied["document"].is_object() || applied["nextDocument"].is_object() || applied.is_object());
}

#[test]
fn docx_epub_reqif_confluence_notion_and_openapi_facades() {
    let payload = json!({
        "documentId": "d-codec",
        "locale": "zh-CN",
        "title": "Codec Doc",
        "body": sample_doc(),
        "assets": []
    });
    let docx = export_docx_inner(&payload.to_string(), None).expect("export docx");
    let parsed_docx = parse_docx_inner(&docx).expect("parse docx");
    assert!(parsed_docx["body"]["content"].is_array());

    let epub = export_epub_inner(&payload.to_string()).expect("export epub");
    assert!(epub.starts_with(b"PK"));

    let reqif_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<REQ-IF xmlns="http://www.omg.org/spec/ReqIF/20110401/reqif.xsd">
  <THE-HEADER>
    <REQ-IF-HEADER IDENTIFIER="hdr-1"><REQ-IF-VERSION>1.0</REQ-IF-VERSION><TITLE>Sample</TITLE></REQ-IF-HEADER>
  </THE-HEADER>
  <CORE-CONTENT><REQ-IF-CONTENT>
    <DATATYPES><DATATYPE-DEFINITION-STRING IDENTIFIER="dt-s" LONG-NAME="Str" MAX-LENGTH="255"/></DATATYPES>
    <SPEC-TYPES><SPEC-OBJECT-TYPE IDENTIFIER="t-req" LONG-NAME="Requirement">
      <SPEC-ATTRIBUTES><ATTRIBUTE-DEFINITION-STRING IDENTIFIER="a-name" LONG-NAME="ReqIF.Name"><TYPE><DATATYPE-DEFINITION-STRING-REF>dt-s</DATATYPE-DEFINITION-STRING-REF></TYPE></ATTRIBUTE-DEFINITION-STRING></SPEC-ATTRIBUTES>
    </SPEC-OBJECT-TYPE></SPEC-TYPES>
    <SPEC-OBJECTS><SPEC-OBJECT IDENTIFIER="obj-1"><TYPE><SPEC-OBJECT-TYPE-REF>t-req</SPEC-OBJECT-TYPE-REF></TYPE><VALUES><ATTRIBUTE-VALUE-STRING THE-VALUE="Hello ReqIF"><DEFINITION><ATTRIBUTE-DEFINITION-STRING-REF>a-name</ATTRIBUTE-DEFINITION-STRING-REF></DEFINITION></ATTRIBUTE-VALUE-STRING></VALUES></SPEC-OBJECT></SPEC-OBJECTS>
    <SPECIFICATIONS/>
  </REQ-IF-CONTENT></CORE-CONTENT>
</REQ-IF>"#;
    let reqif_out = import_reqif_inner(reqif_xml, None).expect("import reqif");
    assert_eq!(reqif_out["objects"].as_array().unwrap().len(), 1);

    let conf = import_confluence_inner(b"<h1>Conf</h1><p>Hello Confluence</p>", "page.html")
        .expect("import confluence");
    assert!(conf["body"]["content"].is_array());

    let notion = import_notion_markdown_inner(b"# Notion Title\n\nBody text.", "Page abcdef1234567890abcdef1234567890.md")
        .expect("import notion");
    assert_eq!(notion["notionPageId"], "abcdef1234567890abcdef1234567890");

    let oapi = br#"{"openapi":"3.0.3","info":{"title":"Demo API","version":"1.0.0"},"paths":{"/ping":{"get":{"operationId":"ping","summary":"Ping","responses":{"200":{"description":"ok"}}}}}}"#;
    let oapi_out = import_openapi_inner(oapi, "demo-api").expect("import openapi");
    assert_eq!(oapi_out["operationCount"], 1);
}
