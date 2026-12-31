use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::json_util::{node_attr_i64, node_attr_str, node_content};

fn is_zero_i64(n: &i64) -> bool {
    *n == 0
}

/// Extracted searchable text for one block plus its owning top-level block ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedBlock {
    pub block_id: String,
    pub top_level_block_id: String,
    pub block_type: String,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub heading_level: i64,
    pub text: String,
}

/// One heading item for outlines and navigation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadingItem {
    pub block_id: String,
    pub level: i64,
    pub text: String,
}

/// One contiguous `documentLink` reference extracted from a KDoc body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentLinkRef {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub occurrence_id: String,
    pub source_block_id: String,
    pub document_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub block_id: String,
}

/// One immutable drawing revision referenced by a `drawingBlock` node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawingRef {
    pub drawing_id: String,
    pub version: i64,
}

/// Optional external overlays supplied to [`extract_index_with_options`].
#[derive(Debug, Clone, Default)]
pub struct ExtractOptions {
    /// Maps `"<drawingId>:<version>"` to preloaded searchable drawing text.
    pub drawing_texts: Option<HashMap<String, String>>,
}

/// All search, outline, link, asset, and drawing signals gathered in a single pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedIndex {
    pub plain_text: String,
    pub blocks: Vec<ExtractedBlock>,
    pub headings: Vec<HeadingItem>,
    pub doc_links: Vec<DocumentLinkRef>,
    pub asset_ids: Vec<String>,
    pub drawing_refs: Vec<DrawingRef>,
}

/// Single-pass extraction over a KDoc document using default options.
pub fn extract_index(doc: &Value) -> ExtractedIndex {
    extract_index_with_options(doc, &ExtractOptions::default())
}

/// Single-pass extraction over a KDoc document with optional drawing text overlays.
/// Mirrors `kdoc/extract.go` identically.
pub fn extract_index_with_options(doc: &Value, opts: &ExtractOptions) -> ExtractedIndex {
    let mut idx = ExtractedIndex {
        plain_text: String::new(),
        blocks: Vec::new(),
        headings: Vec::new(),
        doc_links: Vec::new(),
        asset_ids: Vec::new(),
        drawing_refs: Vec::new(),
    };
    let Some(doc_obj) = doc.as_object() else {
        return idx;
    };
    let mut walker = IndexWalker {
        opts,
        plain: String::new(),
        seen_assets: HashSet::new(),
        seen_drawings: HashSet::new(),
        seen_occ_ids: HashSet::new(),
        out: &mut idx,
    };
    walker.blocks(node_content(doc_obj), "");
    walker.out.plain_text = walker.plain.trim_end_matches('\n').to_string();
    idx
}

struct IndexWalker<'a> {
    opts: &'a ExtractOptions,
    plain: String,
    seen_assets: HashSet<String>,
    seen_drawings: HashSet<String>,
    seen_occ_ids: HashSet<String>,
    out: &'a mut ExtractedIndex,
}

