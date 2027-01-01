//! Single-pass Typst invariant scanner ported from `transfer/typst/invariant_test.go`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::LazyLock;

use kdoc_transfer::{
    DocumentContent, ExportAsset, MemoryResolver, build_single_document_bundle,
    is_well_formed_svg,
};
use kdoc_typst::{Options, SourcePackage, generate};
use regex::Regex;
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Root,
    Bracket,
    Paren,
    TableHeaderParen,
    Brace,
}

#[derive(Default)]
struct ScanSummary {
    declared_labels: HashMap<String, usize>,
    referenced_labels: HashSet<String>,
    included_docs: Vec<String>,
}

static ALLOWED_DOC_INCLUDE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^#include\s+"/(docs/[A-Za-z0-9_.-]+\.typ)"$"#).unwrap());
static DOC_FILE_REL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^docs/\d{4,}_[A-Za-z0-9_-]+\.typ$").unwrap());
static STAGED_IMAGE_CALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:image|df-nested-media)\((?:[^"]*?, )?"/((?:assets|attachments)/[^"]+)""#)
        .unwrap()
});
static RELATIVE_IMAGE_CALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:image|df-nested-media)\((?:[^"]*?, )?"((?:assets|attachments)/[^"]+)""#)
        .unwrap()
});
static COVER_FIELD_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"cover-(?:logo|image): "/([^"]+)""#).unwrap());
static PDF_ATTACH_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"#pdf\.attach\("(/[^"]+)""#).unwrap());

fn is_allowed_import(line: &str) -> bool {
    matches!(
        line,
        r#"#import "@preview/mitex:0.2.7": mitex, mi"#
            | r#"#import "/mitex-prelude.typ": *"#
            | r#"#import "/template-base.typ": *"#
            | r#"#import "/template.typ": *"#
    )
}

fn is_forbidden_directive(ident: &str) -> bool {
    matches!(ident, "import" | "include" | "eval" | "panic" | "read")
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn is_valid_typst_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 300
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':' | b'.'))
}

fn is_following_hash_call(src: &[u8], paren_idx: usize) -> bool {
    if paren_idx == 0 {
        return false;
    }
    let prev = src[paren_idx - 1];
    if prev == b']' || prev == b')' || !is_ident_continue(prev) {
        return false;
    }
    let mut j = paren_idx as isize - 1;
    while j >= 0 && (is_ident_continue(src[j as usize]) || src[j as usize] == b'.') {
        j -= 1;
    }
    j >= 0 && src[j as usize] == b'#'
}

fn is_table_header_call(src: &[u8], paren_idx: usize) -> bool {
    let mut j = paren_idx;
    while j > 0 && matches!(src[j - 1], b' ' | b'\t') {
        j -= 1;
    }
    const NEEDLE: &[u8] = b"table.header";
    if j < NEEDLE.len() || &src[j - NEEDLE.len()..j] != NEEDLE {
        return false;
    }
    let before = j - NEEDLE.len();
    before == 0 || (!is_ident_continue(src[before - 1]) && src[before - 1] != b'.')
}

fn verify_typst_invariants(src: &str) -> Result<ScanSummary, String> {
    verify_typst_file_invariants(src, false, true)
}

fn verify_typst_file_invariants(
    src: &str,
    allow_doc_includes: bool,
    check_label_closure: bool,
) -> Result<ScanSummary, String> {
    let mut summary = ScanSummary::default();
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut stack = vec![FrameKind::Root];
    let mut in_code_stmt = false;
    let mut table_header_depth = 0usize;
    let mut at_line_start = true;
    let mut seen_non_space = false;

    let mut i = 0usize;
    while i < n {
        let top = *stack.last().unwrap();
        let in_code_mode = matches!(
            top,
            FrameKind::Paren | FrameKind::TableHeaderParen | FrameKind::Brace
        ) || in_code_stmt;
        let b = bytes[i];

        if b == b'\n' {
            if in_code_stmt && matches!(top, FrameKind::Root | FrameKind::Bracket) {
                in_code_stmt = false;
            }
            at_line_start = true;
            seen_non_space = false;
            i += 1;
            continue;
        }
        if b == b'\r' {
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            let mut depth = 1usize;
            i += 2;
            while i < n && depth > 0 {
                if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < n && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth > 0 {
                return Err("unclosed block comment /*".to_string());
            }
            continue;
        }
        if in_code_mode && b == b'"' {
            i += 1;
            let mut closed = false;
            while i < n {
                if bytes[i] == b'\\' {
                    if i + 1 >= n {
                        return Err("unclosed string literal after trailing backslash".to_string());
                    }
                    let ch = src[i + 1..].chars().next().unwrap();
                    i += 1 + ch.len_utf8();
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    closed = true;
                    break;
                }
                let ch = src[i..].chars().next().unwrap();
                i += ch.len_utf8();
            }
            if !closed {
                return Err("unclosed string literal".to_string());
            }
            at_line_start = false;
            seen_non_space = true;
            continue;
        }
        if !in_code_mode && b == b'\\' {
            if i + 1 >= n {
                return Err("trailing backslash at EOF".to_string());
            }
            let next_ch = src[i + 1..].chars().next().unwrap();
            if matches!(next_ch, '\n' | '\r' | ' ' | '\t') {
                return Err(format!("stray unescaped backslash before whitespace at byte {i}"));
            }
            i += 1 + next_ch.len_utf8();
            at_line_start = false;
            seen_non_space = true;
            continue;
        }
        if !in_code_mode && at_line_start && !seen_non_space {
            let ch = src[i..].chars().next().unwrap();
            if ch.is_whitespace() {
                i += ch.len_utf8();
                continue;
            }
            if b.is_ascii_digit() {
                let mut j = i;
                while j < n && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if j < n && bytes[j] == b'.' {
                    let after = j + 1;
                    let is_list = after == n
                        || src[after..].chars().next().is_some_and(char::is_whitespace);
                    if is_list {
                        return Err(format!("unescaped line-start ordered list at byte {i}"));
                    }
                }
            }
            at_line_start = false;
            seen_non_space = true;
        }
        if in_code_stmt && matches!(top, FrameKind::Root | FrameKind::Bracket) && b == b';' {
            in_code_stmt = false;
            i += 1;
            continue;
        }
        if !in_code_mode && b == b'#' {
            if src[i..].starts_with("#import") && (i + 7 == n || !is_ident_continue(bytes[i + 7])) {
                let line_end = src[i..].find('\n').map(|o| i + o).unwrap_or(n);
                let line = src[i..line_end].trim();
                if !is_allowed_import(line) {
                    return Err(format!("disallowed #import directive {line:?}"));
                }
                i = line_end;
                continue;
            }
            if allow_doc_includes
                && src[i..].starts_with("#include")
                && (i + 8 == n || !is_ident_continue(bytes[i + 8]))
            {
                let line_end = src[i..].find('\n').map(|o| i + o).unwrap_or(n);
                let line = src[i..line_end].trim();
                let Some(caps) = ALLOWED_DOC_INCLUDE_RE.captures(line) else {
                    return Err(format!("disallowed #include directive {line:?}"));
                };
                summary.included_docs.push(caps[1].to_string());
                i = line_end;
                continue;
            }
            let mut j = i + 1;
            while j < n && is_ident_continue(bytes[j]) {
                j += 1;
            }
            let ident = &src[i + 1..j];
            if is_forbidden_directive(ident) {
                return Err(format!("forbidden unescaped #{ident} directive"));
            }
            if matches!(ident, "set" | "show" | "let") {
                in_code_stmt = true;
            }
            at_line_start = false;
            seen_non_space = true;
            i = j;
            continue;
        }
        if in_code_mode && b == b'#' {
            let mut j = i + 1;
            while j < n && is_ident_continue(bytes[j]) {
                j += 1;
            }
            let ident = &src[i + 1..j];
            if is_forbidden_directive(ident) {
                return Err(format!("forbidden #{ident} directive in code mode"));
            }
            i = j;
            continue;
        }
        if b == b'<' {
            let Some(end_rel) = src[i + 1..].find('>') else {
                return Err("unclosed <label>".to_string());
            };
            if end_rel == 0 {
                return Err("empty <label>".to_string());
            }
            let label = &src[i + 1..i + 1 + end_rel];
            if !is_valid_typst_label(label) {
                return Err(format!("invalid <label> {label:?}"));
            }
            if in_code_mode {
                summary.referenced_labels.insert(label.to_string());
            } else {
                if table_header_depth > 0 {
                    return Err(format!("label <{label}> forbidden inside repeating table.header"));
                }
                let cnt = summary.declared_labels.entry(label.to_string()).or_insert(0);
                *cnt += 1;
                if *cnt > 1 {
                    return Err(format!("duplicate label declaration <{label}>"));
                }
            }
            at_line_start = false;
            seen_non_space = true;
            i += 1 + end_rel + 1;
            continue;
        }
        if b == b'>' {
            return Err("unexpected unescaped '>'".to_string());
        }
        match b {
            b'[' => {
                stack.push(FrameKind::Bracket);
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b']' => {
                if top != FrameKind::Bracket {
                    return Err("unmatched closing ']'".to_string());
                }
                stack.pop();
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b'(' if in_code_mode || is_following_hash_call(bytes, i) => {
                if in_code_mode && is_table_header_call(bytes, i) {
                    stack.push(FrameKind::TableHeaderParen);
                    table_header_depth += 1;
                } else {
                    stack.push(FrameKind::Paren);
                }
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b')' if top == FrameKind::TableHeaderParen => {
                table_header_depth -= 1;
                stack.pop();
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b')' if top == FrameKind::Paren => {
                stack.pop();
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b'{' if in_code_mode => {
                stack.push(FrameKind::Brace);
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            b'}' if top == FrameKind::Brace => {
                stack.pop();
                at_line_start = false;
                seen_non_space = true;
                i += 1;
                continue;
            }
            _ => {}
        }
        let ch = src[i..].chars().next().unwrap();
        if !matches!(b, b' ' | b'\t') {
            at_line_start = false;
            seen_non_space = true;
        }
        i += ch.len_utf8();
    }

    if stack.len() != 1 || stack[0] != FrameKind::Root {
        return Err("unclosed delimiter stack at EOF".to_string());
    }
    if check_label_closure {
        for r in &summary.referenced_labels {
            if !summary.declared_labels.contains_key(r) {
                return Err(format!("dangling label reference <{r}>"));
            }
        }
    }
    Ok(summary)
}

pub fn verify_source_package(pkg: &SourcePackage) -> Result<(), String> {
    let main_sum = verify_typst_file_invariants(&pkg.main_typst, true, false)?;
    if pkg.doc_files.is_empty() {
        return Err("missing per-document DocFiles".to_string());
    }
    for lbl in main_sum.declared_labels.keys() {
        if lbl.starts_with("blk-") {
            return Err(format!("MainTypst must not declare block anchor <{lbl}>"));
        }
    }
    let mut global_decl = main_sum.declared_labels;
    let mut global_ref = main_sum.referenced_labels;

    let mut file_map: HashMap<&str, &[u8]> = HashMap::new();
    for f in &pkg.files {
        if f.rel_path.starts_with('/') || f.rel_path.contains("..") {
            return Err(format!("unsafe SourceFile path {:?}", f.rel_path));
        }
        if file_map.insert(f.rel_path.as_str(), f.data.as_slice()).is_some() {
            return Err(format!("duplicate SourceFile path {:?}", f.rel_path));
        }
    }
    if !file_map.contains_key("template.typ") {
        return Err("missing template.typ".to_string());
    }

    let included: HashSet<&str> = main_sum.included_docs.iter().map(String::as_str).collect();
    for df in &pkg.doc_files {
        if !DOC_FILE_REL_RE.is_match(&df.rel_path) {
            return Err(format!("unexpected doc rel_path {:?}", df.rel_path));
        }
        if !df.source.starts_with(r#"#import "/template.typ": *"#) {
            return Err(format!("doc file {:?} missing leading template import", df.rel_path));
        }
        if df.source.contains("#pdf.attach(") {
            return Err(format!("doc file {:?} must not emit #pdf.attach", df.rel_path));
        }
        if !included.contains(df.rel_path.as_str()) {
            return Err(format!("MainTypst missing #include for {:?}", df.rel_path));
        }
        let doc_sum = verify_typst_file_invariants(&df.source, false, false)?;
        for (lbl, cnt) in doc_sum.declared_labels {
            let entry = global_decl.entry(lbl.clone()).or_insert(0);
            *entry += cnt;
            if *entry > 1 {
                return Err(format!("duplicate label declaration <{lbl}>"));
            }
        }
        global_ref.extend(doc_sum.referenced_labels);
    }

    for r in &global_ref {
        if !global_decl.contains_key(r) {
            return Err(format!("dangling label reference <{r}>"));
        }
    }

    let check_media = |rel: &str| -> Result<(), String> {
        let Some(data) = file_map.get(rel) else {
            return Err(format!("missing staged media {rel:?}"));
        };
        if rel.ends_with(".png") {
            if !data.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']) {
                return Err(format!("{rel:?} lacks PNG magic"));
            }
        } else if rel.ends_with(".svg") && !is_well_formed_svg(data) {
            return Err(format!("{rel:?} is not well-formed SVG"));
        }
        Ok(())
    };

    for cap in COVER_FIELD_PATH_RE.captures_iter(&pkg.main_typst) {
        check_media(&cap[1])?;
    }
    for cap in PDF_ATTACH_PATH_RE.captures_iter(&pkg.main_typst) {
        let rel = cap[1].trim_start_matches('/');
        if !file_map.contains_key(rel) {
            return Err(format!("pdf.attach missing staged file {rel:?}"));
        }
    }
    for df in &pkg.doc_files {
        if RELATIVE_IMAGE_CALL_RE.is_match(&df.source) {
            return Err(format!("doc {:?} has relative image path", df.rel_path));
        }
        for cap in STAGED_IMAGE_CALL_RE.captures_iter(&df.source) {
            check_media(&cap[1])?;
        }
    }
    Ok(())
}

#[test]
fn invariant_scanner_rejects_all_18_negative_cases() {
    let cases = [
        ("unclosed bracket", "#df-quote[\nhello\n"),
        ("trailing escaped closing bracket", "#df-quote[\nhello\\]"),
        ("stray backslash before newline", "#df-quote[\nhello\\\n]"),
        ("stray backslash before space", "#df-quote[\nhello\\ \n]"),
        ("unclosed paren", "#df-card(\"Title\", [body]"),
        ("unclosed string literal", "#df-codeblock(\"go\", \"unterminated)"),
        ("unclosed label", "#metadata(\"blk\") <blk-unclosed\n"),
        ("unexpected unescaped gt", "hello > world\n"),
        ("injected import in body", "#import \"/etc/passwd\": *\n"),
        ("injected include", "#include \"secret.typ\"\n"),
        ("injected eval", "#eval(\"1+1\")\n"),
        ("dangling label reference", "#link(<blk-missing-1>)[Jump]\n"),
        (
            "duplicate label declaration",
            "#metadata(\"blk\") <blk-dup>\n#metadata(\"blk\") <blk-dup>\n",
        ),
        ("unescaped line start ordered list", "#df-quote[\n1. accidental enum\n]\n"),
        ("unescaped indented ordered list", "  42. item\n"),
        ("unclosed block comment", "/* dangling comment"),
        (
            "label inside repeating table.header",
            "#table(columns: (1fr, 1fr), table.header(repeat: true, [#metadata(\"blk\") <blk-in-hdr>\nH1], [H2]), [B1], [B2])\n",
        ),
        ("injected include in doc file", "#include \"/docs/0000_a.typ\"\n"),
    ];
    for (name, src) in cases {
        assert!(
            verify_typst_invariants(src).is_err(),
            "expected scanner to reject {name:?}"
        );
    }
}

#[test]
fn invariant_scanner_passes_rich_document_package() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let body: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("schema/kdoc/fixtures/rich-document.json")).unwrap(),
    )
    .unwrap();
    let png = std::fs::read(root.join("transfer/docxroundtrip/testdata/sample-asset.png")).unwrap();
    let mut resolver = MemoryResolver::default();
    for id in ["img-1", "asset-1", "asset-png", "sample-asset-png", "att-1"] {
        resolver.assets.insert(
            id.to_string(),
            ExportAsset {
                asset_id: id.to_string(),
                filename: format!("{id}.png"),
                media_type: "image/png".to_string(),
                byte_size: png.len() as i64,
                data: png.clone(),
                ..Default::default()
            },
        );
    }
    let doc = DocumentContent {
        document_id: "doc-inv-rich".to_string(),
        locale: "zh-CN".to_string(),
        title: "Invariant Check".to_string(),
        slug: "inv".to_string(),
        revision: Some(1),
        body,
    };
    let mut bundle = build_single_document_bundle(&doc, &resolver).unwrap();
    let mut opts = Options {
        single_document: true,
        cover_date: "2026-12-18".to_string(),
        ..Default::default()
    };
    let pkg = generate(&mut bundle, &mut opts).unwrap();
    verify_source_package(&pkg).expect("rich document must pass all Typst invariants");
}
