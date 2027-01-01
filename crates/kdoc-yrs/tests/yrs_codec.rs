#![recursion_limit = "256"]

use std::collections::HashMap;

use kdoc_core::{
    BlockPatchOp, BlockPatchOpType, BlockPermissionConfig, BlockPermissionOverride, Validator,
    Verdict,
};
use kdoc_yrs::{
    DEFAULT_FRAGMENT_NAME, RemoteUpdateOptions, YrsError, apply_block_ops_to_doc,
    apply_remote_update_authorized, apply_update_v1, encode_diff_v1, encode_state_as_update_v1,
    encode_state_vector, fnv1a_base36_utf16, new_kdoc_doc, read_kdoc_from_fragment,
    read_raw_kdoc_from_fragment, repair_block_ids, repair_empty_containers, seed_kdoc_fragment,
    self_heal_fragment,
};
use serde_json::{Value, json};
use yrs::{
    Any, Doc, In, ReadTxn, Text, Transact, WriteTxn, Xml, XmlElementPrelim, XmlFragment,
    XmlTextPrelim,
};

fn assert_valid_kdoc(doc: &Value) {
    let res = Validator::formal().validate(doc);
    assert_eq!(
        res.verdict,
        Verdict::Valid,
        "expected valid KDoc, got issues: {:?}",
        res.issues
    );
}

