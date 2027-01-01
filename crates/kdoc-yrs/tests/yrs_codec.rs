#![recursion_limit = "256"]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use kdoc_core::{
    BlockPatchOp, BlockPatchOpType, BlockPermissionConfig, BlockPermissionOverride,
    ValidatePermissionOptions, Validator, Verdict,
};
use kdoc_yrs::{
    CodecLimits, CollabSession, DEFAULT_FRAGMENT_NAME, MAX_JS_SAFE_CLIENT_ID,
    RemoteUpdateOptions, UpdateLimits, ValidationMode, YrsError, apply_block_ops_authorized,
    apply_block_ops_to_doc, apply_remote_update_authorized, apply_remote_update_fast,
    apply_update_v1, encode_diff_v1, encode_state_as_update_v1, encode_state_vector,
    fnv1a_base36_utf16, heal_illegal_nesting, new_kdoc_doc, read_kdoc_from_fragment,
    read_kdoc_from_fragment_with_limits, read_raw_kdoc_from_fragment, repair_block_ids,
    repair_empty_containers, seed_kdoc_fragment, self_heal_fragment,
};
use serde_json::{Value, json};
use yrs::branch::Branch;
use yrs::sync::{Awareness, Clock, Message, SyncMessage, Timestamp};
use yrs::updates::decoder::Decode;
use yrs::updates::encoder::Encode;
use yrs::{
    Any, BranchID, Doc, In, Map, Out, ReadTxn, Text, Transact, WriteTxn, Xml, XmlElementPrelim,
    XmlElementRef, XmlFragment, XmlOut, XmlTextPrelim,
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

fn find_elem_item_id(doc: &Doc, frag_name: &str, target_id: &str) -> Option<(u64, u32)> {
    fn walk<T: ReadTxn>(
        txn: &T,
        elem: &XmlElementRef,
        target_id: &str,
    ) -> Option<(u64, u32)> {
        if let Some(Out::Any(Any::String(id))) = elem.get_attribute(txn, "id")
            && id.as_ref() == target_id
        {
            let branch: &Branch = elem.as_ref();
            return match branch.id() {
                BranchID::Nested(nid) => Some((nid.client.get(), nid.clock)),
                BranchID::Root(_) => None,
            };
        }
        for child in elem.children(txn) {
            if let XmlOut::Element(ce) = child
                && let Some(found) = walk(txn, &ce, target_id)
            {
                return Some(found);
            }
        }
        None
    }

    let txn = doc.transact();
    let frag = txn.get_xml_fragment(frag_name)?;
    for child in frag.children(&txn) {
        if let XmlOut::Element(ce) = child
            && let Some(found) = walk(&txn, &ce, target_id)
        {
            return Some(found);
        }
    }
    None
}

#[derive(Default)]
struct TestClock(AtomicU64);

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        self.0.fetch_add(1, Ordering::Relaxed) + 1
    }
}

