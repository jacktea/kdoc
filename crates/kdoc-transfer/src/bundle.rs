//! Export domain model, permission-safe tree collector, and static KDoc
//! reference/link resolver mirroring `transfer/bundle.go` and `transfer/resolver.go`.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::drawing::{drawing_key, drawing_zip_schema_path, drawing_zip_svg_path};
use crate::filename::{NameDeduplicator, sanitize_asset_filename, sanitize_filename};
use crate::import_model::sha256_hex;
use crate::types::{ContentMode, ExportWarning, ExportWarningCode, NodeKind, TransferError};

/// Bounds recursive `snippetRef` expansion to prevent cycles.
pub const MAX_SNIPPET_DEPTH: usize = 8;
/// Bounds recursive `documentRef` excerpt expansion.
pub const MAX_DOCUMENT_REF_DEPTH: usize = 3;

/// Storage-agnostic space tree node supplied by callers.
#[derive(Debug, Clone)]
pub struct TreeNodeInput {
    pub id: String,
    pub kind: NodeKind,
    pub title: String,
    pub slug: String,
    pub position: i64,
    pub document_id: String,
    /// `"" | "kdoc" | "file" | "board"` (empty defaults to `"kdoc"`).
    pub document_kind: String,
    /// Unreadable documents are silently dropped without emitting warnings or counts.
    pub readable: bool,
    pub has_locale: bool,
    pub has_approved_revision: bool,
    pub content: Option<DocumentContent>,
    pub children: Vec<TreeNodeInput>,
}

impl Default for TreeNodeInput {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: NodeKind::Document,
            title: String::new(),
            slug: String::new(),
            position: 0,
            document_id: String::new(),
            document_kind: String::new(),
            readable: true,
            has_locale: true,
            has_approved_revision: true,
            content: None,
            children: Vec::new(),
        }
    }
}

/// One resolved Document locale body.
#[derive(Debug, Clone)]
pub struct DocumentContent {
    pub document_id: String,
    pub locale: String,
    pub title: String,
    pub slug: String,
    pub revision: Option<i64>,
    pub body: Value,
}

/// One resolved, exact approved snippet revision.
#[derive(Debug, Clone)]
pub struct SnippetContent {
    pub snippet_id: String,
    pub revision: i64,
    pub locale: String,
    pub blocks: Vec<Value>,
}

/// An authorized, resolved target block or excerpt.
#[derive(Debug, Clone)]
pub struct DocumentRefContent {
    pub document_id: String,
    pub document_title: String,
    pub block_id: String,
    pub blocks: Vec<Value>,
}

/// Lazy stream factory for large assets (uses `std::io::Read`, zero OS IO).
pub type AssetStreamOpener = Arc<dyn Fn() -> std::io::Result<Box<dyn Read>> + Send + Sync>;

/// One deduplicated asset collected for export.
#[derive(Clone, Default)]
pub struct ExportAsset {
    pub asset_id: String,
    pub filename: String,
    pub media_type: String,
    pub byte_size: i64,
    pub data: Vec<u8>,
    pub default_alt_text: String,
    pub metadata_only: bool,
    pub zip_path: String,
    pub object_key: String,
    pub sha256: String,
    pub open_stream: Option<AssetStreamOpener>,
}

impl fmt::Debug for ExportAsset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportAsset")
            .field("asset_id", &self.asset_id)
            .field("filename", &self.filename)
            .field("media_type", &self.media_type)
            .field("byte_size", &self.byte_size)
            .field("data_len", &self.data.len())
            .field("metadata_only", &self.metadata_only)
            .field("zip_path", &self.zip_path)
            .field("has_stream", &self.open_stream.is_some())
            .finish()
    }
}

impl ExportAsset {
    /// Returns the asset bytes, reading once from `open_stream` when `data` is empty.
    pub fn load_bytes(&self) -> Result<Vec<u8>, TransferError> {
        if !self.data.is_empty() || self.open_stream.is_none() {
            return Ok(self.data.clone());
        }
        let opener = self.open_stream.as_ref().expect("checked Some");
        let mut reader = opener()?;
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        Ok(buf)
    }
}

/// One immutable drawing revision resolved for export.
#[derive(Debug, Clone, Default)]
pub struct ExportDrawing {
    pub drawing_id: String,
    pub version: i64,
    pub title: String,
    pub width_px: i32,
    pub height_px: i32,
    pub svg_data: Vec<u8>,
    pub png_data: Vec<u8>,
    pub schema_data: Vec<u8>,
    pub zip_svg_path: String,
    pub metadata_only: bool,
}

impl ExportDrawing {
    /// Paired `.drawing.json` ZIP path beside `zip_svg_path`.
    pub fn zip_schema_path(&self) -> String {
        if !self.zip_svg_path.is_empty() {
            let lower = self.zip_svg_path.to_ascii_lowercase();
            if lower.ends_with(".svg") {
                return format!(
                    "{}.drawing.json",
                    &self.zip_svg_path[..self.zip_svg_path.len() - 4]
                );
            }
            return format!("{}.drawing.json", self.zip_svg_path);
        }
        drawing_zip_schema_path(&self.drawing_id, self.version)
    }
}

/// One deduplicated pre-rendered Mermaid PNG diagram.
#[derive(Debug, Clone, Default)]
pub struct MermaidRender {
    pub code_sha256: String,
    pub media_type: String,
    pub byte_size: i64,
    pub width_px: i32,
    pub height_px: i32,
    pub data: Vec<u8>,
}

/// Optional display metadata for `apiRef` blocks.
#[derive(Debug, Clone, Default)]
pub struct ApiRefInfo {
    pub api_definition_id: String,
    pub title: String,
    pub operation_id: String,
    pub method: String,
    pub path: String,
    pub summary: String,
    pub description: String,
    pub deprecated: bool,
    pub tags: Vec<String>,
    pub server_url: String,
}