fn load_fixture(name: &str) -> Value {
    let path = format!(
        "{}/../../schema/kdoc/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = std::fs::read_to_string(&path).expect("read fixture");
    serde_json::from_str(&raw).expect("parse fixture json")
}

#[test]
fn roundtrip_repo_fixtures_and_seed_idempotency() {
    for name in [
        "minimal-document.json",
        "rich-document.json",
        "help-guide.json",
    ] {
        let fixture = load_fixture(name);
        assert_valid_kdoc(&fixture);

        let doc = new_kdoc_doc(Some(42));
        assert!(seed_kdoc_fragment(&doc, DEFAULT_FRAGMENT_NAME, &fixture).unwrap());
        // Second seed is strictly idempotent.
        assert!(!seed_kdoc_fragment(&doc, DEFAULT_FRAGMENT_NAME, &fixture).unwrap());

        let decoded = read_kdoc_from_fragment(&doc, DEFAULT_FRAGMENT_NAME).unwrap();
        assert_valid_kdoc(&decoded);

        // Wire round-trip into a fresh replica yields identical decoded KDoc JSON.
        let update = encode_state_as_update_v1(&doc);
        let replica = new_kdoc_doc(Some(99));
        apply_update_v1(&replica, &update).unwrap();
        let replica_decoded = read_kdoc_from_fragment(&replica, DEFAULT_FRAGMENT_NAME).unwrap();
        assert_eq!(decoded, replica_decoded, "mismatch on fixture {name}");
    }
}

#[test]
fn roundtrip_all_37_nodes_11_marks_emoji_cjk_and_inline_atoms() {
    let all_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "section",
                "id": "sec-1",
                "content": [
                    {
                        "type": "heading",
                        "id": "h-1",
                        "attrs": { "level": 2, "numbering": true, "numberingStart": 3 },
                        "content": [
                            { "type": "text", "text": "中文标题 🚀🧪 " },
                            { "type": "text", "text": "bold", "marks": [{ "type": "bold" }] },
                            { "type": "text", "text": "i", "marks": [{ "type": "italic" }] },
                            { "type": "text", "text": "u", "marks": [{ "type": "underline" }] },
                            { "type": "text", "text": "s", "marks": [{ "type": "strike" }] },
                            { "type": "text", "text": "c", "marks": [{ "type": "code" }] },
                            { "type": "text", "text": "2", "marks": [{ "type": "sub" }] },
                            { "type": "text", "text": "n", "marks": [{ "type": "sup" }] },
                            { "type": "text", "text": "hl", "marks": [{ "type": "highlight", "attrs": { "color": "#fef08a", "opacity": 80 } }] },
                            { "type": "text", "text": "hl0", "marks": [{ "type": "highlight" }] },
                            { "type": "text", "text": "lnk", "marks": [{ "type": "link", "attrs": { "href": "https://example.org/docs" } }] },
                            { "type": "text", "text": "dlnk", "marks": [{ "type": "documentLink", "attrs": { "occurrenceId": "occ-1", "documentId": "doc-2", "blockId": "blk-9" } }] },
                            { "type": "text", "text": "sty", "marks": [{ "type": "textStyle", "attrs": { "color": "#2563eb", "fontSize": 18 } }] }
                        ]
                    },
                    {
                        "type": "paragraph",
                        "id": "p-atoms",
                        "content": [
                            { "type": "text", "text": "Before 😀 " },
                            { "type": "inlineMath", "attrs": { "latex": "E=mc^2" } },
                            { "type": "text", "text": " middle " },
                            { "type": "mention", "attrs": { "userId": "u-alice" } },
                            { "type": "hardBreak" },
                            { "type": "text", "text": "After line break ✅" }
                        ]
                    },
                    {
                        "type": "blockquote",
                        "id": "bq-1",
                        "content": [{ "type": "paragraph", "id": "bq-p", "content": [{ "type": "text", "text": "Quoted" }] }]
                    },
                    {
                        "type": "codeBlock",
                        "id": "cb-1",
                        "attrs": {},
                        "content": [{ "type": "text", "text": "let x = 1;" }]
                    },
                    { "type": "divider", "id": "div-1" },
                    {
                        "type": "bulletList",
                        "id": "bl-1",
                        "content": [{
                            "type": "listItem",
                            "id": "li-1",
                            "content": [{ "type": "paragraph", "id": "li-p", "content": [{ "type": "text", "text": "b" }] }]
                        }]
                    },
                    {
                        "type": "orderedList",
                        "id": "ol-1",
                        "attrs": { "start": 2 },
                        "content": [{
                            "type": "listItem",
                            "id": "oli-1",
                            "content": [{ "type": "paragraph", "id": "oli-p", "content": [{ "type": "text", "text": "o" }] }]
                        }]
                    },
                    {
                        "type": "taskList",
                        "id": "tl-1",
                        "content": [{
                            "type": "taskItem",
                            "id": "ti-1",
                            "attrs": { "checked": true },
                            "content": [{ "type": "paragraph", "id": "ti-p", "content": [{ "type": "text", "text": "done" }] }]
                        }]
                    },
                    { "type": "image", "id": "img-1", "attrs": { "assetId": "ast-1", "altText": "diagram" } },
                    { "type": "attachment", "id": "att-1", "attrs": { "assetId": "ast-2" } },
                    {
                        "type": "table",
                        "id": "tbl-1",
                        "content": [{
                            "type": "tableRow",
                            "id": "tr-1",
                            "content": [
                                {
                                    "type": "tableHeader",
                                    "id": "th-1",
                                    "attrs": { "colwidth": [160] },
                                    "content": [{ "type": "paragraph", "id": "th-p", "content": [{ "type": "text", "text": "H" }] }]
                                },
                                {
                                    "type": "tableCell",
                                    "id": "td-1",
                                    "attrs": { "colwidth": [240] },
                                    "content": [{ "type": "paragraph", "id": "td-p", "content": [{ "type": "text", "text": "C" }] }]
                                }
                            ]
                        }]
                    },
                    {
                        "type": "callout",
                        "id": "co-1",
                        "attrs": { "kind": "warning" },
                        "content": [{ "type": "paragraph", "id": "co-p", "content": [{ "type": "text", "text": "warn" }] }]
                    },
                    {
                        "type": "steps",
                        "id": "st-1",
                        "content": [{
                            "type": "step",
                            "id": "sp-1",
                            "content": [{ "type": "paragraph", "id": "sp-p", "content": [{ "type": "text", "text": "step 1" }] }]
                        }]
                    },
                    {
                        "type": "tabs",
                        "id": "tb-1",
                        "content": [{
                            "type": "tab",
                            "id": "tab-1",
                            "attrs": { "label": "Tab A" },
                            "content": [{ "type": "paragraph", "id": "tab-p", "content": [{ "type": "text", "text": "body" }] }]
                        }]
                    },
                    {
                        "type": "details",
                        "id": "dt-1",
                        "attrs": { "summary": "More" },
                        "content": [{ "type": "paragraph", "id": "dt-p", "content": [{ "type": "text", "text": "hidden" }] }]
                    },
                    {
                        "type": "columns",
                        "id": "cols-1",
                        "content": [
                            {
                                "type": "column",
                                "id": "col-1",
                                "attrs": { "width": 50 },
                                "content": [{ "type": "paragraph", "id": "col-p", "content": [{ "type": "text", "text": "left" }] }]
                            },
                            {
                                "type": "column",
                                "id": "col-2",
                                "attrs": { "width": 50 },
                                "content": [{ "type": "paragraph", "id": "col-p2", "content": [{ "type": "text", "text": "right" }] }]
                            }
                        ]
                    },
                    { "type": "snippetRef", "id": "sr-1", "attrs": { "snippetId": "snp-1", "revision": 1 } },
                    { "type": "documentRef", "id": "dr-1", "attrs": { "documentId": "doc-9", "blockId": "blk-1" } },
                    { "type": "documentInclude", "id": "di-1", "attrs": { "documentId": "doc-8" } },
                    { "type": "apiRef", "id": "ar-1", "attrs": { "apiDefinitionId": "api-1", "operationId": "getOrder" } },
                    { "type": "embed", "id": "em-1", "attrs": { "provider": "youtube", "resourceId": "abc123def45" } },
                    { "type": "mathBlock", "id": "mb-1", "attrs": { "latex": "\\int_0^1 x\\,dx" } },
                    { "type": "mermaidBlock", "id": "mm-1", "attrs": { "code": "graph TD; A-->B;" } },
                    { "type": "drawingBlock", "id": "dw-1", "attrs": { "drawingId": "draw-1", "version": 1 } }
                ]
            }
        ]
    });
    assert_valid_kdoc(&all_doc);

    let ydoc = new_kdoc_doc(Some(7));
    seed_kdoc_fragment(&ydoc, DEFAULT_FRAGMENT_NAME, &all_doc).unwrap();
    let decoded = read_kdoc_from_fragment(&ydoc, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_valid_kdoc(&decoded);
    assert_eq!(decoded, all_doc);
}