#[test]
fn incremental_block_ops_preserve_unrelated_crdt_ids_and_merge_concurrent_edits() {
    let initial = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "Alpha" }] },
            { "type": "paragraph", "id": "p2", "content": [{ "type": "text", "text": "Hello 🚀 world!" }] },
            { "type": "paragraph", "id": "p3", "content": [{ "type": "text", "text": "Remove me" }] },
            {
                "type": "callout",
                "id": "co1",
                "attrs": { "kind": "info" },
                "content": [
                    { "type": "paragraph", "id": "p-in", "content": [{ "type": "text", "text": "Inside" }] }
                ]
            },
            { "type": "paragraph", "id": "p4", "content": [{ "type": "text", "text": "Tail" }] }
        ]
    });

    let server = new_kdoc_doc(Some(1));
    seed_kdoc_fragment(&server, DEFAULT_FRAGMENT_NAME, &initial).unwrap();
    let before_p1 = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p1").unwrap();
    let before_p2 = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p2").unwrap();
    let before_co1 = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "co1").unwrap();
    let before_p_in = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p-in").unwrap();
    let before_p4 = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p4").unwrap();

    // Clone peer for concurrent human offline edit on p1.
    let human = new_kdoc_doc(Some(2));
    apply_update_v1(&human, &encode_state_as_update_v1(&server)).unwrap();
    let base_sv = encode_state_vector(&human);
    {
        let mut txn = human.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p1 = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let xt = p1.get(&txn, 0).unwrap().into_xml_text().unwrap();
        let len = xt.len(&txn);
        xt.insert(&mut txn, len, " +human");
    }
    let human_diff = encode_diff_v1(&human, &base_sv).unwrap();

    // AI applies insert_before, insert_after, delete, same-ID Emoji text replace, nested replace.
    let (_, ai_diff) = apply_block_ops_to_doc(
        &server,
        DEFAULT_FRAGMENT_NAME,
        &[
            BlockPatchOp {
                op: BlockPatchOpType::InsertBefore,
                target_block_id: "p1".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": "p-before",
                    "content": [{ "type": "text", "text": "Before" }]
                })],
            },
            BlockPatchOp {
                op: BlockPatchOpType::InsertAfter,
                target_block_id: "p2".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": "p-after",
                    "content": [{ "type": "text", "text": "After" }]
                })],
            },
            BlockPatchOp {
                op: BlockPatchOpType::Delete,
                target_block_id: "p3".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: Vec::new(),
            },
            BlockPatchOp {
                op: BlockPatchOpType::Replace,
                target_block_id: "p2".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": "p2",
                    "content": [{ "type": "text", "text": "Hello 🧪 world!" }]
                })],
            },
            BlockPatchOp {
                op: BlockPatchOpType::Replace,
                target_block_id: "p-in".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": "p-in",
                    "content": [{ "type": "text", "text": "Inside updated" }]
                })],
            },
        ],
    )
    .unwrap();

    // Unrelated and in-place updated blocks retain exact CRDT creation IDs!
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p1").unwrap(), before_p1);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p2").unwrap(), before_p2);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "co1").unwrap(), before_co1);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p-in").unwrap(), before_p_in);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p4").unwrap(), before_p4);

    // Concurrent merge preserves human edit on p1 and AI updates everywhere else.
    apply_update_v1(&server, &human_diff).unwrap();
    apply_update_v1(&human, &ai_diff).unwrap();
    let server_kdoc = read_kdoc_from_fragment(&server, DEFAULT_FRAGMENT_NAME).unwrap();
    let human_kdoc = read_kdoc_from_fragment(&human, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(server_kdoc, human_kdoc);
    assert_eq!(server_kdoc["content"][1]["content"][0]["text"], "Alpha +human");
    assert_eq!(server_kdoc["content"][2]["content"][0]["text"], "Hello 🧪 world!");

    // Replace changing node type and Move keep unrelated siblings intact.
    let (_, _) = apply_block_ops_to_doc(
        &server,
        DEFAULT_FRAGMENT_NAME,
        &[
            BlockPatchOp {
                op: BlockPatchOpType::Replace,
                target_block_id: "p4".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "heading",
                    "id": "p4",
                    "attrs": { "level": 2 },
                    "content": [{ "type": "text", "text": "Tail heading" }]
                })],
            },
            BlockPatchOp {
                op: BlockPatchOpType::Move,
                target_block_id: "p-before".to_string(),
                after_block_id: "p-after".to_string(),
                markdown: String::new(),
                blocks: Vec::new(),
            },
        ],
    )
    .unwrap();
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p1").unwrap(), before_p1);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p2").unwrap(), before_p2);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "co1").unwrap(), before_co1);
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "p-in").unwrap(), before_p_in);

    // apply_block_ops_authorized blocks AI mutation of a readonly block.
    let mut cfg = BlockPermissionConfig::default();
    cfg.blocks
        .insert("p1".to_string(), BlockPermissionOverride::readonly());
    let err = apply_block_ops_authorized(
        &server,
        DEFAULT_FRAGMENT_NAME,
        &[BlockPatchOp {
            op: BlockPatchOpType::Replace,
            target_block_id: "p1".to_string(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "p1",
                "content": [{ "type": "text", "text": "Forbidden" }]
            })],
        }],
        Some(&cfg),
        &ValidatePermissionOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, YrsError::PermissionDenied(_)));
}

#[test]
fn broadcast_diff_is_transaction_scoped_without_full_delete_set() {
    let mut blocks = Vec::new();
    for i in 0..200 {
        blocks.push(json!({
            "type": "paragraph",
            "id": format!("p-{i}"),
            "content": [{ "type": "text", "text": format!("Paragraph body {i}") }]
        }));
    }
    let initial = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": blocks
    });

    let server = new_kdoc_doc(Some(1));
    seed_kdoc_fragment(&server, DEFAULT_FRAGMENT_NAME, &initial).unwrap();
    // Create 195 tombstones across separate ranges to inflate the historical DeleteSet.
    {
        let mut txn = server.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        for idx in (0..195).rev() {
            frag.remove_range(&mut txn, idx as u32, 1);
        }
    }

    let peer = new_kdoc_doc(Some(2));
    apply_update_v1(&peer, &encode_state_as_update_v1(&server)).unwrap();
    let before_sv = encode_state_vector(&server);

    let client = new_kdoc_doc(Some(3));
    apply_update_v1(&client, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = client.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let xt = p.get(&txn, 0).unwrap().into_xml_text().unwrap();
        let len = xt.len(&txn);
        xt.insert(&mut txn, len, "!");
    }
    let client_update = encode_diff_v1(&client, &before_sv).unwrap();

    let res = apply_remote_update_authorized(
        &server,
        &client_update,
        &RemoteUpdateOptions::default(),
    )
    .unwrap();
    let full_diff = encode_diff_v1(&server, &before_sv).unwrap();

    assert!(
        res.applied_diff_v1.len() < 100,
        "expected compact txn-scoped update, got {} bytes",
        res.applied_diff_v1.len()
    );
    assert!(
        res.applied_diff_v1.len() < full_diff.len(),
        "txn-scoped update ({}) should be smaller than encode_diff_v1 ({})",
        res.applied_diff_v1.len(),
        full_diff.len()
    );

    apply_update_v1(&peer, &res.applied_diff_v1).unwrap();
    assert_eq!(
        read_kdoc_from_fragment(&peer, DEFAULT_FRAGMENT_NAME).unwrap(),
        read_kdoc_from_fragment(&server, DEFAULT_FRAGMENT_NAME).unwrap()
    );
}

