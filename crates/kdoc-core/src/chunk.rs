use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::extract::{ExtractOptions, extract_index_with_options};
use crate::json_util::{node_attr_i64, node_content};

const DEFAULT_CHUNK_MAX_TOKENS: usize = 512;

fn is_false(v: &bool) -> bool {
    !*v
}

/// Configuration for structure-aware RAG chunking.
#[derive(Default)]
pub struct ChunkOptions<'a> {
    pub document_id: String,
    pub max_tokens: usize,
    pub min_tokens: usize,
    pub overlap_blocks: usize,
    pub drawing_texts: Option<HashMap<String, String>>,
    pub token_counter: Option<&'a dyn Fn(&str) -> isize>,
}

/// One structure-aware RAG chunk with full block provenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentChunk {
    pub chunk_index: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub document_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section_id: String,
    pub heading_path: Vec<String>,
    pub top_level_block_id: String,
    pub top_level_block_ids: Vec<String>,
    pub block_ids: Vec<String>,
    pub block_types: Vec<String>,
    pub text: String,
    pub token_count: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub oversized: bool,
}

/// Estimates token count identically to Go `EstimateTokens`:
/// whitespace flushes non-CJK runs, CJK/fullwidth code points count as 1 token
/// each, and each remaining contiguous run of length L contributes `(L + 3) / 4`.
pub fn estimate_tokens(text: &str) -> usize {
    let mut tokens = 0usize;
    let mut run_len = 0usize;
    for ch in text.chars() {
        if is_chunk_whitespace(ch) {
            if run_len > 0 {
                tokens += run_len.div_ceil(4);
                run_len = 0;
            }
            continue;
        }
        if is_cjk_char(ch) {
            if run_len > 0 {
                tokens += run_len.div_ceil(4);
                run_len = 0;
            }
            tokens += 1;
            continue;
        }
        run_len += 1;
    }
    if run_len > 0 {
        tokens += run_len.div_ceil(4);
    }
    tokens
}

fn is_chunk_whitespace(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c' | '\u{00a0}' | '\u{3000}'
    )
}

fn is_cjk_char(ch: char) -> bool {
    let c = ch as u32;
    (0x3000..=0x30FF).contains(&c)
        || (0x3400..=0x4DBF).contains(&c)
        || (0x4E00..=0x9FFF).contains(&c)
        || (0xAC00..=0xD7AF).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0xFF00..=0xFFEF).contains(&c)
}

#[derive(Clone)]
struct AtomicChunkUnit {
    seq: usize,
    is_heading: bool,
    heading_level: i64,
    heading_text: String,
    top_level_block_id: String,
    block_ids: Vec<String>,
    block_types: Vec<String>,
    text: String,
    tokens: usize,
}

struct HeadingFrame {
    level: i64,
    text: String,
}

#[derive(Clone)]
struct PendingChunk {
    section_id: String,
    heading_path: Vec<String>,
    units: Vec<AtomicChunkUnit>,
    tokens: usize,
}

struct ChunkState<'a> {
    idx_blocks: &'a [crate::extract::ExtractedBlock],
    max_tokens: usize,
    overlap_blocks: usize,
    token_counter: Option<&'a dyn Fn(&str) -> isize>,
    cursor: usize,
    unit_seq: usize,
    emitted: Vec<PendingChunk>,
    buf: Vec<AtomicChunkUnit>,
    buf_tokens: usize,
    buf_section_id: String,
    buf_heading_path: Vec<String>,
    heading_stack: Vec<HeadingFrame>,
    prev_emitted_idx: Option<usize>,
}

impl<'a> ChunkState<'a> {
    fn count_tokens(&self, s: &str) -> usize {
        if let Some(counter) = self.token_counter {
            let n = counter(s);
            if n < 0 { 0 } else { n as usize }
        } else {
            estimate_tokens(s)
        }
    }

    fn flush(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        self.emitted.push(PendingChunk {
            section_id: std::mem::take(&mut self.buf_section_id),
            heading_path: std::mem::take(&mut self.buf_heading_path),
            units: std::mem::take(&mut self.buf),
            tokens: self.buf_tokens,
        });
        self.prev_emitted_idx = Some(self.emitted.len() - 1);
        self.buf_tokens = 0;
    }

