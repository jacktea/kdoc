//! Pure-Rust Typst source package generator mirroring `transfer/typst/generator.go`.
//! Zero external `typst` CLI invocation, zero `std::fs`, zero `SystemTime::now()`.

use std::collections::{HashMap, HashSet};

use kdoc_core::MAX_STRUCTURAL_NESTING_DEPTH;
use kdoc_transfer::{
    ExportAsset, ExportBundle, ExportNode, ExportTreeItem, ExportWarning, ExportWarningCode,
    HeadingTracker, LinkTarget, NameDeduplicator, PdfPaperSize, PdfTemplate, ResolvedBlock,
    ResolvedInline, ResolvedMark, TransferError, callout_label, drawing_key, drawing_zip_svg_path,
    effective_drawing_title, effective_image_alt_text, primary_language_subtag,
    sanitize_asset_filename, validate_drawing_svg,
};
use percent_encoding::percent_decode_str;
use serde_json::Value;

use crate::TypstError;
use crate::escape::{
    blend_hex_on_white, block_label, doc_label, escape_linebreak_ordered_lists,
    escape_typst_markup, folder_label, format_byte_size, has_trailing_odd_backslashes,
    is_safe_external_href, is_safe_hex_color, normalize_hex_color, posix_clean, posix_join,
    root_abs_path, sanitize_label_part, sanitize_lang, typst_string, wrap_code_lines,
    write_bracket_block,
};
use crate::math::is_supported_mitex_latex;
use crate::media::{
    attachment_fallback_ext, ext_for_asset, prepare_sandbox_asset, sanitize_typst_mime_type,
};
use crate::normalize::normalize_resolved_blocks_for_export;
use crate::theme::{CustomTemplate, HEX_COLOR_RE, Theme, render_theme_dict};
use crate::EMBEDDED_TEMPLATE;

const EDITOR_DEFAULT_FONT_SIZE_PX: f64 = 16.0;

pub type ProgressFn<'a> = dyn FnMut(usize, usize) + 'a;

/// Configuration for `generate`.
#[derive(Default)]
pub struct Options<'a> {
    pub single_document: bool,
    pub pdf_options: Option<&'a kdoc_transfer::PdfOptions>,
    pub cover_logo_asset: Option<&'a ExportAsset>,
    pub cover_image_asset: Option<&'a ExportAsset>,
    /// Deterministic cover date string (left empty when omitted; zero `SystemTime::now()`).
    pub cover_date: String,
    pub theme: Option<&'a Theme>,
    pub custom_template: Option<&'a CustomTemplate>,
    pub strict_mode: bool,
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
    pub warnings: Vec<ExportWarning>,
    pub all_labels: Vec<String>,
    pub referenced_labels: HashSet<String>,
    pub single_document: bool,
    pub attachment_lines: String,
    pub skeleton_body: String,
    pub has_base_template: bool,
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

#[derive(Debug, Clone)]
struct StagedAttachmentEntry {
    rel_path: String,
    filename: String,
    media_type: String,
}

#[derive(Debug, Clone)]
struct ResolvedOptions {
    template: String,
    paper: String,
    include_cover: bool,
    cover_title: String,
    cover_subtitle: String,
    cover_logo_path: String,
    cover_image_path: String,
    cover_footer: String,
    cover_date: String,
    locale: String,
    include_toc: bool,
    toc_depth: i32,
    number_sections: bool,
    page_break_per_doc: bool,
    header_text: String,
    footer_text: String,
    accent_color: String,
    theme: Option<Theme>,
    entry_func: String,
    has_base_template: bool,
}

#[derive(Debug, Clone, Copy)]
struct RenderCtx {
    heading_offset: usize,
    allow_labels: bool,
    in_table_cell: bool,
    container_depth: usize,
}

impl RenderCtx {
    fn enter_container(self) -> Self {
        Self {
            container_depth: self.container_depth + 1,
            ..self
        }
    }

    fn enter_table_cell(self) -> Self {
        Self {
            in_table_cell: true,
            ..self
        }
    }
}

struct Generator<'a> {
    bundle: &'a mut ExportBundle,
    ro: ResolvedOptions,
    uses_mitex: bool,
    has_emitted_doc: bool,
    in_fresh_folder_group: bool,
    used_labels: HashSet<String>,
    all_labels: Vec<String>,
    referenced_labels: HashSet<String>,
    active_block_labels: Vec<String>,
    capturing_block_labels: bool,
    active_block_mitex: bool,
    asset_files: HashMap<String, String>,
    attachment_files: HashMap<String, String>,
    attached_paths: HashSet<String>,
    staged_attachments: Vec<StagedAttachmentEntry>,
    embedded_docs: HashSet<String>,
    unembedded_docs: HashSet<String>,
    drawing_files: HashMap<String, String>,
    mermaid_files: HashMap<String, String>,
    direct_block: HashMap<String, HashSet<String>>,
    prepared_blocks: HashMap<String, Vec<ResolvedBlock>>,
    sandbox_paths: HashSet<String>,
    files: Vec<SourceFile>,
    doc_files: Vec<DocFile>,
    heading_tracker: HeadingTracker,
    doc_index_map: HashMap<String, usize>,
}

/// Generates a complete, injection-safe Typst `SourcePackage` from an `ExportBundle`.
pub fn generate(bundle: &mut ExportBundle, opts: &mut Options<'_>) -> Result<SourcePackage, TypstError> {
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

    let mut sandbox_paths = HashSet::new();
    sandbox_paths.insert("template.typ".to_string());

    let mut g = Generator {
        bundle,
        ro: ro.clone(),
        uses_mitex: false,
        has_emitted_doc: false,
        in_fresh_folder_group: false,
        used_labels: HashSet::new(),
        all_labels: Vec::new(),
        referenced_labels: HashSet::new(),
        active_block_labels: Vec::new(),
        capturing_block_labels: false,
        active_block_mitex: false,
        asset_files: HashMap::new(),
        attachment_files: HashMap::new(),
        attached_paths: HashSet::new(),
        staged_attachments: Vec::new(),
        embedded_docs: HashSet::new(),
        unembedded_docs: HashSet::new(),
        drawing_files: HashMap::new(),
        mermaid_files: HashMap::new(),
        direct_block: HashMap::new(),
        prepared_blocks: HashMap::new(),
        sandbox_paths,
        files: Vec::new(),
        doc_files: Vec::new(),
        heading_tracker: HeadingTracker::new(),
        doc_index_map,
    };

    // Normalize nested containers in memory and index direct block IDs.
    let total_docs = g.bundle.ordered_docs.len();
    for idx in 0..total_docs {
        let doc_id = g.bundle.ordered_docs[idx].document_id.clone();
        let prepared = normalize_resolved_blocks_for_export(&g.bundle.ordered_docs[idx].resolved_blocks);
        let mut set = HashSet::new();
        collect_direct_block_ids(&prepared, &mut set);
        g.direct_block.insert(doc_id.clone(), set);
        g.prepared_blocks.insert(doc_id, prepared);
        if let Some(cb) = opts.on_progress.as_deref_mut() {
            cb(idx + 1, total_docs);
        }
    }

    // Stage template files.
    if let Some(ct) = opts.custom_template {
        g.files.push(SourceFile {
            rel_path: "template-base.typ".to_string(),
            data: EMBEDDED_TEMPLATE.as_bytes().to_vec(),
        });
        g.files.push(SourceFile {
            rel_path: "template.typ".to_string(),
            data: ct.source.as_bytes().to_vec(),
        });
        g.sandbox_paths.insert("template-base.typ".to_string());
        for asset in &ct.assets {
            let clean_rel = posix_clean(&asset.rel_path.trim().replace('\\', "/"));
            g.sandbox_paths.insert(clean_rel.clone());
            g.files.push(SourceFile {
                rel_path: clean_rel,
                data: asset.data.clone(),
            });
        }
    } else {
        g.files.push(SourceFile {
            rel_path: "template.typ".to_string(),
            data: EMBEDDED_TEMPLATE.as_bytes().to_vec(),
        });
    }

    // Stage image assets.
    let asset_order = g.bundle.asset_order.clone();
    for asset_id in asset_order {
        let Some((zip_path, media_type, raw_data)) = g.bundle.assets.get(&asset_id).map(|a| {
            let data = if !a.data.is_empty() {
                a.data.clone()
            } else {
                a.load_bytes().unwrap_or_default()
            };
            (a.zip_path.clone(), a.media_type.clone(), data)
        }) else {
            continue;
        };
        if raw_data.is_empty() {
            continue;
        }
        if let Some((rel, data)) = prepare_sandbox_asset(&zip_path, &media_type, &raw_data) {
            let rel = g.dedup_sandbox_path(&rel);
            g.asset_files.insert(asset_id, rel.clone());
            g.files.push(SourceFile { rel_path: rel, data });
        }
    }

    // Stage mermaid PNG renders.
    let mermaid_order = g.bundle.mermaid_render_order.clone();
    for sha in mermaid_order {
        let Some((media_type, data)) = g
            .bundle
            .mermaid_renders
            .get(&sha)
            .map(|mr| (mr.media_type.clone(), mr.data.clone()))
        else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        let short = &sha[..sha.len().min(16)];
        let candidate = posix_join("assets", &format!("mermaid-{short}.png"));
        if let Some((rel, bytes)) = prepare_sandbox_asset(&candidate, &media_type, &data) {
            let rel = g.dedup_sandbox_path(&rel);
            g.mermaid_files.insert(sha, rel.clone());
            g.files.push(SourceFile { rel_path: rel, data: bytes });
        }
    }

    // Stage drawings (prefer validated SVG, fall back to PNG).
    let drawing_order = g.bundle.drawing_order.clone();
    for dr_key in drawing_order {
        let Some(dr) = g.bundle.drawings.get(&dr_key).cloned() else {
            continue;
        };
        let svg_path = if dr.zip_svg_path.is_empty() {
            drawing_zip_svg_path(&dr.drawing_id, dr.version)
        } else {
            dr.zip_svg_path.clone()
        };
        if !dr.svg_data.is_empty()
            && validate_drawing_svg(&dr.svg_data).is_ok()
            && let Some((rel, bytes)) =
                prepare_sandbox_asset(&svg_path, "image/svg+xml", &dr.svg_data)
        {
            let rel = g.dedup_sandbox_path(&rel);
            g.drawing_files.insert(dr_key, rel.clone());
            g.files.push(SourceFile { rel_path: rel, data: bytes });
            continue;
        }
        if !dr.png_data.is_empty() {
            let png_path = if let Some(stem) = svg_path.strip_suffix(".svg") {
                format!("{stem}.png")
            } else {
                format!("{svg_path}.png")
            };
            if let Some((rel, bytes)) = prepare_sandbox_asset(&png_path, "image/png", &dr.png_data)
            {
                let rel = g.dedup_sandbox_path(&rel);
                g.drawing_files.insert(dr_key, rel.clone());
                g.files.push(SourceFile { rel_path: rel, data: bytes });
            }
        }
    }

    // Stage attachments (deduplicated; emitted at top level of main.typ only).
    let mut attachment_dedup = NameDeduplicator::new();
    let doc_ids: Vec<String> = g
        .bundle
        .ordered_docs
        .iter()
        .map(|d| d.document_id.clone())
        .collect();
    for doc_id in doc_ids {
        let blocks = g.prepared_blocks.get(&doc_id).cloned().unwrap_or_default();
        g.stage_attachments(&doc_id, &blocks, &mut attachment_dedup);
    }

    // Stage cover assets.
    let cover_logo_path = g.stage_cover_asset(opts.cover_logo_asset, "cover-logo", "cover logo");
    let cover_image_path =
        g.stage_cover_asset(opts.cover_image_asset, "cover-image", "cover image");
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

    let attachment_lines = build_attachment_lines(&g.staged_attachments);
    let main_typst = build_main_typst(&g.ro, &attachment_lines, &body_buf);

    let mut pkg_warnings = Vec::with_capacity(g.bundle.warnings.len());
    for w in &g.bundle.warnings {
        if w.code == ExportWarningCode::AttachmentMetadataOnly && !w.document_ids.is_empty() {
            let remaining: Vec<String> = w
                .document_ids
                .iter()
                .filter(|doc_id| {
                    !g.embedded_docs.contains(*doc_id) || g.unembedded_docs.contains(*doc_id)
                })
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
        files: g.files,
        doc_files: g.doc_files,
        uses_mitex: g.uses_mitex,
        warnings: pkg_warnings,
        all_labels: g.all_labels,
        referenced_labels: g.referenced_labels,
        single_document: opts.single_document,
        attachment_lines,
        skeleton_body: body_buf,
        has_base_template: g.ro.has_base_template,
    })
}