/// Normalizes line endings and surrounding whitespace for Mermaid cache keys.
pub fn canonical_mermaid_code(code: &str) -> String {
    code.replace("\r\n", "\n").replace('\r', "\n").trim().to_string()
}

/// Lowercase hex SHA-256 of canonical Mermaid source.
pub fn mermaid_code_sha256(code: &str) -> String {
    sha256_hex(canonical_mermaid_code(code).as_bytes())
}

/// Read-only, permission-enforced resolver decoupled from storage drivers.
pub trait ExportResolver {
    fn resolve_snippet(&self, _snippet_id: &str, _revision: i64) -> Option<SnippetContent> {
        None
    }
    fn resolve_document_ref(
        &self,
        _document_id: &str,
        _block_id: &str,
    ) -> Option<DocumentRefContent> {
        None
    }
    fn resolve_asset(&self, _asset_id: &str) -> Option<ExportAsset> {
        None
    }
    fn resolve_user(&self, _user_id: &str) -> Option<String> {
        None
    }
    fn resolve_api(&self, _api_definition_id: &str, _operation_id: &str) -> Option<ApiRefInfo> {
        None
    }
    fn resolve_mermaid(&self, _code_sha256: &str) -> Option<MermaidRender> {
        None
    }
    fn resolve_drawing(&self, _drawing_id: &str, _version: i64) -> Option<ExportDrawing> {
        None
    }
}

/// Empty resolver degrading all external references gracefully.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopResolver;

impl ExportResolver for NoopResolver {}

/// Pure in-memory resolver for tests, WASM, and offline CLI exports.
#[derive(Debug, Default, Clone)]
pub struct MemoryResolver {
    pub snippets: HashMap<(String, i64), SnippetContent>,
    pub document_refs: HashMap<(String, String), DocumentRefContent>,
    pub assets: HashMap<String, ExportAsset>,
    pub users: HashMap<String, String>,
    pub apis: HashMap<(String, String), ApiRefInfo>,
    pub mermaids: HashMap<String, MermaidRender>,
    pub drawings: HashMap<(String, i64), ExportDrawing>,
}

impl ExportResolver for MemoryResolver {
    fn resolve_snippet(&self, snippet_id: &str, revision: i64) -> Option<SnippetContent> {
        self.snippets
            .get(&(snippet_id.to_string(), revision))
            .cloned()
    }
    fn resolve_document_ref(
        &self,
        document_id: &str,
        block_id: &str,
    ) -> Option<DocumentRefContent> {
        self.document_refs
            .get(&(document_id.to_string(), block_id.to_string()))
            .cloned()
    }
    fn resolve_asset(&self, asset_id: &str) -> Option<ExportAsset> {
        self.assets.get(asset_id).cloned()
    }
    fn resolve_user(&self, user_id: &str) -> Option<String> {
        self.users.get(user_id).cloned()
    }
    fn resolve_api(&self, api_definition_id: &str, operation_id: &str) -> Option<ApiRefInfo> {
        self.apis
            .get(&(api_definition_id.to_string(), operation_id.to_string()))
            .cloned()
    }
    fn resolve_mermaid(&self, code_sha256: &str) -> Option<MermaidRender> {
        self.mermaids.get(code_sha256).cloned()
    }
    fn resolve_drawing(&self, drawing_id: &str, version: i64) -> Option<ExportDrawing> {
        self.drawings
            .get(&(drawing_id.to_string(), version))
            .cloned()
    }
}

/// Resolved inline node (`text`, `hardBreak`, `mention`, `inlineMath`).
#[derive(Debug, Clone, Default)]
pub struct ResolvedInline {
    pub inline_type: String,
    pub text: String,
    pub marks: Vec<ResolvedMark>,
    pub user_id: String,
    pub display_name: String,
    pub latex: String,
}

/// Resolved inline mark.
#[derive(Debug, Clone, Default)]
pub struct ResolvedMark {
    pub mark_type: String,
    pub attrs: Map<String, Value>,
}

/// KDoc block normalized for export rendering after static reference expansion.
#[derive(Debug, Clone, Default)]
pub struct ResolvedBlock {
    pub block_type: String,
    pub id: String,
    pub attrs: Map<String, Value>,
    pub content: Vec<ResolvedBlock>,
    pub inlines: Vec<ResolvedInline>,

    pub unavailable: bool,
    pub placeholder_text: String,
    pub snippet_blocks: Vec<ResolvedBlock>,
    pub document_ref_title: String,
    pub document_ref_blocks: Vec<ResolvedBlock>,
    pub api_display_title: String,
    pub api_info: Option<ApiRefInfo>,
    pub asset: Option<ExportAsset>,
    pub drawing: Option<ExportDrawing>,
    pub mermaid_render: Option<MermaidRender>,
}

/// How a KDoc `documentLink` resolves inside an `ExportBundle`.
#[derive(Debug, Clone, Default)]
pub struct LinkTarget {
    pub document_id: String,
    pub block_id: String,
    pub in_scope: bool,
    /// Index into `ExportBundle::ordered_docs` when `in_scope` is true.
    pub target_doc_index: Option<usize>,
    pub target_heading: String,
}

/// Arena-backed tree entry avoiding `Rc<RefCell<...>>` cycles.
#[derive(Debug, Clone)]
pub enum ExportTreeItem {
    Folder {
        id: String,
        title: String,
        slug: String,
        sanitized_name: String,
        dir_path: String,
        children: Vec<ExportTreeItem>,
    },
    Document {
        doc_index: usize,
        children: Vec<ExportTreeItem>,
    },
}