#[test]
fn fast_path_batch_validation_redundant_short_circuit_and_compaction() {
    let base_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "Base" }] }
        ]
    });
    let session = CollabSession::from_kdoc_default(&base_doc, Some(10)).unwrap();
    session.set_validation_mode(ValidationMode::FastPath);

    let client = new_kdoc_doc(Some(11));
    apply_update_v1(&client, &session.encode_state_v1()).unwrap();
    let sv0 = encode_state_vector(&client);
    {
        let mut txn = client.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let xt = p.get(&txn, 0).unwrap().into_xml_text().unwrap();
        let len = xt.len(&txn);
        xt.insert(&mut txn, len, " fast");
    }
    let u1 = encode_diff_v1(&client, &sv0).unwrap();
    let msg1 = Message::Sync(SyncMessage::Update(u1.clone())).encode_v1();

    // Fast path runs when permission_config is None.
    let fast_out = session
        .handle_sync_message(&msg1, None, &ValidatePermissionOptions::default())
        .unwrap();
    assert!(fast_out.fast_update.is_some());
    assert!(fast_out.authorized.is_none());
    assert!(fast_out.broadcast_message.is_some());

    // Redundant replay short-circuits with no broadcast.
    let dup_out = session
        .handle_sync_message(&msg1, None, &ValidatePermissionOptions::default())
        .unwrap();
    assert!(dup_out.broadcast_message.is_none());
    assert!(dup_out.fast_update.unwrap().applied_diff_v1.is_empty());

    // Passing permission_config forces Strict fallback even in FastPath mode.
    let mut cfg = BlockPermissionConfig::default();
    cfg.blocks
        .insert("p1".to_string(), BlockPermissionOverride::readonly());
    let sv1 = encode_state_vector(&client);
    {
        let mut txn = client.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let xt = p.get(&txn, 0).unwrap().into_xml_text().unwrap();
        let len = xt.len(&txn);
        xt.insert(&mut txn, len, " denied");
    }
    let u_bad = encode_diff_v1(&client, &sv1).unwrap();
    let msg_bad = Message::Sync(SyncMessage::Update(u_bad)).encode_v1();
    let err = session
        .handle_sync_message(&msg_bad, Some(&cfg), &ValidatePermissionOptions::default())
        .unwrap_err();
    assert!(matches!(err, YrsError::PermissionDenied(_)));

    // Batched updates apply atomically.
    let peer_a = new_kdoc_doc(Some(12));
    let peer_b = new_kdoc_doc(Some(13));
    let state_v1 = session.encode_state_v1();
    apply_update_v1(&peer_a, &state_v1).unwrap();
    apply_update_v1(&peer_b, &state_v1).unwrap();
    let sv_a = encode_state_vector(&peer_a);
    let sv_b = encode_state_vector(&peer_b);
    {
        let mut txn = peer_a.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("pa".into())));
        p.push_back(&mut txn, XmlTextPrelim::new("from A"));
    }
    {
        let mut txn = peer_b.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("pb".into())));
        p.push_back(&mut txn, XmlTextPrelim::new("from B"));
    }
    let diff_a = encode_diff_v1(&peer_a, &sv_a).unwrap();
    let diff_b = encode_diff_v1(&peer_b, &sv_b).unwrap();
    let batch_out = session
        .apply_remote_updates_batch(&[&diff_a, &diff_b], None, &ValidatePermissionOptions::default())
        .unwrap();
    assert!(batch_out.authorized.is_some());
    assert!(batch_out.broadcast_message.is_some());

    // validate_and_heal refreshes cache cleanly.
    let healed = session.validate_and_heal().unwrap();
    assert_eq!(healed.doc_json["content"].as_array().unwrap().len(), 3);

    // Inflate tombstones, then compact and restore via from_state_v1.
    for i in 0..80 {
        let id = format!("tmp-{i}");
        session
            .apply_block_ops(&[BlockPatchOp {
                op: BlockPatchOpType::InsertAfter,
                target_block_id: "p1".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": id,
                    "content": [{ "type": "text", "text": "temporary block content for compaction" }]
                })],
            }])
            .unwrap();
        session
            .apply_block_ops(&[BlockPatchOp {
                op: BlockPatchOpType::Delete,
                target_block_id: id,
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: Vec::new(),
            }])
            .unwrap();
    }
    let before_compact_json = session.snapshot_kdoc().unwrap();
    let old_client_id = session.doc_handle().client_id().get();
    assert!(matches!(
        session.compact(Some(old_client_id)),
        Err(YrsError::Encoding(_))
    ));
    assert!(matches!(
        session.compact(Some(MAX_JS_SAFE_CLIENT_ID + 1)),
        Err(YrsError::Encoding(_))
    ));
    let report = session.compact(None).unwrap();
    assert_eq!(report.epoch, 1);
    assert!(
        report.after_bytes < report.before_bytes,
        "expected compaction to shrink state: {} -> {}",
        report.before_bytes,
        report.after_bytes
    );

    let restored = CollabSession::from_state_v1(
        &report.snapshot_v1,
        Some(999),
        DEFAULT_FRAGMENT_NAME,
        UpdateLimits::default(),
        true,
    )
    .unwrap();
    assert_eq!(restored.snapshot_kdoc().unwrap(), before_compact_json);
}

