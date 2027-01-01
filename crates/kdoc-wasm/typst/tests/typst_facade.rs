use kdoc_typst_wasm::core_api::TypstEngineCore;
use serde_json::json;

#[test]
fn typst_engine_core_registers_external_fonts_and_compiles_cjk_math() {
    let mut engine = TypstEngineCore::new();
    assert_eq!(engine.font_count(), 0);

    let cjk_candidates = [
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    ];
    let Some(bytes) = cjk_candidates.iter().find_map(|p| std::fs::read(p).ok()) else {
        eprintln!("skipping typst_facade font test: no system CJK font found");
        return;
    };
    let added = engine.register_font(bytes);
    assert!(added > 0);
    let families = engine.loaded_font_families();
    assert!(!families.is_empty());

    let input = json!({
        "documentId": "doc-wasm-typst",
        "locale": "zh-CN",
        "title": "WASM Typst",
        "body": {
            "schema": "kdoc",
            "version": 1,
            "type": "document",
            "content": [
                { "type": "heading", "id": "h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "浏览器按需字体 PDF 编译" }] },
                { "type": "mathBlock", "id": "m1", "attrs": { "latex": r"\frac{1}{2} + \sqrt{x}" } }
            ]
        }
    });
    let opts = json!({
        "coverDate": "2026-01-01",
        "theme": {
            "bodyFonts": [families[0]],
            "headingFonts": [families[0]]
        }
    });
    let (pdf, meta) = engine
        .compile_kdoc_to_pdf(&input.to_string(), Some(&opts.to_string()))
        .expect("compile PDF via TypstEngineCore");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(meta.page_count >= 1);
    assert!(meta.uses_native_mitex);
}
