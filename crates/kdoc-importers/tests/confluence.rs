use kdoc_importers::confluence::{
    ConfluenceError, ParseOptions, ResolvedAttachment, parse,
};
use kdoc_markdown::{RenderOptions, parse_markdown, render_kdoc};
use kdoc_transfer::{ImportWarningCode, validate_kdoc_body};

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N',
    b'D', 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn parse_rich_confluence_storage_format_and_id_inheritance() {
    let raw = br##"
<h1 style="text-align: center">System Design</h1>
<p style="margin-left: 60px">Water H<sub>2</sub>O and x<sup>2</sup> with <span style="color:#ff0000;background-color:#fef08a;font-size:16px">Alert</span> <ac:structured-macro ac:name="status"><ac:parameter ac:name="title">READY</ac:parameter><ac:parameter ac:name="colour">green</ac:parameter></ac:structured-macro></p>
<p>Owner <ac:link><ri:user ri:account-id="alice_1"/></ac:link> see <ac:link><ri:page ri:space-key="ENG" ri:content-title="API Guide"/><ac:plain-text-link-body><![CDATA[API Spec]]></ac:plain-text-link-body></ac:link></p>
<ac:structured-macro ac:name="code"><ac:parameter ac:name="language">rust</ac:parameter><ac:parameter ac:name="title">Main</ac:parameter><ac:parameter ac:name="linenumbers">true</ac:parameter><ac:parameter ac:name="collapse">true</ac:parameter><ac:plain-text-body><![CDATA[fn main() { println!("hi"); }]]></ac:plain-text-body></ac:structured-macro>
<ac:structured-macro ac:name="warning"><ac:parameter ac:name="title">Heads up</ac:parameter><ac:rich-text-body><p>Careful</p></ac:rich-text-body></ac:structured-macro>
<ac:structured-macro ac:name="expand"><ac:parameter ac:name="title">More</ac:parameter><ac:rich-text-body><p>Details body</p></ac:rich-text-body></ac:structured-macro>
<ac:structured-macro ac:name="toc"/>
<ac:structured-macro ac:name="custom-unknown"><ac:plain-text-body>Fallback text</ac:plain-text-body></ac:structured-macro>
<ac:task-list><ac:task><ac:task-status>complete</ac:task-status><ac:task-body>Ship v1</ac:task-body></ac:task></ac:task-list>
<table><tr><th style="text-align:center">Col A</th><th align="right">Col B</th></tr><tr><td style="background-color:#fee2e2" align="center">Val 1</td><td data-highlight-colour="#d1fae5">Val 2</td></tr></table>
<ac:layout><ac:layout-section><ac:layout-cell><p>Left</p></ac:layout-cell><ac:layout-cell><p>Right</p></ac:layout-cell></ac:layout-section></ac:layout>
<p><ac:image ac:alt="Diagram" ac:width="400"><ri:attachment ri:filename="arch.png"/></ac:image></p>
"##;

    let att_cb = |name: &str| {
        (name == "arch.png").then(|| ResolvedAttachment {
            asset_id: "asset_arch_1".to_string(),
            data: TINY_PNG.to_vec(),
            media_type: "image/png".to_string(),
            alt_text: "Arch".to_string(),
        })
    };
    let page_cb = |space: &str, title: &str| {
        (space == "ENG" && title == "API Guide")
            .then(|| ("doc_api".to_string(), "blk_h1".to_string()))
    };

    let parsed = parse(
        raw,
        &ParseOptions {
            file_name: "design.xhtml".to_string(),
            entry_path: "design.xhtml".to_string(),
            resolve_attachment: Some(&att_cb),
            resolve_page_link: Some(&page_cb),
            ..Default::default()
        },
    )
    .expect("parse rich confluence");

    assert_eq!(parsed.explicit_title, "System Design");
    assert!(validate_kdoc_body(&parsed.body).is_ok());
    let json_str = parsed.body.to_string();
    assert!(json_str.contains("asset_arch_1"));
    assert!(json_str.contains("doc_api"));
    assert!(json_str.contains("alice_1"));
    assert!(json_str.contains(r#""type":"callout""#));
    assert!(json_str.contains(r#""type":"details""#));
    assert!(json_str.contains(r#""type":"taskList""#));
    assert!(json_str.contains(r#""type":"columns""#));
    assert!(json_str.contains("Fallback text"));
    assert_eq!(parsed.link_stats.resolved, 1);
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::MacroIgnored)
    );

    // Markdown round-trip preserves table alignment.
    let md = render_kdoc(&parsed.body, &RenderOptions::default()).unwrap();
    assert!(md.contains(":---:") || md.contains("---:"));
    let reparsed = parse_markdown(md.as_bytes(), &kdoc_markdown::ParseOptions::default()).unwrap();
    assert!(validate_kdoc_body(&reparsed.document).is_ok());

    // Re-import inherits stable block IDs.
    let re = parse(
        raw,
        &ParseOptions {
            resolve_attachment: Some(&att_cb),
            resolve_page_link: Some(&page_cb),
            previous_body: Some(&parsed.body),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        re.body["content"][0]["id"],
        parsed.body["content"][0]["id"]
    );
}

#[test]
fn confluence_security_boundaries_and_single_entity_decode() {
    let xxe = br#"<!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><p>&xxe;</p>"#;
    assert!(matches!(
        parse(xxe, &ParseOptions::default()),
        Err(ConfluenceError::InvalidInput(_))
    ));

    assert!(matches!(
        parse(
            b"<p>hello</p>",
            &ParseOptions {
                max_input_bytes: 4,
                ..Default::default()
            }
        ),
        Err(ConfluenceError::InvalidInput(_))
    ));

    assert!(matches!(
        parse(
            b"<div><div><div><div><p>x</p></div></div></div></div>",
            &ParseOptions {
                max_xml_depth: 3,
                ..Default::default()
            }
        ),
        Err(ConfluenceError::InvalidInput(_))
    ));

    let xss = br##"
<p onclick="alert(1)">Hello <a href="javascript:alert(1)">click</a> &amp;lt;literal&amp;gt;</p>
<script>alert(1)</script>
<iframe src="https://evil.example"></iframe>
<img src="javascript:alert(1)"/>
<table><tr><td style="background-color:#fee2e2" align="center">Cell</td></tr></table>
"##;
    let parsed = parse(xss, &ParseOptions::default()).expect("xss sanitized");
    assert!(validate_kdoc_body(&parsed.body).is_ok());
    let s = parsed.body.to_string();
    assert!(!s.contains("javascript:"));
    assert!(!s.contains("<script>"));
    assert!(!s.contains("onclick"));
    assert!(s.contains("&lt;literal&gt;"));
    assert!(s.contains("#fee2e2"));
    assert!(s.contains(r#""align":"center""#));
    assert!(
        parsed
            .warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::HtmlStripped)
    );
}