fn resolve_pdf_options(bundle: &ExportBundle, opts: &Options<'_>) -> ResolvedOptions {
    let is_single = opts.single_document;
    let mut ro = ResolvedOptions {
        template: PdfTemplate::TechnicalHandbook.as_str().to_string(),
        paper: "a4".to_string(),
        include_cover: !is_single,
        cover_title: if is_single && !bundle.ordered_docs.is_empty() {
            bundle.ordered_docs[0].title.clone()
        } else {
            bundle.space_name.clone()
        },
        cover_subtitle: bundle.project_name.clone(),
        cover_logo_path: String::new(),
        cover_image_path: String::new(),
        cover_footer: String::new(),
        cover_date: opts.cover_date.clone(),
        locale: typst_lang_code(&bundle.locale).to_string(),
        include_toc: !is_single,
        toc_depth: 3,
        number_sections: !is_single,
        page_break_per_doc: !is_single,
        header_text: String::new(),
        footer_text: String::new(),
        accent_color: String::new(),
        theme: None,
        entry_func: "docfabric-handbook".to_string(),
        has_base_template: false,
    };
    if ro.cover_title.is_empty() {
        ro.cover_title = "DocFabric Document".to_string();
    }

    if let Some(ct) = opts.custom_template {
        ro.entry_func = ct.effective_entry_function().to_string();
        ro.theme = Theme::merge_opt(ct.default_theme.as_ref(), opts.theme);
        ro.has_base_template = true;
    } else {
        ro.theme = Theme::merge_opt(opts.theme, None);
    }

    if let Some(ref th) = ro.theme {
        let accent = th.accent_color.trim();
        if !accent.is_empty() && HEX_COLOR_RE.is_match(accent) {
            ro.accent_color = accent.to_ascii_uppercase();
        }
        if !th.cover_style.is_empty()
            || !th.cover_background.is_empty()
            || !th.cover_text_color.is_empty()
            || !th.cover_meta.is_empty()
        {
            ro.include_cover = true;
        }
    }

    let Some(p) = opts.pdf_options else {
        return ro;
    };
    if let Some(tpl) = p.template
        && tpl.is_valid()
    {
        ro.template = tpl.as_str().to_string();
    }
    if p.paper_size == Some(PdfPaperSize::Letter) {
        ro.paper = "us-letter".to_string();
    }
    if let Some(v) = p.include_cover {
        ro.include_cover = v;
    }
    if let Some(t) = p.cover_title.get() {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            ro.cover_title = trimmed.to_string();
        }
    }
    if p.cover_subtitle.is_specified() {
        ro.cover_subtitle = p
            .cover_subtitle
            .get()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
    }
    if let Some(f) = p.cover_footer_text.get() {
        ro.cover_footer = f.trim().to_string();
    }
    if let Some(v) = p.include_toc {
        ro.include_toc = v;
    }
    if let Some(d) = p.toc_depth
        && (1..=4).contains(&d)
    {
        ro.toc_depth = d;
    }
    if let Some(v) = p.number_sections {
        ro.number_sections = v;
    }
    if let Some(v) = p.page_break_per_document {
        ro.page_break_per_doc = v;
    }
    if let Some(h) = p.header_text.get() {
        ro.header_text = h.trim().to_string();
    }
    if let Some(f) = p.footer_text.get() {
        ro.footer_text = f.trim().to_string();
    }
    if let Some(accent) = p.accent_color.get() {
        let trimmed = accent.trim();
        if HEX_COLOR_RE.is_match(trimmed) {
            ro.accent_color = trimmed.to_ascii_uppercase();
        }
    }
    ro
}

fn typst_lang_code(locale: &str) -> &'static str {
    match primary_language_subtag(locale).as_str() {
        "zh" => "zh",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "en" => "en",
        _ => "en",
    }
}