#[test]
fn decodes_yprosemirror_mark_hash_suffixes_and_strips_runtime_defaults() {
    let doc = new_kdoc_doc(Some(1));
    {
        let mut txn = doc.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("p1".into())));
        p.insert_attribute(&mut txn, "indent", In::Any(Any::Number(0.0)));
        p.insert_attribute(&mut txn, "ychange", In::Any(Any::Null));
        let xt = p.push_back(&mut txn, XmlTextPrelim::new(""));
        let mut sub_attrs = HashMap::new();
        sub_attrs.insert("sub--2fdnO0KL".into(), Any::Map(std::sync::Arc::new(HashMap::new())));
        sub_attrs.insert("sup--/SMrn35/".into(), Any::Map(std::sync::Arc::new(HashMap::new())));
        sub_attrs.insert("ychange".into(), Any::Undefined);
        sub_attrs.insert(
            "textStyle".into(),
            Any::Map(std::sync::Arc::new(HashMap::from([(
                "color".to_string(),
                Any::Null,
            )]))),
        );
        xt.insert_with_attributes(&mut txn, 0, "x", sub_attrs);
        let hr = frag.push_back(&mut txn, XmlElementPrelim::empty("horizontalRule"));
        hr.insert_attribute(&mut txn, "id", In::Any(Any::String("hr1".into())));
    }
    let decoded = read_kdoc_from_fragment(&doc, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_valid_kdoc(&decoded);
    let marks = decoded["content"][0]["content"][0]["marks"]
        .as_array()
        .unwrap();
    assert_eq!(marks, &vec![json!({ "type": "sub" }), json!({ "type": "sup" })]);
    assert_eq!(decoded["content"][1]["type"], "divider");
    assert!(decoded["content"][0].get("attrs").is_none());
}

