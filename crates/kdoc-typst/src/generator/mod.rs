//! Pure-Rust Typst source package generator mirroring `transfer/typst/generator.go`.
//! Zero external `typst` CLI invocation, zero `std::fs`, zero `SystemTime::now()`.

mod blocks;
mod degrade;
mod helpers;
mod inlines;
mod labels;
mod media_blocks;
mod options;
mod sandbox;
mod table;

use std::collections::{HashMap, HashSet};

use kdoc_transfer::{
    ExportBundle, ExportWarning, ExportWarningCode, HeadingTracker, NameDeduplicator,
    ResolvedBlock, TransferError,
};

use crate::TypstError;
use crate::escape::posix_clean;
use crate::normalize::normalize_resolved_blocks_for_export;
use crate::theme::{CustomTemplate, Theme};

pub use degrade::{render_degraded_document_plain_text, render_doc_file_with_degraded_blocks};

use labels::LabelRegistry;
pub(crate) use options::{ResolvedOptions, build_main_typst};
use options::{build_attachment_lines, resolve_pdf_options};
use sandbox::SandboxStager;

pub type ProgressFn<'a> = dyn FnMut(usize, usize) + 'a;

/// Selects how LaTeX math blocks and inline formulas are emitted into Typst source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MathMode {
    /// Emits `#import "@preview/mitex:0.2.7": mitex, mi` (byte-compatible with Go CLI).
    #[default]
    LegacyMitexPackage,
    /// Translates LaTeX directly with Rust `mitex` into native Typst math + `/mitex-prelude.typ`.
    #[cfg(feature = "native-mitex")]
    NativeMitex,
}

/// Configuration for `generate`.
#[derive(Default)]
pub struct Options<'a> {
    pub single_document: bool,
    pub pdf_options: Option<&'a kdoc_transfer::PdfOptions>,
    pub cover_logo_asset: Option<&'a kdoc_transfer::ExportAsset>,
    pub cover_image_asset: Option<&'a kdoc_transfer::ExportAsset>,
    /// Deterministic cover date string (left empty when omitted; zero `SystemTime::now()`).
    pub cover_date: String,
    pub theme: Option<&'a Theme>,
    pub custom_template: Option<&'a CustomTemplate>,
    pub strict_mode: bool,
    pub math_mode: MathMode,
    pub on_progress: Option<&'a mut ProgressFn<'a>>,
}

/// One staged file relative to the Typst sandbox root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub rel_path: String,
    pub data: Vec<u8>,
}

/// 1-based inclusive line span and hazard metadata for a top-level block in a doc file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockLineRange {
    pub block_idx: usize,
    pub block_id: String,
    pub block_type: String,
    pub start_line: usize,
    pub end_line: usize,
    pub declared_labels: Vec<String>,
    pub uses_mitex: bool,
    pub uses_native_mitex: bool,
    pub has_math: bool,
    pub has_media: bool,
    pub has_table: bool,
    pub is_container: bool,
}

/// One per-document Typst body file generated under `docs/`.
#[derive(Debug, Clone)]
pub struct DocFile {
    pub index: usize,
    pub document_id: String,
    pub title: String,
    pub rel_path: String,
    pub source: String,
    pub uses_mitex: bool,
    pub uses_native_mitex: bool,
    pub heading_offset: usize,
    pub declared_labels: Vec<String>,
    pub block_ranges: Vec<BlockLineRange>,
    pub block_sources: Vec<String>,
    pub prepared_blocks: Vec<ResolvedBlock>,
}

/// Complete, self-contained Typst input bundle ready for rendering by any Typst host/WASM compiler.
#[derive(Debug, Clone)]
pub struct SourcePackage {
    pub main_typst: String,
    pub files: Vec<SourceFile>,
    pub doc_files: Vec<DocFile>,
    pub uses_mitex: bool,
    pub uses_native_mitex: bool,
    pub warnings: Vec<ExportWarning>,
    pub all_labels: Vec<String>,
    pub referenced_labels: HashSet<String>,
    pub single_document: bool,
    pub attachment_lines: String,
    pub skeleton_body: String,
    pub has_base_template: bool,
    pub(crate) resolved_options: ResolvedOptions,
}

impl SourcePackage {
    /// Returns `main_typst` followed by all per-document files in document order.
    pub fn combined_typst(&self) -> String {
        if self.doc_files.is_empty() {
            return self.main_typst.clone();
        }
        let mut out = String::from(&self.main_typst);
        for df in &self.doc_files {
            out.push('\n');
            out.push_str(&df.source);
        }
        out
    }

    pub fn doc_file_by_id(&self, doc_id: &str) -> Option<&DocFile> {
        self.doc_files.iter().find(|df| df.document_id == doc_id)
    }

    pub fn file_data(&self, rel_path: &str) -> Option<&[u8]> {
        let clean = posix_clean(rel_path.trim_start_matches('/'));
        if clean == "main.typ" {
            return Some(self.main_typst.as_bytes());
        }
        self.files
            .iter()
            .find(|f| posix_clean(f.rel_path.trim_start_matches('/')) == clean)
            .map(|f| f.data.as_slice())
    }
}

pub(crate) struct DocRenderState {
    pub uses_mitex: bool,
    pub uses_native_mitex: bool,
    pub has_emitted_doc: bool,
    pub in_fresh_folder_group: bool,
    pub prepared_blocks: HashMap<String, Vec<ResolvedBlock>>,
    pub doc_files: Vec<DocFile>,
    pub heading_tracker: HeadingTracker,
    pub doc_index_map: HashMap<String, usize>,
}