#[test]
fn concurrent_session_access_is_serialized_without_lost_updates() {
    let base = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "anchor", "content": [{ "type": "text", "text": "Anchor" }] }
        ]
    });
    let session = Arc::new(CollabSession::from_kdoc_default(&base, Some(50)).unwrap());
    let base_state = session.encode_state_v1();

    let mut handles = Vec::new();
    for t in 0..4u64 {
        let s = Arc::clone(&session);
        let init = base_state.clone();
        handles.push(thread::spawn(move || {
            let client = new_kdoc_doc(Some(100 + t));
            apply_update_v1(&client, &init).unwrap();
            for step in 0..3 {
                let sv = encode_state_vector(&client);
                {
                    let mut txn = client.transact_mut();
                    let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
                    let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
                    p.insert_attribute(
                        &mut txn,
                        "id",
                        In::Any(Any::String(format!("ws-{t}-{step}").into())),
                    );
                    p.push_back(&mut txn, XmlTextPrelim::new(format!("ws {t} {step}")));
                }
                let diff = encode_diff_v1(&client, &sv).unwrap();
                let msg = Message::Sync(SyncMessage::Update(diff)).encode_v1();
                s.handle_sync_message(&msg, None, &ValidatePermissionOptions::default())
                    .unwrap();
            }
        }));
    }
    for t in 0..2u64 {
        let s = Arc::clone(&session);
        handles.push(thread::spawn(move || {
            for step in 0..3 {
                s.apply_block_ops(&[BlockPatchOp {
                    op: BlockPatchOpType::InsertAfter,
                    target_block_id: "anchor".to_string(),
                    after_block_id: String::new(),
                    markdown: String::new(),
                    blocks: vec![json!({
                        "type": "paragraph",
                        "id": format!("ai-{t}-{step}"),
                        "content": [{ "type": "text", "text": format!("ai {t} {step}") }]
                    })],
                }])
                .unwrap();
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    let final_doc = session.snapshot_kdoc().unwrap();
    assert_valid_kdoc(&final_doc);
    let ids: Vec<&str> = final_doc["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| n.get("id").and_then(Value::as_str))
        .collect();
    assert_eq!(ids.len(), 1 + 4 * 3 + 2 * 3);
    for t in 0..4 {
        for step in 0..3 {
            assert!(ids.contains(&format!("ws-{t}-{step}").as_str()));
        }
    }
    for t in 0..2 {
        for step in 0..3 {
            assert!(ids.contains(&format!("ai-{t}-{step}").as_str()));
        }
    }
}

#[test]
fn awareness_query_framing_client_validation_disconnect_and_heal_reply() {
    let base = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "callout",
                "id": "co1",
                "attrs": { "kind": "info" },
                "content": [
                    { "type": "paragraph", "id": "p-sole", "content": [{ "type": "text", "text": "Only" }] }
                ]
            }
        ]
    });
    let session = CollabSession::from_kdoc_default(&base, Some(70)).unwrap();

    let aw_doc = new_kdoc_doc(Some(501));
    let aw = Awareness::with_clock(aw_doc, TestClock::default());
    aw.set_local_state(json!({ "user": { "name": "Alice" } }))
        .unwrap();
    let aw_frame = Message::Awareness(aw.update().unwrap()).encode_v1();

    // Spoofed clientID is rejected.
    let spoof_err = session
        .handle_sync_message_for_client(
            &aw_frame,
            Some(999),
            None,
            &ValidatePermissionOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(spoof_err, YrsError::Encoding(_)));

    // Valid clientID succeeds with full MSG_AWARENESS framing.
    let out = session
        .handle_sync_message_for_client(
            &aw_frame,
            Some(501),
            None,
            &ValidatePermissionOptions::default(),
        )
        .unwrap();
    let framed = out.awareness_update.expect("framed awareness update");
    assert_eq!(framed[0], 1, "expected MSG_AWARENESS=1 header byte");
    assert!(matches!(
        Message::decode_v1(&framed).unwrap(),
        Message::Awareness(_)
    ));
    assert_eq!(out.broadcast_message.as_deref(), Some(framed.as_slice()));

    // AwarenessQuery returns active client state.
    let query_frame = Message::AwarenessQuery.encode_v1();
    let query_out = session
        .handle_sync_message(&query_frame, None, &ValidatePermissionOptions::default())
        .unwrap();
    let qreply = query_out.reply_message.expect("awareness query reply");
    match Message::decode_v1(&qreply).unwrap() {
        Message::Awareness(u) => assert!(u.clients.len() == 1),
        other => panic!("expected Awareness reply, got {other:?}"),
    }

    // Disconnecting removes client and produces framed removal notification.
    let removal = session
        .remove_awareness_clients(&[501])
        .expect("removal frame");
    assert_eq!(removal[0], 1);
    assert!(session.remove_awareness_clients(&[501]).is_none());
    let after_query = session
        .handle_sync_message(&query_frame, None, &ValidatePermissionOptions::default())
        .unwrap();
    assert!(after_query.reply_message.is_none());

    // Self-heal diff is sent back to originating peer in reply_message.
    let peer = new_kdoc_doc(Some(502));
    apply_update_v1(&peer, &session.encode_state_v1()).unwrap();
    let sv = encode_state_vector(&peer);
    {
        let mut txn = peer.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let co = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        co.remove_range(&mut txn, 0, 1);
    }
    let del_msg = Message::Sync(SyncMessage::Update(encode_diff_v1(&peer, &sv).unwrap())).encode_v1();
    let heal_out = session
        .handle_sync_message(&del_msg, None, &ValidatePermissionOptions::default())
        .unwrap();
    let reply = heal_out.reply_message.expect("expected heal reply");
    match Message::decode_v1(&reply).unwrap() {
        Message::Sync(SyncMessage::Update(diff)) => apply_update_v1(&peer, &diff).unwrap(),
        other => panic!("expected Sync Update heal reply, got {other:?}"),
    }
    assert_eq!(
        read_kdoc_from_fragment(&peer, DEFAULT_FRAGMENT_NAME).unwrap(),
        session.snapshot_kdoc().unwrap()
    );
}

#[test]
fn concurrent_empty_container_dedup_strict_containers_local_nesting_and_id_preservation() {
    // 1. Concurrent empty container repair deduplicates on merge.
    let a = new_kdoc_doc(Some(10));
    {
        let mut txn = a.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let co = frag.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co1".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::String("info".into())));
    }
    let b = new_kdoc_doc(Some(20));
    apply_update_v1(&b, &encode_state_as_update_v1(&a)).unwrap();
    repair_empty_containers(&a, DEFAULT_FRAGMENT_NAME);
    repair_empty_containers(&b, DEFAULT_FRAGMENT_NAME);
    let a_state = encode_state_as_update_v1(&a);
    let b_state = encode_state_as_update_v1(&b);
    apply_update_v1(&a, &b_state).unwrap();
    apply_update_v1(&b, &a_state).unwrap();
    let ra = self_heal_fragment(&a, DEFAULT_FRAGMENT_NAME);
    self_heal_fragment(&b, DEFAULT_FRAGMENT_NAME);
    assert!(ra.empty_containers_healed.iter().any(|e| e.starts_with("empty_container_deduped:")));
    let da = read_kdoc_from_fragment(&a, DEFAULT_FRAGMENT_NAME).unwrap();
    let db = read_kdoc_from_fragment(&b, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(da, db);
    assert_eq!(da["content"][0]["content"].as_array().unwrap().len(), 1);

    // 2. When one replica typed text into the synthetic empty paragraph, keep the non-empty one.
    let c = new_kdoc_doc(Some(30));
    {
        let mut txn = c.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let co = frag.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co2".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::String("tip".into())));
    }
    let d = new_kdoc_doc(Some(40));
    apply_update_v1(&d, &encode_state_as_update_v1(&c)).unwrap();
    repair_empty_containers(&c, DEFAULT_FRAGMENT_NAME);
    repair_empty_containers(&d, DEFAULT_FRAGMENT_NAME);
    {
        let mut txn = c.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let co = frag.get(&txn, 0).unwrap().into_xml_element().unwrap();
        let p = co.get(&txn, 0).unwrap().into_xml_element().unwrap();
        p.push_back(&mut txn, XmlTextPrelim::new("kept text"));
    }
    apply_update_v1(&c, &encode_state_as_update_v1(&d)).unwrap();
    self_heal_fragment(&c, DEFAULT_FRAGMENT_NAME);
    let dc = read_kdoc_from_fragment(&c, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(dc["content"][0]["content"].as_array().unwrap().len(), 1);
    assert_eq!(dc["content"][0]["content"][0]["content"][0]["text"], "kept text");

    // 3. Strict structural containers heal cleanly to valid KDoc.
    let strict = new_kdoc_doc(Some(50));
    {
        let mut txn = strict.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        for (tag, id) in [
            ("table", "t1"),
            ("bulletList", "bl1"),
            ("orderedList", "ol1"),
            ("taskList", "tl1"),
            ("tabs", "tb1"),
            ("steps", "st1"),
        ] {
            let el = frag.push_back(&mut txn, XmlElementPrelim::empty(tag));
            el.insert_attribute(&mut txn, "id", In::Any(Any::String(id.into())));
        }
        let tbl = frag.push_back(&mut txn, XmlElementPrelim::empty("table"));
        tbl.insert_attribute(&mut txn, "id", In::Any(Any::String("t2".into())));
        let row = tbl.push_back(&mut txn, XmlElementPrelim::empty("tableRow"));
        row.insert_attribute(&mut txn, "id", In::Any(Any::String("tr-empty".into())));
        let cols = frag.push_back(&mut txn, XmlElementPrelim::empty("columns"));
        cols.insert_attribute(&mut txn, "id", In::Any(Any::String("cols-1".into())));
        let col = cols.push_back(&mut txn, XmlElementPrelim::empty("column"));
        col.insert_attribute(&mut txn, "id", In::Any(Any::String("col-only".into())));
    }
    self_heal_fragment(&strict, DEFAULT_FRAGMENT_NAME);
    let strict_json = read_kdoc_from_fragment(&strict, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_valid_kdoc(&strict_json);
    assert_eq!(strict_json["content"][7]["content"].as_array().unwrap().len(), 2);

    // 4. Local nesting repair preserves section & sibling CRDT creation IDs.
    let big_sec = new_kdoc_doc(Some(60));
    {
        let mut txn = big_sec.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let sec = frag.push_back(&mut txn, XmlElementPrelim::empty("section"));
        sec.insert_attribute(&mut txn, "id", In::Any(Any::String("sec-big".into())));
        let p_ok_1 = sec.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p_ok_1.insert_attribute(&mut txn, "id", In::Any(Any::String("p-ok-1".into())));
        p_ok_1.push_back(&mut txn, XmlTextPrelim::new("Keep 1"));
        let p_ok_2 = sec.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p_ok_2.insert_attribute(&mut txn, "id", In::Any(Any::String("p-ok-2".into())));
        p_ok_2.push_back(&mut txn, XmlTextPrelim::new("Keep 2"));
        let d1 = sec.push_back(&mut txn, XmlElementPrelim::empty("details"));
        d1.insert_attribute(&mut txn, "id", In::Any(Any::String("d1".into())));
        d1.insert_attribute(&mut txn, "summary", In::Any(Any::String("Outer".into())));
        let bq = d1.push_back(&mut txn, XmlElementPrelim::empty("blockquote"));
        bq.insert_attribute(&mut txn, "id", In::Any(Any::String("bq".into())));
        let co = bq.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::String("info".into())));
        let d4 = co.push_back(&mut txn, XmlElementPrelim::empty("details"));
        d4.insert_attribute(&mut txn, "id", In::Any(Any::String("d4".into())));
        d4.insert_attribute(&mut txn, "summary", In::Any(Any::String("Deep".into())));
        let dp = d4.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        dp.insert_attribute(&mut txn, "id", In::Any(Any::String("dp".into())));
        dp.push_back(&mut txn, XmlTextPrelim::new("Deep text"));
        let p_ok_3 = sec.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p_ok_3.insert_attribute(&mut txn, "id", In::Any(Any::String("p-ok-3".into())));
        p_ok_3.push_back(&mut txn, XmlTextPrelim::new("Keep 3"));
    }
    let id_sec = find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "sec-big").unwrap();
    let id_ok1 = find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-1").unwrap();
    let id_ok2 = find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-2").unwrap();
    let id_ok3 = find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-3").unwrap();
    let events = heal_illegal_nesting(&big_sec, DEFAULT_FRAGMENT_NAME);
    assert!(!events.is_empty());
    assert_eq!(find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "sec-big").unwrap(), id_sec);
    assert_eq!(find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-1").unwrap(), id_ok1);
    assert_eq!(find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-2").unwrap(), id_ok2);
    assert_eq!(find_elem_item_id(&big_sec, DEFAULT_FRAGMENT_NAME, "p-ok-3").unwrap(), id_ok3);
    assert_valid_kdoc(&read_kdoc_from_fragment(&big_sec, DEFAULT_FRAGMENT_NAME).unwrap());

    // 5. Preexisting block ID is never hijacked by a duplicate inserted before it.
    let base_kdoc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "locked", "content": [{ "type": "text", "text": "Original" }] }
        ]
    });
    let server = new_kdoc_doc(Some(70));
    seed_kdoc_fragment(&server, DEFAULT_FRAGMENT_NAME, &base_kdoc).unwrap();
    let orig_locked_item = find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "locked").unwrap();
    let sv = encode_state_vector(&server);

    let rogue = new_kdoc_doc(Some(69));
    apply_update_v1(&rogue, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = rogue.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let dup = frag.insert(&mut txn, 0, XmlElementPrelim::empty("paragraph"));
        dup.insert_attribute(&mut txn, "id", In::Any(Any::String("locked".into())));
        dup.push_back(&mut txn, XmlTextPrelim::new("Impostor"));
    }
    let rogue_diff = encode_diff_v1(&rogue, &sv).unwrap();
    let res = apply_remote_update_authorized(&server, &rogue_diff, &RemoteUpdateOptions::default())
        .unwrap();
    assert_eq!(find_elem_item_id(&server, DEFAULT_FRAGMENT_NAME, "locked").unwrap(), orig_locked_item);
    let new_id = res.doc_json["content"][0]["id"].as_str().unwrap();
    assert!(new_id.starts_with("b_y_"), "expected impostor renamed to b_y_*, got {new_id}");
    assert_eq!(res.doc_json["content"][0]["content"][0]["text"], "Impostor");
    assert_eq!(res.doc_json["content"][1]["id"], "locked");
    assert_eq!(res.doc_json["content"][1]["content"][0]["text"], "Original");
}

