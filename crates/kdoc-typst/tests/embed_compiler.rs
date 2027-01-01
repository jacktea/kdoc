#![cfg(feature = "embed-compiler")]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use kdoc_transfer::{
    DocumentContent, ExportAsset, ExportWarningCode, MemoryResolver, build_single_document_bundle,
};
use kdoc_typst::{
    CompileLimits, CompileOptions, FontCollection, MathMode, Options, TypstCompilePool, TypstError,
    compile_bundle_to_pdf, compile_source_package, generate, translate_latex_to_typst_math,
};
use serde_json::json;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn default_fonts() -> Arc<FontCollection> {
    #[cfg(feature = "embed-default-fonts")]
    {
        Arc::new(FontCollection::with_embedded_default_fonts())
    }
    #[cfg(not(feature = "embed-default-fonts"))]
    {
        let mut fc = FontCollection::new();
        let candidates = [
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ];
        for path in candidates {
            if let Ok(bytes) = std::fs::read(path) {
                fc.push_font_bytes(bytes);
            }
        }
        Arc::new(fc)
    }
}

fn find_cjk_font_bytes() -> Option<(String, Vec<u8>)> {
    if let Ok(custom) = std::env::var("KDOC_TEST_CJK_FONT")
        && let Ok(bytes) = std::fs::read(&custom)
    {
        return Some((custom, bytes));
    }
    for path in [
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            return Some((path.to_string(), bytes));
        }
    }
    None
}

#[test]
fn native_mitex_translates_complex_math_without_preview_package() {
    let formulas = [
        r"\frac{a+b}{c} + \sqrt[3]{x_i^2}",
        r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}",
        r"\int_0^{\infty} e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}",
        r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
        r"\begin{bmatrix} a & b \\ c & d \end{bmatrix}",
        r"\begin{cases} x^2 & x \ge 0 \\ -x & x < 0 \end{cases}",
        r"\mathbb{R}^n \to \mathcal{H}",
        r"\operatorname*{argmin}_{x \in \mathbb{R}} f(x)",
    ];
    for f in formulas {
        let converted = translate_latex_to_typst_math(f)
            .unwrap_or_else(|e| panic!("failed to translate {f:?}: {e}"));
        assert!(
            !converted.contains("@preview/mitex"),
            "must not emit @preview/mitex for {f:?}: {converted}"
        );
    }

    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "Embedded MiTeX Math" }] },
            {
                "type": "paragraph",
                "id": "p1",
                "content": [
                    { "type": "text", "text": "Inline formula: " },
                    { "type": "inlineMath", "attrs": { "latex": r"\frac{a+b}{c} + \sqrt{x}" } },
                    { "type": "text", "text": " end." }
                ]
            },
            { "type": "mathBlock", "id": "m1", "attrs": { "latex": r"\sum_{i=1}^{n} i^2 = \frac{n(n+1)(2n+1)}{6}" } },
            { "type": "mathBlock", "id": "m2", "attrs": { "latex": r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}" } },
            { "type": "mathBlock", "id": "m3", "attrs": { "latex": r"\begin{cases} x^2 & x \ge 0 \\ -x & x < 0 \end{cases}" } },
            { "type": "mathBlock", "id": "m4", "attrs": { "latex": r"\int_0^1 x^2\,dx = \frac{1}{3}" } },
            { "type": "mathBlock", "id": "m5", "attrs": { "latex": r"\operatorname*{argmin}_{x \in \mathbb{R}} f(x)" } }
        ]
    });
    let doc = DocumentContent {
        document_id: "doc-math".to_string(),
        locale: "en-US".to_string(),
        title: "Math Test".to_string(),
        slug: "math".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-01-01".to_string(),
        math_mode: MathMode::NativeMitex,
        ..Default::default()
    };
    let pkg = generate(&mut bundle, &mut opts).unwrap();
    assert!(pkg.uses_native_mitex);
    assert!(!pkg.uses_mitex);
    assert!(!pkg.combined_typst().contains("@preview/mitex"));
    assert!(pkg.file_data("mitex-prelude.typ").is_some());

    let res = compile_source_package(
        &pkg,
        default_fonts(),
        &CompileOptions {
            strict_mode: true,
            ..Default::default()
        },
    )
    .expect("native mitex math PDF must compile in strict mode");
    assert!(res.pdf.starts_with(b"%PDF-"));
    assert!(res.page_count >= 1);
    assert!(res.uses_native_mitex);
    assert!(
        !res.warnings
            .iter()
            .any(|w| w.code == ExportWarningCode::MathDegraded),
        "unexpected math degradation warnings: {:?}",
        res.warnings
    );
}

