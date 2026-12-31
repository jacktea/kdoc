use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;

use kdoc_transfer::{
    DocumentContent, ExportAsset, ExportDrawing, ExportWarningCode, MemoryResolver,
    PdfOptions, ResolvedBlock, TriState, build_single_document_bundle,
};
use kdoc_typst::{
    CustomTemplate, EMBEDDED_TEMPLATE, Options, SourceFile, Theme, generate,
    is_supported_mitex_latex, normalize_resolved_blocks_for_export, parse_theme_json,
    parse_theme_yaml, prepare_sandbox_asset, render_degraded_document_plain_text,
    render_doc_file_with_degraded_blocks, render_theme_dict,
};
use serde_json::json;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn embedded_template_matches_go_byte_for_byte() {
    let go_tpl = std::fs::read_to_string(repo_root().join("transfer/typst/template.typ"))
        .expect("read go template.typ");
    assert_eq!(EMBEDDED_TEMPLATE, go_tpl);
}

#[test]
fn theme_json_yaml_merge_accent_promotion_and_custom_template_security() {
    let json_raw = br##"{
        "accentColor": "#2563eb",
        "bodyFonts": ["Noto Sans CJK SC"],
        "bodyFontSizePt": 10.5,
        "marginTopMm": 20,
        "coverStyle": "banner",
        "showPageNumbers": true,
        "pageNumberFormat": "{page} / {total}"
    }"##;
    let th_json = parse_theme_json(json_raw).expect("parse json theme");
    assert_eq!(th_json.accent_color, "#2563eb");

    // Unknown field rejected.
    assert!(parse_theme_json(br#"{"unknownField": 1}"#).is_err());

    let yaml_raw = br##"
accentColor: "#0f172a"
bodyFonts:
  - "Inter"
  - "Noto Sans"
bodyFontSizePt: 11
marginLeftMm: 18
coverStyle: centered
coverMeta:
  - label: Author
    value: Alice
"##;
    let th_yaml = parse_theme_yaml(yaml_raw).expect("parse yaml theme");
    assert_eq!(th_yaml.body_fonts.len(), 2);
    assert_eq!(th_yaml.cover_meta[0].label, "Author");

    // Duplicate YAML key, unknown field, non-mapping root rejected.
    assert!(parse_theme_yaml(b"coverStyle: centered\ncoverStyle: banner\n").is_err());
    assert!(parse_theme_yaml(b"bogus: true\n").is_err());
    assert!(parse_theme_yaml(b"- a\n- b\n").is_err());

    // Single-element arrays keep trailing comma; accentColor excluded from theme dict.
    let dict = render_theme_dict(Some(&th_json));
    assert!(dict.contains(r#"body-fonts: ("Noto Sans CJK SC",)"#));
    assert!(!dict.contains("accent-color"));
    assert!(dict.contains(r#"(kind: "page", value: "")"#));

    let merged = th_json.merge(Some(&th_yaml));
    assert_eq!(merged.accent_color, "#0f172a");
    assert_eq!(merged.margin_top_mm, 20.0);

    // CustomTemplate rejects traversal and reserved sandbox paths.
    let bad_trav = CustomTemplate {
        source: "#let f() = []".to_string(),
        assets: vec![SourceFile {
            rel_path: "../secret.png".to_string(),
            data: vec![1],
        }],
        ..Default::default()
    };
    assert!(bad_trav.validate().is_err());

    let bad_reserved = CustomTemplate {
        source: "#let f() = []".to_string(),
        assets: vec![SourceFile {
            rel_path: "docs/0000_x.typ".to_string(),
            data: vec![1],
        }],
        ..Default::default()
    };
    assert!(bad_reserved.validate().is_err());

    // Valid theme promotes accentColor to top-level accent-color arg.
    let doc = DocumentContent {
        document_id: "d-theme".to_string(),
        locale: "zh-CN".to_string(),
        title: "Theme Doc".to_string(),
        slug: "theme".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [{ "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "Hi" }] }]
        }),
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        theme: Some(&th_json),
        ..Default::default()
    };
    let pkg = generate(&mut bundle, &mut opts).unwrap();
    assert!(pkg.main_typst.contains(r##"accent-color: "#2563EB""##));
    assert!(pkg.main_typst.contains("cover-date: \"\""));
}

#[test]
fn mitex_validator_accepts_safe_subset_and_rejects_hazards() {
    assert!(is_supported_mitex_latex(r"\frac{a+b}{c} + \sqrt{x_i^2}").is_ok());
    assert!(is_supported_mitex_latex(r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}").is_ok());
    assert!(is_supported_mitex_latex(r"\left( \sum_{i=1}^n x_i \right)").is_ok());

    for bad in [
        "",
        r"x $ y",
        r"\def\foo{1}",
        r"\input{secret}",
        r"\begin{tikzpicture}\end{tikzpicture}",
        r"\frac{a}{b",
        r"\left( x",
        r"\begin{matrix} a \end{pmatrix}",
        r"\unknownmacro{x}",
    ] {
        assert!(is_supported_mitex_latex(bad).is_err(), "should reject {bad:?}");
    }
    let too_deep = format!("{}x{}", "{".repeat(40), "}".repeat(40));
    assert!(is_supported_mitex_latex(&too_deep).is_err());
}

#[test]
fn media_validation_covers_formats_and_malformed_payloads() {
    let png = std::fs::read(repo_root().join("transfer/docxroundtrip/testdata/sample-asset.png")).unwrap();
    assert!(prepare_sandbox_asset("assets/ok.png", "image/png", &png).is_some());
    // Truncated PNG rejected.
    assert!(prepare_sandbox_asset("assets/bad.png", "image/png", &png[..20]).is_none());
    // BMP / ICO / TIFF / AVIF rejected.
    assert!(prepare_sandbox_asset("assets/a.bmp", "image/bmp", b"BM123456").is_none());
    assert!(prepare_sandbox_asset("assets/a.ico", "image/x-icon", &[0, 0, 1, 0, 1, 0]).is_none());
    assert!(prepare_sandbox_asset("assets/a.tif", "image/tiff", b"II*\x001234").is_none());
    assert!(prepare_sandbox_asset("assets/a.avif", "image/avif", b"\x00\x00\x00\x18ftypavif").is_none());
    // Scanless JPEG rejected.
    assert!(prepare_sandbox_asset("assets/bad.jpg", "image/jpeg", &[0xFF, 0xD8, 0xFF, 0xD9]).is_none());
    // Valid SVG accepted; malformed SVG / non-SVG XML rejected (and script SVG rejected for drawingBlock).
    let good_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20"/></svg>"#;
    let malformed_svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect></svg>"#;
    let not_svg = br#"<html/>"#;
    let script_svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
    assert!(prepare_sandbox_asset("assets/ok.svg", "image/svg+xml", good_svg).is_some());
    assert!(prepare_sandbox_asset("assets/bad.svg", "image/svg+xml", malformed_svg).is_none());
    assert!(prepare_sandbox_asset("assets/not.svg", "image/svg+xml", not_svg).is_none());
    assert!(kdoc_transfer::validate_drawing_svg(script_svg).is_err());
}

#[test]
fn normalize_preserves_one_column_merges_7_columns_and_caps_depths() {
    let one_col = vec![ResolvedBlock {
        block_type: "columns".to_string(),
        id: "c1".to_string(),
        content: vec![ResolvedBlock {
            block_type: "column".to_string(),
            id: "col-0".to_string(),
            content: vec![ResolvedBlock {
                block_type: "paragraph".to_string(),
                id: "p0".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    let norm_one = normalize_resolved_blocks_for_export(&one_col);
    assert_eq!(norm_one.len(), 1);
    assert_eq!(norm_one[0].block_type, "columns");
    assert_eq!(norm_one[0].content.len(), 1);

    let seven_cols = vec![ResolvedBlock {
        block_type: "columns".to_string(),
        id: "c7".to_string(),
        content: (0..7)
            .map(|i| ResolvedBlock {
                block_type: "column".to_string(),
                id: format!("col-{i}"),
                content: vec![ResolvedBlock {
                    block_type: "paragraph".to_string(),
                    id: format!("p-{i}"),
                    ..Default::default()
                }],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }];
    let norm_seven = normalize_resolved_blocks_for_export(&seven_cols);
    assert_eq!(norm_seven[0].content.len(), 6);
    assert_eq!(norm_seven[0].content[5].content.len(), 2);

    // List nesting deeper than 8 is flattened.
    let mut node = ResolvedBlock {
        block_type: "paragraph".to_string(),
        id: "leaf".to_string(),
        ..Default::default()
    };
    for lvl in 0..10 {
        node = ResolvedBlock {
            block_type: "bulletList".to_string(),
            id: format!("ul-{lvl}"),
            content: vec![ResolvedBlock {
                block_type: "listItem".to_string(),
                id: format!("li-{lvl}"),
                content: vec![node],
                ..Default::default()
            }],
            ..Default::default()
        };
    }
    let norm_list = normalize_resolved_blocks_for_export(&[node]);
    fn max_list_depth(blocks: &[ResolvedBlock]) -> usize {
        blocks
            .iter()
            .map(|b| {
                let self_d = usize::from(b.block_type == "bulletList");
                self_d + max_list_depth(&b.content)
            })
            .max()
            .unwrap_or(0)
    }
    assert!(max_list_depth(&norm_list) <= 8);
}

#[test]
fn font_size_13_12pt_attachments_dedup_drawings_and_degraded_anchors() {
    let png = std::fs::read(repo_root().join("transfer/docxroundtrip/testdata/sample-asset.png")).unwrap();
    let bad_svg = br#"<svg><script>alert(1)</script></svg>"#;
    let mut resolver = MemoryResolver::default();
    resolver.assets.insert(
        "att-shared".to_string(),
        ExportAsset {
            asset_id: "att-shared".to_string(),
            filename: "spec.txt".to_string(),
            media_type: "text/plain".to_string(),
            byte_size: 5,
            data: b"hello".to_vec(),
            ..Default::default()
        },
    );
    resolver.drawings.insert(
        ("dr-1".to_string(), 1),
        ExportDrawing {
            drawing_id: "dr-1".to_string(),
            version: 1,
            title: "Diagram".to_string(),
            width_px: 240,
            height_px: 120,
            svg_data: bad_svg.to_vec(),
            png_data: png,
            schema_data: vec![],
            zip_svg_path: "drawings/dr-1.svg".to_string(),
            metadata_only: false,
        },
    );

    let doc = DocumentContent {
        document_id: "doc-feat".to_string(),
        locale: "zh-CN".to_string(),
        title: "Features".to_string(),
        slug: "feat".to_string(),
        revision: Some(1),
        body: json!({
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                {
                    "type": "paragraph",
                    "id": "p-font",
                    "content": [{
                        "type": "text",
                        "text": "Sized 20px",
                        "marks": [
                            { "type": "textStyle", "attrs": { "fontSize": 20 } },
                            { "type": "link", "attrs": { "href": "#p-target" } }
                        ]
                    }]
                },
                { "type": "paragraph", "id": "p-target", "content": [{ "type": "text", "text": "Target" }] },
                { "type": "mathBlock", "id": "m-bad", "attrs": { "latex": "\\def\\x{1}" } },
                { "type": "attachment", "id": "a1", "attrs": { "assetId": "att-shared" } },
                { "type": "attachment", "id": "a2", "attrs": { "assetId": "att-shared" } },
                { "type": "drawingBlock", "id": "d1", "attrs": { "drawingId": "dr-1", "version": 1 } }
            ]
        }),
    };
    let mut bundle = build_single_document_bundle(&doc, &resolver).unwrap();
    let pdf_opts = PdfOptions {
        include_cover: Some(false),
        include_toc: Some(false),
        accent_color: TriState::Value("#123456".to_string()),
        ..Default::default()
    };
    let mut opts = Options {
        single_document: true,
        pdf_options: Some(&pdf_opts),
        cover_date: "2026-01-01".to_string(),
        ..Default::default()
    };
    let pkg = generate(&mut bundle, &mut opts).unwrap();
    let df = pkg.doc_file_by_id("doc-feat").unwrap();

    // 20px * 10.5 / 16 = 13.125 -> round-half-to-even -> 13.12pt.
    assert!(df.source.contains("size: 13.12pt"), "{}", df.source);
    // Attachments emitted ONCE at top level of main.typ, never inside docs/*.typ.
    assert_eq!(pkg.main_typst.matches("#pdf.attach(").count(), 1);
    assert!(!df.source.contains("#pdf.attach("));
    assert!(!pkg.warnings.iter().any(|w| w.code == ExportWarningCode::AttachmentMetadataOnly));
    // Degraded math warning emitted.
    assert!(pkg.warnings.iter().any(|w| w.code == ExportWarningCode::MathDegraded));
    // Invalid SVG fell back to PNG for drawingBlock.
    assert!(pkg.files.iter().any(|f| f.rel_path.ends_with(".png")));

    // Degraded block and document preserve referenced anchors.
    let mut deg = HashSet::new();
    deg.insert(1usize);
    let (deg_src, _) = render_doc_file_with_degraded_blocks(df, &deg, "zh", false);
    assert!(deg_src.contains("<blk-doc-feat-p-target>"));
    let deg_doc = render_degraded_document_plain_text(df, &pkg.referenced_labels, "zh", false);
    assert!(deg_doc.contains("<blk-doc-feat-p-target>"));
}

#[test]
fn go_cli_typst_export_parity_structure() {
    let root = repo_root();
    let fixture = root.join("schema/kdoc/fixtures/rich-document.json");
    let out_dir = std::env::temp_dir().join(format!("kdoc-typst-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);

    let out_dir_arg = format!("{}/", out_dir.to_str().unwrap());
    let go_res = Command::new("go")
        .current_dir(&root)
        .args([
            "run",
            "./cmd/kdoc",
            "export",
            "--to",
            "typst",
            "-o",
            &out_dir_arg,
            fixture.to_str().unwrap(),
        ])
        .output()
        .expect("run go export typst");
    assert!(
        go_res.status.success(),
        "go typst export failed: {}",
        String::from_utf8_lossy(&go_res.stderr)
    );
    let go_main = std::fs::read_to_string(out_dir.join("main.typ")).expect("read go main.typ");

    let body: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&fixture).unwrap()).unwrap();
    let doc = DocumentContent {
        document_id: "doc-rich".to_string(),
        locale: "zh-CN".to_string(),
        title: "rich-document".to_string(),
        slug: "rich-document".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-01-01".to_string(),
        ..Default::default()
    };
    let rust_pkg = generate(&mut bundle, &mut opts).unwrap();

    assert!(go_main.contains(r#"#import "/template.typ": *"#));
    assert!(rust_pkg.main_typst.contains(r#"#import "/template.typ": *"#));
    assert!(go_main.contains("#include \"/docs/"));
    assert!(rust_pkg.main_typst.contains("#include \"/docs/"));
    assert_eq!(rust_pkg.doc_files.len(), 1);
    assert!(rust_pkg.file_data("template.typ").unwrap() == EMBEDDED_TEMPLATE.as_bytes());
    let _ = Theme::default();
    let _ = std::fs::remove_dir_all(&out_dir);
}