/// One pruned, permission-trimmed document ready for format serialization.
#[derive(Debug, Clone)]
pub struct ExportNode {
    pub id: String,
    pub kind: NodeKind,
    pub title: String,
    pub slug: String,
    pub document_id: String,
    pub locale: String,
    pub revision: Option<i64>,
    pub sanitized_name: String,
    pub dir_path: String,
    pub is_container_doc: bool,
    pub resolved_blocks: Vec<ResolvedBlock>,
    pub heading_anchors: HashMap<String, String>,
    pub link_targets: HashMap<String, LinkTarget>,
    pub referenced_assets: Vec<String>,
    pub referenced_drawings: Vec<String>,
}

impl ExportNode {
    /// Returns the relative POSIX export path for this document using `ext`
    /// (e.g. `".md"` or `".docx"`).
    pub fn file_path(&self, ext: &str) -> String {
        if self.kind != NodeKind::Document {
            return String::new();
        }
        let leaf = format!("{}{}", self.sanitized_name, ext);
        if self.is_container_doc {
            join_posix_parts(&[&self.dir_path, &self.sanitized_name, &leaf])
        } else {
            join_posix_parts(&[&self.dir_path, &leaf])
        }
    }

    /// Resolves a `documentLink` mark's `attrs` against `link_targets`.
    pub fn lookup_link_target(&self, attrs: &Map<String, Value>) -> Option<&LinkTarget> {
        let occ_id = attrs.get("occurrenceId").and_then(Value::as_str).unwrap_or("");
        let doc_id = attrs.get("documentId").and_then(Value::as_str).unwrap_or("");
        let blk_id = attrs.get("blockId").and_then(Value::as_str).unwrap_or("");
        if !occ_id.is_empty()
            && let Some(t) = self.link_targets.get(&format!("occ:{occ_id}"))
        {
            return Some(t);
        }
        self.link_targets.get(&format!("doc:{doc_id}#{blk_id}"))
    }
}

/// Complete, self-contained export payload produced by tree collection and
/// static reference resolution.
#[derive(Debug, Clone)]
pub struct ExportBundle {
    pub space_id: String,
    pub space_name: String,
    pub space_cover_image_asset_id: String,
    pub project_name: String,
    pub root_node_id: String,
    pub locale: String,
    pub content_mode: ContentMode,
    pub tree: Vec<ExportTreeItem>,
    pub ordered_docs: Vec<ExportNode>,
    pub doc_index_by_id: HashMap<String, usize>,
    pub assets: HashMap<String, ExportAsset>,
    pub asset_order: Vec<String>,
    pub drawings: HashMap<String, ExportDrawing>,
    pub drawing_order: Vec<String>,
    pub mermaid_renders: HashMap<String, MermaidRender>,
    pub mermaid_render_order: Vec<String>,
    pub warnings: Vec<ExportWarning>,
    pub document_count: usize,
    pub skipped_non_kdoc_count: usize,

    asset_dedup: NameDeduplicator,
    warn_index: HashMap<ExportWarningCode, usize>,
}

impl ExportBundle {
    pub fn new(
        space_id: impl Into<String>,
        space_name: impl Into<String>,
        project_name: impl Into<String>,
        root_node_id: impl Into<String>,
        locale: impl Into<String>,
        content_mode: ContentMode,
    ) -> Self {
        Self {
            space_id: space_id.into(),
            space_name: space_name.into(),
            space_cover_image_asset_id: String::new(),
            project_name: project_name.into(),
            root_node_id: root_node_id.into(),
            locale: locale.into(),
            content_mode,
            tree: Vec::new(),
            ordered_docs: Vec::new(),
            doc_index_by_id: HashMap::new(),
            assets: HashMap::new(),
            asset_order: Vec::new(),
            drawings: HashMap::new(),
            drawing_order: Vec::new(),
            mermaid_renders: HashMap::new(),
            mermaid_render_order: Vec::new(),
            warnings: Vec::new(),
            document_count: 0,
            skipped_non_kdoc_count: 0,
            asset_dedup: NameDeduplicator::new(),
            warn_index: HashMap::new(),
        }
    }

    /// Appends a structured warning while deduplicating `(code, document_id)`.
    pub fn add_warning(&mut self, code: ExportWarningCode, message: &str, document_id: &str) {
        if let Some(&idx) = self.warn_index.get(&code) {
            if !document_id.is_empty() {
                let ids = &mut self.warnings[idx].document_ids;
                if !ids.iter().any(|existing| existing == document_id) {
                    ids.push(document_id.to_string());
                }
            }
            return;
        }
        let document_ids = if document_id.is_empty() {
            Vec::new()
        } else {
            vec![document_id.to_string()]
        };
        let idx = self.warnings.len();
        self.warn_index.insert(code, idx);
        self.warnings.push(ExportWarning {
            code,
            message: message.to_string(),
            document_ids,
        });
    }

    /// Deduplicated, sorted list of warning codes.
    pub fn warning_codes(&self) -> Vec<ExportWarningCode> {
        let mut codes: Vec<ExportWarningCode> = self.warnings.iter().map(|w| w.code).collect();
        codes.sort();
        codes.dedup();
        codes
    }

    pub fn document_by_id(&self, doc_id: &str) -> Option<&ExportNode> {
        self.doc_index_by_id
            .get(doc_id)
            .and_then(|&idx| self.ordered_docs.get(idx))
    }
}

/// Whole-Space or subtree export input.
#[derive(Debug, Clone, Default)]
pub struct SpaceBundleInput {
    pub space_id: String,
    pub space_name: String,
    pub space_cover_image_asset_id: String,
    pub project_name: String,
    pub root_node_id: String,
    pub locale: String,
    pub content_mode: ContentMode,
    pub roots: Vec<TreeNodeInput>,
}