#[test]
fn deterministic_self_healing_converges_across_replicas() {
    // 1. Empty container healing produces identical b_e_* IDs on two replicas.
    let d1 = new_kdoc_doc(Some(10));
    {
        let mut txn = d1.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let callout = frag.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        callout.insert_attribute(&mut txn, "id", In::Any(Any::String("co1".into())));
        callout.insert_attribute(&mut txn, "kind", In::Any(Any::String("info".into())));
    }
    let d2 = new_kdoc_doc(Some(20));
    apply_update_v1(&d2, &encode_state_as_update_v1(&d1)).unwrap();

    let h1 = repair_empty_containers(&d1, DEFAULT_FRAGMENT_NAME);
    let h2 = repair_empty_containers(&d2, DEFAULT_FRAGMENT_NAME);
    assert_eq!(h1, h2);
    assert!(h1[0].contains("b_e_"));
    assert_eq!(
        read_kdoc_from_fragment(&d1, DEFAULT_FRAGMENT_NAME).unwrap(),
        read_kdoc_from_fragment(&d2, DEFAULT_FRAGMENT_NAME).unwrap()
    );

    // 2. Block ID repair on duplicate/invalid IDs converges to identical b_y_* IDs.
    let a = new_kdoc_doc(Some(101));
    {
        let mut txn = a.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let p1 = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p1.insert_attribute(&mut txn, "id", In::Any(Any::String("dup".into())));
        let p2 = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p2.insert_attribute(&mut txn, "id", In::Any(Any::String("dup".into())));
        let p3 = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p3.insert_attribute(&mut txn, "id", In::Any(Any::String("bad id!".into())));
    }
    let b = new_kdoc_doc(Some(202));
    apply_update_v1(&b, &encode_state_as_update_v1(&a)).unwrap();
    let r1 = repair_block_ids(&a, DEFAULT_FRAGMENT_NAME);
    let r2 = repair_block_ids(&b, DEFAULT_FRAGMENT_NAME);
    assert_eq!(r1, r2);
    assert_eq!(r1.len(), 2);
    assert!(r1.iter().all(|id| id.starts_with("b_y_")));
    assert_valid_kdoc(&read_kdoc_from_fragment(&a, DEFAULT_FRAGMENT_NAME).unwrap());

    // 3. Illegal nesting (nested table + depth > 3 details/tab) heals cleanly.
    let nest = new_kdoc_doc(Some(303));
    {
        let mut txn = nest.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let d_outer = frag.push_back(&mut txn, XmlElementPrelim::empty("details"));
        d_outer.insert_attribute(&mut txn, "id", In::Any(Any::String("d1".into())));
        d_outer.insert_attribute(&mut txn, "summary", In::Any(Any::String("L1".into())));
        let bq = d_outer.push_back(&mut txn, XmlElementPrelim::empty("blockquote"));
        bq.insert_attribute(&mut txn, "id", In::Any(Any::String("bq".into())));
        let co = bq.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::String("tip".into())));
        let d_deep = co.push_back(&mut txn, XmlElementPrelim::empty("details"));
        d_deep.insert_attribute(&mut txn, "id", In::Any(Any::String("d4".into())));
        d_deep.insert_attribute(&mut txn, "summary", In::Any(Any::String("Preserved Summary".into())));
        let p = d_deep.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("dp".into())));
        let xt = p.push_back(&mut txn, XmlTextPrelim::new(""));
        xt.insert(&mut txn, 0, "Deep text");
    }
    let raw_before = read_raw_kdoc_from_fragment(&nest, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(Validator::formal().validate(&raw_before).verdict, Verdict::Invalid);
    let report = self_heal_fragment(&nest, DEFAULT_FRAGMENT_NAME);
    assert!(!report.nesting_healed.is_empty());
    let healed = read_kdoc_from_fragment(&nest, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_valid_kdoc(&healed);
    let s = healed.to_string();
    assert!(s.contains("Preserved Summary"));
    assert!(s.contains("Deep text"));
    assert!(s.contains("b_s_"));

    // Sanity check JS-matching UTF-16 FNV-1a base36.
    assert!(!fnv1a_base36_utf16("🚀:中文").is_empty());
}

#[test]
fn server_permission_gate_and_block_ops_bridge() {
    let base_kdoc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "locked",
                "content": [{ "type": "text", "text": "Immutable text" }]
            },
            {
                "type": "paragraph",
                "id": "editable",
                "content": [{ "type": "text", "text": "Hello" }]
            }
        ]
    });

    let server = new_kdoc_doc(Some(1));
    seed_kdoc_fragment(&server, DEFAULT_FRAGMENT_NAME, &base_kdoc).unwrap();
    let initial_sv = encode_state_vector(&server);

    let mut cfg = BlockPermissionConfig::default();
    cfg.blocks
        .insert("locked".to_string(), BlockPermissionOverride::readonly());

    // Client tries to mutate locked block -> rejected, server doc unchanged.
    let bad_client = new_kdoc_doc(Some(2));
    apply_update_v1(&bad_client, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = bad_client.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let locked_el = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let txt = locked_el.get(&txn, 0).unwrap().into_xml_text().unwrap();
        txt.insert(&mut txn, 0, "Tampered ");
    }
    let bad_diff = encode_diff_v1(&bad_client, &initial_sv).unwrap();
    let err = apply_remote_update_authorized(
        &server,
        &bad_diff,
        &RemoteUpdateOptions {
            permission_config: Some(&cfg),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, YrsError::PermissionDenied(_)));
    assert_eq!(read_kdoc_from_fragment(&server, DEFAULT_FRAGMENT_NAME).unwrap(), base_kdoc);

    // Authorized edit to editable block succeeds and emits broadcastable diff.
    let good_client = new_kdoc_doc(Some(3));
    apply_update_v1(&good_client, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = good_client.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let ed_el = frag.get(&txn, 1).unwrap().into_xml_element().unwrap();
        let txt = ed_el.get(&txn, 0).unwrap().into_xml_text().unwrap();
        txt.insert(&mut txn, 5, " world");
    }
    let good_diff = encode_diff_v1(&good_client, &initial_sv).unwrap();
    let ok = apply_remote_update_authorized(
        &server,
        &good_diff,
        &RemoteUpdateOptions {
            permission_config: Some(&cfg),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(ok.doc_json["content"][1]["content"][0]["text"], "Hello world");

    // Atomic block patch bridge returns diff syncing cleanly to a fresh peer.
    let peer = new_kdoc_doc(Some(4));
    apply_update_v1(&peer, &encode_state_as_update_v1(&server)).unwrap();
    let (patch_res, patch_diff) = apply_block_ops_to_doc(
        &server,
        DEFAULT_FRAGMENT_NAME,
        &[BlockPatchOp {
            op: BlockPatchOpType::InsertAfter,
            target_block_id: "editable".to_string(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "added-by-patch",
                "content": [{ "type": "text", "text": "Patched block" }]
            })],
        }],
    )
    .unwrap();
    assert_eq!(patch_res.doc["content"].as_array().unwrap().len(), 3);
    apply_update_v1(&peer, &patch_diff).unwrap();
    assert_eq!(
        read_kdoc_from_fragment(&peer, DEFAULT_FRAGMENT_NAME).unwrap(),
        read_kdoc_from_fragment(&server, DEFAULT_FRAGMENT_NAME).unwrap()
    );

    // Silence unused Doc import warning on targets where helper types differ.
    let _: Doc = new_kdoc_doc(None);
}