impl Generator<'_> {
    fn dedup_sandbox_path(&mut self, rel: &str) -> String {
        let mut clean = posix_clean(rel.trim_start_matches('/'));
        if clean == "." || clean.starts_with("..") {
            clean = "assets/asset.bin".to_string();
        }
        if self.sandbox_paths.insert(clean.clone()) {
            return clean;
        }
        let ext = crate::escape::posix_ext(&clean).to_string();
        let stem = &clean[..clean.len() - ext.len()];
        let mut i = 2usize;
        loop {
            let candidate = format!("{stem}-{i}{ext}");
            if self.sandbox_paths.insert(candidate.clone()) {
                return candidate;
            }
            i += 1;
        }
    }

    fn stage_cover_asset(
        &mut self,
        asset: Option<&ExportAsset>,
        name_prefix: &str,
        kind_label: &str,
    ) -> String {
        let Some(asset) = asset else {
            return String::new();
        };
        if let Some(existing) = self.asset_files.get(&asset.asset_id)
            && !existing.is_empty()
        {
            return existing.clone();
        }
        let raw_data = if !asset.data.is_empty() {
            asset.data.clone()
        } else {
            asset.load_bytes().unwrap_or_default()
        };
        if raw_data.is_empty() {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                &format!("{kind_label} asset invalid or unsupported during PDF export"),
                "",
            );
            return String::new();
        }
        let ext = ext_for_asset(&asset.filename, &asset.media_type);
        let rel = posix_join("assets", &format!("{name_prefix}{ext}"));
        let Some((clean_rel, data)) = prepare_sandbox_asset(&rel, &asset.media_type, &raw_data)
        else {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                &format!("{kind_label} asset invalid or unsupported during PDF export"),
                "",
            );
            return String::new();
        };
        let deduped = self.dedup_sandbox_path(&clean_rel);
        self.files.push(SourceFile {
            rel_path: deduped.clone(),
            data,
        });
        deduped
    }

    fn stage_attachments(
        &mut self,
        doc_id: &str,
        blocks: &[ResolvedBlock],
        dedup: &mut NameDeduplicator,
    ) {
        for blk in blocks {
            if blk.block_type == "attachment" {
                if blk.unavailable || blk.asset.as_ref().is_none_or(|a| a.metadata_only) {
                    self.unembedded_docs.insert(doc_id.to_string());
                } else if let Some(ref asset) = blk.asset {
                    let key = if !asset.asset_id.is_empty() {
                        format!("id:{}", asset.asset_id)
                    } else {
                        format!("fn:{}:{}", asset.filename, asset.byte_size)
                    };
                    if let Some(existing_rel) = self.attachment_files.get(&key).cloned() {
                        if !existing_rel.is_empty() {
                            self.embedded_docs.insert(doc_id.to_string());
                            if self.attached_paths.insert(existing_rel.clone()) {
                                self.staged_attachments.push(StagedAttachmentEntry {
                                    rel_path: existing_rel,
                                    filename: asset.filename.clone(),
                                    media_type: asset.media_type.clone(),
                                });
                            }
                        } else {
                            self.unembedded_docs.insert(doc_id.to_string());
                        }
                    } else {
                        let data = if !asset.data.is_empty() {
                            asset.data.clone()
                        } else {
                            asset.load_bytes().unwrap_or_default()
                        };
                        if !data.is_empty() {
                            let fallback_ext = attachment_fallback_ext(&asset.media_type);
                            let stem = if asset.asset_id.is_empty() {
                                "attachment"
                            } else {
                                &asset.asset_id
                            };
                            let (sanitized, _) =
                                sanitize_asset_filename(&asset.filename, stem, fallback_ext);
                            let (unique_name, _) = dedup.allocate_with_ext(&sanitized);
                            let rel =
                                self.dedup_sandbox_path(&posix_join("attachments", &unique_name));
                            self.attachment_files.insert(key, rel.clone());
                            self.files.push(SourceFile { rel_path: rel.clone(), data });
                            self.embedded_docs.insert(doc_id.to_string());
                            if self.attached_paths.insert(rel.clone()) {
                                self.staged_attachments.push(StagedAttachmentEntry {
                                    rel_path: rel,
                                    filename: asset.filename.clone(),
                                    media_type: asset.media_type.clone(),
                                });
                            }
                        } else {
                            self.attachment_files.insert(key, String::new());
                            self.unembedded_docs.insert(doc_id.to_string());
                        }
                    }
                }
            }
            if !blk.content.is_empty() {
                self.stage_attachments(doc_id, &blk.content, dedup);
            }
            if !blk.snippet_blocks.is_empty() {
                self.stage_attachments(doc_id, &blk.snippet_blocks, dedup);
            }
            if !blk.document_ref_blocks.is_empty() {
                self.stage_attachments(doc_id, &blk.document_ref_blocks, dedup);
            }
        }
    }

    fn claim_label(&mut self, candidate: &str) -> Option<String> {
        if candidate.is_empty() || !self.used_labels.insert(candidate.to_string()) {
            return None;
        }
        self.all_labels.push(candidate.to_string());
        if self.capturing_block_labels {
            self.active_block_labels.push(candidate.to_string());
        }
        Some(candidate.to_string())
    }

    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        localized_text(&self.ro.locale, zh, en)
    }

    fn write_single_document(&mut self, b: &mut String, doc: &ExportNode) {
        let blocks = self
            .prepared_blocks
            .get(&doc.document_id)
            .cloned()
            .unwrap_or_default();
        let d_lbl = doc_label(&doc.document_id);
        if !self.ro.include_cover && !doc.title.is_empty() && !starts_with_h1(&blocks) {
            b.push_str(&format!(
                "#heading(level: 1)[{}]",
                escape_typst_markup(&doc.title)
            ));
            if let Some(lbl) = self.claim_label(&d_lbl) {
                b.push_str(&format!(" <{lbl}>"));
            }
            b.push_str("\n\n");
        } else if let Some(lbl) = self.claim_label(&d_lbl) {
            b.push_str(&format!("#metadata(\"doc\") <{lbl}>\n\n"));
        }
        self.emit_document_file(b, doc, &doc.title, 0);
    }

    fn write_tree_items(&mut self, b: &mut String, items: &[ExportTreeItem], depth: usize) {
        for item in items {
            match item {
                ExportTreeItem::Folder {
                    id,
                    title,
                    slug,
                    children,
                    ..
                } => {
                    if self.ro.page_break_per_doc && self.has_emitted_doc && !self.in_fresh_folder_group {
                        b.push_str("#pagebreak(weak: true)\n\n");
                    }
                    let heading = if !title.is_empty() {
                        title.as_str()
                    } else if !slug.is_empty() {
                        slug.as_str()
                    } else {
                        "Section"
                    };
                    b.push_str(&format!(
                        "#heading(level: {})[{}]",
                        depth.max(1),
                        escape_typst_markup(heading)
                    ));
                    if let Some(lbl) = self.claim_label(&folder_label(id)) {
                        b.push_str(&format!(" <{lbl}>"));
                    }
                    b.push_str("\n\n");
                    self.in_fresh_folder_group = true;
                    self.write_tree_items(b, children, depth + 1);
                }
                ExportTreeItem::Document {
                    doc_index,
                    children,
                } => {
                    if self.ro.page_break_per_doc && self.has_emitted_doc && !self.in_fresh_folder_group {
                        b.push_str("#pagebreak(weak: true)\n\n");
                    }
                    let doc = self.bundle.ordered_docs[*doc_index].clone();
                    let heading = if !doc.title.is_empty() {
                        doc.title.as_str()
                    } else if !doc.slug.is_empty() {
                        doc.slug.as_str()
                    } else {
                        doc.document_id.as_str()
                    };
                    b.push_str(&format!(
                        "#heading(level: {})[{}]",
                        depth.max(1),
                        escape_typst_markup(heading)
                    ));
                    if let Some(lbl) = self.claim_label(&doc_label(&doc.document_id)) {
                        b.push_str(&format!(" <{lbl}>"));
                    }
                    b.push_str("\n\n");
                    self.emit_document_file(b, &doc, heading, depth);
                    self.has_emitted_doc = true;
                    self.in_fresh_folder_group = false;
                    if !children.is_empty() {
                        self.write_tree_items(b, children, depth + 1);
                    }
                }
            }
        }
    }

    fn emit_document_file(
        &mut self,
        main_body: &mut String,
        doc: &ExportNode,
        title: &str,
        heading_offset: usize,
    ) {
        self.heading_tracker = HeadingTracker::new();
        let blocks = self
            .prepared_blocks
            .get(&doc.document_id)
            .cloned()
            .unwrap_or_default();
        let doc_idx = self.doc_files.len();
        let candidate_rel = format!(
            "docs/{doc_idx:04}_{}.typ",
            sanitize_doc_filename_part(&doc.document_id)
        );
        let rel_path = self.dedup_sandbox_path(&candidate_rel);

        let mut block_sources = Vec::with_capacity(blocks.len());
        let mut block_meta = Vec::with_capacity(blocks.len());
        let mut doc_declared_labels = Vec::new();
        let mut doc_uses_mitex = false;

        for (blk_idx, blk) in blocks.iter().enumerate() {
            let mut blk_buf = String::new();
            self.active_block_labels.clear();
            self.capturing_block_labels = true;
            self.active_block_mitex = false;
            self.write_block(
                &mut blk_buf,
                doc,
                blk,
                RenderCtx {
                    heading_offset,
                    allow_labels: true,
                    in_table_cell: false,
                    container_depth: 0,
                },
            );
            self.capturing_block_labels = false;
            let blk_labels = std::mem::take(&mut self.active_block_labels);
            if self.active_block_mitex {
                doc_uses_mitex = true;
            }
            doc_declared_labels.extend(blk_labels.iter().cloned());
            let (has_math, has_media, has_table, is_container) = classify_block_hazards(blk);
            block_sources.push(blk_buf);
            block_meta.push(BlockLineRange {
                block_idx: blk_idx,
                block_id: blk.id.clone(),
                block_type: blk.block_type.clone(),
                start_line: 0,
                end_line: 0,
                declared_labels: blk_labels,
                uses_mitex: self.active_block_mitex,
                has_math,
                has_media,
                has_table,
                is_container,
            });
        }

        let (doc_source, ranges) = assemble_doc_file_source(
            &block_sources,
            &block_meta,
            doc_uses_mitex,
            self.ro.has_base_template,
        );
        self.files.push(SourceFile {
            rel_path: rel_path.clone(),
            data: doc_source.as_bytes().to_vec(),
        });
        self.doc_files.push(DocFile {
            index: doc_idx,
            document_id: doc.document_id.clone(),
            title: title.to_string(),
            rel_path: rel_path.clone(),
            source: doc_source,
            uses_mitex: doc_uses_mitex,
            heading_offset,
            declared_labels: doc_declared_labels,
            block_ranges: ranges,
            block_sources,
            prepared_blocks: blocks,
        });
        main_body.push_str(&format!(
            "#include {}\n\n",
            typst_string(&root_abs_path(&rel_path))
        ));
    }

    fn write_blocks(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blocks: &[ResolvedBlock],
        ctx: RenderCtx,
    ) {
        for blk in blocks {
            self.write_block(b, doc, blk, ctx);
        }
    }

    fn write_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        match blk.block_type.as_str() {
            "heading" => {
                let num_label = self.heading_tracker.next_for_resolved_block(blk);
                let kdoc_level = int_attr(&blk.attrs, "level", 2).clamp(1, 6);
                let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
                let indent_level = int_attr(&blk.attrs, "indent", 0);
                let mut content = self.render_inlines(doc, &blk.inlines);
                if !num_label.is_empty() {
                    let prefix = format!(
                        "#text(fill: rgb(\"#64748B\"), weight: \"semibold\")[{}] ",
                        escape_typst_markup(&num_label)
                    );
                    content = format!("{prefix}{content}");
                }
                if content.is_empty() {
                    content = " ".to_string();
                }
                if ctx.in_table_cell {
                    self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                    let sz_em = match kdoc_level {
                        1 => 1.35,
                        2 => 1.25,
                        3 => 1.12,
                        4 => 1.05,
                        _ => 1.0,
                    };
                    let expr = format!(
                        "#block(above: 1.05em, below: 1.2em, sticky: true)[#set par(leading: 0.65em); #text(weight: \"bold\", size: {sz_em:.2}em, fill: rgb(\"#0F172A\"))[{content}]]"
                    );
                    write_with_align_and_indent(b, &expr, align, indent_level);
                    b.push_str("\n\n");
                    return;
                }
                let eff_level = (ctx.heading_offset + kdoc_level as usize).max(1);
                let mut h = if !num_label.is_empty() {
                    format!("#heading(level: {eff_level}, numbering: none)[{content}]")
                } else {
                    format!("#heading(level: {eff_level})[{content}]")
                };
                if ctx.allow_labels
                    && !blk.id.is_empty()
                    && let Some(lbl) = self.claim_label(&block_label(&doc.document_id, &blk.id))
                {
                    h.push_str(&format!(" <{lbl}>"));
                }
                write_with_align_and_indent(b, &h, align, indent_level);
                b.push_str("\n\n");
            }
            "paragraph" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
                let indent_level = int_attr(&blk.attrs, "indent", 0);
                let content = self.render_inlines(doc, &blk.inlines);
                if content.is_empty() {
                    b.push_str("#v(0.4em)\n\n");
                    return;
                }
                write_with_align_and_indent(b, &content, align, indent_level);
                b.push_str("\n\n");
            }
            "blockquote" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let mut inner = String::new();
                self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container());
                b.push_str("#df-quote");
                write_bracket_block(b, &inner, "");
                b.push_str("\n\n");
            }
            "codeBlock" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let lang = sanitize_lang(
                    blk.attrs
                        .get("language")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                let title = blk
                    .attrs
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let raw_code = blk
                    .inlines
                    .iter()
                    .filter(|inl| !inl.text.is_empty())
                    .map(|inl| inl.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let show_ln = blk
                    .attrs
                    .get("showLineNumbers")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let mut hl_nums = Vec::new();
                if let Some(arr) = blk.attrs.get("highlightLines").and_then(Value::as_array) {
                    let mut seen = HashSet::new();
                    for item in arr {
                        let n = int_from_value(Some(item));
                        if (1..=100_000).contains(&n) && seen.insert(n) {
                            hl_nums.push(n.to_string());
                        }
                    }
                }
                let code = if !show_ln && hl_nums.is_empty() {
                    wrap_code_lines(&raw_code, 88)
                } else {
                    raw_code
                };
                let mut args = vec![typst_string(&lang), typst_string(&code)];
                if !title.is_empty() {
                    args.push(format!("title: {}", typst_string(title)));
                }
                if show_ln {
                    args.push("show-line-numbers: true".to_string());
                }
                if hl_nums.len() == 1 {
                    args.push(format!("highlight-lines: ({},)", hl_nums[0]));
                } else if hl_nums.len() > 1 {
                    args.push(format!("highlight-lines: ({})", hl_nums.join(", ")));
                }
                b.push_str(&format!("#df-codeblock({})\n\n", args.join(", ")));
            }
            "divider" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                b.push_str("#line(length: 100%, stroke: 0.75pt + rgb(\"#CBD5E1\"))\n\n");
            }
            "bulletList" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                self.write_list(b, doc, blk, false, 1, ctx);
                b.push('\n');
            }
            "orderedList" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let start = int_attr(&blk.attrs, "start", 1).max(1);
                self.write_list(b, doc, blk, true, start, ctx);
                b.push('\n');
            }
            "taskList" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                self.write_task_list(b, doc, blk, ctx);
                b.push('\n');
            }
            "drawingBlock" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                self.write_drawing_block(b, doc, blk, ctx);
            }
            "image" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                self.write_image(b, doc, blk, ctx);
            }
            "attachment" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let Some(asset) = blk.asset.as_ref().filter(|_| !blk.unavailable) else {
                    b.push_str(&format!(
                        "#df-card({}, [{}])\n\n",
                        typst_string(self.t("附件", "Attachment")),
                        escape_typst_markup(self.t("附件不可用", "Attachment unavailable"))
                    ));
                    return;
                };
                b.push_str(&format!(
                    "#df-card({}, [#raw({}, block: false); ({}, {})])\n\n",
                    typst_string(self.t("附件", "Attachment")),
                    typst_string(&asset.filename),
                    escape_typst_markup(&asset.media_type),
                    escape_typst_markup(&format_byte_size(asset.byte_size))
                ));
            }
            "table" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                self.write_table(b, doc, blk, ctx.enter_container());
            }
            "callout" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let raw_kind = blk.attrs.get("kind").and_then(Value::as_str).unwrap_or("");
                let kind = match raw_kind {
                    "info" | "tip" | "warning" | "danger" => raw_kind,
                    _ => "info",
                };
                let mut inner = String::new();
                self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container());
                let doc_locale = doc.locale.trim();
                if !doc_locale.is_empty() && typst_lang_code(doc_locale) != self.ro.locale {
                    b.push_str(&format!(
                        "#df-callout({}, title: {}, ",
                        typst_string(kind),
                        typst_string(callout_label(kind, doc_locale))
                    ));
                } else {
                    b.push_str(&format!("#df-callout({}, ", typst_string(kind)));
                }
                write_bracket_block(b, &inner, "");
                b.push_str(")\n\n");
            }
            "steps" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let child_ctx = ctx.enter_container();
                for (idx, step) in blk.content.iter().enumerate() {
                    let mut inner = String::new();
                    self.write_blocks(&mut inner, doc, &step.content, child_ctx);
                    let body = inner.trim();
                    let body_owned;
                    let body_str = if body.is_empty() {
                        body_owned = if self.ro.locale == "zh" {
                            format!("步骤 {}", idx + 1)
                        } else {
                            format!("Step {}", idx + 1)
                        };
                        body_owned.as_str()
                    } else {
                        body
                    };
                    b.push_str(&format!("#df-step({}, ", idx + 1));
                    write_bracket_block(b, body_str, "");
                    b.push_str(")\n\n");
                }
            }
            "tabs" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let child_ctx = ctx.enter_container();
                for tab in &blk.content {
                    let label = tab
                        .attrs
                        .get("label")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Tab");
                    let mut inner = String::new();
                    self.write_blocks(&mut inner, doc, &tab.content, child_ctx);
                    b.push_str(&format!("#df-tab({}, ", typst_string(label)));
                    write_bracket_block(b, &inner, "");
                    b.push_str(")\n\n");
                }
            }
            "details" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let summary = blk
                    .attrs
                    .get("summary")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| self.t("详情", "Details"));
                let mut inner = String::new();
                self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container());
                b.push_str(&format!("#df-details({}, ", typst_string(summary)));
                write_bracket_block(b, &inner, "");
                b.push_str(")\n\n");
            }
            "snippetRef" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                if blk.unavailable {
                    b.push_str(&format!(
                        "#df-card({}, [{}])\n\n",
                        typst_string(self.t("引用片段", "Snippet")),
                        escape_typst_markup(self.t("引用片段不可用", "Snippet unavailable"))
                    ));
                    return;
                }
                let snip_ctx = RenderCtx {
                    allow_labels: false,
                    ..ctx
                };
                self.write_blocks(b, doc, &blk.snippet_blocks, snip_ctx);
            }
            "documentRef" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                if blk.unavailable || blk.document_ref_blocks.is_empty() {
                    b.push_str(&format!(
                        "#df-card({}, [{}])\n\n",
                        typst_string(self.t("文档引用", "Document Reference")),
                        escape_typst_markup(self.t("引用内容不可用", "Referenced content unavailable"))
                    ));
                    return;
                }
                let title = if !blk.document_ref_title.is_empty() {
                    format!("{}{}", self.t("引用: ", "Reference: "), blk.document_ref_title)
                } else {
                    self.t("文档引用", "Document Reference").to_string()
                };
                let ref_ctx = RenderCtx {
                    allow_labels: false,
                    ..ctx
                };
                if ctx.container_depth >= MAX_STRUCTURAL_NESTING_DEPTH {
                    if !title.trim().is_empty() {
                        b.push_str(&format!(
                            "#text(weight: \"semibold\", fill: rgb(\"#334155\"))[{}]\n\n",
                            escape_typst_markup(&title)
                        ));
                    }
                    self.write_blocks(b, doc, &blk.document_ref_blocks, ref_ctx);
                    return;
                }
                let mut inner = String::new();
                self.write_blocks(&mut inner, doc, &blk.document_ref_blocks, ref_ctx.enter_container());
                b.push_str(&format!("#df-card({}, ", typst_string(&title)));
                write_bracket_block(b, &inner, "");
                b.push_str(")\n\n");
            }
            "apiRef" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let api_id = blk
                    .attrs
                    .get("apiDefinitionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let op_id = blk
                    .attrs
                    .get("operationId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let desc = if let Some(ref info) = blk.api_info {
                    let title = if info.title.is_empty() { api_id } else { &info.title };
                    let summary_suffix = if !info.summary.trim().is_empty() {
                        format!(" — {}", escape_typst_markup(info.summary.trim()))
                    } else {
                        String::new()
                    };
                    if !info.method.is_empty() && !info.path.is_empty() {
                        format!(
                            "{} (#raw({}, block: false)){summary_suffix}",
                            escape_typst_markup(title),
                            typst_string(&format!("{} {}", info.method, info.path))
                        )
                    } else if !op_id.is_empty() {
                        format!(
                            "{} (#raw({}, block: false)){summary_suffix}",
                            escape_typst_markup(title),
                            typst_string(op_id)
                        )
                    } else {
                        format!("{}{summary_suffix}", escape_typst_markup(title))
                    }
                } else if !op_id.is_empty() {
                    format!("#raw({}, block: false)", typst_string(&format!("{api_id}#{op_id}")))
                } else {
                    format!("#raw({}, block: false)", typst_string(api_id))
                };
                b.push_str(&format!(
                    "#df-card({}, [{desc}])\n\n",
                    typst_string(self.t("API 引用", "API Reference"))
                ));
            }
            "embed" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let provider = blk.attrs.get("provider").and_then(Value::as_str).unwrap_or("");
                let res_id = blk.attrs.get("resourceId").and_then(Value::as_str).unwrap_or("");
                let card = match provider {
                    "youtube" => Some((self.t("YouTube 视频", "YouTube Video"), format!("https://www.youtube.com/watch?v={res_id}"))),
                    "vimeo" => Some((self.t("Vimeo 视频", "Vimeo Video"), format!("https://vimeo.com/{res_id}"))),
                    "figma" => Some((self.t("Figma 设计", "Figma Design"), format!("https://www.figma.com/{res_id}"))),
                    "bilibili" => Some((self.t("Bilibili 视频", "Bilibili Video"), format!("https://www.bilibili.com/video/{res_id}"))),
                    "codesandbox" => Some((self.t("CodeSandbox 示例", "CodeSandbox Demo"), format!("https://codesandbox.io/s/{res_id}"))),
                    _ => None,
                };
                if let Some((label, href)) = card {
                    b.push_str(&format!(
                        "#df-card({}, [#link({})[{}]])\n\n",
                        typst_string(label),
                        typst_string(&href),
                        escape_typst_markup(&href)
                    ));
                } else {
                    b.push_str(&format!(
                        "#df-card({}, [{}])\n\n",
                        typst_string(self.t("嵌入内容", "Embed")),
                        escape_typst_markup(self.t("嵌入内容不可用", "Embed unavailable"))
                    ));
                }
            }
            "mathBlock" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let latex = blk.attrs.get("latex").and_then(Value::as_str).unwrap_or("");
                let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
                if is_supported_mitex_latex(latex).is_ok() {
                    self.uses_mitex = true;
                    self.active_block_mitex = true;
                    let expr = format!("mitex({})", typst_string(latex.trim()));
                    let align_tok = match align {
                        "left" => "left",
                        "right" => "right",
                        _ => "center",
                    };
                    b.push_str(&format!("#df-math-block({align_tok}, {expr})\n\n"));
                    return;
                }
                self.bundle.add_warning(
                    ExportWarningCode::MathDegraded,
                    "complex mathBlock degraded to monospace box in PDF",
                    &doc.document_id,
                );
                b.push_str(&format!(
                    "#df-codebox({}, {})\n\n",
                    typst_string(self.t("LaTeX 公式源码", "LaTeX Formula Source")),
                    typst_string(latex.trim())
                ));
            }
            "mermaidBlock" => {
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                if let Some(ref mr) = blk.mermaid_render
                    && let Some(rel) = self.mermaid_files.get(&mr.code_sha256).cloned()
                {
                    self.write_mermaid_image(b, blk, &rel, ctx);
                    return;
                }
                let code = blk
                    .attrs
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim_end_matches('\n');
                self.bundle.add_warning(
                    ExportWarningCode::MermaidDegraded,
                    "mermaidBlock exported as monospace diagram source card in PDF",
                    &doc.document_id,
                );
                b.push_str(&format!(
                    "#df-codebox({}, {})\n\n",
                    typst_string(self.t("Mermaid 图表源码", "Mermaid Diagram Source")),
                    typst_string(code)
                ));
            }
            "columns" => {
                let cols: Vec<&ResolvedBlock> = blk
                    .content
                    .iter()
                    .filter(|c| c.block_type == "column")
                    .collect();
                if cols.is_empty() {
                    return;
                }
                self.emit_block_anchor(b, doc, &blk.id, ctx.allow_labels);
                let gap_px = int_attr(&blk.attrs, "gap", 24).clamp(0, 64);
                let gutter_pt = (gap_px as f64) * 0.75;
                let tracks: Vec<String> = cols
                    .iter()
                    .map(|c| {
                        let w = int_attr(&c.attrs, "width", 0);
                        if w > 0 {
                            format!("{}fr", w.clamp(10, 90))
                        } else {
                            "1fr".to_string()
                        }
                    })
                    .collect();
                let child_ctx = ctx.enter_container();
                b.push_str(&format!(
                    "#block(above: 0.8em, below: 0.9em)[#grid(\n  columns: ({}),\n  column-gutter: {gutter_pt:.2}pt,\n  align: top,\n",
                    tracks.join(", ")
                ));
                for col in cols {
                    let mut inner = String::new();
                    self.write_blocks(&mut inner, doc, &col.content, child_ctx);
                    let body = inner.trim();
                    let body_str = if body.is_empty() { " " } else { body };
                    b.push_str("  ");
                    write_bracket_block(b, body_str, "  ");
                    b.push_str(",\n");
                }
                b.push_str(")]\n\n");
            }
            _ => {
                if !blk.content.is_empty() {
                    self.write_blocks(b, doc, &blk.content, ctx);
                }
            }
        }
    }

    fn emit_block_anchor(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        block_id: &str,
        allow_labels: bool,
    ) {
        if !allow_labels || block_id.is_empty() {
            return;
        }
        if let Some(lbl) = self.claim_label(&block_label(&doc.document_id, block_id)) {
            b.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }

    fn write_list(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ordered: bool,
        start: i32,
        ctx: RenderCtx,
    ) {
        if blk.content.is_empty() {
            return;
        }
        if ordered {
            b.push_str(&format!("#enum(start: {start},\n"));
        } else {
            b.push_str("#list(\n");
        }
        for item in &blk.content {
            let mut inner = String::new();
            self.write_blocks(&mut inner, doc, &item.content, ctx);
            let body = inner.trim();
            let body_str = if body.is_empty() { " " } else { body };
            b.push_str("  ");
            write_bracket_block(b, body_str, "  ");
            b.push_str(",\n");
        }
        b.push_str(")\n");
    }

    fn write_task_list(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        if blk.content.is_empty() {
            return;
        }
        b.push_str("#list(marker: none,\n");
        for item in &blk.content {
            let checked = item
                .attrs
                .get("checked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let sym = if checked { "☑" } else { "☐" };
            let mut inner = String::new();
            self.write_blocks(&mut inner, doc, &item.content, ctx);
            let trimmed = inner.trim();
            let body = if trimmed.is_empty() {
                sym.to_string()
            } else {
                format!("{sym} {trimmed}")
            };
            b.push_str("  ");
            write_bracket_block(b, &body, "  ");
            b.push_str(",\n");
        }
        b.push_str(")\n");
    }

    fn write_image(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        let alt = effective_image_alt_text(blk);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let unavailable_card = |out: &mut String, locale: &str| {
            let label = if alt.trim().is_empty() {
                localized_text(locale, "图片不可用", "Image unavailable").to_string()
            } else {
                format!(
                    "{}{}",
                    localized_text(locale, "图片不可用: ", "Image unavailable: "),
                    alt.trim()
                )
            };
            out.push_str(&format!(
                "#df-card({}, [{}])\n\n",
                typst_string(localized_text(locale, "图片", "Image")),
                escape_typst_markup(&label)
            ));
        };

        if blk.unavailable || blk.asset.is_none() {
            unavailable_card(b, &self.ro.locale);
            return;
        }
        let asset_id = &blk.asset.as_ref().unwrap().asset_id;
        let Some(rel_path) = self.asset_files.get(asset_id).filter(|s| !s.is_empty()) else {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                "image asset invalid or unsupported during PDF export",
                &doc.document_id,
            );
            unavailable_card(b, &self.ro.locale);
            return;
        };
        let abs_path = root_abs_path(rel_path);
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "left",
        };
        let req_w = int_attr(&blk.attrs, "width", 0);
        let req_h = int_attr(&blk.attrs, "height", 0);
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let req_w_arg = if req_w > 0 {
                format!("{}pt", (req_w * 3 / 4).clamp(24, 440))
            } else {
                "none".to_string()
            };
            let req_h_arg = if req_h > 0 {
                format!("{}pt", (req_h * 3 / 4).clamp(24, 480))
            } else {
                "none".to_string()
            };
            let cap_arg = if !alt.trim().is_empty() {
                format!("[{}]", escape_typst_markup(&alt))
            } else {
                "none".to_string()
            };
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, caption: {cap_arg})\n\n",
                typst_string(&abs_path)
            ));
            return;
        }

        let img_expr = if req_w == 0 && req_h == 0 {
            format!("box(width: auto, image({}, fit: \"contain\"))", typst_string(&abs_path))
        } else {
            let mut img_args = vec![typst_string(&abs_path)];
            if req_w > 0 {
                let raw_w = (req_w * 3 / 4).max(24);
                let w_pt = raw_w.min(460);
                img_args.push(format!("width: {w_pt}pt"));
                if req_h > 0 {
                    let raw_h = (req_h * 3 / 4).max(24);
                    let h_pt = ((raw_h as i64 * w_pt as i64 / raw_w as i64) as i32).clamp(24, 620);
                    img_args.push(format!("height: {h_pt}pt"));
                }
            } else {
                img_args.push("width: auto".to_string());
                if req_h > 0 {
                    let h_pt = (req_h * 3 / 4).clamp(24, 620);
                    img_args.push(format!("height: {h_pt}pt"));
                }
            }
            format!("box(width: auto, image({}))", img_args.join(", "))
        };

        if !alt.trim().is_empty() {
            b.push_str(&format!(
                "#df-figure({typ_align}, {img_expr}, [{}])\n\n",
                escape_typst_markup(&alt)
            ));
        } else {
            b.push_str(&format!(
                "#block(above: 0.85em, below: 0.95em, width: 100%, align({typ_align}, {img_expr}))\n\n"
            ));
        }
    }

    fn write_drawing_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        let title = effective_drawing_title(blk);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "center",
        };
        let rel_path = if !blk.unavailable
            && let Some(ref dr) = blk.drawing
        {
            self.drawing_files
                .get(&drawing_key(&dr.drawing_id, dr.version))
                .cloned()
                .unwrap_or_default()
        } else {
            String::new()
        };
        if rel_path.is_empty() {
            self.bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                "drawing block unavailable during PDF export",
                &doc.document_id,
            );
            let label = if title.trim().is_empty() {
                self.t("画板不可用", "Drawing unavailable").to_string()
            } else {
                format!("{}{}", self.t("画板不可用: ", "Drawing unavailable: "), title.trim())
            };
            b.push_str(&format!(
                "#df-card({}, [{}])\n\n",
                typst_string(self.t("画板", "Drawing")),
                escape_typst_markup(&label)
            ));
            return;
        }
        let abs_path = root_abs_path(&rel_path);
        let dr = blk.drawing.as_ref().unwrap();
        let req_w = int_attr(&blk.attrs, "width", 0);
        let (nat_w, nat_h) = (dr.width_px, dr.height_px);
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let (mut req_w_arg, mut req_h_arg) = ("none".to_string(), "none".to_string());
            if req_w > 0 {
                let w_pt = (req_w * 3 / 4).clamp(24, 440);
                if nat_w > 0 && nat_h > 0 && (w_pt as i64 * nat_h as i64 / nat_w as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            } else if nat_w > 0 && nat_h > 0 {
                let w_pt = (nat_w * 3 / 4).clamp(48, 440);
                if (w_pt as i64 * nat_h as i64 / nat_w as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            }
            let cap_arg = if !title.is_empty() {
                format!("[{}]", escape_typst_markup(&title))
            } else {
                "none".to_string()
            };
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, caption: {cap_arg}, keep-together: true)\n\n",
                typst_string(&abs_path)
            ));
            return;
        }
        let size_args = if req_w > 0 {
            let w_pt = (req_w * 3 / 4).clamp(24, 460);
            if nat_w > 0 && nat_h > 0 && (w_pt as i64 * nat_h as i64 / nat_w as i64) > 620 {
                ", height: 620pt, fit: \"contain\"".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else if nat_w > 0 && nat_h > 0 {
            let w_pt = (nat_w * 3 / 4).clamp(48, 460);
            if (w_pt as i64 * nat_h as i64 / nat_w as i64) > 620 {
                ", height: 620pt, fit: \"contain\"".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else {
            ", fit: \"contain\"".to_string()
        };
        let img_expr = format!(
            "box(width: auto, image({}{size_args}))",
            typst_string(&abs_path)
        );
        if !title.is_empty() {
            b.push_str(&format!(
                "#df-figure({typ_align}, {img_expr}, [{}])\n\n",
                escape_typst_markup(&title)
            ));
        } else {
            b.push_str(&format!(
                "#block(above: 0.85em, below: 0.95em, width: 100%, breakable: false, align({typ_align}, {img_expr}))\n\n"
            ));
        }
    }

    fn write_mermaid_image(
        &mut self,
        b: &mut String,
        blk: &ResolvedBlock,
        rel_path: &str,
        ctx: RenderCtx,
    ) {
        let abs_path = root_abs_path(rel_path);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let typ_align = match align {
            "left" | "center" | "right" => align,
            _ => "center",
        };
        let mr = blk.mermaid_render.as_ref();
        if ctx.in_table_cell || ctx.container_depth > 0 {
            let (mut req_w_arg, mut req_h_arg) = ("none".to_string(), "none".to_string());
            if let Some(m) = mr
                && m.width_px > 0
                && m.height_px > 0
            {
                let w_pt = (m.width_px * 3 / 8).clamp(60, 440);
                if (w_pt as i64 * m.height_px as i64 / m.width_px as i64) > 480 {
                    req_h_arg = "480pt".to_string();
                } else {
                    req_w_arg = format!("{w_pt}pt");
                }
            }
            b.push_str(&format!(
                "#df-nested-media({typ_align}, {}, req-w: {req_w_arg}, req-h: {req_h_arg}, keep-together: true)\n\n",
                typst_string(&abs_path)
            ));
            return;
        }
        let size_args = if let Some(m) = mr
            && m.width_px > 0
            && m.height_px > 0
        {
            let w_pt = (m.width_px * 3 / 8).clamp(60, 460);
            if (w_pt as i64 * m.height_px as i64 / m.width_px as i64) > 620 {
                ", height: 620pt".to_string()
            } else {
                format!(", width: {w_pt}pt")
            }
        } else {
            ", fit: \"contain\"".to_string()
        };
        let img_expr = format!(
            "box(width: auto, image({}{size_args}))",
            typst_string(&abs_path)
        );
        b.push_str(&format!(
            "#block(above: 0.85em, below: 0.95em, width: 100%, breakable: false, align({typ_align}, {img_expr}))\n\n"
        ));
    }

    fn write_table(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
    ) {
        let rows = &blk.content;
        if rows.is_empty() {
            return;
        }
        let header_row_count = table_header_row_count(rows);
        let (max_cols, placements, occupied) = compute_table_layout(rows, header_row_count);

        let mut col_weights = vec![0i32; max_cols];
        for row_ps in &placements {
            for p in row_ps {
                if let Some(raw_widths) = p.cell.attrs.get("colwidth").and_then(Value::as_array) {
                    for dc in 0..p.colspan.min(raw_widths.len()) {
                        let w = int_from_value(Some(&raw_widths[dc]));
                        if w > 0 && p.col + dc < max_cols && col_weights[p.col + dc] == 0 {
                            col_weights[p.col + dc] = w;
                        }
                    }
                }
            }
        }
        let (known_sum, known_cols): (i32, usize) = col_weights
            .iter()
            .filter(|&&w| w > 0)
            .fold((0, 0), |(s, c), &w| (s + w, c + 1));
        let all_sized = known_cols == max_cols && max_cols > 0;
        if known_cols > 0 {
            let fallback = (known_sum / known_cols as i32).max(1);
            for w in &mut col_weights {
                if *w == 0 {
                    *w = fallback;
                }
            }
        }
        let total_px: i32 = col_weights.iter().copied().sum();
        let col_spec: Vec<String> = col_weights
            .iter()
            .map(|&w| if w > 0 { format!("{w}fr") } else { "1fr".to_string() })
            .collect();

        let border_style = str_attr(&blk.attrs, "borderStyle", "solid");
        let border_width_pt = (int_attr(&blk.attrs, "borderWidth", 1).max(1) as f64) * 0.6;
        let border_color_hex = blend_hex_on_white(
            str_attr(&blk.attrs, "borderColor", "#CBD5E1"),
            int_attr(&blk.attrs, "borderOpacity", 100),
        );
        let tbl_stroke = if border_style == "none" {
            "none".to_string()
        } else {
            format!("{border_width_pt:.2}pt + rgb(\"#{border_color_hex}\")")
        };

        let use_sized_wrapper = all_sized && total_px > 0;
        if use_sized_wrapper {
            b.push_str(&format!(
                "#df-sized-table({:.2}pt, table(\n  columns: ({}),\n  inset: 6pt,\n  stroke: {tbl_stroke},\n  align: left + top,\n",
                (total_px as f64) * 0.75,
                col_spec.join(", ")
            ));
        } else {
            b.push_str(&format!(
                "#table(\n  columns: ({}),\n  inset: 6pt,\n  stroke: {tbl_stroke},\n  align: left + top,\n",
                col_spec.join(", ")
            ));
        }

        let emit_row = |this: &mut Self, out: &mut String, r_idx: usize, indent: &str| {
            let mut c_idx = 0usize;
            for p in &placements[r_idx] {
                let cell = &p.cell;
                let mut args = Vec::new();
                if p.colspan > 1 {
                    args.push(format!("colspan: {}", p.colspan));
                }
                if p.rowspan > 1 {
                    args.push(format!("rowspan: {}", p.rowspan));
                }
                if let Some(bg) = cell
                    .attrs
                    .get("backgroundColor")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let fill_hex =
                        blend_hex_on_white(bg, int_attr(&cell.attrs, "backgroundOpacity", 100));
                    args.push(format!("fill: rgb(\"#{fill_hex}\")"));
                } else if cell.block_type == "tableHeader" {
                    args.push("fill: rgb(\"#F1F5F9\")".to_string());
                }
                if let Some(align) = cell.attrs.get("align").and_then(Value::as_str)
                    && matches!(align, "left" | "center" | "right")
                {
                    args.push(format!("align: {align} + top"));
                }
                let mut cell_ctx = ctx.enter_table_cell();
                if r_idx < header_row_count {
                    // Repeating table.header forbids <blk-...> label declarations.
                    cell_ctx.allow_labels = false;
                }
                let mut cell_body = String::new();
                this.write_blocks(&mut cell_body, doc, &cell.content, cell_ctx);
                let mut body_str = cell_body.trim().to_string();
                if cell.block_type == "tableHeader" && !body_str.is_empty() {
                    body_str = format!("#set text(weight: \"bold\"); {body_str}");
                }
                if !args.is_empty() {
                    out.push_str(&format!("{indent}  table.cell({})", args.join(", ")));
                } else {
                    out.push_str(&format!("{indent}  "));
                }
                write_bracket_block(out, &body_str, &format!("{indent}  "));
                out.push_str(",\n");
                c_idx = p.col + p.colspan;
            }
            while c_idx < max_cols {
                if !occupied.contains(&(r_idx, c_idx)) {
                    out.push_str(&format!("{indent}  [],\n"));
                }
                c_idx += 1;
            }
        };

        if header_row_count > 0 {
            b.push_str("  table.header(\n    repeat: true,\n");
            for r_idx in 0..header_row_count {
                emit_row(self, b, r_idx, "  ");
            }
            b.push_str("  ),\n");
        }
        for r_idx in header_row_count..rows.len() {
            emit_row(self, b, r_idx, "");
        }
        if use_sized_wrapper {
            b.push_str("))\n\n");
        } else {
            b.push_str(")\n\n");
        }
    }

    fn render_inlines(&mut self, doc: &ExportNode, inlines: &[ResolvedInline]) -> String {
        if inlines.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        for inl in inlines {
            match inl.inline_type.as_str() {
                "hardBreak" => out.push_str("#linebreak();"),
                "mention" => {
                    let name = if inl.display_name.is_empty() {
                        &inl.user_id
                    } else {
                        &inl.display_name
                    };
                    out.push_str(&format!(
                        "#text(weight: \"semibold\", fill: rgb(\"#1D4ED8\"))[\\@{}];",
                        escape_typst_markup(name)
                    ));
                }
                "inlineMath" => {
                    if is_supported_mitex_latex(&inl.latex).is_ok() {
                        self.uses_mitex = true;
                        self.active_block_mitex = true;
                        out.push_str(&format!("#mi({});", typst_string(inl.latex.trim())));
                    } else {
                        self.bundle.add_warning(
                            ExportWarningCode::MathDegraded,
                            "complex inlineMath degraded to monospace text in PDF",
                            &doc.document_id,
                        );
                        out.push_str(&format!(
                            "#raw({}, block: false);",
                            typst_string(inl.latex.trim())
                        ));
                    }
                }
                "text" => {
                    if !inl.text.is_empty() {
                        out.push_str(&self.render_text_run(doc, &inl.text, &inl.marks));
                    }
                }
                _ => {}
            }
        }
        escape_linebreak_ordered_lists(&out)
    }

    fn render_text_run(
        &mut self,
        doc: &ExportNode,
        text: &str,
        marks: &[ResolvedMark],
    ) -> String {
        let has_code = marks.iter().any(|m| m.mark_type == "code");
        let mut out = if has_code {
            format!("#raw({}, block: false)", typst_string(text))
        } else {
            escape_typst_markup(text)
        };
        for m in marks {
            match m.mark_type.as_str() {
                "code" => {}
                "bold" | "strong" => out = format!("#strong[{out}]"),
                "italic" | "em" => out = format!("#emph[{out}]"),
                "underline" => out = format!("#underline[{out}]"),
                "sub" => out = format!("#sub[{out}]"),
                "sup" => out = format!("#super[{out}]"),
                "strike" => out = format!("#strike[{out}]"),
                "highlight" => {
                    let fill = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                        .map(normalize_hex_color)
                        .unwrap_or_else(|| "#FEF08A".to_string());
                    out = format!("#highlight(fill: rgb({}))[{out}]", typst_string(&fill));
                }
                "textStyle" => {
                    let mut style_args = Vec::new();
                    if let Some(c) = m
                        .attrs
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| is_safe_hex_color(c))
                    {
                        style_args.push(format!("fill: rgb({})", typst_string(&normalize_hex_color(c))));
                    }
                    let sz = int_attr(&m.attrs, "fontSize", 0);
                    if (8..=72).contains(&sz) {
                        let pt = (sz as f64) * self.body_size_pt() / EDITOR_DEFAULT_FONT_SIZE_PX;
                        style_args.push(format!("size: {pt:.2}pt"));
                    }
                    if !style_args.is_empty() {
                        out = format!("#text({})[{out}]", style_args.join(", "));
                    }
                }
                "link" => {
                    let href = m.attrs.get("href").and_then(Value::as_str).unwrap_or("");
                    if let Some(target_id) = parse_internal_anchor_href(href) {
                        if let Some(lbl) = self.resolve_local_block_label(doc, target_id) {
                            self.referenced_labels.insert(lbl.clone());
                            out = format!("#link(<{lbl}>)[{out}]");
                        }
                    } else if is_safe_external_href(href) {
                        out = format!("#link({})[{out}]", typst_string(href));
                    }
                }
                "documentLink" => {
                    if let Some(target) = doc.lookup_link_target(&m.attrs)
                        && target.in_scope
                        && let Some(lbl) = self.resolve_link_label(target)
                    {
                        self.referenced_labels.insert(lbl.clone());
                        out = format!("#link(<{lbl}>)[{out}]");
                    }
                }
                _ => {}
            }
        }
        if out.starts_with('#') {
            out.push(';');
        }
        out
    }

    fn body_size_pt(&self) -> f64 {
        if self.ro.template == PdfTemplate::CompactPrint.as_str() {
            9.5
        } else {
            10.5
        }
    }

    fn resolve_local_block_label(&self, doc: &ExportNode, target_id: &str) -> Option<String> {
        let block_set = self.direct_block.get(&doc.document_id)?;
        if block_set.is_empty() {
            return None;
        }
        let resolved_id = if block_set.contains(target_id) {
            target_id.to_string()
        } else {
            let decoded = percent_decode_str(target_id).decode_utf8().ok()?.into_owned();
            if !decoded.is_empty() && block_set.contains(&decoded) {
                decoded
            } else {
                return None;
            }
        };
        Some(block_label(&doc.document_id, &resolved_id))
    }

    fn resolve_link_label(&self, target: &LinkTarget) -> Option<String> {
        let target_doc_id = if !target.document_id.is_empty() {
            target.document_id.as_str()
        } else if let Some(idx) = target.target_doc_index {
            self.bundle.ordered_docs.get(idx)?.document_id.as_str()
        } else {
            return None;
        };
        if !self.doc_index_map.contains_key(target_doc_id) {
            return None;
        }
        if !target.block_id.is_empty()
            && self
                .direct_block
                .get(target_doc_id)
                .is_some_and(|set| set.contains(&target.block_id))
        {
            return Some(block_label(target_doc_id, &target.block_id));
        }
        Some(doc_label(target_doc_id))
    }
}

