//! Document tree traversal, per-document file emission, and block-level Typst rendering.

use std::collections::HashSet;

use kdoc_core::MAX_STRUCTURAL_NESTING_DEPTH;
use kdoc_transfer::{
    ExportNode, ExportTreeItem, ExportWarningCode, HeadingTracker, ResolvedBlock, callout_label,
};
use serde_json::Value;

use crate::escape::{
    block_label, doc_label, escape_typst_markup, folder_label, format_byte_size,
    has_trailing_odd_backslashes, root_abs_path, sanitize_lang, typst_string, wrap_code_lines,
    write_bracket_block,
};
use crate::math::is_supported_mitex_latex;

use super::degrade::{assemble_doc_file_source, classify_block_hazards, sanitize_doc_filename_part};
use super::helpers::{int_attr, int_from_value, starts_with_h1};
use super::labels::BlockCapture;
use super::options::typst_lang_code;
use super::{BlockLineRange, DocFile, Generator};

#[derive(Debug, Clone, Copy)]
pub(crate) struct RenderCtx {
    pub heading_offset: usize,
    pub allow_labels: bool,
    pub in_table_cell: bool,
    pub container_depth: usize,
}

impl RenderCtx {
    pub(crate) fn enter_container(self) -> Self {
        Self {
            container_depth: self.container_depth + 1,
            ..self
        }
    }

    pub(crate) fn enter_table_cell(self) -> Self {
        Self {
            in_table_cell: true,
            ..self
        }
    }
}