    fn process_unit(&mut self, node: &Map<String, Value>, section_id: &str) {
        let mut unit_ids = HashSet::new();
        collect_subtree_ids(node, &mut unit_ids);
        let start = self.cursor;
        while self.cursor < self.idx_blocks.len()
            && unit_ids.contains(&self.idx_blocks[self.cursor].block_id)
        {
            self.cursor += 1;
        }
        let entries = &self.idx_blocks[start..self.cursor];
        if entries.is_empty() {
            return;
        }
        let mut texts = Vec::with_capacity(entries.len());
        let mut block_ids = Vec::new();
        let mut block_types = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut seen_types = HashSet::new();
        for e in entries {
            texts.push(e.text.as_str());
            if !e.block_id.is_empty() && seen_ids.insert(e.block_id.as_str()) {
                block_ids.push(e.block_id.clone());
            }
            if !e.block_type.is_empty() && seen_types.insert(e.block_type.as_str()) {
                block_types.push(e.block_type.clone());
            }
        }
        let joined = texts.join("\n");
        let node_type = node.get("type").and_then(Value::as_str).unwrap_or("");
        let is_heading = node_type == "heading";
        let heading_level = if is_heading {
            let lvl = node_attr_i64(node, "level");
            if lvl <= 0 { 1 } else { lvl }
        } else {
            0
        };
        self.unit_seq += 1;
        let tokens = self.count_tokens(&joined);
        let unit = AtomicChunkUnit {
            seq: self.unit_seq,
            is_heading,
            heading_level,
            heading_text: joined.clone(),
            top_level_block_id: entries[0].top_level_block_id.clone(),
            block_ids,
            block_types,
            tokens,
            text: joined,
        };

        if unit.is_heading {
            while self
                .heading_stack
                .last()
                .is_some_and(|f| f.level >= unit.heading_level)
            {
                self.heading_stack.pop();
            }
            self.heading_stack.push(HeadingFrame {
                level: unit.heading_level,
                text: unit.heading_text.clone(),
            });
            let hp: Vec<String> = self.heading_stack.iter().map(|f| f.text.clone()).collect();
            let has_non_heading = self.buf.iter().any(|u| !u.is_heading);
            if !self.buf.is_empty()
                && (has_non_heading || self.buf_tokens + unit.tokens > self.max_tokens)
            {
                self.flush();
            }
            if self.buf.is_empty() {
                self.buf_section_id = section_id.to_string();
            }
            self.buf_heading_path = hp;
            self.buf_tokens += unit.tokens;
            self.buf.push(unit);
            return;
        }

        let hp: Vec<String> = self.heading_stack.iter().map(|f| f.text.clone()).collect();
        if !self.buf.is_empty() && self.buf_tokens + unit.tokens > self.max_tokens {
            self.flush();
            if self.overlap_blocks > 0 && unit.tokens <= self.max_tokens {
                if let Some(prev_idx) = self.prev_emitted_idx {
                    let prev = &self.emitted[prev_idx];
                    if prev.section_id == section_id && prev.heading_path == hp {
                        let max_carry = self.overlap_blocks.min(prev.units.len().saturating_sub(1));
                        let mut carry_rev: Vec<AtomicChunkUnit> = Vec::new();
                        let mut carry_tokens = 0usize;
                        for cand in prev.units.iter().rev() {
                            if carry_rev.len() >= max_carry || cand.is_heading {
                                break;
                            }
                            if carry_tokens + cand.tokens + unit.tokens > self.max_tokens {
                                break;
                            }
                            carry_tokens += cand.tokens;
                            carry_rev.push(cand.clone());
                        }
                        if !carry_rev.is_empty() {
                            for carried in carry_rev.into_iter().rev() {
                                self.buf.push(carried);
                            }
                            self.buf_tokens = carry_tokens;
                            self.buf_section_id = section_id.to_string();
                            self.buf_heading_path = hp.clone();
                        }
                    }
                }
            }
        }
        if self.buf.is_empty() {
            self.buf_section_id = section_id.to_string();
            self.buf_heading_path = hp;
        }
        self.buf_tokens += unit.tokens;
        self.buf.push(unit);
    }
}