fn write_with_align_and_indent(b: &mut String, expr: &str, align: &str, indent_level: i32) {
    let safe_wrap = |s: &str| -> String {
        if has_trailing_odd_backslashes(s) {
            format!("{s}\\")
        } else {
            s.to_string()
        }
    };
    let padded = if indent_level > 0 {
        format!("#pad(left: {}pt)[{}]", indent_level * 16, safe_wrap(expr))
    } else {
        expr.to_string()
    };
    match align {
        "center" | "right" | "left" => {
            b.push_str(&format!("#align({align})[{}]", safe_wrap(&padded)));
        }
        _ => b.push_str(&padded),
    }
}

fn build_attachment_lines(entries: &[StagedAttachmentEntry]) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for entry in entries {
        let abs_path = root_abs_path(&entry.rel_path);
        if abs_path.is_empty() {
            continue;
        }
        let mut args = vec![typst_string(&abs_path)];
        let desc = entry.filename.trim();
        if !desc.is_empty() {
            args.push(format!("description: {}", typst_string(desc)));
        }
        let mime_type = sanitize_typst_mime_type(&entry.media_type);
        if !mime_type.is_empty() {
            args.push(format!("mime-type: {}", typst_string(&mime_type)));
        }
        args.push(r#"relationship: "supplement""#.to_string());
        out.push_str(&format!("#pdf.attach({})\n", args.join(", ")));
    }
    out.push('\n');
    out
}