#[test]
fn fail_closed_hardening_rejects_foreign_roots_invalid_attrs_marks_pending_and_dos_limits() {
    let base_kdoc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p1", "content": [{ "type": "text", "text": "Clean" }] }
        ]
    });
    let server = new_kdoc_doc(Some(1));
    seed_kdoc_fragment(&server, DEFAULT_FRAGMENT_NAME, &base_kdoc).unwrap();
    let sv = encode_state_vector(&server);

    // 1. Foreign root shared type rejected.
    let foreign = new_kdoc_doc(Some(2));
    apply_update_v1(&foreign, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = foreign.transact_mut();
        let map = txn.get_or_insert_map("junk");
        map.insert(&mut txn, "evil", "payload");
    }
    let foreign_diff = encode_diff_v1(&foreign, &sv).unwrap();
    assert!(matches!(
        apply_remote_update_authorized(&server, &foreign_diff, &RemoteUpdateOptions::default()),
        Err(YrsError::Encoding(_))
    ));

    // 2. Extra attrs on !spec.attrs nodes (divider, blockquote) rejected.
    for (tag, id) in [("horizontalRule", "hr1"), ("blockquote", "bq1")] {
        let d = new_kdoc_doc(Some(3));
        {
            let mut txn = d.transact_mut();
            let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
            let el = frag.push_back(&mut txn, XmlElementPrelim::empty(tag));
            el.insert_attribute(&mut txn, "id", In::Any(Any::String(id.into())));
            el.insert_attribute(&mut txn, "foo", In::Any(Any::String("bar".into())));
        }
        assert!(matches!(
            read_kdoc_from_fragment(&d, DEFAULT_FRAGMENT_NAME),
            Err(YrsError::Encoding(_))
        ));
    }

    // 3. Child node inside leaf block rejected.
    let leaf = new_kdoc_doc(Some(4));
    {
        let mut txn = leaf.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let hr = frag.push_back(&mut txn, XmlElementPrelim::empty("horizontalRule"));
        hr.insert_attribute(&mut txn, "id", In::Any(Any::String("hr1".into())));
        hr.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
    }
    assert!(matches!(
        read_kdoc_from_fragment(&leaf, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::Encoding(_))
    ));

    // 4. Non-empty XmlText inside container rejected.
    let bad_cont = new_kdoc_doc(Some(5));
    {
        let mut txn = bad_cont.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let co = frag.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co1".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::String("info".into())));
        co.push_back(&mut txn, XmlTextPrelim::new("stray text"));
    }
    assert!(matches!(
        read_kdoc_from_fragment(&bad_cont, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::Encoding(_))
    ));

    // 5. Unknown mark rejected.
    let bad_mark = new_kdoc_doc(Some(6));
    {
        let mut txn = bad_mark.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("p1".into())));
        let xt = p.push_back(&mut txn, XmlTextPrelim::new(""));
        let mut attrs = HashMap::new();
        attrs.insert("blink".into(), Any::Map(Arc::new(HashMap::new())));
        xt.insert_with_attributes(&mut txn, 0, "hi", attrs);
    }
    assert!(matches!(
        read_kdoc_from_fragment(&bad_mark, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::Encoding(_))
    ));

    // 6. Non-whitelisted null attrs rejected (callout.kind: null, image.altText: null).
    let null_callout = new_kdoc_doc(Some(7));
    {
        let mut txn = null_callout.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let co = frag.push_back(&mut txn, XmlElementPrelim::empty("callout"));
        co.insert_attribute(&mut txn, "id", In::Any(Any::String("co1".into())));
        co.insert_attribute(&mut txn, "kind", In::Any(Any::Null));
        let p = co.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("p1".into())));
    }
    assert!(matches!(
        read_kdoc_from_fragment(&null_callout, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::InvalidKdoc(_))
    ));

    let null_img = new_kdoc_doc(Some(8));
    {
        let mut txn = null_img.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let img = frag.push_back(&mut txn, XmlElementPrelim::empty("image"));
        img.insert_attribute(&mut txn, "id", In::Any(Any::String("img1".into())));
        img.insert_attribute(&mut txn, "assetId", In::Any(Any::String("ast-1".into())));
        img.insert_attribute(&mut txn, "altText", In::Any(Any::Null));
    }
    assert!(matches!(
        read_kdoc_from_fragment(&null_img, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::InvalidKdoc(_))
    ));

    // 7. Any::Buffer attribute rejected.
    let buf_doc = new_kdoc_doc(Some(9));
    {
        let mut txn = buf_doc.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("p1".into())));
        p.insert_attribute(&mut txn, "align", In::Any(Any::Buffer(Arc::from([1u8, 2, 3]))));
    }
    assert!(matches!(
        read_kdoc_from_fragment(&buf_doc, DEFAULT_FRAGMENT_NAME),
        Err(YrsError::Encoding(_))
    ));

    // 8. Multiple same-type hash-suffixed marks decode deterministically (sorted key order).
    let hash_doc = new_kdoc_doc(Some(10));
    {
        let mut txn = hash_doc.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("p1".into())));
        let xt = p.push_back(&mut txn, XmlTextPrelim::new(""));
        let mut attrs = HashMap::new();
        attrs.insert(
            "highlight--AAAAAAAA".into(),
            Any::Map(Arc::new(HashMap::from([(
                "color".to_string(),
                Any::String("#fef08a".into()),
            )]))),
        );
        attrs.insert(
            "highlight--ZZZZZZZZ".into(),
            Any::Map(Arc::new(HashMap::from([(
                "color".to_string(),
                Any::String("#bbf7d0".into()),
            )]))),
        );
        xt.insert_with_attributes(&mut txn, 0, "x", attrs);
    }
    let decoded_hash = read_kdoc_from_fragment(&hash_doc, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(
        decoded_hash["content"][0]["content"][0]["marks"][0]["attrs"]["color"],
        "#bbf7d0"
    );

    // 9. Oversized update rejected.
    let big_opts = RemoteUpdateOptions {
        limits: UpdateLimits {
            max_update_bytes: 16,
            ..Default::default()
        },
        ..Default::default()
    };
    let oversized = vec![0u8; 32];
    assert!(matches!(
        apply_remote_update_authorized(&server, &oversized, &big_opts),
        Err(YrsError::LimitExceeded(_))
    ));

    // 10. Deeply nested XML rejected by max_depth.
    let deep = new_kdoc_doc(Some(11));
    {
        let mut txn = deep.transact_mut();
        let frag = txn.get_or_insert_xml_fragment(DEFAULT_FRAGMENT_NAME);
        let mut cur = frag.push_back(&mut txn, XmlElementPrelim::empty("section"));
        cur.insert_attribute(&mut txn, "id", In::Any(Any::String("s0".into())));
        for i in 1..10 {
            let next = cur.push_back(&mut txn, XmlElementPrelim::empty("section"));
            next.insert_attribute(&mut txn, "id", In::Any(Any::String(format!("s{i}").into())));
            cur = next;
        }
    }
    assert!(matches!(
        read_kdoc_from_fragment_with_limits(
            &deep,
            DEFAULT_FRAGMENT_NAME,
            CodecLimits {
                max_depth: 5,
                max_nodes: 100
            }
        ),
        Err(YrsError::LimitExceeded(_))
    ));

    // 11. Out-of-order client update with clock gap rejected without mutating server (Strict & FastPath).
    let ooo = new_kdoc_doc(Some(777));
    apply_update_v1(&ooo, &encode_state_as_update_v1(&server)).unwrap();
    {
        let mut txn = ooo.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("gap-1".into())));
        p.push_back(&mut txn, XmlTextPrelim::new("first"));
    }
    let sv_after_first = encode_state_vector(&ooo);
    {
        let mut txn = ooo.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p = frag.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        p.insert_attribute(&mut txn, "id", In::Any(Any::String("gap-2".into())));
        p.push_back(&mut txn, XmlTextPrelim::new("second"));
    }
    let gap_update = encode_diff_v1(&ooo, &sv_after_first).unwrap();

    assert!(matches!(
        apply_remote_update_authorized(&server, &gap_update, &RemoteUpdateOptions::default()),
        Err(YrsError::PendingUpdateRejected(_))
    ));
    assert!(matches!(
        apply_remote_update_fast(
            &server,
            DEFAULT_FRAGMENT_NAME,
            &gap_update,
            true,
            &UpdateLimits::default()
        ),
        Err(YrsError::PendingUpdateRejected(_))
    ));
    assert_eq!(read_kdoc_from_fragment(&server, DEFAULT_FRAGMENT_NAME).unwrap(), base_kdoc);
}