#[test]
fn malformed_and_hazardous_latex_degrades_gracefully() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "mathBlock", "id": "m-def", "attrs": { "latex": r"\def\foo{1}\foo" } },
            { "type": "mathBlock", "id": "m-input", "attrs": { "latex": r"\input{/etc/passwd}" } },
            { "type": "mathBlock", "id": "m-brace", "attrs": { "latex": r"\frac{a}{b" } },
            { "type": "paragraph", "id": "p-eval", "content": [{ "type": "inlineMath", "attrs": { "latex": r#"#eval("1+1")"# } }] }
        ]
    });
    let doc = DocumentContent {
        document_id: "doc-bad-math".to_string(),
        locale: "en-US".to_string(),
        title: "Bad Math".to_string(),
        slug: "bad-math".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-01-01".to_string(),
        ..Default::default()
    };
    let res = compile_bundle_to_pdf(
        &mut bundle,
        &mut opts,
        default_fonts(),
        &CompileOptions::default(),
    )
    .expect("degraded math must still produce valid PDF");
    assert!(res.pdf.starts_with(b"%PDF-"));
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == ExportWarningCode::MathDegraded)
    );
}

#[test]
fn structured_source_diagnostic_degrades_only_bad_block_without_regex() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p-ok-1", "content": [{ "type": "text", "text": "Good block zero" }] },
            { "type": "paragraph", "id": "p-bad", "content": [{ "type": "text", "text": "REPLACEWITHBROKEN" }] },
            { "type": "paragraph", "id": "p-ok-2", "content": [{ "type": "text", "text": "Good block two" }] }
        ]
    });
    let doc = DocumentContent {
        document_id: "doc-diag".to_string(),
        locale: "en-US".to_string(),
        title: "Diagnostic Isolation".to_string(),
        slug: "diag".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-01-01".to_string(),
        math_mode: MathMode::NativeMitex,
        ..Default::default()
    };
    let mut pkg = generate(&mut bundle, &mut opts).unwrap();

    // Inject a deterministic Typst runtime error into block index 1 only.
    let broken_src = pkg.doc_files[0].block_sources[1]
        .replace("REPLACEWITHBROKEN", r#"#image("/assets/does-not-exist.png")"#);
    pkg.doc_files[0].block_sources[1] = broken_src.clone();
    pkg.doc_files[0].source = pkg.doc_files[0]
        .source
        .replace("REPLACEWITHBROKEN", r#"#image("/assets/does-not-exist.png")"#);
    let doc_rel = pkg.doc_files[0].rel_path.clone();
    let doc_new_bytes = pkg.doc_files[0].source.as_bytes().to_vec();
    pkg.files
        .iter_mut()
        .find(|f| f.rel_path == doc_rel)
        .unwrap()
        .data = doc_new_bytes;

    let res = compile_source_package(
        &pkg,
        default_fonts(),
        &CompileOptions {
            strict_mode: false,
            ..Default::default()
        },
    )
    .expect("structured diagnostic fallback must recover");
    assert!(res.pdf.starts_with(b"%PDF-"));
    assert!(
        res.warnings
            .iter()
            .any(|w| w.code == ExportWarningCode::RenderBlockDegraded)
    );
    assert_eq!(res.degradations.len(), 1);
    assert_eq!(res.degradations[0].block_idx, 1);
    assert_eq!(res.degradations[0].block_id, "p-bad");
}

#[test]
fn chinese_and_math_pdf_prototype_compiles_with_cjk_font() {
    let mut fc = (*default_fonts()).clone_for_test();
    let Some((font_path, cjk_bytes)) = find_cjk_font_bytes() else {
        eprintln!("skipping CJK font check: no local CJK font found");
        return;
    };
    let added = fc.push_font_bytes(cjk_bytes);
    assert!(added > 0, "failed to parse CJK font from {font_path}");
    let families = fc.family_names();
    let cjk_family = families
        .iter()
        .find(|f| f.contains("Noto Sans CJK") || f.contains("Hiragino Sans GB") || f.contains("WenQuanYi"))
        .cloned()
        .unwrap_or_else(|| families[0].clone());

    let png = std::fs::read(repo_root().join("transfer/docxroundtrip/testdata/sample-asset.png"))
        .unwrap();
    let mut resolver = MemoryResolver::default();
    resolver.assets.insert(
        "img-1".to_string(),
        ExportAsset {
            asset_id: "img-1".to_string(),
            filename: "sample.png".to_string(),
            media_type: "image/png".to_string(),
            byte_size: png.len() as i64,
            data: png,
            ..Default::default()
        },
    );

    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "heading", "id": "h1", "attrs": { "level": 1 }, "content": [{ "type": "text", "text": "中文与公式内嵌排版原型" }] },
            {
                "type": "paragraph",
                "id": "p1",
                "content": [
                    { "type": "text", "text": "本测试验证进程内直接调用 Typst 与 Rust MiTeX 编译中文正文、行内公式 " },
                    { "type": "inlineMath", "attrs": { "latex": r"E = mc^2" } },
                    { "type": "text", "text": "、矩阵与图片。" }
                ]
            },
            { "type": "mathBlock", "id": "m1", "attrs": { "latex": r"A = \begin{pmatrix} \alpha & \beta \\ \gamma & \delta \end{pmatrix}, \quad \det(A) = \alpha\delta - \beta\gamma" } },
            {
                "type": "table",
                "id": "tbl1",
                "content": [
                    {
                        "type": "tableRow",
                        "id": "tr1",
                        "content": [
                            { "type": "tableHeader", "id": "th1", "content": [{ "type": "paragraph", "id": "thp1", "content": [{ "type": "text", "text": "维度" }] }] },
                            { "type": "tableHeader", "id": "th2", "content": [{ "type": "paragraph", "id": "thp2", "content": [{ "type": "text", "text": "结果" }] }] }
                        ]
                    },
                    {
                        "type": "tableRow",
                        "id": "tr2",
                        "content": [
                            { "type": "tableCell", "id": "td1", "content": [{ "type": "paragraph", "id": "tdp1", "content": [{ "type": "text", "text": "外部 CLI" }] }] },
                            { "type": "tableCell", "id": "td2", "content": [{ "type": "paragraph", "id": "tdp2", "content": [{ "type": "text", "text": "已彻底消除" }] }] }
                        ]
                    }
                ]
            },
            { "type": "image", "id": "img1", "attrs": { "assetId": "img-1", "altText": "示例图片" } }
        ]
    });
    let doc = DocumentContent {
        document_id: "doc-zh-proto".to_string(),
        locale: "zh-CN".to_string(),
        title: "中文与公式 PDF 原型".to_string(),
        slug: "zh-proto".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &resolver).unwrap();
    let theme = kdoc_typst::Theme {
        body_fonts: vec![cjk_family.clone(), "Libertinus Serif".to_string()],
        heading_fonts: vec![cjk_family],
        ..Default::default()
    };
    let mut opts = Options {
        single_document: true,
        theme: Some(&theme),
        cover_date: "2026-01-01".to_string(),
        ..Default::default()
    };
    let started = Instant::now();
    let res = compile_bundle_to_pdf(
        &mut bundle,
        &mut opts,
        Arc::new(fc),
        &CompileOptions {
            strict_mode: true,
            ..Default::default()
        },
    )
    .expect("chinese + math + image PDF must compile");
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert!(res.pdf.starts_with(b"%PDF-"));
    assert!(res.page_count >= 1);
    eprintln!(
        "[embed-typst-proto] font={font_path} pages={} pdf_bytes={} compile_ms={elapsed_ms:.2}",
        res.page_count,
        res.pdf.len()
    );
}