fn build_main_typst(ro: &ResolvedOptions, attachment_lines: &str, body: &str) -> String {
    let entry_func = if ro.entry_func.is_empty() {
        "docfabric-handbook"
    } else {
        ro.entry_func.as_str()
    };
    let mut out = String::new();
    out.push_str("// Generated by DocFabric Typst Publisher (ADR-061)\n");
    if ro.has_base_template {
        out.push_str("#import \"/template-base.typ\": *\n");
    }
    out.push_str("#import \"/template.typ\": *\n\n");
    out.push_str(&format!("#show: {entry_func}.with(\n"));
    out.push_str(&format!("  template: {},\n", typst_string(&ro.template)));
    out.push_str(&format!("  paper: {},\n", typst_string(&ro.paper)));
    out.push_str(&format!("  include-cover: {},\n", ro.include_cover));
    out.push_str(&format!("  cover-title: {},\n", typst_string(&ro.cover_title)));
    out.push_str(&format!(
        "  cover-subtitle: {},\n",
        typst_string(&ro.cover_subtitle)
    ));
    let abs_logo = root_abs_path(&ro.cover_logo_path);
    if !abs_logo.is_empty() {
        out.push_str(&format!("  cover-logo: {},\n", typst_string(&abs_logo)));
    } else {
        out.push_str("  cover-logo: none,\n");
    }
    let abs_img = root_abs_path(&ro.cover_image_path);
    if !abs_img.is_empty() {
        out.push_str(&format!("  cover-image: {},\n", typst_string(&abs_img)));
    } else {
        out.push_str("  cover-image: none,\n");
    }
    out.push_str(&format!("  cover-footer: {},\n", typst_string(&ro.cover_footer)));
    out.push_str(&format!("  cover-date: {},\n", typst_string(&ro.cover_date)));
    out.push_str(&format!("  accent-color: {},\n", typst_string(&ro.accent_color)));
    out.push_str(&format!("  locale: {},\n", typst_string(&ro.locale)));
    out.push_str(&format!("  include-toc: {},\n", ro.include_toc));
    out.push_str(&format!("  toc-depth: {},\n", ro.toc_depth));
    out.push_str(&format!("  number-sections: {},\n", ro.number_sections));
    out.push_str(&format!("  header-text: {},\n", typst_string(&ro.header_text)));
    out.push_str(&format!("  footer-text: {},\n", typst_string(&ro.footer_text)));
    if let Some(ref th) = ro.theme {
        out.push_str(&format!("  theme: {},\n", render_theme_dict(Some(th))));
    }
    out.push_str(")\n\n");
    if !attachment_lines.is_empty() {
        out.push_str(attachment_lines);
    }
    out.push_str(body);
    out
}