/// Validates and resolves a single document into a one-document `ExportBundle`.
pub fn build_single_document_bundle(
    doc: &DocumentContent,
    resolver: &dyn ExportResolver,
) -> Result<ExportBundle, TransferError> {
    if !has_exportable_body(&doc.body) {
        return Err(TransferError::EmptyScope);
    }
    let mut bundle = ExportBundle::new("", "", "", "", &doc.locale, ContentMode::LatestDraft);
    let (name, altered) = sanitize_filename(&doc.title, &doc.slug);
    if altered {
        bundle.add_warning(
            ExportWarningCode::FilenameNormalized,
            &format!("normalized export filename to {name:?}"),
            &doc.document_id,
        );
    }
    let node = ExportNode {
        id: doc.document_id.clone(),
        kind: NodeKind::Document,
        title: doc.title.clone(),
        slug: doc.slug.clone(),
        document_id: doc.document_id.clone(),
        locale: doc.locale.clone(),
        revision: doc.revision,
        sanitized_name: name,
        dir_path: String::new(),
        is_container_doc: false,
        resolved_blocks: Vec::new(),
        heading_anchors: HashMap::new(),
        link_targets: HashMap::new(),
        referenced_assets: Vec::new(),
        referenced_drawings: Vec::new(),
    };
    bundle.doc_index_by_id.insert(doc.document_id.clone(), 0);
    bundle.ordered_docs.push(node);
    bundle.tree.push(ExportTreeItem::Document {
        doc_index: 0,
        children: Vec::new(),
    });
    bundle.document_count = 1;

    resolve_document_node(&mut bundle, 0, &doc.body, resolver)?;
    if bundle.ordered_docs[0].resolved_blocks.is_empty() {
        return Err(TransferError::EmptyScope);
    }
    Ok(bundle)
}

/// Traverses a Space tree, trims unreadable documents with zero leakage (lifting
/// readable descendants), filters by locale/revision, prunes empty folders,
/// assigns deterministic paths, and statically resolves references.
pub fn build_space_bundle(
    input: &SpaceBundleInput,
    resolver: &dyn ExportResolver,
) -> Result<ExportBundle, TransferError> {
    let mut bundle = ExportBundle::new(
        &input.space_id,
        &input.space_name,
        &input.project_name,
        &input.root_node_id,
        &input.locale,
        input.content_mode,
    );
    bundle.space_cover_image_asset_id = input.space_cover_image_asset_id.trim().to_string();

    struct CollectedItem<'a> {
        kind: NodeKind,
        id: String,
        title: String,
        slug: String,
        document_id: String,
        locale: String,
        revision: Option<i64>,
        raw_body: Option<&'a Value>,
        children: Vec<CollectedItem<'a>>,
    }

    fn collect_list<'a>(
        inputs: &'a [TreeNodeInput],
        bundle: &mut ExportBundle,
        target_locale: &str,
        mode: ContentMode,
    ) -> Vec<CollectedItem<'a>> {
        let mut sorted: Vec<&'a TreeNodeInput> = inputs.iter().collect();
        sorted.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        let mut out = Vec::new();
        for inp in sorted {
            if inp.kind == NodeKind::Folder {
                let child_items = collect_list(&inp.children, bundle, target_locale, mode);
                if child_items.is_empty() {
                    continue;
                }
                let title = if inp.title.is_empty() {
                    inp.slug.clone()
                } else {
                    inp.title.clone()
                };
                out.push(CollectedItem {
                    kind: NodeKind::Folder,
                    id: inp.id.clone(),
                    title,
                    slug: inp.slug.clone(),
                    document_id: String::new(),
                    locale: String::new(),
                    revision: None,
                    raw_body: None,
                    children: child_items,
                });
                continue;
            }

            let child_items = collect_list(&inp.children, bundle, target_locale, mode);
            if !inp.readable {
                // Zero-leak: unreadable documents emit no warning/count, readable descendants lift.
                out.extend(child_items);
                continue;
            }

            let doc_id = if inp.document_id.is_empty() {
                inp.id.as_str()
            } else {
                inp.document_id.as_str()
            };

            if !inp.document_kind.is_empty() && inp.document_kind != "kdoc" {
                bundle.skipped_non_kdoc_count += 1;
                bundle.add_warning(
                    ExportWarningCode::NonKdocSkipped,
                    &format!(
                        "skipped {} document (not supported for this export format)",
                        inp.document_kind
                    ),
                    doc_id,
                );
                out.extend(child_items);
                continue;
            }

            if let Some(reason) = check_document_availability(inp, mode) {
                match reason {
                    ExportWarningCode::MissingLocale => bundle.add_warning(
                        ExportWarningCode::MissingLocale,
                        &format!("skipped document missing locale {target_locale:?}"),
                        doc_id,
                    ),
                    ExportWarningCode::NoApprovedRevision => bundle.add_warning(
                        ExportWarningCode::NoApprovedRevision,
                        &format!(
                            "skipped document without approved revision in locale {target_locale:?}"
                        ),
                        doc_id,
                    ),
                    _ => {}
                }
                out.extend(child_items);
                continue;
            }

            let content = inp.content.as_ref().expect("checked available");
            let title = if content.title.is_empty() {
                inp.title.clone()
            } else {
                content.title.clone()
            };
            let slug = if content.slug.is_empty() {
                inp.slug.clone()
            } else {
                content.slug.clone()
            };
            out.push(CollectedItem {
                kind: NodeKind::Document,
                id: inp.id.clone(),
                title,
                slug,
                document_id: doc_id.to_string(),
                locale: content.locale.clone(),
                revision: content.revision,
                raw_body: Some(&content.body),
                children: child_items,
            });
        }
        out
    }

    let collected = collect_list(&input.roots, &mut bundle, &input.locale, input.content_mode);

    fn assign_paths<'a>(
        items: Vec<CollectedItem<'a>>,
        dir_path: &str,
        bundle: &mut ExportBundle,
        raw_bodies: &mut Vec<&'a Value>,
    ) -> Vec<ExportTreeItem> {
        let mut dedup = NameDeduplicator::new();
        let mut tree_out = Vec::with_capacity(items.len());
        for item in items {
            let fallback = if item.slug.is_empty() {
                item.id.as_str()
            } else {
                item.slug.as_str()
            };
            let (sanitized, altered) = sanitize_filename(&item.title, fallback);
            let (unique_name, deduped) = dedup.allocate(&sanitized);
            if (altered || deduped) && item.kind == NodeKind::Document {
                bundle.add_warning(
                    ExportWarningCode::FilenameNormalized,
                    &format!("normalized export filename to {unique_name:?}"),
                    &item.document_id,
                );
            }
            let sub_dir = join_posix_parts(&[dir_path, &unique_name]);
            if item.kind == NodeKind::Folder {
                let children = assign_paths(item.children, &sub_dir, bundle, raw_bodies);
                tree_out.push(ExportTreeItem::Folder {
                    id: item.id,
                    title: item.title,
                    slug: item.slug,
                    sanitized_name: unique_name,
                    dir_path: dir_path.to_string(),
                    children,
                });
            } else {
                let doc_index = bundle.ordered_docs.len();
                let is_container_doc = !item.children.is_empty();
                bundle
                    .doc_index_by_id
                    .insert(item.document_id.clone(), doc_index);
                bundle.ordered_docs.push(ExportNode {
                    id: item.id,
                    kind: NodeKind::Document,
                    title: item.title,
                    slug: item.slug,
                    document_id: item.document_id,
                    locale: item.locale,
                    revision: item.revision,
                    sanitized_name: unique_name,
                    dir_path: dir_path.to_string(),
                    is_container_doc,
                    resolved_blocks: Vec::new(),
                    heading_anchors: HashMap::new(),
                    link_targets: HashMap::new(),
                    referenced_assets: Vec::new(),
                    referenced_drawings: Vec::new(),
                });
                raw_bodies.push(item.raw_body.expect("document body present"));
                bundle.document_count += 1;
                let children = if is_container_doc {
                    assign_paths(item.children, &sub_dir, bundle, raw_bodies)
                } else {
                    Vec::new()
                };
                tree_out.push(ExportTreeItem::Document {
                    doc_index,
                    children,
                });
            }
        }
        tree_out
    }

    let mut raw_bodies = Vec::new();
    bundle.tree = assign_paths(collected, "", &mut bundle, &mut raw_bodies);
    if bundle.document_count == 0 {
        return Err(TransferError::EmptyScope);
    }

    for (doc_index, body) in raw_bodies.into_iter().enumerate() {
        resolve_document_node(&mut bundle, doc_index, body, resolver)?;
    }

    Ok(bundle)
}

