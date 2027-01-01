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