/// Splits `doc` into structure-aware RAG chunks aligned with `extract_index_with_options`.
/// Mirrors `kdoc/chunk.go` identically.
pub fn chunk_document(doc: &Value, opts: &ChunkOptions<'_>) -> Vec<DocumentChunk> {
    let Some(doc_obj) = doc.as_object() else {
        return Vec::new();
    };
    let max_tokens = if opts.max_tokens == 0 {
        DEFAULT_CHUNK_MAX_TOKENS
    } else {
        opts.max_tokens
    };
    let min_tokens = opts.min_tokens;

    let idx = extract_index_with_options(
        doc,
        &ExtractOptions {
            drawing_texts: opts.drawing_texts.clone(),
        },
    );
    if idx.blocks.is_empty() {
        return Vec::new();
    }

    let mut state = ChunkState {
        idx_blocks: &idx.blocks,
        max_tokens,
        overlap_blocks: opts.overlap_blocks,
        token_counter: opts.token_counter,
        cursor: 0,
        unit_seq: 0,
        emitted: Vec::new(),
        buf: Vec::new(),
        buf_tokens: 0,
        buf_section_id: String::new(),
        buf_heading_path: Vec::new(),
        heading_stack: Vec::new(),
        prev_emitted_idx: None,
    };

    for raw in node_content(doc_obj) {
        let Some(node) = raw.as_object() else {
            continue;
        };
        if node.get("type").and_then(Value::as_str) == Some("section") {
            state.flush();
            state.prev_emitted_idx = None;
            state.heading_stack.clear();
            let section_id = node.get("id").and_then(Value::as_str).unwrap_or("");
            for child_raw in node_content(node) {
                if let Some(child) = child_raw.as_object() {
                    state.process_unit(child, section_id);
                }
            }
            state.flush();
            state.prev_emitted_idx = None;
            state.heading_stack.clear();
            continue;
        }
        state.process_unit(node, "");
    }
    state.flush();
    let mut emitted = state.emitted;

    if min_tokens > 0 && emitted.len() >= 2 {
        let last_idx = emitted.len() - 1;
        let prev_idx = emitted.len() - 2;
        let can_merge = emitted[last_idx].section_id == emitted[prev_idx].section_id
            && emitted[last_idx].heading_path == emitted[prev_idx].heading_path
            && emitted[last_idx].tokens < min_tokens;
        if can_merge {
            let seen_seq: HashSet<usize> = emitted[prev_idx].units.iter().map(|u| u.seq).collect();
            let mut extra = Vec::new();
            let mut extra_tokens = 0usize;
            for u in &emitted[last_idx].units {
                if !seen_seq.contains(&u.seq) {
                    extra_tokens += u.tokens;
                    extra.push(u.clone());
                }
            }
            if emitted[prev_idx].tokens + extra_tokens <= max_tokens {
                emitted[prev_idx].units.extend(extra);
                emitted[prev_idx].tokens += extra_tokens;
                emitted.pop();
            }
        }
    }

    let mut out = Vec::with_capacity(emitted.len());
    for (i, pc) in emitted.into_iter().enumerate() {
        let mut texts = Vec::with_capacity(pc.units.len());
        let mut top_ids = Vec::new();
        let mut block_ids = Vec::new();
        let mut block_types = Vec::new();
        let mut seen_top = HashSet::new();
        let mut seen_id = HashSet::new();
        let mut seen_type = HashSet::new();
        for u in &pc.units {
            texts.push(u.text.as_str());
            if !u.top_level_block_id.is_empty() && seen_top.insert(u.top_level_block_id.as_str()) {
                top_ids.push(u.top_level_block_id.clone());
            }
            for bid in &u.block_ids {
                if seen_id.insert(bid.as_str()) {
                    block_ids.push(bid.clone());
                }
            }
            for bt in &u.block_types {
                if seen_type.insert(bt.as_str()) {
                    block_types.push(bt.clone());
                }
            }
        }
        let top_level_block_id = top_ids.first().cloned().unwrap_or_default();
        out.push(DocumentChunk {
            chunk_index: i,
            document_id: opts.document_id.clone(),
            section_id: pc.section_id,
            heading_path: pc.heading_path,
            top_level_block_id,
            top_level_block_ids: top_ids,
            block_ids,
            block_types,
            text: texts.join("\n\n"),
            token_count: pc.tokens,
            oversized: pc.tokens > max_tokens,
        });
    }
    out
}

fn collect_subtree_ids(node: &Map<String, Value>, dst: &mut HashSet<String>) {
    if let Some(id) = node.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            dst.insert(id.to_string());
        }
    }
    for raw in node_content(node) {
        if let Some(child) = raw.as_object() {
            collect_subtree_ids(child, dst);
        }
    }
}