pub(crate) struct Generator<'a> {
    pub bundle: &'a mut ExportBundle,
    pub ro: ResolvedOptions,
    pub math_mode: MathMode,
    pub sandbox: SandboxStager,
    pub labels: LabelRegistry,
    pub docs: DocRenderState,
}

impl Generator<'_> {
    pub(crate) fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        helpers::localized_text(&self.ro.locale, zh, en)
    }
}

/// Generates a complete, injection-safe Typst `SourcePackage` from an `ExportBundle`.
pub fn generate(
    bundle: &mut ExportBundle,
    opts: &mut Options<'_>,
) -> Result<SourcePackage, TypstError> {
    if bundle.document_count == 0 || bundle.ordered_docs.is_empty() {
        return Err(TypstError::Transfer(TransferError::EmptyScope));
    }
    if let Some(ct) = opts.custom_template {
        ct.validate()?;
    }
    if let Some(th) = opts.theme {
        th.validate()?;
    }

    let ro = resolve_pdf_options(bundle, opts);
    let mut doc_index_map = HashMap::with_capacity(bundle.ordered_docs.len());
    for (idx, d) in bundle.ordered_docs.iter().enumerate() {
        doc_index_map.insert(d.document_id.clone(), idx);
    }

    let mut g = Generator {
        bundle,
        ro,
        math_mode: opts.math_mode,
        sandbox: SandboxStager::new(),
        labels: LabelRegistry::new(),
        docs: DocRenderState {
            uses_mitex: false,
            uses_native_mitex: false,
            has_emitted_doc: false,
            in_fresh_folder_group: false,
            prepared_blocks: HashMap::new(),
            doc_files: Vec::new(),
            heading_tracker: HeadingTracker::new(),
            doc_index_map,
        },
    };

    // Normalize nested containers in memory and index direct block IDs.
    let total_docs = g.bundle.ordered_docs.len();
    for idx in 0..total_docs {
        let doc_id = g.bundle.ordered_docs[idx].document_id.clone();
        let prepared =
            normalize_resolved_blocks_for_export(&g.bundle.ordered_docs[idx].resolved_blocks);
        g.labels.index_doc_blocks(&doc_id, &prepared);
        g.docs.prepared_blocks.insert(doc_id, prepared);
        if let Some(cb) = opts.on_progress.as_deref_mut() {
            cb(idx + 1, total_docs);
        }
    }

    // Stage template, media, drawings, attachments, and cover assets.
    g.sandbox.stage_template_files(opts.custom_template);
    g.sandbox.stage_bundle_assets(g.bundle);
    g.sandbox.stage_bundle_mermaids(g.bundle);
    g.sandbox.stage_bundle_drawings(g.bundle);

    let mut attachment_dedup = NameDeduplicator::new();
    let doc_ids: Vec<String> = g
        .bundle
        .ordered_docs
        .iter()
        .map(|d| d.document_id.clone())
        .collect();
    for doc_id in doc_ids {
        let blocks = g
            .docs
            .prepared_blocks
            .get(&doc_id)
            .cloned()
            .unwrap_or_default();
        g.sandbox
            .stage_attachments(&doc_id, &blocks, &mut attachment_dedup);
    }

    let cover_logo_path =
        g.sandbox
            .stage_cover_asset(g.bundle, opts.cover_logo_asset, "cover-logo", "cover logo");
    let cover_image_path = g.sandbox.stage_cover_asset(
        g.bundle,
        opts.cover_image_asset,
        "cover-image",
        "cover image",
    );
    g.ro.cover_logo_path = cover_logo_path;
    g.ro.cover_image_path = cover_image_path;

    let mut body_buf = String::new();
    if opts.single_document && g.bundle.ordered_docs.len() == 1 {
        let doc = g.bundle.ordered_docs[0].clone();
        g.write_single_document(&mut body_buf, &doc);
    } else {
        let tree = g.bundle.tree.clone();
        g.write_tree_items(&mut body_buf, &tree, 1);
    }

    #[cfg(feature = "native-mitex")]
    if g.docs.uses_native_mitex {
        g.sandbox.stage_mitex_prelude();
    }

    let attachment_lines = build_attachment_lines(g.sandbox.staged_attachments());
    let main_typst = build_main_typst(&g.ro, &attachment_lines, &body_buf);

    let mut pkg_warnings = Vec::with_capacity(g.bundle.warnings.len());
    for w in &g.bundle.warnings {
        if w.code == ExportWarningCode::AttachmentMetadataOnly && !w.document_ids.is_empty() {
            let remaining: Vec<String> = w
                .document_ids
                .iter()
                .filter(|doc_id| !g.sandbox.is_attachment_fully_embedded(doc_id))
                .cloned()
                .collect();
            if remaining.is_empty() {
                continue;
            }
            let mut copied = w.clone();
            copied.document_ids = remaining;
            pkg_warnings.push(copied);
            continue;
        }
        pkg_warnings.push(w.clone());
    }

    Ok(SourcePackage {
        main_typst,
        files: g.sandbox.into_files(),
        doc_files: g.docs.doc_files,
        uses_mitex: g.docs.uses_mitex,
        uses_native_mitex: g.docs.uses_native_mitex,
        warnings: pkg_warnings,
        all_labels: g.labels.all_labels,
        referenced_labels: g.labels.referenced_labels,
        single_document: opts.single_document,
        attachment_lines,
        skeleton_body: body_buf,
        has_base_template: g.ro.has_base_template,
        resolved_options: g.ro,
    })
}