struct TableCellPlacement<'a> {
    cell: &'a ResolvedBlock,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

fn compute_table_layout<'a>(
    rows: &'a [ResolvedBlock],
    header_row_count: usize,
) -> (usize, Vec<Vec<TableCellPlacement<'a>>>, HashSet<(usize, usize)>) {
    let mut max_cols = 0usize;
    let mut occupied: HashSet<(usize, usize)> = HashSet::new();
    let mut placements = Vec::with_capacity(rows.len());
    for (r_idx, row) in rows.iter().enumerate() {
        let row_end = if r_idx < header_row_count {
            header_row_count
        } else {
            rows.len()
        };
        let mut c_idx = 0usize;
        let mut row_ps = Vec::with_capacity(row.content.len());
        for cell in &row.content {
            while occupied.contains(&(r_idx, c_idx)) {
                c_idx += 1;
            }
            let raw_colspan = int_attr(&cell.attrs, "colspan", 1).clamp(1, 64) as usize;
            let raw_rowspan = int_attr(&cell.attrs, "rowspan", 1).max(1) as usize;
            let rowspan = if r_idx + raw_rowspan > row_end {
                (row_end - r_idx).max(1)
            } else {
                raw_rowspan
            };
            let mut avail_colspan = 1usize;
            while avail_colspan < raw_colspan && !occupied.contains(&(r_idx, c_idx + avail_colspan)) {
                avail_colspan += 1;
            }
            for dr in 0..rowspan {
                for dc in 0..avail_colspan {
                    occupied.insert((r_idx + dr, c_idx + dc));
                }
            }
            row_ps.push(TableCellPlacement {
                cell,
                col: c_idx,
                colspan: avail_colspan,
                rowspan,
            });
            max_cols = max_cols.max(c_idx + avail_colspan);
            c_idx += avail_colspan;
        }
        placements.push(row_ps);
    }
    (max_cols.max(1), placements, occupied)
}

