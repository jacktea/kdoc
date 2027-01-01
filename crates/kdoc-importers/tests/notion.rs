use std::io::{Cursor, Write};

use kdoc_importers::notion::{
    ArchiveParseOptions, ParseOptions, parse_archive, parse_markdown, strip_notion_id,
};
use kdoc_markdown::{RenderOptions, parse_markdown as md_parse, render_kdoc};
use kdoc_transfer::{
    ImportArchiveState, ImportBlockingCode, ImportWarningCode, validate_kdoc_body,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn parse_notion_markdown_id_inheritance_and_roundtrip() {
    let (stem, id) = strip_notion_id("Home Page 0123456789abcdef0123456789abcdef");
    assert_eq!(stem, "Home Page");
    assert_eq!(id, "0123456789abcdef0123456789abcdef");

    let raw = r#"# Product Spec 0123456789abcdef0123456789abcdef

Owner: Alice
Status: Draft

<aside>💡 Helpful tip line</aside>

<aside>⚠️ Warning line</aside>

<details><summary>Expand me</summary>

Inside details body.

</details>

Text with <sub>sub</sub>, <sup>sup</sup>, <u>under</u>, and <mark>marked</mark>.
"#
    .as_bytes();
    let parsed = parse_markdown(
        raw,
        &ParseOptions {
            file_name: "Product Spec 0123456789abcdef0123456789abcdef.md".to_string(),
            ..Default::default()
        },
    )
    .expect("parse notion md");

    assert_eq!(parsed.suggested_title, "Product Spec");
    assert_eq!(parsed.notion_page_id, "0123456789abcdef0123456789abcdef");
    assert_eq!(parsed.properties.get("Owner").map(String::as_str), Some("Alice"));
    assert_eq!(parsed.properties.get("Status").map(String::as_str), Some("Draft"));
    assert!(validate_kdoc_body(&parsed.body).is_ok());

    let s = parsed.body.to_string();
    assert!(s.contains(r#""kind":"tip""#));
    assert!(s.contains(r#""kind":"warning""#));
    assert!(s.contains(r#""type":"details""#));
    assert!(s.contains(r#""type":"sub""#));
    assert!(s.contains(r#""type":"sup""#));
    assert!(s.contains(r#""type":"underline""#));
    assert!(s.contains(r#""type":"highlight""#));

    // Re-import inherits block IDs.
    let re = parse_markdown(
        raw,
        &ParseOptions {
            previous_body: Some(&parsed.body),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(re.body["content"][0]["id"], parsed.body["content"][0]["id"]);

    // Export Markdown and re-parse.
    let md = render_kdoc(&parsed.body, &RenderOptions::default()).unwrap();
    let round = md_parse(md.as_bytes(), &kdoc_markdown::ParseOptions::default()).unwrap();
    assert!(validate_kdoc_body(&round.document).is_ok());
}

#[test]
fn preserves_code_and_expands_nested_inline_tags() {
    let raw = r#"# Code Safety

```markdown
<aside>💡 keep literal</aside>
<details><summary>s</summary>keep</details>
```

Inline `<aside>x</aside>` and `<sub>y</sub>` stay literal, while <u><sup>combo</sup></u> nests.
"#
    .as_bytes();
    let parsed = parse_markdown(raw, &ParseOptions::default()).unwrap();
    let s = parsed.body.to_string();
    assert!(!s.contains("NOTIONMARK"));
    assert!(!s.contains("NOTIONDETAILS"));
    assert!(!s.contains("NOTIONFENCE"));
    assert!(s.contains("keep literal"));
    assert!(s.contains(r#""type":"underline""#));
    assert!(s.contains(r#""type":"sup""#));
}

#[test]
fn nested_archive_cross_page_links_and_security_guards() {
    // Inner ZIP with two Markdown docs, one PNG, and macOS metadata.
    let mut inner = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut inner);
        let opts = SimpleFileOptions::default();
        zw.start_file("Docs/Index 11111111111111111111111111111111.md", opts)
            .unwrap();
        zw.write_all(
            b"# Index\n\nSee [Guide](Guide%2099999999999999999999999999999999.md) and ![Img](pic.png)\n",
        )
        .unwrap();
        zw.start_file("Docs/Guide 99999999999999999999999999999999.md", opts)
            .unwrap();
        zw.write_all(b"# Guide\n\nHello guide.\n").unwrap();
        zw.start_file("Docs/pic.png", opts).unwrap();
        zw.write_all(TINY_PNG).unwrap();
        zw.start_file("__MACOSX/._ignore", opts).unwrap();
        zw.write_all(b"junk").unwrap();
        zw.finish().unwrap();
    }
    let mut outer = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut outer);
        zw.start_file("Export-Part-1.zip", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(&inner.into_inner()).unwrap();
        zw.finish().unwrap();
    }

    let archive = parse_archive(&outer.into_inner(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(archive.state, ImportArchiveState::Ready);
    assert_eq!(archive.document_count, 2);
    assert_eq!(archive.image_count, 1);
    assert_eq!(archive.link_stats.resolved, 1);
    assert!(
        archive
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::SystemFileIgnored)
    );
    let preview = archive.to_archive_import_preview(Some("job-1"), Some("2027-01-01T00:00:00Z"));
    assert_eq!(preview.format, "archive_notion");

    // Path traversal blocked.
    let mut trav = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut trav);
        zw.start_file("../evil.md", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"# Evil").unwrap();
        zw.finish().unwrap();
    }
    let trav_res = parse_archive(&trav.into_inner(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(trav_res.state, ImportArchiveState::Blocked);
    assert_eq!(
        trav_res.blocking_errors[0].code,
        ImportBlockingCode::ImportArchiveUnsafe
    );

    // Symlink blocked.
    let mut sym = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut sym);
        zw.add_symlink("evil.md", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        zw.finish().unwrap();
    }
    let sym_res = parse_archive(&sym.into_inner(), &ArchiveParseOptions::default()).unwrap();
    assert_eq!(sym_res.state, ImportArchiveState::Blocked);

    // ZIP-bomb blocked.
    let mut bomb = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut bomb);
        zw.start_file(
            "huge.md",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zw.write_all(&vec![b'A'; 256 << 10]).unwrap();
        zw.finish().unwrap();
    }
    let bomb_res = parse_archive(
        &bomb.into_inner(),
        &ArchiveParseOptions {
            max_expansion_ratio: 2,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(bomb_res.state, ImportArchiveState::Blocked);
}
