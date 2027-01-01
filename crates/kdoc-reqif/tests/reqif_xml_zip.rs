use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};

use kdoc_reqif::{
    AttributeDefinition, AttributeValue, DatatypeDefinition, DatatypeKind, DecodeOptions, Document,
    EncodeOptions, EnumValue, Header, Package, RawXmlFragment, ReadPackageOptions, RelationGroup,
    ReqIFError, SpecHierarchy, SpecObject, SpecRelation, SpecType, SpecTypeKind, Specification,
    decode_xml, encode_xml, normalize_date_utc, read_package, resolve_media_path,
    sanitize_media_filename, write_reqifz,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn sample_full_document() -> Document {
    let mut doc = Document {
        header: Header {
            identifier: "hdr-1".to_string(),
            title: "Full ReqIF 1.2 Sample".to_string(),
            creation_time: "2026-06-30T16:00:00+08:00".to_string(),
            source_tool_id: "DocFabric".to_string(),
            reqif_tool_id: "DocFabric".to_string(),
            reqif_version: "1.0".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };

    let mut dt_str = DatatypeDefinition::new(DatatypeKind::String, "dt-str");
    dt_str.long_name = "String".to_string();
    dt_str.max_length = Some(10);

    let mut dt_int = DatatypeDefinition::new(DatatypeKind::Integer, "dt-int");
    dt_int.int_min = Some(0);
    dt_int.int_max = Some(100);

    let mut dt_real = DatatypeDefinition::new(DatatypeKind::Real, "dt-real");
    dt_real.accuracy = Some(2);
    dt_real.real_min = Some(0.0);
    dt_real.real_max = Some(50.0);

    let dt_bool = DatatypeDefinition::new(DatatypeKind::Boolean, "dt-bool");
    let dt_date = DatatypeDefinition::new(DatatypeKind::Date, "dt-date");
    let dt_xhtml = DatatypeDefinition::new(DatatypeKind::Xhtml, "dt-xhtml");

    let mut dt_enum = DatatypeDefinition::new(DatatypeKind::Enumeration, "dt-enum");
    dt_enum.specified_values = vec![
        EnumValue {
            identifier: "ev-high".to_string(),
            long_name: "High".to_string(),
            key: "1".to_string(),
            other_content: "critical".to_string(),
            ..Default::default()
        },
        EnumValue {
            identifier: "ev-low".to_string(),
            long_name: "Low".to_string(),
            key: "2".to_string(),
            ..Default::default()
        },
    ];
    doc.content.datatypes = vec![dt_xhtml, dt_str, dt_int, dt_real, dt_bool, dt_date, dt_enum];

    let mut sot = SpecType::new(SpecTypeKind::SpecObject, "sot-req");
    sot.long_name = "Requirement".to_string();
    sot.spec_attributes = vec![
        AttributeDefinition::new(DatatypeKind::String, "ad-str", "dt-str"),
        AttributeDefinition::new(DatatypeKind::Integer, "ad-int", "dt-int"),
        AttributeDefinition::new(DatatypeKind::Real, "ad-real", "dt-real"),
        AttributeDefinition::new(DatatypeKind::Boolean, "ad-bool", "dt-bool"),
        AttributeDefinition::new(DatatypeKind::Date, "ad-date", "dt-date"),
        {
            let mut ad = AttributeDefinition::new(DatatypeKind::Enumeration, "ad-enum", "dt-enum");
            ad.multi_valued = Some(false);
            ad
        },
        AttributeDefinition::new(DatatypeKind::Xhtml, "ad-xhtml", "dt-xhtml"),
    ];
    let st_spec = SpecType::new(SpecTypeKind::Specification, "st-spec");
    let st_rel = SpecType::new(SpecTypeKind::SpecRelation, "st-rel");
    let st_rg = SpecType::new(SpecTypeKind::RelationGroup, "st-rg");
    doc.content.spec_types = vec![st_rg, st_rel, st_spec, sot];

    let mut obj1 = SpecObject {
        identifier: "obj-2".to_string(),
        long_name: "Second".to_string(),
        type_ref: "sot-req".to_string(),
        ..Default::default()
    };
    obj1.values = vec![
        {
            let mut v = AttributeValue::new(DatatypeKind::String, "ad-str");
            v.string_value = "Short".to_string();
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Integer, "ad-int");
            v.integer_value = Some(42);
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Real, "ad-real");
            v.real_value = Some(12.5);
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Boolean, "ad-bool");
            v.boolean_value = Some(true);
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Date, "ad-date");
            v.date_value = "2026-06-30T16:00:00+08:00".to_string();
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Enumeration, "ad-enum");
            v.enum_value_refs = vec!["ev-high".to_string()];
            v
        },
        {
            let mut v = AttributeValue::new(DatatypeKind::Xhtml, "ad-xhtml");
            v.xhtml_value = "<xhtml:div><xhtml:p>Hello &amp; world</xhtml:p></xhtml:div>".to_string();
            v
        },
    ];
    let obj2 = SpecObject {
        identifier: "obj-1".to_string(),
        long_name: "First".to_string(),
        type_ref: "sot-req".to_string(),
        ..Default::default()
    };
    doc.content.spec_objects = vec![obj1, obj2];
    doc.content.spec_relations = vec![SpecRelation {
        identifier: "rel-1".to_string(),
        type_ref: "st-rel".to_string(),
        source_ref: "obj-2".to_string(),
        target_ref: "obj-1".to_string(),
        ..Default::default()
    }];
    doc.content.specifications = vec![Specification {
        identifier: "spec-1".to_string(),
        long_name: "Main Spec".to_string(),
        type_ref: "st-spec".to_string(),
        children: vec![SpecHierarchy {
            identifier: "h-1".to_string(),
            object_ref: "obj-1".to_string(),
            children: vec![SpecHierarchy {
                identifier: "h-2".to_string(),
                object_ref: "obj-2".to_string(),
                editable_atts: vec!["ad-int".to_string()],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    doc.content.spec_relation_groups = vec![RelationGroup {
        identifier: "rg-1".to_string(),
        type_ref: "st-rg".to_string(),
        source_specification_ref: "spec-1".to_string(),
        target_specification_ref: "spec-1".to_string(),
        spec_relation_refs: vec!["rel-1".to_string()],
        ..Default::default()
    }];
    doc.tool_extensions = vec![RawXmlFragment {
        inner_xml: r#"<VENDOR-EXT xmlns="https://vendor.example/ext"><ITEM ID="42"/></VENDOR-EXT>"#
            .to_string(),
    }];
    doc
}

#[test]
fn seven_datatypes_four_spec_types_idempotent_xml_roundtrip() {
    let doc = sample_full_document();
    assert!(doc.validate().is_empty());

    let enc1 = encode_xml(&doc, EncodeOptions::default()).expect("encode 1");
    let dec1 = decode_xml(&enc1, DecodeOptions::default()).expect("decode 1");
    let enc2 = encode_xml(&dec1, EncodeOptions::default()).expect("encode 2");
    assert_eq!(enc1, enc2);

    assert_eq!(dec1.tool_extensions, doc.tool_extensions);
    assert_eq!(dec1.content.spec_relations[0].source_ref, "obj-2");
    assert_eq!(dec1.content.spec_relations[0].target_ref, "obj-1");
    assert_eq!(
        normalize_date_utc("2026-06-30T16:00:00+08:00").unwrap(),
        "2026-06-30T08:00:00Z"
    );
    assert_eq!(
        normalize_date_utc("2026-06-30").unwrap(),
        "2026-06-30T00:00:00Z"
    );
    assert_eq!(
        normalize_date_utc("2026-06-30T16:00:00.500+0800").unwrap(),
        "2026-06-30T08:00:00.5Z"
    );
}

#[test]
fn validate_reports_six_violations_without_truncation() {
    let mut doc = sample_full_document();
    let vals = &mut doc.content.spec_objects[0].values;
    vals[0].string_value = "ThisStringIsDefinitelyLongerThanTen".to_string();
    vals[1].integer_value = Some(150);
    vals[2].real_value = Some(-1.5);
    vals[4].date_value = "not-a-date".to_string();
    vals[5].enum_value_refs = vec!["ev-high".to_string(), "ev-missing".to_string()];

    let codes: Vec<String> = doc.validate().into_iter().map(|w| w.code).collect();
    for expected in [
        "string_max_length_exceeded",
        "integer_above_max",
        "real_below_min",
        "invalid_date_format",
        "enum_multi_value_violation",
        "unknown_enum_value_ref",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "missing warning {expected} in {codes:?}"
        );
    }
    assert_eq!(
        doc.content.spec_objects[0].values[0].string_value,
        "ThisStringIsDefinitelyLongerThanTen"
    );
}

#[test]
fn security_xxe_depth_zip_traversal_symlink_and_bomb() {
    let xxe = br#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><REQ-IF>&xxe;</REQ-IF>"#;
    assert!(matches!(
        decode_xml(xxe, DecodeOptions::default()),
        Err(ReqIFError::UnsafeXml(_))
    ));

    let billion_laughs = br#"<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;">]><REQ-IF>&lol2;</REQ-IF>"#;
    assert!(matches!(
        decode_xml(billion_laughs, DecodeOptions::default()),
        Err(ReqIFError::UnsafeXml(_))
    ));

    let deep = b"<REQ-IF><A><B><C><D><E><F/></E></D></C></B></A></REQ-IF>";
    assert!(matches!(
        decode_xml(
            deep,
            DecodeOptions {
                max_xml_depth: 5,
                ..Default::default()
            }
        ),
        Err(ReqIFError::UnsafeXml(_))
    ));

    // Path traversal ZIP entry.
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        zw.start_file("../evil.txt", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"evil").unwrap();
        zw.finish().unwrap();
    }
    assert!(matches!(
        read_package(&buf.into_inner(), ReadPackageOptions::default()),
        Err(ReqIFError::UnsafeArchivePath(_))
    ));

    // POSIX symlink ZIP entry (use add_symlink because unix_permissions masks to 0o777).
    let mut sym_buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut sym_buf);
        zw.add_symlink("doc.reqif", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        zw.finish().unwrap();
    }
    assert!(matches!(
        read_package(&sym_buf.into_inner(), ReadPackageOptions::default()),
        Err(ReqIFError::UnsafeArchivePath(_))
    ));

    // ZIP-bomb expansion ratio check.
    let mut bomb_buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut bomb_buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zw.start_file("bomb.reqif", opts).unwrap();
        zw.write_all(&vec![b'A'; 2 << 20]).unwrap();
        zw.finish().unwrap();
    }
    assert!(matches!(
        read_package(
            &bomb_buf.into_inner(),
            ReadPackageOptions {
                max_expansion_ratio: 5,
                ..Default::default()
            }
        ),
        Err(ReqIFError::ZipBomb(_))
    ));

    // Media path and filename helpers.
    assert_eq!(
        resolve_media_path("sub/doc.reqif", "files/img_01.png").unwrap(),
        "sub/files/img_01.png"
    );
    for bad in [
        "../secret.png",
        "files/../../x.png",
        "/abs/x.png",
        r"files\..\x.png",
        "https://evil.example/a.png",
        "data:image/png;base64,AAA",
    ] {
        assert!(
            matches!(
                resolve_media_path("sub/doc.reqif", bad),
                Err(ReqIFError::UnsafeMediaPath(_))
            ),
            "expected UnsafeMediaPath for {bad:?}"
        );
    }
    let clean = sanitize_media_filename("../../架构图 01 (final)!.PNG", "asset", ".png");
    assert!(clean.ends_with(".png"));
    assert!(
        clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    );
    assert!(sanitize_media_filename("CON.png", "asset", ".png").starts_with("CON_"));
}

#[test]
fn reqifz_write_and_read_is_byte_deterministic() {
    let mut files = HashMap::new();
    files.insert("files/hello.txt".to_string(), b"hello reqifz".to_vec());
    let pkg = Package {
        reqif_name: "sub/main.reqif".to_string(),
        document: sample_full_document(),
        additional_documents: BTreeMap::new(),
        files,
    };
    let z1 = write_reqifz(&pkg, EncodeOptions::default()).unwrap();
    let z2 = write_reqifz(&pkg, EncodeOptions::default()).unwrap();
    assert_eq!(z1, z2);

    let unpacked = read_package(&z1, ReadPackageOptions::default()).unwrap();
    assert_eq!(unpacked.reqif_name, "sub/main.reqif");
    assert_eq!(unpacked.files["files/hello.txt"], b"hello reqifz");
}
