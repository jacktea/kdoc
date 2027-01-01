//! KDoc reference inspection, ID/ref remapping, inline snippet expansion,
//! dangling link flattening, and nesting self-healing mirroring
//! `transfer/nativepkg/remap.go`.

use std::collections::{BTreeSet, HashMap, HashSet};

use kdoc_core::{Validator, Verdict};
use kdoc_transfer::{
    BlockIdAllocator, ImportWarningCode, normalize_kdoc_arrays, normalize_kdoc_nesting,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::model::{ErrorCode, PackageError, SpaceMetadata, json_value_as_whole_i64};

const MAX_SNIPPET_EXPANSION_DEPTH: usize = 5;

/// Identifies one versioned drawing referenced by a `drawingBlock`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawingRef {
    pub drawing_id: String,
    pub version: i64,
}

/// Identifies one pinned snippet revision referenced by a `snippetRef`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetRef {
    pub snippet_id: String,
    pub revision: i64,
}

/// Deduplicated, sorted summary of all external/resource references inside a KDoc body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KDocReferences {
    pub asset_ids: Vec<String>,
    pub drawings: Vec<DrawingRef>,
    pub snippets: Vec<SnippetRef>,
    pub document_link_doc_ids: Vec<String>,
    pub document_ref_doc_ids: Vec<String>,
    pub api_definition_ids: Vec<String>,
    pub mention_user_ids: Vec<String>,
}