impl<'a> IndexWalker<'a> {
    fn blocks(&mut self, nodes: &[Value], top_level_block_id: &str) {
        for raw in nodes {
            let Some(block) = raw.as_object() else {
                continue;
            };
            let block_id = block.get("id").and_then(Value::as_str).unwrap_or("");
            let top_id = if top_level_block_id.is_empty() {
                block_id
            } else {
                top_level_block_id
            };
            let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
            match block_type {
                "heading" => {
                    let text = self.inlines(node_content(block), block_id);
                    let level = node_attr_i64(block, "level");
                    self.out.headings.push(HeadingItem {
                        block_id: block_id.to_string(),
                        level,
                        text: text.clone(),
                    });
                    self.record_text_block(block_id, top_id, block_type, level, &text);
                    self.plain.push_str(&text);
                    self.plain.push('\n');
                }
                "paragraph" => {
                    let text = self.inlines(node_content(block), block_id);
                    self.record_text_block(block_id, top_id, block_type, 0, &text);
                    self.plain.push_str(&text);
                    self.plain.push('\n');
                }
                "codeBlock" => {
                    let mut parts = Vec::new();
                    for child in node_content(block) {
                        let Some(code) = child.as_object() else {
                            continue;
                        };
                        if let Some(text) = code.get("text").and_then(Value::as_str) {
                            parts.push(text);
                            self.plain.push_str(text);
                            self.plain.push('\n');
                        }
                    }
                    if !parts.is_empty() {
                        let joined = parts.join("\n");
                        self.record_text_block(block_id, top_id, block_type, 0, &joined);
                    }
                }
                "mathBlock" => {
                    let latex = node_attr_str(block, "latex");
                    if !latex.is_empty() {
                        self.plain.push_str(latex);
                        self.plain.push('\n');
                        self.record_text_block(block_id, top_id, block_type, 0, latex);
                    }
                }
                "mermaidBlock" => {
                    let code = node_attr_str(block, "code");
                    if !code.is_empty() {
                        self.plain.push_str(code);
                        self.plain.push('\n');
                        self.record_text_block(block_id, top_id, block_type, 0, code);
                    }
                }
                "image" => {
                    self.record_asset(node_attr_str(block, "assetId"));
                    let alt = node_attr_str(block, "altText");
                    if !alt.is_empty() {
                        self.plain.push_str(alt);
                        self.plain.push('\n');
                        self.record_text_block(block_id, top_id, block_type, 0, alt);
                    }
                }
                "attachment" => {
                    self.record_asset(node_attr_str(block, "assetId"));
                }
                "drawingBlock" => {
                    let drawing_id = node_attr_str(block, "drawingId");
                    let version = node_attr_i64(block, "version");
                    if !drawing_id.is_empty() && version >= 1 {
                        let key = format!("{drawing_id}:{version}");
                        if self.seen_drawings.insert(key) {
                            self.out.drawing_refs.push(DrawingRef {
                                drawing_id: drawing_id.to_string(),
                                version,
                            });
                        }
                    }
                    let mut parts: Vec<&str> = Vec::new();
                    let title = node_attr_str(block, "title").trim();
                    if !title.is_empty() {
                        self.plain.push_str(title);
                        self.plain.push('\n');
                        parts.push(title);
                    }
                    let overlay_text = if let Some(map) = self.opts.drawing_texts.as_ref() {
                        if !drawing_id.is_empty() && version >= 1 {
                            let key = format!("{drawing_id}:{version}");
                            map.get(&key).map(|s| s.trim()).filter(|s| !s.is_empty())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(extracted) = overlay_text {
                        self.plain.push_str(extracted);
                        self.plain.push('\n');
                        parts.push(extracted);
                    }
                    if !parts.is_empty() {
                        self.out.blocks.push(ExtractedBlock {
                            block_id: block_id.to_string(),
                            top_level_block_id: top_id.to_string(),
                            block_type: block_type.to_string(),
                            heading_level: 0,
                            text: parts.join("\n"),
                        });
                    }
                }
                "tab" => {
                    let label = node_attr_str(block, "label");
                    if !label.is_empty() {
                        self.plain.push_str(label);
                        self.plain.push('\n');
                        self.record_text_block(block_id, top_id, block_type, 0, label);
                    }
                    self.blocks(node_content(block), top_id);
                }
                "details" => {
                    let summary = node_attr_str(block, "summary");
                    if !summary.is_empty() {
                        self.plain.push_str(summary);
                        self.plain.push('\n');
                        self.record_text_block(block_id, top_id, block_type, 0, summary);
                    }
                    self.blocks(node_content(block), top_id);
                }
                "divider" | "snippetRef" | "documentRef" | "documentInclude" | "apiRef"
                | "embed" => {}
                _ => {
                    self.blocks(node_content(block), top_id);
                }
            }
        }
    }

    fn record_text_block(
        &mut self,
        block_id: &str,
        top_level_block_id: &str,
        block_type: &str,
        heading_level: i64,
        text: &str,
    ) {
        if text.trim().is_empty() {
            return;
        }
        self.out.blocks.push(ExtractedBlock {
            block_id: block_id.to_string(),
            top_level_block_id: top_level_block_id.to_string(),
            block_type: block_type.to_string(),
            heading_level,
            text: text.to_string(),
        });
    }

    fn inlines(&mut self, nodes: &[Value], source_block_id: &str) -> String {
        let mut buf = String::new();
        let mut previous_occ_id = String::new();
        for raw in nodes {
            let Some(inline) = raw.as_object() else {
                continue;
            };
            let mut occ_id = String::new();
            if let Some(marks) = inline.get("marks").and_then(Value::as_array) {
                for raw_mark in marks {
                    let Some(mark) = raw_mark.as_object() else {
                        continue;
                    };
                    if mark.get("type").and_then(Value::as_str) != Some("documentLink") {
                        continue;
                    }
                    let attrs = mark.get("attrs").and_then(Value::as_object);
                    let id = attrs_str(attrs, "occurrenceId");
                    let doc_id = attrs_str(attrs, "documentId");
                    let target_block_id = attrs_str(attrs, "blockId");
                    occ_id = id.to_string();
                    if doc_id.is_empty() {
                        break;
                    }
                    if !id.is_empty() {
                        if previous_occ_id != id && self.seen_occ_ids.insert(id.to_string()) {
                            self.out.doc_links.push(DocumentLinkRef {
                                occurrence_id: id.to_string(),
                                source_block_id: source_block_id.to_string(),
                                document_id: doc_id.to_string(),
                                block_id: target_block_id.to_string(),
                            });
                        }
                    } else {
                        self.out.doc_links.push(DocumentLinkRef {
                            occurrence_id: String::new(),
                            source_block_id: source_block_id.to_string(),
                            document_id: doc_id.to_string(),
                            block_id: target_block_id.to_string(),
                        });
                    }
                    break;
                }
            }
            previous_occ_id = occ_id;
            match inline.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = inline.get("text").and_then(Value::as_str) {
                        buf.push_str(text);
                    }
                }
                Some("hardBreak") => buf.push('\n'),
                Some("inlineMath") => {
                    let latex = node_attr_str(inline, "latex");
                    if !latex.is_empty() {
                        buf.push_str(latex);
                    }
                }
                _ => {}
            }
        }
        buf
    }

    fn record_asset(&mut self, asset_id: &str) {
        if asset_id.is_empty() {
            return;
        }
        if self.seen_assets.insert(asset_id.to_string()) {
            self.out.asset_ids.push(asset_id.to_string());
        }
    }
}

fn attrs_str<'a>(attrs: Option<&'a Map<String, Value>>, key: &str) -> &'a str {
    attrs
        .and_then(|m| m.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
}