#[test]
fn prepend_at_index_zero_succeeds_even_when_server_client_id_exceeds_author() {
    let base_kdoc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p-first", "content": [{ "type": "text", "text": "First" }] },
            { "type": "paragraph", "id": "p-second", "content": [{ "type": "text", "text": "Second" }] }
        ]
    });

    // Author uses lower client_id=10; server uses higher client_id=9999.
    let author = new_kdoc_doc(Some(10));
    seed_kdoc_fragment(&author, DEFAULT_FRAGMENT_NAME, &base_kdoc).unwrap();
    let orig_first_id = find_elem_item_id(&author, DEFAULT_FRAGMENT_NAME, "p-first").unwrap();
    assert_eq!(orig_first_id.0, 10);

    // Case 1: InsertBefore the first block.
    let server_insert = new_kdoc_doc(Some(9999));
    apply_update_v1(&server_insert, &encode_state_as_update_v1(&author)).unwrap();
    let (_, insert_diff) = apply_block_ops_to_doc(
        &server_insert,
        DEFAULT_FRAGMENT_NAME,
        &[BlockPatchOp {
            op: BlockPatchOpType::InsertBefore,
            target_block_id: "p-first".to_string(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "p-prepended",
                "content": [{ "type": "text", "text": "Prepended" }]
            })],
        }],
    )
    .unwrap();
    let server_insert_json = read_kdoc_from_fragment(&server_insert, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(server_insert_json["content"][0]["id"], "p-prepended");
    assert_eq!(server_insert_json["content"][1]["id"], "p-first");
    assert_eq!(server_insert_json["content"][2]["id"], "p-second");
    assert_eq!(
        find_elem_item_id(&server_insert, DEFAULT_FRAGMENT_NAME, "p-first").unwrap(),
        orig_first_id
    );
    let author_after_insert = new_kdoc_doc(Some(10));
    apply_update_v1(&author_after_insert, &encode_state_as_update_v1(&author)).unwrap();
    apply_update_v1(&author_after_insert, &insert_diff).unwrap();
    assert_eq!(
        read_kdoc_from_fragment(&author_after_insert, DEFAULT_FRAGMENT_NAME).unwrap(),
        server_insert_json
    );
    assert_eq!(
        find_elem_item_id(&author_after_insert, DEFAULT_FRAGMENT_NAME, "p-first").unwrap(),
        orig_first_id
    );

    // Case 2: Move p-third to index 0 (after_block_id = "") ahead of [p-first, p-second].
    // With 3 blocks, LIS keeps [p-first, p-second] in place so p-third is truly prepended at index 0.
    let base3_kdoc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p-first", "content": [{ "type": "text", "text": "First" }] },
            { "type": "paragraph", "id": "p-second", "content": [{ "type": "text", "text": "Second" }] },
            { "type": "paragraph", "id": "p-third", "content": [{ "type": "text", "text": "Third" }] }
        ]
    });
    let author3 = new_kdoc_doc(Some(10));
    seed_kdoc_fragment(&author3, DEFAULT_FRAGMENT_NAME, &base3_kdoc).unwrap();
    let orig3_first_id = find_elem_item_id(&author3, DEFAULT_FRAGMENT_NAME, "p-first").unwrap();
    let orig3_second_id = find_elem_item_id(&author3, DEFAULT_FRAGMENT_NAME, "p-second").unwrap();
    let server_move = new_kdoc_doc(Some(9999));
    apply_update_v1(&server_move, &encode_state_as_update_v1(&author3)).unwrap();
    let (_, move_diff) = apply_block_ops_to_doc(
        &server_move,
        DEFAULT_FRAGMENT_NAME,
        &[BlockPatchOp {
            op: BlockPatchOpType::Move,
            target_block_id: "p-third".to_string(),
            after_block_id: String::new(),
            markdown: String::new(),
            blocks: Vec::new(),
        }],
    )
    .unwrap();
    let server_move_json = read_kdoc_from_fragment(&server_move, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_eq!(server_move_json["content"][0]["id"], "p-third");
    assert_eq!(server_move_json["content"][1]["id"], "p-first");
    assert_eq!(server_move_json["content"][2]["id"], "p-second");
    assert_eq!(
        find_elem_item_id(&server_move, DEFAULT_FRAGMENT_NAME, "p-first").unwrap(),
        orig3_first_id
    );
    assert_eq!(
        find_elem_item_id(&server_move, DEFAULT_FRAGMENT_NAME, "p-second").unwrap(),
        orig3_second_id
    );
    apply_update_v1(&author3, &move_diff).unwrap();
    assert_eq!(
        read_kdoc_from_fragment(&author3, DEFAULT_FRAGMENT_NAME).unwrap(),
        server_move_json
    );
    assert_eq!(
        find_elem_item_id(&author3, DEFAULT_FRAGMENT_NAME, "p-first").unwrap(),
        orig3_first_id
    );
    assert_eq!(
        find_elem_item_id(&author3, DEFAULT_FRAGMENT_NAME, "p-second").unwrap(),
        orig3_second_id
    );
}