impl Generator<'_> {
    pub(crate) fn write_single_document(&mut self, b: &mut String, doc: &ExportNode) {
        let blocks = self
            .docs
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
            if let Some(lbl) = self.labels.claim_label(&d_lbl, None) {
                b.push_str(&format!(" <{lbl}>"));
            }
            b.push_str("\n\n");
        } else if let Some(lbl) = self.labels.claim_label(&d_lbl, None) {
            b.push_str(&format!("#metadata(\"doc\") <{lbl}>\n\n"));
        }
        self.emit_document_file(b, doc, &doc.title, 0);
    }

    pub(crate) fn write_tree_items(
        &mut self,
        b: &mut String,
        items: &[ExportTreeItem],
        depth: usize,
    ) {
        for item in items {
            match item {
                ExportTreeItem::Folder {
                    id,
                    title,
                    slug,
                    children,
                    ..
                } => {
                    if self.ro.page_break_per_doc
                        && self.docs.has_emitted_doc
                        && !self.docs.in_fresh_folder_group
                    {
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
                    if let Some(lbl) = self.labels.claim_label(&folder_label(id), None) {
                        b.push_str(&format!(" <{lbl}>"));
                    }
                    b.push_str("\n\n");
                    self.docs.in_fresh_folder_group = true;
                    self.write_tree_items(b, children, depth + 1);
                }
                ExportTreeItem::Document {
                    doc_index,
                    children,
                } => {
                    if self.ro.page_break_per_doc
                        && self.docs.has_emitted_doc
                        && !self.docs.in_fresh_folder_group
                    {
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
                    if let Some(lbl) = self.labels.claim_label(&doc_label(&doc.document_id), None) {
                        b.push_str(&format!(" <{lbl}>"));
                    }
                    b.push_str("\n\n");
                    self.emit_document_file(b, &doc, heading, depth);
                    self.docs.has_emitted_doc = true;
                    self.docs.in_fresh_folder_group = false;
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
        self.docs.heading_tracker = HeadingTracker::new();
        let blocks = self
            .docs
            .prepared_blocks
            .get(&doc.document_id)
            .cloned()
            .unwrap_or_default();
        let doc_idx = self.docs.doc_files.len();
        let candidate_rel = format!(
            "docs/{doc_idx:04}_{}.typ",
            sanitize_doc_filename_part(&doc.document_id)
        );
        let rel_path = self.sandbox.dedup_sandbox_path(&candidate_rel);

        let mut block_sources = Vec::with_capacity(blocks.len());
        let mut block_meta = Vec::with_capacity(blocks.len());
        let mut doc_declared_labels = Vec::new();
        let mut doc_uses_mitex = false;
        let mut doc_uses_native_mitex = false;

        for (blk_idx, blk) in blocks.iter().enumerate() {
            let mut blk_buf = String::new();
            let mut capture = BlockCapture::default();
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
                Some(&mut capture),
            );
            if capture.uses_mitex {
                doc_uses_mitex = true;
            }
            if capture.uses_native_mitex {
                doc_uses_native_mitex = true;
            }
            doc_declared_labels.extend(capture.labels.iter().cloned());
            let (has_math, has_media, has_table, is_container) = classify_block_hazards(blk);
            block_sources.push(blk_buf);
            block_meta.push(BlockLineRange {
                block_idx: blk_idx,
                block_id: blk.id.clone(),
                block_type: blk.block_type.clone(),
                start_line: 0,
                end_line: 0,
                declared_labels: capture.labels,
                uses_mitex: capture.uses_mitex,
                uses_native_mitex: capture.uses_native_mitex,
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
            doc_uses_native_mitex,
            self.ro.has_base_template,
        );
        self.sandbox
            .push_file(rel_path.clone(), doc_source.as_bytes().to_vec());
        self.docs.doc_files.push(DocFile {
            index: doc_idx,
            document_id: doc.document_id.clone(),
            title: title.to_string(),
            rel_path: rel_path.clone(),
            source: doc_source,
            uses_mitex: doc_uses_mitex,
            uses_native_mitex: doc_uses_native_mitex,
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

    pub(crate) fn write_blocks(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blocks: &[ResolvedBlock],
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        for blk in blocks {
            self.write_block(b, doc, blk, ctx, capture.as_deref_mut());
        }
    }

    fn write_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        match blk.block_type.as_str() {
            "heading" => self.write_heading(b, doc, blk, ctx, capture),
            "paragraph" => self.write_paragraph(b, doc, blk, ctx, capture),
            "blockquote" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
                let mut inner = String::new();
                self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container(), capture);
                b.push_str("#df-quote");
                write_bracket_block(b, &inner, "");
                b.push_str("\n\n");
            }
            "codeBlock" => self.write_code_block(b, doc, blk, ctx, capture),
            "divider" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
                b.push_str("#line(length: 100%, stroke: 0.75pt + rgb(\"#CBD5E1\"))\n\n");
            }
            "bulletList" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
                self.write_list(b, doc, blk, None, ctx, capture);
                b.push('\n');
            }
            "orderedList" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
                let start = int_attr(&blk.attrs, "start", 1).max(1);
                self.write_list(b, doc, blk, Some(start), ctx, capture);
                b.push('\n');
            }
            "taskList" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
                self.write_task_list(b, doc, blk, ctx, capture);
                b.push('\n');
            }
            "drawingBlock" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
                self.write_drawing_block(b, doc, blk, ctx);
            }
            "image" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
                self.write_image(b, doc, blk, ctx);
            }
            "attachment" => self.write_attachment(b, doc, blk, ctx, capture),
            "table" => {
                self.labels
                    .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
                self.write_table(b, doc, blk, ctx.enter_container(), capture);
            }
            "callout" => self.write_callout(b, doc, blk, ctx, capture),
            "steps" => self.write_steps(b, doc, blk, ctx, capture),
            "tabs" => self.write_tabs(b, doc, blk, ctx, capture),
            "details" => self.write_details(b, doc, blk, ctx, capture),
            "snippetRef" => self.write_snippet_ref(b, doc, blk, ctx, capture),
            "documentRef" => self.write_document_ref(b, doc, blk, ctx, capture),
            "apiRef" => self.write_api_ref(b, doc, blk, ctx, capture),
            "embed" => self.write_embed(b, doc, blk, ctx, capture),
            "mathBlock" => self.write_math_block(b, doc, blk, ctx, capture),
            "mermaidBlock" => self.write_mermaid_block(b, doc, blk, ctx, capture),
            "columns" => self.write_columns(b, doc, blk, ctx, capture),
            _ => {
                if !blk.content.is_empty() {
                    self.write_blocks(b, doc, &blk.content, ctx, capture);
                }
            }
        }
    }

    fn write_heading(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        let num_label = self.docs.heading_tracker.next_for_resolved_block(blk);
        let kdoc_level = int_attr(&blk.attrs, "level", 2).clamp(1, 6);
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let indent_level = int_attr(&blk.attrs, "indent", 0);
        let mut content = self.render_inlines(doc, &blk.inlines, capture.as_deref_mut());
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
            self.labels
                .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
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
            && let Some(lbl) = self
                .labels
                .claim_label(&block_label(&doc.document_id, &blk.id), capture)
        {
            h.push_str(&format!(" <{lbl}>"));
        }
        write_with_align_and_indent(b, &h, align, indent_level);
        b.push_str("\n\n");
    }

    fn write_paragraph(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let indent_level = int_attr(&blk.attrs, "indent", 0);
        let content = self.render_inlines(doc, &blk.inlines, capture);
        if content.is_empty() {
            b.push_str("#v(0.4em)\n\n");
            return;
        }
        write_with_align_and_indent(b, &content, align, indent_level);
        b.push_str("\n\n");
    }

    fn write_code_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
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

    fn write_attachment(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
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

    fn write_callout(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let raw_kind = blk.attrs.get("kind").and_then(Value::as_str).unwrap_or("");
        let kind = match raw_kind {
            "info" | "tip" | "warning" | "danger" => raw_kind,
            _ => "info",
        };
        let mut inner = String::new();
        self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container(), capture);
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

    fn write_steps(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let child_ctx = ctx.enter_container();
        for (idx, step) in blk.content.iter().enumerate() {
            let mut inner = String::new();
            self.write_blocks(&mut inner, doc, &step.content, child_ctx, capture.as_deref_mut());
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

    fn write_tabs(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let child_ctx = ctx.enter_container();
        for tab in &blk.content {
            let label = tab
                .attrs
                .get("label")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Tab");
            let mut inner = String::new();
            self.write_blocks(&mut inner, doc, &tab.content, child_ctx, capture.as_deref_mut());
            b.push_str(&format!("#df-tab({}, ", typst_string(label)));
            write_bracket_block(b, &inner, "");
            b.push_str(")\n\n");
        }
    }

    fn write_details(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let summary = blk
            .attrs
            .get("summary")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.t("详情", "Details"));
        let mut inner = String::new();
        self.write_blocks(&mut inner, doc, &blk.content, ctx.enter_container(), capture);
        b.push_str(&format!("#df-details({}, ", typst_string(summary)));
        write_bracket_block(b, &inner, "");
        b.push_str(")\n\n");
    }

    fn write_snippet_ref(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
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
        self.write_blocks(b, doc, &blk.snippet_blocks, snip_ctx, capture);
    }

    fn write_document_ref(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        if blk.unavailable || blk.document_ref_blocks.is_empty() {
            b.push_str(&format!(
                "#df-card({}, [{}])\n\n",
                typst_string(self.t("文档引用", "Document Reference")),
                escape_typst_markup(self.t("引用内容不可用", "Referenced content unavailable"))
            ));
            return;
        }
        let title = if !blk.document_ref_title.is_empty() {
            format!(
                "{}{}",
                self.t("引用: ", "Reference: "),
                blk.document_ref_title
            )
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
            self.write_blocks(b, doc, &blk.document_ref_blocks, ref_ctx, capture);
            return;
        }
        let mut inner = String::new();
        self.write_blocks(
            &mut inner,
            doc,
            &blk.document_ref_blocks,
            ref_ctx.enter_container(),
            capture,
        );
        b.push_str(&format!("#df-card({}, ", typst_string(&title)));
        write_bracket_block(b, &inner, "");
        b.push_str(")\n\n");
    }

    fn write_api_ref(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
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
            let title = if info.title.is_empty() {
                api_id
            } else {
                &info.title
            };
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
            format!(
                "#raw({}, block: false)",
                typst_string(&format!("{api_id}#{op_id}"))
            )
        } else {
            format!("#raw({}, block: false)", typst_string(api_id))
        };
        b.push_str(&format!(
            "#df-card({}, [{desc}])\n\n",
            typst_string(self.t("API 引用", "API Reference"))
        ));
    }

    fn write_embed(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
        let provider = blk
            .attrs
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("");
        let res_id = blk
            .attrs
            .get("resourceId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let card = match provider {
            "youtube" => Some((
                self.t("YouTube 视频", "YouTube Video"),
                format!("https://www.youtube.com/watch?v={res_id}"),
            )),
            "vimeo" => Some((
                self.t("Vimeo 视频", "Vimeo Video"),
                format!("https://vimeo.com/{res_id}"),
            )),
            "figma" => Some((
                self.t("Figma 设计", "Figma Design"),
                format!("https://www.figma.com/{res_id}"),
            )),
            "bilibili" => Some((
                self.t("Bilibili 视频", "Bilibili Video"),
                format!("https://www.bilibili.com/video/{res_id}"),
            )),
            "codesandbox" => Some((
                self.t("CodeSandbox 示例", "CodeSandbox Demo"),
                format!("https://codesandbox.io/s/{res_id}"),
            )),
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

    fn write_math_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
        let latex = blk.attrs.get("latex").and_then(Value::as_str).unwrap_or("");
        let align = blk.attrs.get("align").and_then(Value::as_str).unwrap_or("");
        let align_tok = match align {
            "left" => "left",
            "right" => "right",
            _ => "center",
        };
        #[cfg(feature = "native-mitex")]
        if self.math_mode == super::MathMode::NativeMitex {
            if let Ok(typst_math) = crate::math::translate_latex_to_typst_math(latex) {
                self.docs.uses_native_mitex = true;
                if let Some(cap) = capture {
                    cap.uses_native_mitex = true;
                }
                b.push_str(&format!("#df-math-block({align_tok}, $ {typst_math} $)\n\n"));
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
            return;
        }
        if is_supported_mitex_latex(latex).is_ok() {
            self.docs.uses_mitex = true;
            if let Some(cap) = capture {
                cap.uses_mitex = true;
            }
            let expr = format!("mitex({})", typst_string(latex.trim()));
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

    fn write_mermaid_block(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        capture: Option<&mut BlockCapture>,
    ) {
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture);
        if let Some(ref mr) = blk.mermaid_render
            && let Some(rel) = self.sandbox.mermaid_path(&mr.code_sha256).map(str::to_string)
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

    fn write_columns(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        let cols: Vec<&ResolvedBlock> = blk
            .content
            .iter()
            .filter(|c| c.block_type == "column")
            .collect();
        if cols.is_empty() {
            return;
        }
        self.labels
            .emit_block_anchor(b, doc, &blk.id, ctx.allow_labels, capture.as_deref_mut());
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
            self.write_blocks(&mut inner, doc, &col.content, child_ctx, capture.as_deref_mut());
            let body = inner.trim();
            let body_str = if body.is_empty() { " " } else { body };
            b.push_str("  ");
            write_bracket_block(b, body_str, "  ");
            b.push_str(",\n");
        }
        b.push_str(")]\n\n");
    }

    fn write_list(
        &mut self,
        b: &mut String,
        doc: &ExportNode,
        blk: &ResolvedBlock,
        ordered_start: Option<i32>,
        ctx: RenderCtx,
        mut capture: Option<&mut BlockCapture>,
    ) {
        if blk.content.is_empty() {
            return;
        }
        if let Some(start) = ordered_start {
            b.push_str(&format!("#enum(start: {start},\n"));
        } else {
            b.push_str("#list(\n");
        }
        for item in &blk.content {
            let mut inner = String::new();
            self.write_blocks(&mut inner, doc, &item.content, ctx, capture.as_deref_mut());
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
        mut capture: Option<&mut BlockCapture>,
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
            self.write_blocks(&mut inner, doc, &item.content, ctx, capture.as_deref_mut());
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