fn table_header_row_count(rows: &[ResolvedBlock]) -> usize {
    let mut count = 0usize;
    for row in rows {
        if !row.content.is_empty() && row.content.iter().any(|c| c.block_type == "tableHeader") {
            count += 1;
        } else {
            break;
        }
    }
    count
}

fn parse_internal_anchor_href(href: &str) -> Option<&str> {
    let target = href.trim().strip_prefix('#')?.trim();
    if target.is_empty() {
        None
    } else {
        Some(target)
    }
}

fn collect_direct_block_ids(blocks: &[ResolvedBlock], set: &mut HashSet<String>) {
    for blk in blocks {
        if blk.block_type == "columns"
            && !blk.content.iter().any(|c| c.block_type == "column")
        {
            continue;
        }
        if !blk.id.is_empty() && is_labelled_block_type(&blk.block_type) {
            set.insert(blk.id.clone());
        }
        match blk.block_type.as_str() {
            "snippetRef" | "documentRef" | "heading" | "paragraph" | "codeBlock" | "divider"
            | "image" | "drawingBlock" | "attachment" | "apiRef" | "embed" | "mathBlock"
            | "mermaidBlock" => continue,
            "columns" => {
                for c in &blk.content {
                    if c.block_type == "column" && !c.content.is_empty() {
                        collect_direct_block_ids(&c.content, set);
                    }
                }
            }
            "bulletList" | "orderedList" | "taskList" | "steps" | "tabs" => {
                for item in &blk.content {
                    if !item.content.is_empty() {
                        collect_direct_block_ids(&item.content, set);
                    }
                }
            }
            "table" => {
                let header_rows = table_header_row_count(&blk.content);
                for row in &blk.content[header_rows..] {
                    for cell in &row.content {
                        if !cell.content.is_empty() {
                            collect_direct_block_ids(&cell.content, set);
                        }
                    }
                }
            }
            _ => {
                if !blk.content.is_empty() {
                    collect_direct_block_ids(&blk.content, set);
                }
            }
        }
    }
}

fn is_labelled_block_type(block_type: &str) -> bool {
    matches!(
        block_type,
        "heading"
            | "paragraph"
            | "blockquote"
            | "codeBlock"
            | "divider"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "image"
            | "attachment"
            | "table"
            | "callout"
            | "steps"
            | "tabs"
            | "details"
            | "columns"
            | "snippetRef"
            | "documentRef"
            | "apiRef"
            | "embed"
            | "mathBlock"
            | "mermaidBlock"
            | "drawingBlock"
    )
}

