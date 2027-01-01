#![cfg(not(target_arch = "wasm32"))]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::io::Write;

use kdoc_core::{Validator, Verdict};
use kdoc_yrs::{
    DEFAULT_FRAGMENT_NAME, apply_update_v1, encode_diff_v1, encode_state_as_update_v1,
    encode_state_vector, new_kdoc_doc, read_kdoc_from_fragment, seed_kdoc_fragment,
};
use serde_json::{Value, json};
use yrs::{ReadTxn, Text, Transact, XmlFragment};

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    let trimmed = hex.trim();
    assert!(trimmed.len() % 2 == 0, "odd hex length");
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16).expect("hex hi") as u8;
        let lo = (pair[1] as char).to_digit(16).expect("hex lo") as u8;
        out.push((hi << 4) | lo);
    }
    out
}

fn collab_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/kdoc-collab")
}

fn run_node_script(script: &str, payload: &Value) -> Value {
    let mut child = Command::new("node")
        .args(["--experimental-strip-types", "--input-type=module", "-e", script])
        .current_dir(collab_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn node");

    let input = serde_json::to_vec(payload).expect("serialize payload");
    child.stdin.as_mut().unwrap().write_all(&input).expect("write stdin");
    let output = child.wait_with_output().expect("wait node");
    if !output.status.success() {
        panic!(
            "node interop script failed (status={:?})\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let last_line = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .expect("expected JSON line on stdout");
    serde_json::from_str(last_line).unwrap_or_else(|e| {
        panic!("invalid JSON from node: {e}\nraw stdout:\n{stdout}")
    })
}

const NODE_PREAMBLE: &str = r#"
import fs from "node:fs";
import * as Y from "yjs";
import { Window } from "happy-dom";
import { yXmlFragmentToProseMirrorRootNode } from "y-prosemirror";
import { mountKdocEditorCore, toKdocInput } from "@jacktea/kdoc-editor/core";
import { tiptapToKdoc } from "@jacktea/kdoc-tiptap";
import { seedKdocYFragment } from "./src/docCodec.ts";

function setupDom() {
  const win = new Window();
  const keys = [
    "window", "document", "Node", "HTMLElement", "Element", "DocumentFragment",
    "DOMParser", "MutationObserver", "getComputedStyle", "Range", "Selection",
    "Event", "CustomEvent", "KeyboardEvent", "MouseEvent", "ClipboardEvent",
    "DataTransfer", "navigator", "requestAnimationFrame", "cancelAnimationFrame",
  ];
  for (const key of keys) {
    const val = win[key];
    if (val !== undefined) {
      Object.defineProperty(globalThis, key, {
        value: key === "getComputedStyle" ? win.getComputedStyle.bind(win) : val,
        configurable: true,
        writable: true,
      });
    }
  }
  return win;
}

function canonicalize(value) {
  if (Array.isArray(value)) return value.map(canonicalize);
  if (value && typeof value === "object") {
    const out = {};
    for (const k of Object.keys(value).sort()) {
      out[k] = canonicalize(value[k]);
    }
    return out;
  }
  return value;
}

function decodeFragment(ydoc, fragName, schema) {
  const frag = ydoc.getXmlFragment(fragName);
  const pmNode = yXmlFragmentToProseMirrorRootNode(frag, schema);
  const kdocInput = toKdocInput(pmNode.toJSON());
  const res = tiptapToKdoc(kdocInput);
  if (!res.ok) {
    throw new Error("tiptapToKdoc failed: " + JSON.stringify(res.issues));
  }
  return canonicalize(res.value);
}

const payload = JSON.parse(fs.readFileSync(0, "utf8"));
const win = setupDom();
const container = document.createElement("div");
document.body.appendChild(container);
"#;

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Array(arr) => Value::Array(arr.iter().map(canonical_json).collect()),
        Value::Object(map) => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let mut out = serde_json::Map::new();
            for k in keys {
                out.insert(k.to_string(), canonical_json(&map[k]));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn rich_interop_doc() -> Value {
    json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "heading",
                "id": "h-interop",
                "attrs": { "level": 2 },
                "content": [
                    { "type": "text", "text": "协作互操作 🚀🧪 " },
                    { "type": "text", "text": "sub", "marks": [{ "type": "sub" }] },
                    { "type": "text", "text": "sup", "marks": [{ "type": "sup" }] },
                    { "type": "text", "text": "combo", "marks": [{ "type": "bold" }, { "type": "sub" }] }
                ]
            },
            {
                "type": "paragraph",
                "id": "p-interop-1",
                "content": [
                    { "type": "text", "text": "Alpha " },
                    { "type": "text", "text": "hi", "marks": [{ "type": "highlight", "attrs": { "color": "#fef08a", "opacity": 75 } }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "styled", "marks": [{ "type": "textStyle", "attrs": { "color": "#2563eb", "fontSize": 16 } }] },
                    { "type": "text", "text": " " },
                    { "type": "text", "text": "ref", "marks": [{ "type": "documentLink", "attrs": { "occurrenceId": "occ-interop-1", "documentId": "doc-target", "blockId": "blk-42" } }] },
                    { "type": "text", "text": " " },
                    { "type": "inlineMath", "attrs": { "latex": "a^2+b^2=c^2" } },
                    { "type": "text", "text": " " },
                    { "type": "mention", "attrs": { "userId": "u-bob" } },
                    { "type": "hardBreak" },
                    { "type": "text", "text": "Line2" }
                ]
            },
            {
                "type": "paragraph",
                "id": "p-interop-2",
                "content": [
                    { "type": "text", "text": "Beta base" }
                ]
            },
            {
                "type": "codeBlock",
                "id": "cb-interop",
                "attrs": {},
                "content": [{ "type": "text", "text": "fn main() {}" }]
            },
            { "type": "divider", "id": "div-interop" },
            {
                "type": "table",
                "id": "tbl-interop",
                "content": [{
                    "type": "tableRow",
                    "id": "tr-interop",
                    "content": [{
                        "type": "tableCell",
                        "id": "td-interop",
                        "attrs": { "colwidth": [180] },
                        "content": [{
                            "type": "paragraph",
                            "id": "td-p-interop",
                            "content": [{ "type": "text", "text": "Cell 中文" }]
                        }]
                    }]
                }]
            }
        ]
    })
}

fn assert_valid(doc: &Value) {
    let res = Validator::formal().validate(doc);
    assert_eq!(res.verdict, Verdict::Valid, "invalid KDoc: {:?}", res.issues);
}

#[test]
fn js_to_rust_and_rust_to_js_wire_roundtrip() {
    let kdoc = rich_interop_doc();
    assert_valid(&kdoc);

    // Check JS -> Rust produces valid KDoc matching JS's own y-prosemirror decode
    // (prosemirrorToYXmlFragment extends trailing unformatted spaces into preceding marks
    // when marks stay open in Y.Text).
    let js_encode = format!(
        r#"{NODE_PREAMBLE}
const instance = mountKdocEditorCore(container, {{ value: payload.doc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 101;
const frag = ydoc.getXmlFragment(payload.frag);
seedKdocYFragment(ydoc, frag, payload.doc, instance.editor.schema);
const hex = Buffer.from(Y.encodeStateAsUpdate(ydoc)).toString("hex");
const jsSelfDecoded = decodeFragment(ydoc, payload.frag, instance.editor.schema);
instance.destroy();
ydoc.destroy();
win.close();
console.log(JSON.stringify({{ hex, jsSelfDecoded }}));
"#
    );
    let out_js = run_node_script(
        &js_encode,
        &json!({ "doc": kdoc, "frag": DEFAULT_FRAGMENT_NAME }),
    );
    let js_bytes = hex_to_bytes(out_js["hex"].as_str().unwrap());
    let js_self_decoded = out_js["jsSelfDecoded"].clone();

    let rust_from_js = new_kdoc_doc(Some(202));
    apply_update_v1(&rust_from_js, &js_bytes).expect("apply JS update in Rust");
    let decoded_from_js =
        read_kdoc_from_fragment(&rust_from_js, DEFAULT_FRAGMENT_NAME).expect("decode JS doc");
    assert_valid(&decoded_from_js);
    assert_eq!(
        canonical_json(&decoded_from_js),
        canonical_json(&js_self_decoded)
    );
    assert_eq!(canonical_json(&decoded_from_js), canonical_json(&kdoc));

    // 2. Rust -> JS
    let rust_src = new_kdoc_doc(Some(202));
    seed_kdoc_fragment(&rust_src, DEFAULT_FRAGMENT_NAME, &kdoc).expect("seed Rust doc");
    let rust_hex = bytes_to_hex(&encode_state_as_update_v1(&rust_src));

    let js_decode = format!(
        r#"{NODE_PREAMBLE}
const instance = mountKdocEditorCore(container, {{ value: payload.doc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 101;
Y.applyUpdate(ydoc, Buffer.from(payload.hex, "hex"));
const decoded = decodeFragment(ydoc, payload.frag, instance.editor.schema);
instance.destroy();
ydoc.destroy();
win.close();
console.log(JSON.stringify({{ decoded }}));
"#
    );
    let out_rust = run_node_script(
        &js_decode,
        &json!({ "doc": kdoc, "frag": DEFAULT_FRAGMENT_NAME, "hex": rust_hex }),
    );
    let js_decoded = out_rust["decoded"].clone();
    assert_valid(&js_decoded);
    assert_eq!(canonical_json(&js_decoded), canonical_json(&kdoc));
}

#[test]
fn bidirectional_concurrent_offline_merge_converges() {
    let base_doc = rich_interop_doc();
    assert_valid(&base_doc);

    // Rust seeds base state and produces base snapshot + SV.
    let rust_doc = new_kdoc_doc(Some(202));
    seed_kdoc_fragment(&rust_doc, DEFAULT_FRAGMENT_NAME, &base_doc).unwrap();
    let base_bytes = encode_state_as_update_v1(&rust_doc);
    let base_sv = encode_state_vector(&rust_doc);

    // Rust offline edit: append text to paragraph "p-interop-2" and add a new paragraph.
    {
        let mut txn = rust_doc.transact_mut();
        let frag = txn.get_xml_fragment(DEFAULT_FRAGMENT_NAME).unwrap();
        let p2 = frag.get(&txn, 2).unwrap().into_xml_element().unwrap();
        let xt = p2.get(&txn, 0).unwrap().into_xml_text().unwrap();
        let len = xt.len(&txn);
        xt.insert(&mut txn, len, " +rust");
        let p_new = frag.push_back(&mut txn, yrs::XmlElementPrelim::empty("paragraph"));
        use yrs::{Any, In, Xml};
        p_new.insert_attribute(&mut txn, "id", In::Any(Any::String("p-rust-new".into())));
        let txt_new = p_new.push_back(&mut txn, yrs::XmlTextPrelim::new(""));
        txt_new.insert(&mut txn, 0, "Added offline in Rust");
    }
    let rust_diff = encode_diff_v1(&rust_doc, &base_sv).unwrap();

    // JS starts from base_bytes, edits paragraph "p-interop-1" offline (inserting sub/sup text),
    // emits jsDiff, then merges rustDiff and returns both jsDiff and JS final canonical KDoc.
    let js_merge = format!(
        r#"{NODE_PREAMBLE}
const instance = mountKdocEditorCore(container, {{ value: payload.baseDoc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 101;
Y.applyUpdate(ydoc, Buffer.from(payload.baseHex, "hex"));
const baseSv = Y.encodeStateVector(ydoc);
ydoc.transact(() => {{
  const frag = ydoc.getXmlFragment(payload.frag);
  const p1 = frag.get(1);
  const xt = p1.get(0);
  xt.insert(0, "JS ");
  xt.format(0, 2, {{ bold: {{}}, sub: {{}} }});
}});
const jsDiffHex = Buffer.from(Y.encodeStateAsUpdate(ydoc, baseSv)).toString("hex");
Y.applyUpdate(ydoc, Buffer.from(payload.rustDiffHex, "hex"));
const jsFinal = decodeFragment(ydoc, payload.frag, instance.editor.schema);
instance.destroy();
ydoc.destroy();
win.close();
console.log(JSON.stringify({{ jsDiffHex, jsFinal }}));
"#
    );

    let out = run_node_script(
        &js_merge,
        &json!({
            "baseDoc": base_doc,
            "frag": DEFAULT_FRAGMENT_NAME,
            "baseHex": bytes_to_hex(&base_bytes),
            "rustDiffHex": bytes_to_hex(&rust_diff),
        }),
    );
    let js_diff = hex_to_bytes(out["jsDiffHex"].as_str().unwrap());
    let js_final = out["jsFinal"].clone();
    assert_valid(&js_final);

    // Rust merges jsDiff.
    apply_update_v1(&rust_doc, &js_diff).unwrap();
    let rust_final = read_kdoc_from_fragment(&rust_doc, DEFAULT_FRAGMENT_NAME).unwrap();
    assert_valid(&rust_final);

    assert_eq!(
        canonical_json(&rust_final),
        canonical_json(&js_final),
        "bidirectional offline merge diverged between Rust and JS"
    );
}

#[test]
fn ysync_handshake_permission_gate_and_live_rag_with_kdoc_collab() {
    use kdoc_core::{
        BlockPermissionConfig, BlockPermissionOverride, ChunkOptions, ExtractOptions,
        ValidatePermissionOptions,
    };
    use kdoc_yrs::{CollabSession, YrsError};

    let base_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "heading",
                "id": "h-sync",
                "attrs": { "level": 1 },
                "content": [{ "type": "text", "text": "协作规范" }]
            },
            {
                "type": "paragraph",
                "id": "sec-locked",
                "content": [{ "type": "text", "text": "Immutable policy" }]
            },
            {
                "type": "paragraph",
                "id": "p-editable",
                "content": [{ "type": "text", "text": "Editable draft" }]
            }
        ]
    });
    assert_valid(&base_doc);

    let session = CollabSession::from_kdoc_default(&base_doc, Some(901)).expect("seed session");
    let mut cfg = BlockPermissionConfig::default();
    cfg.blocks
        .insert("sec-locked".to_string(), BlockPermissionOverride::readonly());

    // Step 1: JS client sends y-websocket framed SyncStep1 ([MSG_SYNC=0, SyncStep1]) -> Rust replies with SyncStep2.
    let js_step1 = format!(
        r#"{NODE_PREAMBLE}
import {{ createRequire }} from "node:module";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/sync"));
const encoding = ypReq("lib0/encoding");
const syncProtocol = req("y-protocols/sync");
const ydoc = new Y.Doc();
ydoc.clientID = 301;
const enc = encoding.createEncoder();
encoding.writeVarUint(enc, 0);
syncProtocol.writeSyncStep1(enc, ydoc);
console.log(JSON.stringify({{ hex: Buffer.from(encoding.toUint8Array(enc)).toString("hex") }}));
win.close();
"#
    );
    let step1_out = run_node_script(&js_step1, &json!({}));
    let step1_bytes = hex_to_bytes(step1_out["hex"].as_str().unwrap());
    let step1_res = session
        .handle_sync_message(&step1_bytes, Some(&cfg), &ValidatePermissionOptions::default())
        .expect("handle sync step1");
    let step2_bytes = step1_res.reply_message.expect("expected SyncStep2 reply");

    // Step 2: JS applies SyncStep2 via y-protocols/sync, then produces two y-sync Update frames:
    //   (a) unauthorized mutation on sec-locked
    //   (b) authorized mutation on p-editable
    let js_edits = format!(
        r#"{NODE_PREAMBLE}
import {{ createRequire }} from "node:module";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/sync"));
const encoding = ypReq("lib0/encoding");
const decoding = ypReq("lib0/decoding");
const syncProtocol = req("y-protocols/sync");
const instance = mountKdocEditorCore(container, {{ value: payload.baseDoc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 301;
const dec = decoding.createDecoder(Buffer.from(payload.step2Hex, "hex"));
const msgType = decoding.readVarUint(dec);
if (msgType !== 0) throw new Error("expected MSG_SYNC=0, got " + msgType);
const replyEnc = encoding.createEncoder();
syncProtocol.readSyncMessage(dec, replyEnc, ydoc, "server");
const syncedDoc = decodeFragment(ydoc, payload.frag, instance.editor.schema);

const badDoc = new Y.Doc();
badDoc.clientID = 302;
Y.applyUpdate(badDoc, Y.encodeStateAsUpdate(ydoc));
const badSv = Y.encodeStateVector(badDoc);
badDoc.transact(() => {{
  const frag = badDoc.getXmlFragment(payload.frag);
  const locked = frag.get(1);
  locked.get(0).insert(0, "Hacked ");
}});
const badEnc = encoding.createEncoder();
encoding.writeVarUint(badEnc, 0);
syncProtocol.writeUpdate(badEnc, Y.encodeStateAsUpdate(badDoc, badSv));

const goodSv = Y.encodeStateVector(ydoc);
ydoc.transact(() => {{
  const frag = ydoc.getXmlFragment(payload.frag);
  const editable = frag.get(2);
  editable.get(0).insert(editable.get(0).length, " v2");
}});
const goodEnc = encoding.createEncoder();
encoding.writeVarUint(goodEnc, 0);
syncProtocol.writeUpdate(goodEnc, Y.encodeStateAsUpdate(ydoc, goodSv));

instance.destroy();
ydoc.destroy();
badDoc.destroy();
win.close();
console.log(JSON.stringify({{
  syncedDoc,
  badHex: Buffer.from(encoding.toUint8Array(badEnc)).toString("hex"),
  goodHex: Buffer.from(encoding.toUint8Array(goodEnc)).toString("hex"),
}}));
"#
    );
    let edits_out = run_node_script(
        &js_edits,
        &json!({
            "baseDoc": base_doc,
            "frag": DEFAULT_FRAGMENT_NAME,
            "step2Hex": bytes_to_hex(&step2_bytes),
        }),
    );
    assert_eq!(canonical_json(&edits_out["syncedDoc"]), canonical_json(&base_doc));

    // Unauthorized y-sync update is rejected fail-closed and leaves server untouched.
    let bad_bytes = hex_to_bytes(edits_out["badHex"].as_str().unwrap());
    let err = session
        .handle_sync_message(&bad_bytes, Some(&cfg), &ValidatePermissionOptions::default())
        .unwrap_err();
    assert!(matches!(err, YrsError::PermissionDenied(_)), "unexpected err: {err:?}");
    assert_eq!(canonical_json(&session.snapshot_kdoc().unwrap()), canonical_json(&base_doc));

    // Authorized y-sync update succeeds, broadcasts, and updates live extract/chunk views.
    let good_bytes = hex_to_bytes(edits_out["goodHex"].as_str().unwrap());
    let ok = session
        .handle_sync_message(&good_bytes, Some(&cfg), &ValidatePermissionOptions::default())
        .expect("authorized update accepted");
    assert!(ok.broadcast_message.is_some());
    let idx = session.extract_index(&ExtractOptions::default()).unwrap();
    assert!(idx.plain_text.contains("Editable draft v2"));
    let chunks = session
        .chunk_document(&ChunkOptions {
            document_id: "doc-sync".to_string(),
            max_tokens: 128,
            ..Default::default()
        })
        .unwrap();
    assert!(!chunks.is_empty());
    assert!(chunks.iter().any(|c| c.text.contains("Editable draft v2")));
}

#[test]
#[cfg(feature = "markdown")]
fn rust_ai_agent_block_ops_stream_to_js_kdoc_collab() {
    use kdoc_core::{BlockPatchOp, BlockPatchOpType};
    use kdoc_yrs::CollabSession;

    let base_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "p-intro",
                "content": [{ "type": "text", "text": "Intro" }]
            }
        ]
    });
    let session = CollabSession::from_kdoc_default(&base_doc, Some(902)).expect("seed session");
    let base_hex = bytes_to_hex(&session.encode_state_v1());

    let broadcast = session
        .apply_block_ops(&[BlockPatchOp {
            op: BlockPatchOpType::InsertAfter,
            target_block_id: "p-intro".to_string(),
            after_block_id: String::new(),
            markdown: "AI generated paragraph with **bold** text.".to_string(),
            blocks: Vec::new(),
        }])
        .expect("apply markdown block op");
    let server_snapshot = session.snapshot_kdoc().unwrap();
    assert_valid(&server_snapshot);

    let js_apply = format!(
        r#"{NODE_PREAMBLE}
import {{ createRequire }} from "node:module";
import * as syncProtocol from "y-protocols/sync";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/sync"));
const encoding = ypReq("lib0/encoding");
const decoding = ypReq("lib0/decoding");
const instance = mountKdocEditorCore(container, {{ value: payload.baseDoc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 303;
Y.applyUpdate(ydoc, Buffer.from(payload.baseHex, "hex"));
const dec = decoding.createDecoder(Buffer.from(payload.updateMsgHex, "hex"));
const msgType = decoding.readVarUint(dec);
if (msgType !== 0) throw new Error("expected MSG_SYNC=0, got " + msgType);
const replyEnc = encoding.createEncoder();
syncProtocol.readSyncMessage(dec, replyEnc, ydoc, "ai-agent");
const finalDoc = decodeFragment(ydoc, payload.frag, instance.editor.schema);
instance.destroy();
ydoc.destroy();
win.close();
console.log(JSON.stringify({{ finalDoc }}));
"#
    );
    let out = run_node_script(
        &js_apply,
        &json!({
            "baseDoc": base_doc,
            "frag": DEFAULT_FRAGMENT_NAME,
            "baseHex": base_hex,
            "updateMsgHex": bytes_to_hex(&broadcast.sync_update_message),
        }),
    );
    assert_valid(&out["finalDoc"]);
    assert_eq!(
        canonical_json(&out["finalDoc"]),
        canonical_json(&server_snapshot)
    );
}

#[test]
#[cfg(feature = "markdown")]
fn concurrent_js_human_edit_and_rust_ai_incremental_block_ops_converge() {
    use kdoc_core::{BlockPatchOp, BlockPatchOpType, ValidatePermissionOptions};
    use kdoc_yrs::CollabSession;

    let base_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            {
                "type": "paragraph",
                "id": "p-1",
                "content": [{ "type": "text", "text": "Human base" }]
            },
            {
                "type": "paragraph",
                "id": "p-2",
                "content": [{ "type": "text", "text": "AI base 🚀" }]
            }
        ]
    });
    assert_valid(&base_doc);

    let session = CollabSession::from_kdoc_default(&base_doc, Some(910)).expect("seed session");
    let base_hex = bytes_to_hex(&session.encode_state_v1());

    // Rust AI patches p-2 in place and appends a markdown block after p-2.
    let broadcast = session
        .apply_block_ops(&[
            BlockPatchOp {
                op: BlockPatchOpType::Replace,
                target_block_id: "p-2".to_string(),
                after_block_id: String::new(),
                markdown: String::new(),
                blocks: vec![json!({
                    "type": "paragraph",
                    "id": "p-2",
                    "content": [{ "type": "text", "text": "AI updated 🚀" }]
                })],
            },
            BlockPatchOp {
                op: BlockPatchOpType::InsertAfter,
                target_block_id: "p-2".to_string(),
                after_block_id: String::new(),
                markdown: "Inserted by **AI**.".to_string(),
                blocks: Vec::new(),
            },
        ])
        .expect("apply incremental block ops");
    assert!(
        broadcast.diff_v1.len() < 200,
        "expected compact incremental diff, got {} bytes",
        broadcast.diff_v1.len()
    );

    // JS concurrently edits p-1 before receiving AI's update, then merges AI's update.
    let js_script = format!(
        r#"{NODE_PREAMBLE}
import {{ createRequire }} from "node:module";
import * as syncProtocol from "y-protocols/sync";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/sync"));
const encoding = ypReq("lib0/encoding");
const decoding = ypReq("lib0/decoding");
const instance = mountKdocEditorCore(container, {{ value: payload.baseDoc, valueFormat: "kdoc" }});
const ydoc = new Y.Doc();
ydoc.clientID = 411;
Y.applyUpdate(ydoc, Buffer.from(payload.baseHex, "hex"));
const sv = Y.encodeStateVector(ydoc);
ydoc.transact(() => {{
  const frag = ydoc.getXmlFragment(payload.frag);
  const p1 = frag.get(0);
  const xt = p1.get(0);
  xt.insert(xt.length, " +human");
}});
const humanEnc = encoding.createEncoder();
encoding.writeVarUint(humanEnc, 0);
syncProtocol.writeUpdate(humanEnc, Y.encodeStateAsUpdate(ydoc, sv));

const dec = decoding.createDecoder(Buffer.from(payload.aiMsgHex, "hex"));
if (decoding.readVarUint(dec) !== 0) throw new Error("expected MSG_SYNC=0");
const replyEnc = encoding.createEncoder();
syncProtocol.readSyncMessage(dec, replyEnc, ydoc, "ai-agent");
const jsFinal = decodeFragment(ydoc, payload.frag, instance.editor.schema);
instance.destroy();
ydoc.destroy();
win.close();
console.log(JSON.stringify({{
  humanMsgHex: Buffer.from(encoding.toUint8Array(humanEnc)).toString("hex"),
  jsFinal,
}}));
"#
    );
    let out = run_node_script(
        &js_script,
        &json!({
            "baseDoc": base_doc,
            "frag": DEFAULT_FRAGMENT_NAME,
            "baseHex": base_hex,
            "aiMsgHex": bytes_to_hex(&broadcast.sync_update_message),
        }),
    );
    let human_msg = hex_to_bytes(out["humanMsgHex"].as_str().unwrap());
    session
        .handle_sync_message(&human_msg, None, &ValidatePermissionOptions::default())
        .expect("apply human edit");

    let rust_final = session.snapshot_kdoc().unwrap();
    let js_final = out["jsFinal"].clone();
    assert_valid(&rust_final);
    assert_valid(&js_final);
    assert_eq!(canonical_json(&rust_final), canonical_json(&js_final));
    assert_eq!(rust_final["content"][0]["content"][0]["text"], "Human base +human");
    assert_eq!(rust_final["content"][1]["content"][0]["text"], "AI updated 🚀");
    assert_eq!(rust_final["content"].as_array().unwrap().len(), 3);
}

#[test]
fn awareness_roundtrip_and_query_with_y_protocols_awareness() {
    use kdoc_core::ValidatePermissionOptions;
    use kdoc_yrs::{CollabSession, YrsError};

    let base_doc = json!({
        "schema": "kdoc",
        "version": 1,
        "type": "document",
        "content": [
            { "type": "paragraph", "id": "p-aw", "content": [{ "type": "text", "text": "Hello" }] }
        ]
    });
    let session = CollabSession::from_kdoc_default(&base_doc, Some(920)).expect("seed session");

    let js_encode = r##"
import { createRequire } from "node:module";
import * as Y from "yjs";
import * as awarenessProtocol from "y-protocols/awareness";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/awareness"));
const encoding = ypReq("lib0/encoding");

const ydoc = new Y.Doc();
ydoc.clientID = 401;
const awareness = new awarenessProtocol.Awareness(ydoc);
awareness.setLocalState({ user: { name: "Alice", color: "#2563eb" } });
const awEnc = encoding.createEncoder();
encoding.writeVarUint(awEnc, 1);
encoding.writeVarUint8Array(awEnc, awarenessProtocol.encodeAwarenessUpdate(awareness, [401]));

const qEnc = encoding.createEncoder();
encoding.writeVarUint(qEnc, 3);

awareness.destroy();
ydoc.destroy();
console.log(JSON.stringify({
  awHex: Buffer.from(encoding.toUint8Array(awEnc)).toString("hex"),
  queryHex: Buffer.from(encoding.toUint8Array(qEnc)).toString("hex"),
}));
"##;
    let encoded = run_node_script(js_encode, &json!({}));
    let aw_bytes = hex_to_bytes(encoded["awHex"].as_str().unwrap());
    let query_bytes = hex_to_bytes(encoded["queryHex"].as_str().unwrap());

    // Spoofed clientID rejected.
    let err = session
        .handle_sync_message_for_client(
            &aw_bytes,
            Some(999),
            None,
            &ValidatePermissionOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(err, YrsError::Encoding(_)));

    // Valid clientID accepted and returned framed.
    let aw_out = session
        .handle_sync_message_for_client(
            &aw_bytes,
            Some(401),
            None,
            &ValidatePermissionOptions::default(),
        )
        .expect("accept alice awareness");
    assert!(aw_out.awareness_update.is_some());

    // AwarenessQuery returns Alice's awareness state.
    let q_out = session
        .handle_sync_message(&query_bytes, None, &ValidatePermissionOptions::default())
        .expect("handle awareness query");
    let query_reply = q_out.reply_message.expect("expected awareness query reply");

    // Disconnecting Alice produces a framed removal update.
    let removal_reply = session
        .remove_awareness_clients(&[401])
        .expect("expected alice removal frame");

    let js_verify = r#"
import fs from "node:fs";
import { createRequire } from "node:module";
import * as Y from "yjs";
import * as awarenessProtocol from "y-protocols/awareness";
const req = createRequire(import.meta.url);
const ypReq = createRequire(req.resolve("y-protocols/awareness"));
const decoding = ypReq("lib0/decoding");
const payload = JSON.parse(fs.readFileSync(0, "utf8"));

const ydoc = new Y.Doc();
ydoc.clientID = 402;
const awareness = new awarenessProtocol.Awareness(ydoc);

const dec1 = decoding.createDecoder(Buffer.from(payload.queryReplyHex, "hex"));
if (decoding.readVarUint(dec1) !== 1) throw new Error("expected MSG_AWARENESS=1 on query reply");
awarenessProtocol.applyAwarenessUpdate(awareness, decoding.readVarUint8Array(dec1), "server");
const alice = awareness.getStates().get(401);
if (!alice || alice.user?.name !== "Alice") {
  throw new Error("expected Alice in awareness states, got " + JSON.stringify(alice));
}

const dec2 = decoding.createDecoder(Buffer.from(payload.removalHex, "hex"));
if (decoding.readVarUint(dec2) !== 1) throw new Error("expected MSG_AWARENESS=1 on removal");
awarenessProtocol.applyAwarenessUpdate(awareness, decoding.readVarUint8Array(dec2), "server");
const afterRemoval = awareness.getStates().has(401);

awareness.destroy();
ydoc.destroy();
console.log(JSON.stringify({ aliceName: alice.user.name, afterRemoval }));
"#;
    let verified = run_node_script(
        js_verify,
        &json!({
            "queryReplyHex": bytes_to_hex(&query_reply),
            "removalHex": bytes_to_hex(&removal_reply),
        }),
    );
    assert_eq!(verified["aliceName"], "Alice");
    assert_eq!(verified["afterRemoval"], false);
}