/// Scans a KDoc V1 JSON body for all 7 classes of resource/entity references.
pub fn inspect_references(body: &Value) -> KDocReferences {
    #[derive(Default)]
    struct RefSets {
        assets: BTreeSet<String>,
        drawings: BTreeSet<DrawingRef>,
        snippets: BTreeSet<SnippetRef>,
        doc_links: BTreeSet<String>,
        doc_refs: BTreeSet<String>,
        api_refs: BTreeSet<String>,
        mentions: BTreeSet<String>,
    }

    fn walk(node: &Value, sets: &mut RefSets) {
        match node {
            Value::Array(arr) => {
                for item in arr {
                    walk(item, sets);
                }
            }
            Value::Object(map) => {
                let node_type = map.get("type").and_then(Value::as_str).unwrap_or("");
                let attrs = map.get("attrs").and_then(Value::as_object);
                match node_type {
                    "image" | "attachment" => {
                        if let Some(id) = attrs.and_then(|a| a.get("assetId")).and_then(Value::as_str)
                            && !id.is_empty()
                        {
                            sets.assets.insert(id.to_string());
                        }
                    }
                    "drawingBlock" => {
                        if let Some(a) = attrs
                            && let Some(id) = a.get("drawingId").and_then(Value::as_str)
                            && let Some(ver) = a.get("version").and_then(json_value_as_whole_i64)
                            && !id.is_empty()
                            && ver >= 1
                        {
                            sets.drawings.insert(DrawingRef {
                                drawing_id: id.to_string(),
                                version: ver,
                            });
                        }
                    }
                    "snippetRef" => {
                        if let Some(a) = attrs
                            && let Some(id) = a.get("snippetId").and_then(Value::as_str)
                            && let Some(rev) = a.get("revision").and_then(json_value_as_whole_i64)
                            && !id.is_empty()
                            && rev >= 1
                        {
                            sets.snippets.insert(SnippetRef {
                                snippet_id: id.to_string(),
                                revision: rev,
                            });
                        }
                    }
                    "documentRef" => {
                        if let Some(id) =
                            attrs.and_then(|a| a.get("documentId")).and_then(Value::as_str)
                            && !id.is_empty()
                        {
                            sets.doc_refs.insert(id.to_string());
                        }
                    }
                    "apiRef" => {
                        if let Some(id) =
                            attrs.and_then(|a| a.get("apiDefinitionId")).and_then(Value::as_str)
                            && !id.is_empty()
                        {
                            sets.api_refs.insert(id.to_string());
                        }
                    }
                    "mention" => {
                        if let Some(id) = attrs.and_then(|a| a.get("userId")).and_then(Value::as_str)
                            && !id.is_empty()
                        {
                            sets.mentions.insert(id.to_string());
                        }
                    }
                    "text" => {
                        if let Some(marks) = map.get("marks").and_then(Value::as_array) {
                            for raw_mark in marks {
                                if let Some(m) = raw_mark.as_object()
                                    && m.get("type").and_then(Value::as_str) == Some("documentLink")
                                    && let Some(id) = m
                                        .get("attrs")
                                        .and_then(Value::as_object)
                                        .and_then(|a| a.get("documentId"))
                                        .and_then(Value::as_str)
                                    && !id.is_empty()
                                {
                                    sets.doc_links.insert(id.to_string());
                                }
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(content) = map.get("content") {
                    walk(content, sets);
                }
            }
            _ => {}
        }
    }

    let mut sets = RefSets::default();
    walk(body, &mut sets);

    KDocReferences {
        asset_ids: sets.assets.into_iter().collect(),
        drawings: sets.drawings.into_iter().collect(),
        snippets: sets.snippets.into_iter().collect(),
        document_link_doc_ids: sets.doc_links.into_iter().collect(),
        document_ref_doc_ids: sets.doc_refs.into_iter().collect(),
        api_definition_ids: sets.api_refs.into_iter().collect(),
        mention_user_ids: sets.mentions.into_iter().collect(),
    }
}

/// Controls how `remap_kdoc_body` rewrites IDs, links, and snippets.
#[derive(Debug, Clone, Default)]
pub struct RemapOptions {
    pub document_id_map: HashMap<String, String>,
    pub asset_id_map: HashMap<String, String>,
    pub drawing_map: HashMap<DrawingRef, DrawingRef>,
    pub snippet_map: HashMap<SnippetRef, SnippetRef>,
    pub expand_snippets: bool,
    pub snippet_bodies: HashMap<SnippetRef, Value>,
    pub readable_external_doc_ids: HashSet<String>,
    /// `None` disables checking; `Some` warns on unknown API definition IDs.
    pub known_api_definition_ids: Option<HashSet<String>>,
    /// `None` disables checking; `Some` warns on unknown user IDs.
    pub known_user_ids: Option<HashSet<String>>,
}

/// One non-fatal warning produced during `remap_kdoc_body`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemapWarning {
    pub code: ImportWarningCode,
    pub path: String,
    pub message: String,
}

/// Diagnostic summary returned by `remap_kdoc_body`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemapResult {
    pub warnings: Vec<RemapWarning>,
    pub unresolved_snippets: Vec<SnippetRef>,
    pub expanded_snippets: Vec<SnippetRef>,
    pub flattened_links: usize,
}

/// Remaps `space.cover_image_asset_id` when present in `asset_id_map`.
pub fn remap_space_cover_asset(space: &mut SpaceMetadata, asset_id_map: &HashMap<String, String>) {
    if asset_id_map.is_empty() {
        return;
    }
    if let Some(current) = space.cover_image_asset_id.as_deref()
        && let Some(mapped) = asset_id_map.get(current)
        && !mapped.is_empty()
    {
        space.cover_image_asset_id = Some(mapped.clone());
    }
}

struct UniqueIdGen {
    used: HashSet<String>,
    block_seq: usize,
    occ_seq: usize,
}

impl UniqueIdGen {
    fn with_used(used: HashSet<String>) -> Self {
        Self {
            used,
            block_seq: 1,
            occ_seq: 1,
        }
    }

    fn next_block_id(&mut self) -> String {
        loop {
            let candidate = format!("b_nat_{}", self.block_seq);
            self.block_seq += 1;
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }

    fn next_occurrence_id(&mut self) -> String {
        loop {
            let candidate = format!("occ_nat_{}", self.occ_seq);
            self.occ_seq += 1;
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

struct RemapState<'a> {
    opts: &'a RemapOptions,
    alloc: UniqueIdGen,
    snippet_stack: HashSet<SnippetRef>,
    seen_unresolved: HashSet<SnippetRef>,
    seen_dangling: HashSet<String>,
    expanded: bool,
    res: RemapResult,
}

impl RemapState<'_> {
    fn warn(&mut self, code: ImportWarningCode, message: String) {
        self.res.warnings.push(RemapWarning {
            code,
            path: String::new(),
            message,
        });
    }

    fn reassign_occurrence(
        &mut self,
        occ_remap: &mut HashMap<String, String>,
        occ_id: &str,
    ) -> String {
        if let Some(existing) = occ_remap.get(occ_id) {
            return existing.clone();
        }
        let next = self.alloc.next_occurrence_id();
        occ_remap.insert(occ_id.to_string(), next.clone());
        next
    }

    fn remap_block_list(
        &mut self,
        raw_blocks: Vec<Value>,
        container_type: &str,
        reassign_block_ids: bool,
        expansion_depth: usize,
        mut occ_remap: Option<&mut HashMap<String, String>>,
    ) -> Result<Vec<Value>, PackageError> {
        let mut out: Vec<Value> = Vec::with_capacity(raw_blocks.len());
        for (idx, item) in raw_blocks.into_iter().enumerate() {
            let Value::Object(mut blk) = item else {
                continue;
            };
            if reassign_block_ids && blk.contains_key("id") {
                let fresh = self.alloc.next_block_id();
                blk.insert("id".to_string(), Value::String(fresh));
            }
            let node_type = blk
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if node_type == "snippetRef" {
                let sid = blk
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("snippetId"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let rev = blk
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("revision"))
                    .and_then(json_value_as_whole_i64)
                    .unwrap_or(0);
                let sref = SnippetRef {
                    snippet_id: sid,
                    revision: rev,
                };
                if let Some(mapped) = self.opts.snippet_map.get(&sref) {
                    if let Some(Value::Object(attrs)) = blk.get_mut("attrs") {
                        attrs.insert(
                            "snippetId".to_string(),
                            Value::String(mapped.snippet_id.clone()),
                        );
                        attrs.insert("revision".to_string(), json!(mapped.revision));
                    }
                    out.push(Value::Object(blk));
                    continue;
                }
                if self.opts.expand_snippets
                    && let Some(snippet_body) = self.opts.snippet_bodies.get(&sref)
                {
                    if self.snippet_stack.contains(&sref) {
                        return Err(PackageError::new(
                            ErrorCode::ValidationFailed,
                            format!("/content/{idx}"),
                            format!(
                                "cyclic snippetRef {}@{} detected during inline expansion",
                                sref.snippet_id, sref.revision
                            ),
                        ));
                    }
                    if expansion_depth >= MAX_SNIPPET_EXPANSION_DEPTH {
                        return Err(PackageError::new(
                            ErrorCode::ValidationFailed,
                            format!("/content/{idx}"),
                            format!(
                                "snippet inline expansion depth exceeds {MAX_SNIPPET_EXPANSION_DEPTH}"
                            ),
                        ));
                    }
                    let mut cloned_snippet = snippet_body.clone();
                    normalize_kdoc_arrays(&mut cloned_snippet);
                    let snippet_blocks = cloned_snippet
                        .as_object_mut()
                        .and_then(|o| o.remove("content"))
                        .and_then(|v| match v {
                            Value::Array(a) => Some(a),
                            _ => None,
                        })
                        .unwrap_or_default();

                    self.snippet_stack.insert(sref.clone());
                    let mut local_occ_map: HashMap<String, String> = HashMap::new();
                    let expanded_res = self.remap_block_list(
                        snippet_blocks,
                        "",
                        true,
                        expansion_depth + 1,
                        Some(&mut local_occ_map),
                    );
                    self.snippet_stack.remove(&sref);
                    let expanded_blocks = expanded_res?;

                    self.expanded = true;
                    self.res.expanded_snippets.push(sref.clone());
                    self.warn(
                        ImportWarningCode::SnippetInlineExpanded,
                        format!(
                            "Expanded snippetRef {}@{} inline",
                            sref.snippet_id, sref.revision
                        ),
                    );
                    out.extend(expanded_blocks);
                    continue;
                }
                if self.seen_unresolved.insert(sref.clone()) {
                    self.res.unresolved_snippets.push(sref);
                }
                out.push(Value::Object(blk));
                continue;
            }

            match node_type.as_str() {
                "image" | "attachment" => {
                    if let Some(Value::Object(attrs)) = blk.get_mut("attrs")
                        && let Some(aid) = attrs.get("assetId").and_then(Value::as_str)
                        && let Some(mapped) = self.opts.asset_id_map.get(aid)
                        && !mapped.is_empty()
                    {
                        attrs.insert("assetId".to_string(), Value::String(mapped.clone()));
                    }
                }
                "drawingBlock" => {
                    if let Some(Value::Object(attrs)) = blk.get_mut("attrs")
                        && let Some(did) = attrs.get("drawingId").and_then(Value::as_str)
                        && let Some(ver) = attrs.get("version").and_then(json_value_as_whole_i64)
                    {
                        let dref = DrawingRef {
                            drawing_id: did.to_string(),
                            version: ver,
                        };
                        if let Some(mapped) = self.opts.drawing_map.get(&dref) {
                            attrs.insert(
                                "drawingId".to_string(),
                                Value::String(mapped.drawing_id.clone()),
                            );
                            attrs.insert("version".to_string(), json!(mapped.version));
                        }
                    }
                }
                "documentRef" => {
                    let did = blk
                        .get("attrs")
                        .and_then(Value::as_object)
                        .and_then(|a| a.get("documentId"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !did.is_empty() {
                        if let Some(mapped) = self.opts.document_id_map.get(&did)
                            && !mapped.is_empty()
                        {
                            if let Some(Value::Object(attrs)) = blk.get_mut("attrs") {
                                attrs.insert(
                                    "documentId".to_string(),
                                    Value::String(mapped.clone()),
                                );
                            }
                        } else if !self.opts.readable_external_doc_ids.contains(&did) {
                            self.warn(
                                ImportWarningCode::UnresolvedDocumentRef,
                                format!("documentRef target {did:?} is outside package scope"),
                            );
                        }
                    }
                }
                "apiRef" => {
                    if let Some(known) = &self.opts.known_api_definition_ids
                        && let Some(aid) = blk
                            .get("attrs")
                            .and_then(Value::as_object)
                            .and_then(|a| a.get("apiDefinitionId"))
                            .and_then(Value::as_str)
                        && !aid.is_empty()
                        && !known.contains(aid)
                    {
                        self.warn(
                            ImportWarningCode::UnresolvedApiRef,
                            format!("apiRef target {aid:?} does not exist in target project"),
                        );
                    }
                }
                _ => {}
            }

            if let Some(raw_content) = blk.remove("content") {
                match raw_content {
                    Value::Array(content) => {
                        let next_content = if is_inline_carrier_block(&node_type) {
                            self.remap_inlines(content, occ_remap.as_deref_mut())
                        } else {
                            self.remap_block_list(
                                content,
                                &node_type,
                                reassign_block_ids,
                                expansion_depth,
                                occ_remap.as_deref_mut(),
                            )?
                        };
                        blk.insert("content".to_string(), Value::Array(next_content));
                    }
                    other => {
                        blk.insert("content".to_string(), other);
                    }
                }
            }
            out.push(Value::Object(blk));
        }

        if out.is_empty() && requires_min_one_block(container_type) {
            out.push(json!({
                "type": "paragraph",
                "id": self.alloc.next_block_id(),
                "content": []
            }));
        }
        Ok(out)
    }

    fn remap_inlines(
        &mut self,
        inlines: Vec<Value>,
        mut occ_remap: Option<&mut HashMap<String, String>>,
    ) -> Vec<Value> {
        let mut out = Vec::with_capacity(inlines.len());
        for item in inlines {
            let Value::Object(mut node) = item else {
                out.push(item);
                continue;
            };
            let node_type = node
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if node_type == "mention"
                && let Some(known) = &self.opts.known_user_ids
                && let Some(uid) = node
                    .get("attrs")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("userId"))
                    .and_then(Value::as_str)
                && !uid.is_empty()
                && !known.contains(uid)
            {
                self.warn(
                    ImportWarningCode::UnresolvedMention,
                    format!("mention user {uid:?} does not exist in target project"),
                );
            }

            if node_type == "text"
                && let Some(raw_marks_val) = node.remove("marks")
            {
                match raw_marks_val {
                    Value::Array(raw_marks) if !raw_marks.is_empty() => {
                        let mut kept: Vec<Value> = Vec::with_capacity(raw_marks.len());
                        for mark_val in raw_marks {
                            let Value::Object(mut mark) = mark_val else {
                                kept.push(mark_val);
                                continue;
                            };
                            if mark.get("type").and_then(Value::as_str) != Some("documentLink") {
                                kept.push(Value::Object(mark));
                                continue;
                            }
                            let did = mark
                                .get("attrs")
                                .and_then(Value::as_object)
                                .and_then(|a| a.get("documentId"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let occ_id = mark
                                .get("attrs")
                                .and_then(Value::as_object)
                                .and_then(|a| a.get("occurrenceId"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();

                            if let Some(mapped) = self.opts.document_id_map.get(&did)
                                && !mapped.is_empty()
                            {
                                let next_occ = if !occ_id.is_empty() {
                                    occ_remap
                                        .as_deref_mut()
                                        .map(|m| self.reassign_occurrence(m, &occ_id))
                                } else {
                                    None
                                };
                                if let Some(Value::Object(attrs)) = mark.get_mut("attrs") {
                                    attrs.insert(
                                        "documentId".to_string(),
                                        Value::String(mapped.clone()),
                                    );
                                    if let Some(new_occ) = next_occ {
                                        attrs.insert(
                                            "occurrenceId".to_string(),
                                            Value::String(new_occ),
                                        );
                                    }
                                }
                                kept.push(Value::Object(mark));
                            } else if self.opts.readable_external_doc_ids.contains(&did) {
                                let next_occ = if !occ_id.is_empty() {
                                    occ_remap
                                        .as_deref_mut()
                                        .map(|m| self.reassign_occurrence(m, &occ_id))
                                } else {
                                    None
                                };
                                if let Some(new_occ) = next_occ
                                    && let Some(Value::Object(attrs)) = mark.get_mut("attrs")
                                {
                                    attrs.insert(
                                        "occurrenceId".to_string(),
                                        Value::String(new_occ),
                                    );
                                }
                                kept.push(Value::Object(mark));
                            } else {
                                let dedup_key =
                                    if !occ_id.is_empty() { occ_id } else { did.clone() };
                                if self.seen_dangling.insert(dedup_key) {
                                    self.res.flattened_links += 1;
                                    self.warn(
                                        ImportWarningCode::DanglingDocumentLinkFlattened,
                                        format!("Flattened dangling documentLink to {did:?}"),
                                    );
                                }
                            }
                        }
                        if !kept.is_empty() {
                            node.insert("marks".to_string(), Value::Array(kept));
                        }
                    }
                    other => {
                        node.insert("marks".to_string(), other);
                    }
                }
            }
            out.push(Value::Object(node));
        }
        out
    }
}

/// Deep-clones `body`, remaps IDs/links/snippets according to `opts`, optionally
/// heals nesting violations caused by inline snippet expansion, and validates
/// the resulting KDoc V1 document. Never mutates `body`.
pub fn remap_kdoc_body(
    body: &Value,
    opts: &RemapOptions,
) -> Result<(Value, RemapResult), PackageError> {
    if !body.is_object() {
        return Err(PackageError::new(
            ErrorCode::ValidationFailed,
            "",
            "nil kdoc body",
        ));
    }
    let mut cloned = body.clone();
    normalize_kdoc_arrays(&mut cloned);

    let existing_ids = collect_existing_ids(&cloned);
    let mut state = RemapState {
        opts,
        alloc: UniqueIdGen::with_used(existing_ids),
        snippet_stack: HashSet::new(),
        seen_unresolved: HashSet::new(),
        seen_dangling: HashSet::new(),
        expanded: false,
        res: RemapResult::default(),
    };

    let raw_blocks = cloned
        .as_object_mut()
        .and_then(|o| o.remove("content"))
        .and_then(|v| match v {
            Value::Array(a) => Some(a),
            _ => None,
        })
        .unwrap_or_default();
    let remapped_blocks = state.remap_block_list(raw_blocks, "", false, 0, None)?;
    if let Some(obj) = cloned.as_object_mut() {
        obj.insert("content".to_string(), Value::Array(remapped_blocks));
    }
    normalize_kdoc_arrays(&mut cloned);

    let validator = Validator::formal();
    let mut validation = validator.validate(&cloned);
    if validation.verdict != Verdict::Valid && state.expanded && has_nesting_issue(&validation.issues)
    {
        let mut norm_alloc = BlockIdAllocator::new();
        normalize_kdoc_nesting(&mut cloned, &mut norm_alloc);
        ensure_unique_normalized_ids(&mut cloned, &mut state.alloc);
        normalize_kdoc_arrays(&mut cloned);
        validation = validator.validate(&cloned);
    }
    if validation.verdict != Verdict::Valid || !validation.issues.is_empty() {
        let msg = if let Some(first) = validation.issues.first() {
            format!("remapped kdoc failed validation: {}", first.message)
        } else {
            "remapped kdoc failed validation".to_string()
        };
        return Err(PackageError::with_issues(
            ErrorCode::ValidationFailed,
            "",
            msg,
            validation.issues,
        ));
    }
    Ok((cloned, state.res))
}

fn is_inline_carrier_block(node_type: &str) -> bool {
    matches!(node_type, "paragraph" | "heading" | "codeBlock")
}

fn requires_min_one_block(node_type: &str) -> bool {
    matches!(
        node_type,
        "blockquote"
            | "listItem"
            | "taskItem"
            | "tableCell"
            | "tableHeader"
            | "callout"
            | "step"
            | "tab"
            | "details"
            | "column"
    )
}

fn has_nesting_issue(issues: &[kdoc_core::Issue]) -> bool {
    issues.iter().any(|iss| {
        matches!(
            iss.code.as_str(),
            "nested_table"
                | "nested_tabs"
                | "nested_columns"
                | "columns_in_table"
                | "max_nesting_depth"
        )
    })
}

fn collect_existing_ids(node: &Value) -> HashSet<String> {
    fn walk(n: &Value, used: &mut HashSet<String>) {
        match n {
            Value::Array(arr) => {
                for item in arr {
                    walk(item, used);
                }
            }
            Value::Object(map) => {
                if let Some(id) = map.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    used.insert(id.to_string());
                }
                if let Some(marks) = map.get("marks").and_then(Value::as_array) {
                    for m in marks {
                        if let Some(mo) = m.as_object()
                            && mo.get("type").and_then(Value::as_str) == Some("documentLink")
                            && let Some(occ) = mo
                                .get("attrs")
                                .and_then(Value::as_object)
                                .and_then(|a| a.get("occurrenceId"))
                                .and_then(Value::as_str)
                            && !occ.is_empty()
                        {
                            used.insert(occ.to_string());
                        }
                    }
                }
                if let Some(content) = map.get("content") {
                    walk(content, used);
                }
            }
            _ => {}
        }
    }
    let mut used = HashSet::new();
    walk(node, &mut used);
    used
}

fn ensure_unique_normalized_ids(doc: &mut Value, alloc: &mut UniqueIdGen) {
    fn walk_obj(map: &mut Map<String, Value>, seen: &mut HashSet<String>, alloc: &mut UniqueIdGen) {
        if let Some(id) = map.get("id").and_then(Value::as_str)
            && !id.is_empty()
        {
            if !seen.insert(id.to_string()) {
                let fresh = alloc.next_block_id();
                seen.insert(fresh.clone());
                map.insert("id".to_string(), Value::String(fresh));
            } else {
                alloc.used.insert(id.to_string());
            }
        }
        if let Some(Value::Array(children)) = map.get_mut("content") {
            for ch in children {
                if let Value::Object(child_map) = ch {
                    walk_obj(child_map, seen, alloc);
                }
            }
        }
    }
    if let Value::Object(root) = doc {
        let mut seen = HashSet::new();
        walk_obj(root, &mut seen, alloc);
    }
}