fn sanitize_doc_filename_part(doc_id: &str) -> String {
    let part = sanitize_label_part(doc_id);
    if part.len() > 48 {
        let trimmed = part[..48].trim_end_matches(['-', '_']);
        if trimmed.is_empty() {
            "doc".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        part
    }
}

fn doc_file_header(uses_mitex: bool, has_base_template: bool) -> String {
    let mut out = String::new();
    if has_base_template {
        out.push_str("#import \"/template-base.typ\": *\n");
    }
    out.push_str("#import \"/template.typ\": *\n");
    if uses_mitex {
        out.push_str("#import \"@preview/mitex:0.2.7\": mitex, mi\n");
    }
    out.push('\n');
    out
}

fn assemble_doc_file_source(
    block_sources: &[String],
    block_meta: &[BlockLineRange],
    doc_uses_mitex: bool,
    has_base_template: bool,
) -> (String, Vec<BlockLineRange>) {
    let header = doc_file_header(doc_uses_mitex, has_base_template);
    let mut doc_buf = String::from(&header);
    let mut cur_line = 1 + header.bytes().filter(|&b| b == b'\n').count();
    let mut ranges = Vec::with_capacity(block_sources.len());

    for (i, src) in block_sources.iter().enumerate() {
        let mut meta = block_meta.get(i).cloned().unwrap_or_default();
        meta.block_idx = i;
        if src.is_empty() {
            meta.start_line = 0;
            meta.end_line = 0;
            ranges.push(meta);
            continue;
        }
        let newlines = src.bytes().filter(|&b| b == b'\n').count();
        meta.start_line = cur_line;
        if src.ends_with('\n') {
            meta.end_line = cur_line + newlines - 1;
            doc_buf.push_str(src);
            cur_line += newlines;
        } else {
            meta.end_line = cur_line + newlines;
            doc_buf.push_str(src);
            doc_buf.push('\n');
            cur_line += newlines + 1;
        }
        ranges.push(meta);
    }
    (doc_buf, ranges)
}

fn classify_block_hazards(blk: &ResolvedBlock) -> (bool, bool, bool, bool) {
    let mut has_math = blk.block_type == "mathBlock";
    let mut has_media = matches!(blk.block_type.as_str(), "image" | "drawingBlock" | "mermaidBlock");
    let has_table = blk.block_type == "table";
    let mut is_container = matches!(
        blk.block_type.as_str(),
        "table"
            | "blockquote"
            | "callout"
            | "steps"
            | "tabs"
            | "details"
            | "columns"
            | "column"
            | "documentRef"
            | "snippetRef"
            | "bulletList"
            | "orderedList"
            | "taskList"
            | "listItem"
    );
    if blk.inlines.iter().any(|i| i.inline_type == "inlineMath") {
        has_math = true;
    }
    let mut merged_table = has_table;
    for child in blk
        .content
        .iter()
        .chain(&blk.snippet_blocks)
        .chain(&blk.document_ref_blocks)
    {
        let (m, med, tbl, cont) = classify_block_hazards(child);
        has_math |= m;
        has_media |= med;
        merged_table |= tbl;
        is_container |= cont;
    }
    (has_math, has_media, merged_table, is_container)
}

/// Re-renders a `DocFile` with selected block indices degraded to safe plain-text
/// cards while preserving all declared `<blk-...>` anchors.
pub fn render_doc_file_with_degraded_blocks(
    df: &DocFile,
    degraded: &HashSet<usize>,
    locale: &str,
    has_base_template: bool,
) -> (String, Vec<BlockLineRange>) {
    let doc_uses_mitex = df
        .block_ranges
        .iter()
        .enumerate()
        .any(|(i, m)| !degraded.contains(&i) && m.uses_mitex);
    let mut sources = Vec::with_capacity(df.block_sources.len());
    let mut metas = Vec::with_capacity(df.block_ranges.len());
    for (i, src) in df.block_sources.iter().enumerate() {
        let mut meta = df.block_ranges.get(i).cloned().unwrap_or_default();
        if degraded.contains(&i) {
            let empty = ResolvedBlock::default();
            let blk = df.prepared_blocks.get(i).unwrap_or(&empty);
            sources.push(render_degraded_block_typst(blk, &meta.declared_labels, locale));
            meta.uses_mitex = false;
        } else {
            sources.push(src.clone());
        }
        metas.push(meta);
    }
    assemble_doc_file_source(&sources, &metas, doc_uses_mitex, has_base_template)
}

fn render_degraded_block_typst(
    blk: &ResolvedBlock,
    declared_labels: &[String],
    locale: &str,
) -> String {
    let mut out = String::new();
    for lbl in declared_labels {
        if !lbl.is_empty() {
            out.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }
    let title = localized_text(locale, "内容块已简化展示", "Simplified Content");
    let notice = localized_text(
        locale,
        "该内容块因 PDF 排版兼容问题已简化展示。",
        "This content block was simplified due to PDF layout compatibility.",
    );
    let mut card_body = format!(
        "#text(size: 8.5pt, fill: rgb(\"#475569\"), {})",
        typst_string(notice)
    );
    for line in extract_safe_plain_text_from_block(blk, locale)
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(12)
    {
        card_body.push_str("\n#v(3pt)\n");
        card_body.push_str(&format!(
            "#text({})",
            typst_string(&truncate_with_ellipsis(&line, 500))
        ));
    }
    out.push_str(&format!("#df-card({}, ", typst_string(title)));
    write_bracket_block(&mut out, &card_body, "");
    out.push_str(")\n\n");
    out
}

/// Renders an entire `DocFile` as safe plain text while keeping referenced `<blk-...>` anchors.
pub fn render_degraded_document_plain_text(
    df: &DocFile,
    referenced_labels: &HashSet<String>,
    locale: &str,
    has_base_template: bool,
) -> String {
    let mut out = doc_file_header(false, has_base_template);
    for lbl in &df.declared_labels {
        if !lbl.is_empty() && referenced_labels.contains(lbl) {
            out.push_str(&format!("#metadata(\"blk\") <{lbl}>\n"));
        }
    }
    let title = localized_text(locale, "兼容展示提示", "Compatibility Notice");
    let notice = localized_text(
        locale,
        "本文档正文因 PDF 排版兼容问题已降级为纯文本安全展示。",
        "This document body was rendered as plain text due to PDF layout compatibility.",
    );
    out.push_str(&format!(
        "#df-card({}, [#text({})])\n\n",
        typst_string(title),
        typst_string(notice)
    ));
    for blk in &df.prepared_blocks {
        for para in extract_safe_plain_text_from_block(blk, locale) {
            let trimmed = para.trim();
            if !trimmed.is_empty() {
                out.push_str(&format!("#text({})\n\n", typst_string(trimmed)));
            }
        }
    }
    out
}

fn extract_safe_plain_text_from_block(blk: &ResolvedBlock, locale: &str) -> Vec<String> {
    match blk.block_type.as_str() {
        "heading" | "paragraph" => {
            let line = extract_safe_inline_plain_text(&blk.inlines);
            if line.is_empty() { vec![] } else { vec![line] }
        }
        "codeBlock" => {
            let joined: Vec<&str> = blk
                .inlines
                .iter()
                .filter(|i| !i.text.trim().is_empty())
                .map(|i| i.text.as_str())
                .collect();
            if joined.is_empty() {
                vec![]
            } else {
                vec![joined.join("\n")]
            }
        }
        "mathBlock" => blk
            .attrs
            .get("latex")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        "mermaidBlock" => blk
            .attrs
            .get("code")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        "image" => {
            if blk.unavailable || blk.asset.is_none() {
                return vec![localized_text(locale, "图片不可用", "Image unavailable").to_string()];
            }
            let alt = effective_image_alt_text(blk);
            if !alt.trim().is_empty() {
                vec![format!("{}{}", localized_text(locale, "图片: ", "Image: "), alt.trim())]
            } else {
                vec![localized_text(locale, "图片", "Image").to_string()]
            }
        }
        "drawingBlock" => {
            if blk.unavailable || blk.drawing.is_none() {
                return vec![localized_text(locale, "画板不可用", "Drawing unavailable").to_string()];
            }
            let title = effective_drawing_title(blk);
            if !title.trim().is_empty() {
                vec![format!("{}{}", localized_text(locale, "画板: ", "Drawing: "), title.trim())]
            } else {
                vec![localized_text(locale, "画板", "Drawing").to_string()]
            }
        }
        "attachment" => {
            let Some(asset) = blk.asset.as_ref().filter(|_| !blk.unavailable) else {
                return vec![localized_text(locale, "附件不可用", "Attachment unavailable").to_string()];
            };
            if !asset.filename.trim().is_empty() {
                vec![format!(
                    "{}{}",
                    localized_text(locale, "附件: ", "Attachment: "),
                    asset.filename.trim()
                )]
            } else {
                vec![localized_text(locale, "附件", "Attachment").to_string()]
            }
        }
        "snippetRef" => {
            if blk.unavailable {
                vec![localized_text(locale, "引用片段不可用", "Snippet unavailable").to_string()]
            } else {
                blk.snippet_blocks
                    .iter()
                    .flat_map(|c| extract_safe_plain_text_from_block(c, locale))
                    .collect()
            }
        }
        "documentRef" => {
            if blk.unavailable || blk.document_ref_blocks.is_empty() {
                return vec![
                    localized_text(locale, "引用内容不可用", "Referenced content unavailable")
                        .to_string(),
                ];
            }
            let mut out = Vec::new();
            if !blk.document_ref_title.trim().is_empty() {
                out.push(format!(
                    "{}{}",
                    localized_text(locale, "引用: ", "Reference: "),
                    blk.document_ref_title.trim()
                ));
            }
            for c in &blk.document_ref_blocks {
                out.extend(extract_safe_plain_text_from_block(c, locale));
            }
            out
        }
        "table" => blk
            .content
            .iter()
            .filter_map(|row| {
                let cells: Vec<String> = row
                    .content
                    .iter()
                    .map(|cell| {
                        cell.content
                            .iter()
                            .flat_map(|c| extract_safe_plain_text_from_block(c, locale))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .filter(|s| !s.is_empty())
                    .collect();
                (!cells.is_empty()).then(|| cells.join(" | "))
            })
            .collect(),
        _ => {
            let mut out = Vec::new();
            let line = extract_safe_inline_plain_text(&blk.inlines);
            if !line.is_empty() {
                out.push(line);
            }
            for c in &blk.content {
                out.extend(extract_safe_plain_text_from_block(c, locale));
            }
            out
        }
    }
}

fn extract_safe_inline_plain_text(inlines: &[ResolvedInline]) -> String {
    let mut out = String::new();
    for inl in inlines {
        match inl.inline_type.as_str() {
            "hardBreak" => out.push(' '),
            "mention" => {
                let name = if !inl.display_name.trim().is_empty() {
                    inl.display_name.trim()
                } else {
                    inl.user_id.trim()
                };
                if !name.is_empty() {
                    out.push('@');
                    out.push_str(name);
                }
            }
            "inlineMath" => out.push_str(inl.latex.trim()),
            "text" => out.push_str(&inl.text),
            _ => {}
        }
    }
    out.trim().to_string()
}

fn localized_text<'a>(locale: &str, zh: &'a str, en: &'a str) -> &'a str {
    if locale == "zh" { zh } else { en }
}

fn starts_with_h1(blocks: &[ResolvedBlock]) -> bool {
    blocks
        .first()
        .is_some_and(|b| b.block_type == "heading" && int_attr(&b.attrs, "level", 2) == 1)
}

fn int_from_value(v: Option<&Value>) -> i32 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .map(|i| i as i32)
            .or_else(|| n.as_f64().map(|f| f as i32))
            .unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i32>().unwrap_or(0),
        _ => 0,
    }
}

fn int_attr(attrs: &serde_json::Map<String, Value>, key: &str, def: i32) -> i32 {
    let Some(v) = attrs.get(key) else {
        return def;
    };
    let parsed = int_from_value(Some(v));
    if parsed == 0 {
        match v {
            Value::Number(_) => 0,
            _ => def,
        }
    } else {
        parsed
    }
}

fn str_attr<'a>(attrs: &'a serde_json::Map<String, Value>, key: &str, def: &'a str) -> &'a str {
    attrs
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(def)
}

fn truncate_with_ellipsis(s: &str, max_len: usize) -> String {
    if max_len == 0 || s.is_empty() {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_len {
        s.to_string()
    } else {
        format!("{}...", s.chars().take(max_len).collect::<String>())
    }
}