fn check_document_availability(inp: &TreeNodeInput, mode: ContentMode) -> Option<ExportWarningCode> {
    if !inp.has_locale {
        return Some(ExportWarningCode::MissingLocale);
    }
    if mode == ContentMode::Approved && !inp.has_approved_revision {
        return Some(ExportWarningCode::NoApprovedRevision);
    }
    match &inp.content {
        Some(content) if has_exportable_body(&content.body) => None,
        _ => {
            if mode == ContentMode::Approved {
                Some(ExportWarningCode::NoApprovedRevision)
            } else {
                Some(ExportWarningCode::MissingLocale)
            }
        }
    }
}

pub fn has_exportable_body(body: &Value) -> bool {
    body.get("content")
        .and_then(Value::as_array)
        .is_some_and(|c| !c.is_empty())
}

fn media_type_ext(media_type: &str) -> &'static str {
    match media_type.to_ascii_lowercase().as_str() {
        "image/png" => ".png",
        "image/jpeg" | "image/jpg" => ".jpg",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        "image/svg+xml" => ".svg",
        "application/pdf" => ".pdf",
        _ => "",
    }
}

fn resolve_document_node(
    bundle: &mut ExportBundle,
    doc_index: usize,
    body: &Value,
    resolver: &dyn ExportResolver,
) -> Result<(), TransferError> {
    let Some(body_obj) = body.as_object() else {
        return Err(TransferError::InvalidKDoc("body must be an object".to_string()));
    };
    if body_obj.contains_key("schema") {
        let validator = kdoc_core::Validator::formal();
        let res = validator.validate_integrity(body);
        if res.verdict != kdoc_core::Verdict::Valid {
            return Err(TransferError::InvalidKDoc("integrity check failed".to_string()));
        }
    }

    let raw_blocks = body_obj
        .get("content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut state = ResolveState {
        bundle,
        doc_index,
        resolver,
        snippet_stack: HashSet::new(),
        seen_asset_in_doc: HashSet::new(),
        seen_drawing_in_doc: HashSet::new(),
    };
    let resolved = state.resolve_blocks(raw_blocks, 0, 0)?;
    bundle.ordered_docs[doc_index].resolved_blocks = resolved;
    Ok(())
}

struct ResolveState<'a> {
    bundle: &'a mut ExportBundle,
    doc_index: usize,
    resolver: &'a dyn ExportResolver,
    snippet_stack: HashSet<String>,
    seen_asset_in_doc: HashSet<String>,
    seen_drawing_in_doc: HashSet<String>,
}