#[test]
fn compile_limits_and_worker_pool_enforce_bounds() {
    let body = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "Pool job" }] }
        ]
    });
    let doc = DocumentContent {
        document_id: "doc-pool".to_string(),
        locale: "en-US".to_string(),
        title: "Pool".to_string(),
        slug: "pool".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &MemoryResolver::default()).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-01-01".to_string(),
        math_mode: MathMode::NativeMitex,
        ..Default::default()
    };
    let pkg = generate(&mut bundle, &mut opts).unwrap();
    let fonts = default_fonts();

    // Limit exceeded rejected pre-flight.
    let err = compile_source_package(
        &pkg,
        Arc::clone(&fonts),
        &CompileOptions {
            limits: CompileLimits {
                max_total_source_bytes: 16,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, TypstError::LimitExceeded(_)));

    // Worker pool executes concurrent compiles cleanly.
    let pool = TypstCompilePool::new(2, 4).unwrap();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let p = pkg.clone();
        let f = Arc::clone(&fonts);
        handles.push(pool.compile(p, f, CompileOptions::default()));
    }
    for h in handles {
        let out = h.expect("pool compile ok");
        assert!(out.pdf.starts_with(b"%PDF-"));
    }
}

trait FontCloneExt {
    fn clone_for_test(&self) -> FontCollection;
}

impl FontCloneExt for FontCollection {
    fn clone_for_test(&self) -> FontCollection {
        let mut out = FontCollection::new();
        for idx in 0..self.font_count() {
            if let Some(f) = self.font(idx) {
                out.push_font_bytes(f.data().as_slice().to_vec());
            }
        }
        out
    }
}