impl ResolveState<'_> {
    fn doc_id(&self) -> String {
        self.bundle.ordered_docs[self.doc_index].document_id.clone()
    }

    fn resolve_blocks(
        &mut self,
        raw_blocks: &[Value],
        snippet_depth: usize,
        doc_ref_depth: usize,
    ) -> Result<Vec<ResolvedBlock>, TransferError> {
        let mut out = Vec::with_capacity(raw_blocks.len());
        for raw in raw_blocks {
            let Some(m) = raw.as_object() else {
                continue;
            };
            out.push(self.resolve_block(m, snippet_depth, doc_ref_depth)?);
        }
        Ok(out)
    }

    fn resolve_block(
        &mut self,
        raw: &Map<String, Value>,
        snippet_depth: usize,
        doc_ref_depth: usize,
    ) -> Result<ResolvedBlock, TransferError> {
        let block_type = raw
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let id = raw
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let attrs = raw
            .get("attrs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let mut blk = ResolvedBlock {
            block_type: block_type.clone(),
            id: id.clone(),
            attrs,
            ..Default::default()
        };

        match block_type.as_str() {
            "heading" | "paragraph" => {
                let raw_inlines = raw
                    .get("content")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                blk.inlines = self.resolve_inlines(raw_inlines);
                if block_type == "heading" && !id.is_empty() {
                    let text = plain_text_from_inlines(&blk.inlines);
                    self.bundle.ordered_docs[self.doc_index]
                        .heading_anchors
                        .insert(id, text);
                }
                Ok(blk)
            }
            "codeBlock" => {
                let raw_inlines = raw
                    .get("content")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                blk.inlines = raw_inlines
                    .iter()
                    .filter_map(Value::as_object)
                    .filter_map(|m| {
                        let txt = m.get("text").and_then(Value::as_str)?;
                        (!txt.is_empty()).then(|| ResolvedInline {
                            inline_type: "text".to_string(),
                            text: txt.to_string(),
                            ..Default::default()
                        })
                    })
                    .collect();
                Ok(blk)
            }
            "divider" | "mathBlock" | "embed" => Ok(blk),
            "mermaidBlock" => {
                let code = blk.attrs.get("code").and_then(Value::as_str).unwrap_or("");
                let canonical = canonical_mermaid_code(code);
                if canonical.is_empty() {
                    return Ok(blk);
                }
                let sha = mermaid_code_sha256(&canonical);
                if let Some(cached) = self.bundle.mermaid_renders.get(&sha) {
                    blk.mermaid_render = Some(cached.clone());
                    return Ok(blk);
                }
                if let Some(rendered) = self.resolver.resolve_mermaid(&sha)
                    && !rendered.data.is_empty()
                {
                    self.bundle
                        .mermaid_renders
                        .insert(sha.clone(), rendered.clone());
                    self.bundle.mermaid_render_order.push(sha);
                    blk.mermaid_render = Some(rendered);
                }
                Ok(blk)
            }
            "drawingBlock" => {
                let drawing_id = blk
                    .attrs
                    .get("drawingId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let version = i64_from_value(blk.attrs.get("version"));
                let doc_id = self.doc_id();
                if drawing_id.is_empty() || version < 1 {
                    blk.unavailable = true;
                    blk.placeholder_text = unavailable_drawing_text(&blk.attrs);
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        "drawing block unavailable during export",
                        &doc_id,
                    );
                    return Ok(blk);
                }
                let Some(drawing) = self.ensure_drawing(&drawing_id, version) else {
                    blk.unavailable = true;
                    blk.placeholder_text = unavailable_drawing_text(&blk.attrs);
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        &format!("drawing {drawing_id:?} version {version} unavailable"),
                        &doc_id,
                    );
                    return Ok(blk);
                };
                if !drawing.metadata_only && drawing.svg_data.is_empty() && drawing.png_data.is_empty()
                {
                    blk.unavailable = true;
                    blk.placeholder_text = unavailable_drawing_text(&blk.attrs);
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        &format!("drawing {drawing_id:?} version {version} unavailable"),
                        &doc_id,
                    );
                    return Ok(blk);
                }
                blk.drawing = Some(drawing);
                let key = drawing_key(&drawing_id, version);
                if self.seen_drawing_in_doc.insert(key.clone()) {
                    self.bundle.ordered_docs[self.doc_index]
                        .referenced_drawings
                        .push(key);
                }
                Ok(blk)
            }
            "image" => {
                let asset_id = blk
                    .attrs
                    .get("assetId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let doc_id = self.doc_id();
                if asset_id.is_empty() {
                    blk.unavailable = true;
                    blk.placeholder_text = unavailable_image_text(&blk.attrs);
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        "image asset unavailable during export",
                        &doc_id,
                    );
                    return Ok(blk);
                }
                let Some(asset) = self.ensure_asset(&asset_id) else {
                    blk.unavailable = true;
                    blk.placeholder_text = unavailable_image_text(&blk.attrs);
                    self.bundle.add_warning(
                        ExportWarningCode::ImageUnavailable,
                        &format!("image asset {asset_id:?} unavailable"),
                        &doc_id,
                    );
                    return Ok(blk);
                };
                blk.asset = Some(asset);
                if self.seen_asset_in_doc.insert(asset_id.clone()) {
                    self.bundle.ordered_docs[self.doc_index]
                        .referenced_assets
                        .push(asset_id);
                }
                Ok(blk)
            }
            "attachment" => {
                let asset_id = blk
                    .attrs
                    .get("assetId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let doc_id = self.doc_id();
                self.bundle.add_warning(
                    ExportWarningCode::AttachmentMetadataOnly,
                    "attachment exported as metadata card only",
                    &doc_id,
                );
                if !asset_id.is_empty()
                    && let Some(asset) = self.resolver.resolve_asset(&asset_id)
                {
                    blk.asset = Some(asset);
                    return Ok(blk);
                }
                blk.unavailable = true;
                blk.placeholder_text = "附件不可用".to_string();
                Ok(blk)
            }
            "snippetRef" => {
                let snippet_id = blk
                    .attrs
                    .get("snippetId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let revision = i64_from_value(blk.attrs.get("revision"));
                let stack_key = format!("{snippet_id}#{revision}");
                let doc_id = self.doc_id();
                if snippet_depth >= MAX_SNIPPET_DEPTH
                    || self.snippet_stack.contains(&stack_key)
                    || snippet_id.is_empty()
                    || revision <= 0
                {
                    blk.unavailable = true;
                    blk.placeholder_text = "引用片段不可用".to_string();
                    self.bundle.add_warning(
                        ExportWarningCode::SnippetUnavailable,
                        "snippet reference could not be expanded (missing, unapproved, or cycle limit reached)",
                        &doc_id,
                    );
                    return Ok(blk);
                }
                let Some(snippet) = self.resolver.resolve_snippet(&snippet_id, revision) else {
                    blk.unavailable = true;
                    blk.placeholder_text = "引用片段不可用".to_string();
                    self.bundle.add_warning(
                        ExportWarningCode::SnippetUnavailable,
                        &format!("snippet {snippet_id:?} revision {revision} unavailable or unapproved"),
                        &doc_id,
                    );
                    return Ok(blk);
                };
                self.snippet_stack.insert(stack_key.clone());
                let res = self.resolve_blocks(&snippet.blocks, snippet_depth + 1, doc_ref_depth);
                self.snippet_stack.remove(&stack_key);
                blk.snippet_blocks = res?;
                Ok(blk)
            }
            "documentRef" => {
                let target_doc_id = blk
                    .attrs
                    .get("documentId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let target_block_id = blk
                    .attrs
                    .get("blockId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let doc_id = self.doc_id();
                if doc_ref_depth >= MAX_DOCUMENT_REF_DEPTH || target_doc_id.is_empty() {
                    blk.unavailable = true;
                    blk.placeholder_text = "引用内容不可用".to_string();
                    self.bundle.add_warning(
                        ExportWarningCode::DocumentRefUnavailable,
                        "referenced document content is unavailable or restricted",
                        &doc_id,
                    );
                    return Ok(blk);
                }
                let Some(ref_content) = self
                    .resolver
                    .resolve_document_ref(&target_doc_id, &target_block_id)
                    .filter(|r| !r.blocks.is_empty())
                else {
                    blk.unavailable = true;
                    blk.placeholder_text = "引用内容不可用".to_string();
                    self.bundle.add_warning(
                        ExportWarningCode::DocumentRefUnavailable,
                        "referenced document content is unavailable or restricted",
                        &doc_id,
                    );
                    return Ok(blk);
                };
                blk.document_ref_title = ref_content.document_title;
                blk.document_ref_blocks =
                    self.resolve_blocks(&ref_content.blocks, snippet_depth, doc_ref_depth + 1)?;
                Ok(blk)
            }
            "apiRef" => {
                let api_def_id = blk
                    .attrs
                    .get("apiDefinitionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let op_id = blk
                    .attrs
                    .get("operationId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !api_def_id.is_empty()
                    && let Some(info) = self.resolver.resolve_api(&api_def_id, &op_id)
                {
                    blk.api_display_title = info.title.clone();
                    blk.api_info = Some(info);
                    return Ok(blk);
                }
                blk.api_display_title = api_def_id;
                Ok(blk)
            }
            _ => {
                let raw_children = raw
                    .get("content")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                blk.content = self.resolve_blocks(raw_children, snippet_depth, doc_ref_depth)?;
                Ok(blk)
            }
        }
    }

    fn resolve_inlines(&mut self, raw_inlines: &[Value]) -> Vec<ResolvedInline> {
        let mut out = Vec::with_capacity(raw_inlines.len());
        for raw in raw_inlines {
            let Some(m) = raw.as_object() else {
                continue;
            };
            let typ = m.get("type").and_then(Value::as_str).unwrap_or("");
            let attrs = m.get("attrs").and_then(Value::as_object);
            match typ {
                "hardBreak" => out.push(ResolvedInline {
                    inline_type: "hardBreak".to_string(),
                    ..Default::default()
                }),
                "mention" => {
                    let user_id = attrs
                        .and_then(|a| a.get("userId"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let display_name = if !user_id.is_empty() {
                        self.resolver
                            .resolve_user(&user_id)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| user_id.clone())
                    } else {
                        String::new()
                    };
                    out.push(ResolvedInline {
                        inline_type: "mention".to_string(),
                        user_id,
                        display_name,
                        ..Default::default()
                    });
                }
                "inlineMath" => {
                    let latex = attrs
                        .and_then(|a| a.get("latex"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    out.push(ResolvedInline {
                        inline_type: "inlineMath".to_string(),
                        latex,
                        ..Default::default()
                    });
                }
                "text" => {
                    let txt = m.get("text").and_then(Value::as_str).unwrap_or("");
                    if txt.is_empty() {
                        continue;
                    }
                    let mut marks = Vec::new();
                    if let Some(raw_marks) = m.get("marks").and_then(Value::as_array) {
                        for rm in raw_marks.iter().filter_map(Value::as_object) {
                            let Some(mt) = rm.get("type").and_then(Value::as_str) else {
                                continue;
                            };
                            if mt.is_empty() {
                                continue;
                            }
                            let ma = rm
                                .get("attrs")
                                .and_then(Value::as_object)
                                .cloned()
                                .unwrap_or_default();
                            if mt == "documentLink" {
                                self.record_document_link(&ma);
                            }
                            marks.push(ResolvedMark {
                                mark_type: mt.to_string(),
                                attrs: ma,
                            });
                        }
                    }
                    out.push(ResolvedInline {
                        inline_type: "text".to_string(),
                        text: txt.to_string(),
                        marks,
                        ..Default::default()
                    });
                }
                _ => {}
            }
        }
        out
    }

    fn record_document_link(&mut self, attrs: &Map<String, Value>) {
        let target_doc_id = attrs
            .get("documentId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if target_doc_id.is_empty() {
            return;
        }
        let target_block_id = attrs.get("blockId").and_then(Value::as_str).unwrap_or("");
        let occ_id = attrs
            .get("occurrenceId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let target_doc_index = self.bundle.doc_index_by_id.get(target_doc_id).copied();
        let in_scope = target_doc_index.is_some();
        if !in_scope {
            let doc_id = self.doc_id();
            self.bundle.add_warning(
                ExportWarningCode::LinkTargetOutsideScope,
                "document link target is outside the current export scope and degraded to plain text",
                &doc_id,
            );
        }
        let key = if !occ_id.is_empty() {
            format!("occ:{occ_id}")
        } else {
            format!("doc:{target_doc_id}#{target_block_id}")
        };
        self.bundle.ordered_docs[self.doc_index].link_targets.insert(
            key,
            LinkTarget {
                document_id: target_doc_id.to_string(),
                block_id: target_block_id.to_string(),
                in_scope,
                target_doc_index,
                target_heading: String::new(),
            },
        );
    }

    fn ensure_drawing(&mut self, drawing_id: &str, version: i64) -> Option<ExportDrawing> {
        let key = drawing_key(drawing_id, version);
        if let Some(existing) = self.bundle.drawings.get(&key) {
            return Some(existing.clone());
        }
        let mut drawing = self.resolver.resolve_drawing(drawing_id, version)?;
        if drawing.drawing_id.is_empty() {
            drawing.drawing_id = drawing_id.to_string();
        }
        if drawing.version < 1 {
            drawing.version = version;
        }
        if drawing.zip_svg_path.is_empty() {
            drawing.zip_svg_path = drawing_zip_svg_path(&drawing.drawing_id, drawing.version);
        }
        self.bundle.drawings.insert(key.clone(), drawing.clone());
        self.bundle.drawing_order.push(key);
        Some(drawing)
    }

    fn ensure_asset(&mut self, asset_id: &str) -> Option<ExportAsset> {
        if let Some(existing) = self.bundle.assets.get(asset_id) {
            return Some(existing.clone());
        }
        let mut asset = self.resolver.resolve_asset(asset_id)?;
        if asset.asset_id.is_empty() {
            asset.asset_id = asset_id.to_string();
        }
        let fallback_ext = media_type_ext(&asset.media_type);
        let (sanitized, _) = sanitize_asset_filename(&asset.filename, asset_id, fallback_ext);
        let (unique_name, _) = self.bundle.asset_dedup.allocate_with_ext(&sanitized);
        asset.zip_path = format!("assets/{unique_name}");
        self.bundle
            .assets
            .insert(asset_id.to_string(), asset.clone());
        self.bundle.asset_order.push(asset_id.to_string());
        Some(asset)
    }
}

/// Resolves an image block's alt/caption text using 3-state semantics:
/// explicit string `altText` (including `""` to suppress) overrides the asset
/// default, while omitted/null falls back to `Asset.default_alt_text`.
pub fn effective_image_alt_text(blk: &ResolvedBlock) -> String {
    if let Some(alt) = blk.attrs.get("altText").and_then(Value::as_str) {
        return alt.to_string();
    }
    if let Some(asset) = &blk.asset {
        return asset.default_alt_text.clone();
    }
    String::new()
}

fn unavailable_drawing_text(attrs: &Map<String, Value>) -> String {
    if let Some(t) = attrs.get("title").and_then(Value::as_str) {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "画板不可用".to_string()
}

fn unavailable_image_text(attrs: &Map<String, Value>) -> String {
    if let Some(alt) = attrs.get("altText").and_then(Value::as_str)
        && !alt.trim().is_empty()
    {
        return alt.to_string();
    }
    "图片不可用".to_string()
}

/// Concatenated plain text from resolved inline nodes.
pub fn plain_text_from_inlines(inlines: &[ResolvedInline]) -> String {
    let mut out = String::new();
    for inl in inlines {
        match inl.inline_type.as_str() {
            "text" => out.push_str(&inl.text),
            "hardBreak" => out.push(' '),
            "mention" => {
                out.push('@');
                if !inl.display_name.is_empty() {
                    out.push_str(&inl.display_name);
                } else {
                    out.push_str(&inl.user_id);
                }
            }
            "inlineMath" => out.push_str(&inl.latex),
            _ => {}
        }
    }
    out
}

/// One deduplicated Mermaid source extracted from an `ExportBundle`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MermaidDiagramRef {
    pub code_sha256: String,
    pub code: String,
}

/// Walks every resolved block tree (including expanded snippetRef/documentRef)
/// and returns distinct non-empty Mermaid sources in encounter order.
pub fn collect_unique_mermaid_diagrams(bundle: &ExportBundle) -> Vec<MermaidDiagramRef> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    fn walk(blocks: &[ResolvedBlock], seen: &mut HashSet<String>, out: &mut Vec<MermaidDiagramRef>) {
        for blk in blocks {
            if blk.block_type == "mermaidBlock"
                && let Some(code) = blk.attrs.get("code").and_then(Value::as_str)
            {
                let canonical = canonical_mermaid_code(code);
                if !canonical.is_empty() {
                    let sha = mermaid_code_sha256(&canonical);
                    if seen.insert(sha.clone()) {
                        out.push(MermaidDiagramRef {
                            code_sha256: sha,
                            code: canonical,
                        });
                    }
                }
            }
            walk(&blk.content, seen, out);
            walk(&blk.snippet_blocks, seen, out);
            walk(&blk.document_ref_blocks, seen, out);
        }
    }
    for doc in &bundle.ordered_docs {
        walk(&doc.resolved_blocks, &mut seen, &mut out);
    }
    out
}

fn join_posix_parts(parts: &[&str]) -> String {
    let mut out = String::new();
    for p in parts {
        let trimmed = p.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(trimmed);
    }
    out
}

fn i64_from_value(v: Option<&Value>) -> i64 {
    let Some(v) = v else {
        return 0;
    };
    if let Some(i) = v.as_i64() {
        i
    } else if let Some(u) = v.as_u64() {
        i64::try_from(u).unwrap_or(0)
    } else if let Some(f) = v.as_f64() {
        f as i64
    } else {
        0
    }
}
