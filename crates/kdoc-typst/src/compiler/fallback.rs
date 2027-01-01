//! Bounded in-memory fallback isolation driven directly by structured
//! `typst::diag::SourceDiagnostic` spans and tracepoints (zero stderr regex).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use kdoc_transfer::{ExportWarning, ExportWarningCode};
use typst::diag::SourceDiagnostic;
use typst_layout::PagedDocument;

use crate::TypstError;
use crate::escape::{posix_clean, root_abs_path, typst_string};
use crate::generator::{
    BlockLineRange, SourcePackage, build_main_typst, render_degraded_document_plain_text,
    render_doc_file_with_degraded_blocks,
};

use super::world::{FontCollection, InMemoryWorld};
use super::{
    CompileOptions, CompileResult, DegradationDiagnostic, StructuredDiagnostic, format_diag,
};

const MSG_COVER_ASSET_UNAVAILABLE: &str = "Cover image asset unavailable during PDF export";
const MSG_RENDER_BLOCK_DEGRADED: &str =
    "Some content blocks were simplified due to PDF layout compatibility";
const MSG_RENDER_DOCUMENT_DEGRADED: &str =
    "Some documents were rendered as plain text due to PDF layout compatibility";

struct CompileSession<'a> {
    world: InMemoryWorld,
    pkg: &'a SourcePackage,
    ro: crate::generator::ResolvedOptions,
    doc_index_by_rel: HashMap<String, usize>,
    cur_ranges: Vec<Vec<BlockLineRange>>,
    degraded_blocks: HashMap<usize, HashSet<usize>>,
    doc_degraded: HashMap<usize, ExportWarningCode>,
    warnings: Vec<ExportWarning>,
    degradations: Vec<DegradationDiagnostic>,
    compiler_diagnostics: Vec<StructuredDiagnostic>,
    opts: &'a CompileOptions,
}

#[derive(Debug, Clone)]
struct DocDiagnosticHit {
    doc_idx: usize,
    lines: Vec<usize>,
    reason: String,
}

fn max_degraded_docs_limit(total_docs: usize, single_doc: bool) -> usize {
    if single_doc || total_docs <= 1 {
        return 1;
    }
    (total_docs / 10).clamp(5, 20)
}

fn append_export_warning(
    warnings: &mut Vec<ExportWarning>,
    code: ExportWarningCode,
    message: &str,
    doc_id: &str,
) {
    if let Some(existing) = warnings.iter_mut().find(|w| w.code == code) {
        if !doc_id.is_empty() && !existing.document_ids.iter().any(|d| d == doc_id) {
            existing.document_ids.push(doc_id.to_string());
        }
        return;
    }
    warnings.push(ExportWarning {
        code,
        message: message.to_string(),
        document_ids: if doc_id.is_empty() {
            Vec::new()
        } else {
            vec![doc_id.to_string()]
        },
    });
}

fn normalize_rel(path: &str) -> String {
    posix_clean(path.trim().replace('\\', "/").trim_start_matches('/'))
}

/// Compiles a `SourcePackage` completely in memory using embedded Typst 0.15.1.
/// When `opts.strict_mode` is `false`, deterministic compile/layout failures
/// trigger bounded structured-diagnostic bad-block degradation.
pub fn compile_source_package(
    pkg: &SourcePackage,
    fonts: Arc<FontCollection>,
    opts: &CompileOptions,
) -> Result<CompileResult, TypstError> {
    if pkg.main_typst.trim().is_empty() {
        return Err(TypstError::Transfer(kdoc_transfer::TransferError::EmptyScope));
    }
    opts.limits.validate_package(pkg)?;

    let cover_date = if !opts.cover_date.is_empty() {
        opts.cover_date.as_str()
    } else {
        pkg.resolved_options.cover_date.as_str()
    };
    let world = InMemoryWorld::from_source_package(pkg, fonts, cover_date);
    let mut doc_index_by_rel = HashMap::with_capacity(pkg.doc_files.len());
    let mut cur_ranges = Vec::with_capacity(pkg.doc_files.len());
    for (i, df) in pkg.doc_files.iter().enumerate() {
        doc_index_by_rel.insert(normalize_rel(&df.rel_path), i);
        cur_ranges.push(df.block_ranges.clone());
    }

    let mut session = CompileSession {
        world,
        pkg,
        ro: pkg.resolved_options.clone(),
        doc_index_by_rel,
        cur_ranges,
        degraded_blocks: HashMap::new(),
        doc_degraded: HashMap::new(),
        warnings: pkg.warnings.clone(),
        degradations: Vec::new(),
        compiler_diagnostics: Vec::new(),
        opts,
    };

    // Fast path: compile full main.typ without extra probes.
    let mut last_errors = match session.compile_entry("main.typ") {
        Ok(paged) => return session.export_pdf(&paged),
        Err(errs) => errs,
    };

    if opts.strict_mode || pkg.doc_files.is_empty() {
        return Err(session.render_compile_error(&last_errors));
    }

    // Step 0: empty shell pre-check separates faulty cover images from template faults.
    if session.try_recover_cover_shell()? {
        match session.compile_entry("main.typ") {
            Ok(paged) => return session.export_pdf(&paged),
            Err(errs) => last_errors = errs,
        }
    }

    let max_degraded = max_degraded_docs_limit(pkg.doc_files.len(), pkg.single_document);
    let max_rounds = opts.limits.max_fallback_rounds.max(1);

    for _round in 0..max_rounds {
        let mut hits = session.extract_hits_from_diagnostics(&last_errors);
        if hits.is_empty() {
            let (doc_idx, lines, reason) = session.binary_isolate_failing_doc()?;
            hits.push(DocDiagnosticHit {
                doc_idx,
                lines,
                reason,
            });
        }

        for hit in hits {
            if session.doc_degraded.get(&hit.doc_idx)
                == Some(&ExportWarningCode::RenderDocumentDegraded)
            {
                return Err(TypstError::CompileFailed(format!(
                    "document {:?} still failed after plain-text degradation: {}",
                    pkg.doc_files[hit.doc_idx].document_id, hit.reason
                )));
            }
            if !session.doc_degraded.contains_key(&hit.doc_idx)
                && session.doc_degraded.len() + 1 > max_degraded
            {
                return Err(TypstError::CompileFailed(format!(
                    "degraded documents exceeded circuit breaker limit ({}/{})",
                    session.doc_degraded.len() + 1,
                    max_degraded
                )));
            }
            session.degrade_document(hit.doc_idx, &hit.lines, &hit.reason)?;
        }

        match session.compile_entry("main.typ") {
            Ok(paged) => return session.export_pdf(&paged),
            Err(errs) => last_errors = errs,
        }
    }

    Err(TypstError::CompileFailed(format!(
        "exceeded maximum fallback rounds ({max_rounds}): {}",
        session
            .world
            .convert_diagnostics(&last_errors, "error")
            .iter()
            .map(format_diag)
            .collect::<Vec<_>>()
            .join("; ")
    )))
}

impl CompileSession<'_> {
    fn compile_entry(&mut self, rel_path: &str) -> Result<PagedDocument, Vec<SourceDiagnostic>> {
        self.world.set_main(rel_path);
        let warned = typst::compile::<PagedDocument>(&self.world);
        if rel_path == "main.typ" {
            self.compiler_diagnostics = self.world.convert_diagnostics(&warned.warnings, "warning");
        }
        warned.output.map_err(|errs| errs.into_iter().collect())
    }

    fn export_pdf(&mut self, paged: &PagedDocument) -> Result<CompileResult, TypstError> {
        let page_count = paged.pages().len();
        if page_count > self.opts.limits.max_pages {
            return Err(TypstError::LimitExceeded(format!(
                "PDF page count {page_count} exceeds limit {}",
                self.opts.limits.max_pages
            )));
        }
        let pdf = typst_pdf::pdf(paged, &typst_pdf::PdfOptions::default()).map_err(|errs| {
            let diags = self.world.convert_diagnostics(&errs, "error");
            TypstError::CompileFailed(diags.iter().map(format_diag).collect::<Vec<_>>().join("; "))
        })?;
        if !pdf.starts_with(b"%PDF-") {
            return Err(TypstError::CompileFailed(format!(
                "typst produced invalid PDF output ({} bytes)",
                pdf.len()
            )));
        }
        Ok(CompileResult {
            pdf,
            page_count,
            warnings: self.warnings.clone(),
            compiler_diagnostics: self.compiler_diagnostics.clone(),
            degradations: self.degradations.clone(),
            uses_native_mitex: self.pkg.uses_native_mitex,
        })
    }

    fn render_compile_error(&self, errs: &[SourceDiagnostic]) -> TypstError {
        let diags = self.world.convert_diagnostics(errs, "error");
        TypstError::CompileFailed(diags.iter().map(format_diag).collect::<Vec<_>>().join("; "))
    }

    fn try_recover_cover_shell(&mut self) -> Result<bool, TypstError> {
        let shell_src = build_main_typst(
            &self.ro,
            &self.pkg.attachment_lines,
            "#metadata(\"shell\")\n",
        );
        self.world.set_source("probe_shell.typ", shell_src);
        let Err(shell_errs) = self.compile_entry("probe_shell.typ") else {
            return Ok(false);
        };
        if !self.ro.include_cover
            || (self.ro.cover_image_path.is_empty() && self.ro.cover_logo_path.is_empty())
        {
            return Err(self.render_compile_error(&shell_errs));
        }

        let mut attempts = Vec::new();
        if !self.ro.cover_image_path.is_empty() {
            attempts.push((true, false));
        }
        if !self.ro.cover_logo_path.is_empty() {
            attempts.push((false, true));
        }
        if !self.ro.cover_image_path.is_empty() && !self.ro.cover_logo_path.is_empty() {
            attempts.push((true, true));
        }

        let reason = shell_errs
            .first()
            .map(|e| e.message.to_string())
            .unwrap_or_default();

        for (strip_image, strip_logo) in attempts {
            let mut trial = self.ro.clone();
            if strip_image {
                trial.cover_image_path.clear();
            }
            if strip_logo {
                trial.cover_logo_path.clear();
            }
            let trial_src =
                build_main_typst(&trial, &self.pkg.attachment_lines, "#metadata(\"shell\")\n");
            self.world.set_source("probe_shell.typ", trial_src);
            if self.compile_entry("probe_shell.typ").is_ok() {
                if strip_image {
                    self.ro.cover_image_path.clear();
                    append_export_warning(
                        &mut self.warnings,
                        ExportWarningCode::ImageUnavailable,
                        MSG_COVER_ASSET_UNAVAILABLE,
                        "",
                    );
                    self.degradations.push(DegradationDiagnostic {
                        code: ExportWarningCode::ImageUnavailable,
                        document_id: String::new(),
                        doc_rel_path: String::new(),
                        block_idx: -1,
                        block_id: String::new(),
                        block_type: "coverImage".to_string(),
                        reason: reason.clone(),
                    });
                }
                if strip_logo {
                    self.ro.cover_logo_path.clear();
                    append_export_warning(
                        &mut self.warnings,
                        ExportWarningCode::ImageUnavailable,
                        MSG_COVER_ASSET_UNAVAILABLE,
                        "",
                    );
                    self.degradations.push(DegradationDiagnostic {
                        code: ExportWarningCode::ImageUnavailable,
                        document_id: String::new(),
                        doc_rel_path: String::new(),
                        block_idx: -1,
                        block_id: String::new(),
                        block_type: "coverLogo".to_string(),
                        reason: reason.clone(),
                    });
                }
                let updated_main =
                    build_main_typst(&self.ro, &self.pkg.attachment_lines, &self.pkg.skeleton_body);
                self.world.set_source("main.typ", updated_main);
                return Ok(true);
            }
        }
        Err(self.render_compile_error(&shell_errs))
    }

    /// Maps structured `SourceDiagnostic` spans and tracepoints directly to
    /// `docs/*.typ` indices and 1-based line numbers without regex stderr parsing.
    fn extract_hits_from_diagnostics(&self, errs: &[SourceDiagnostic]) -> Vec<DocDiagnosticHit> {
        let mut by_doc: BTreeMap<usize, (Vec<usize>, String)> = BTreeMap::new();
        let mut record = |path: Option<String>, line: Option<usize>, reason: &str| {
            let Some(p) = path else {
                return;
            };
            let Some(&doc_idx) = self.doc_index_by_rel.get(&normalize_rel(&p)) else {
                return;
            };
            let entry = by_doc
                .entry(doc_idx)
                .or_insert_with(|| (Vec::new(), reason.to_string()));
            if let Some(l) = line
                && l > 0
                && !entry.0.contains(&l)
            {
                entry.0.push(l);
            }
        };

        for err in errs {
            let reason = err.message.to_string();
            let (p, l) = self.world.resolve_span_location(err.span);
            record(p, l, &reason);
            for tp in &err.trace {
                let (tp_p, tp_l) = self.world.resolve_span_location(tp.span.into());
                record(tp_p, tp_l, &reason);
            }
        }

        by_doc
            .into_iter()
            .map(|(doc_idx, (lines, reason))| DocDiagnosticHit {
                doc_idx,
                lines,
                reason,
            })
            .collect()
    }

    fn probe_subset(&mut self, subset: &[usize]) -> Result<(), Vec<SourceDiagnostic>> {
        let mut declared = HashSet::new();
        for &d_idx in subset {
            for lbl in &self.pkg.doc_files[d_idx].declared_labels {
                declared.insert(lbl.as_str());
            }
        }
        let mut stubs = String::new();
        for lbl in &self.pkg.all_labels {
            if !lbl.is_empty() && !declared.contains(lbl.as_str()) {
                stubs.push_str(&format!("#metadata(\"stub\") <{lbl}>\n"));
            }
        }
        self.world.set_source("probe_stubs.typ", stubs);

        let mut body = String::new();
        for &d_idx in subset {
            body.push_str(&format!(
                "#include {}\n\n",
                typst_string(&root_abs_path(&self.pkg.doc_files[d_idx].rel_path))
            ));
        }
        body.push_str("#include \"/probe_stubs.typ\"\n");

        let mut probe_ro = self.ro.clone();
        probe_ro.include_cover = false;
        probe_ro.include_toc = false;
        probe_ro.number_sections = false;
        probe_ro.header_text.clear();
        probe_ro.footer_text.clear();
        let probe_src = build_main_typst(&probe_ro, "", &body);
        self.world.set_source("probe.typ", probe_src);
        self.compile_entry("probe.typ").map(|_| ())
    }

    fn binary_isolate_failing_doc(&mut self) -> Result<(usize, Vec<usize>, String), TypstError> {
        let candidates: Vec<usize> = (0..self.pkg.doc_files.len())
            .filter(|i| self.doc_degraded.get(i) != Some(&ExportWarningCode::RenderDocumentDegraded))
            .collect();
        if candidates.is_empty() {
            return Err(TypstError::CompileFailed(
                "no remaining candidate documents to isolate".to_string(),
            ));
        }
        self.binary_search_docs(&candidates, None)
    }

    fn binary_search_docs(
        &mut self,
        candidates: &[usize],
        proven_errs: Option<Vec<SourceDiagnostic>>,
    ) -> Result<(usize, Vec<usize>, String), TypstError> {
        if candidates.is_empty() {
            return Err(TypstError::CompileFailed(
                "empty document isolation range".to_string(),
            ));
        }
        if candidates.len() == 1 {
            let doc_idx = candidates[0];
            let errs = match proven_errs {
                Some(e) => e,
                None => match self.probe_subset(&[doc_idx]) {
                    Ok(()) => {
                        return Err(TypstError::CompileFailed(
                            "unable to isolate single failing document".to_string(),
                        ));
                    }
                    Err(e) => e,
                },
            };
            let hit = self
                .extract_hits_from_diagnostics(&errs)
                .into_iter()
                .find(|h| h.doc_idx == doc_idx);
            let reason = hit
                .as_ref()
                .map(|h| h.reason.clone())
                .or_else(|| errs.first().map(|e| e.message.to_string()))
                .unwrap_or_default();
            let lines = hit.map(|h| h.lines).unwrap_or_default();
            return Ok((doc_idx, lines, reason));
        }

        let mid = candidates.len() / 2;
        let left = &candidates[..mid];
        let right = &candidates[mid..];
        match self.probe_subset(left) {
            Ok(()) => self.binary_search_docs(right, None),
            Err(errs) => {
                if let Some(hit) = self
                    .extract_hits_from_diagnostics(&errs)
                    .into_iter()
                    .find(|h| left.contains(&h.doc_idx))
                {
                    return Ok((hit.doc_idx, hit.lines, hit.reason));
                }
                self.binary_search_docs(left, Some(errs))
            }
        }
    }

    fn degrade_document(
        &mut self,
        doc_idx: usize,
        lines: &[usize],
        reason: &str,
    ) -> Result<(), TypstError> {
        let df = &self.pkg.doc_files[doc_idx];
        let locale = self.ro.locale.clone();
        let has_base = self.pkg.has_base_template;
        let base_degraded = self
            .degraded_blocks
            .get(&doc_idx)
            .cloned()
            .unwrap_or_default();
        let cur_ranges = &self.cur_ranges[doc_idx];

        let mut target_blocks: Vec<usize> = Vec::new();
        for &line in lines {
            for r in cur_ranges {
                if !base_degraded.contains(&r.block_idx)
                    && r.start_line > 0
                    && line >= r.start_line
                    && line <= r.end_line
                    && !target_blocks.contains(&r.block_idx)
                {
                    target_blocks.push(r.block_idx);
                }
            }
        }

        if !target_blocks.is_empty() {
            let mut next_degraded = base_degraded.clone();
            for &b in &target_blocks {
                next_degraded.insert(b);
            }
            let (new_src, new_ranges) =
                render_doc_file_with_degraded_blocks(df, &next_degraded, &locale, has_base);
            self.world.set_source(&df.rel_path, new_src);
            if self.probe_subset(&[doc_idx]).is_ok() {
                self.commit_degraded_blocks(doc_idx, next_degraded, new_ranges, &target_blocks, reason);
                return Ok(());
            }
        }

        // Binary-isolate single remaining failing block inside this document when line spans didn't suffice.
        let candidates: Vec<usize> = df
            .block_ranges
            .iter()
            .map(|r| r.block_idx)
            .filter(|b| !base_degraded.contains(b))
            .collect();
        if let Some(bad_idx) = self.binary_isolate_block(doc_idx, &candidates, &base_degraded)? {
            let mut next_degraded = base_degraded.clone();
            next_degraded.insert(bad_idx);
            let (new_src, new_ranges) =
                render_doc_file_with_degraded_blocks(df, &next_degraded, &locale, has_base);
            self.world.set_source(&df.rel_path, new_src);
            self.commit_degraded_blocks(doc_idx, next_degraded, new_ranges, &[bad_idx], reason);
            return Ok(());
        }

        // Whole-document plain-text fallback.
        let plain = render_degraded_document_plain_text(
            df,
            &self.pkg.referenced_labels,
            &locale,
            has_base,
        );
        self.world.set_source(&df.rel_path, plain);
        self.doc_degraded
            .insert(doc_idx, ExportWarningCode::RenderDocumentDegraded);
        append_export_warning(
            &mut self.warnings,
            ExportWarningCode::RenderDocumentDegraded,
            MSG_RENDER_DOCUMENT_DEGRADED,
            &df.document_id,
        );
        self.degradations.push(DegradationDiagnostic {
            code: ExportWarningCode::RenderDocumentDegraded,
            document_id: df.document_id.clone(),
            doc_rel_path: df.rel_path.clone(),
            block_idx: -1,
            block_id: String::new(),
            block_type: "document".to_string(),
            reason: reason.to_string(),
        });
        Ok(())
    }

    fn binary_isolate_block(
        &mut self,
        doc_idx: usize,
        candidates: &[usize],
        base_degraded: &HashSet<usize>,
    ) -> Result<Option<usize>, TypstError> {
        if candidates.len() <= 1 {
            return Ok(candidates.first().copied());
        }
        let df = &self.pkg.doc_files[doc_idx];
        let locale = self.ro.locale.clone();
        let has_base = self.pkg.has_base_template;

        let mut low = 0usize;
        let mut high = candidates.len();
        while high - low > 1 {
            let mid = (low + high) / 2;
            let mut trial = base_degraded.clone();
            for &b in &candidates[low..mid] {
                trial.insert(b);
            }
            let (src, _) = render_doc_file_with_degraded_blocks(df, &trial, &locale, has_base);
            self.world.set_source(&df.rel_path, src);
            if self.probe_subset(&[doc_idx]).is_ok() {
                high = mid;
            } else {
                // First half degradation did not fix the doc; search second half.
                let mut trial_second = base_degraded.clone();
                for &b in &candidates[mid..high] {
                    trial_second.insert(b);
                }
                let (src2, _) =
                    render_doc_file_with_degraded_blocks(df, &trial_second, &locale, has_base);
                self.world.set_source(&df.rel_path, src2);
                if self.probe_subset(&[doc_idx]).is_ok() {
                    low = mid;
                } else {
                    return Ok(None);
                }
            }
        }
        Ok(Some(candidates[low]))
    }

    fn commit_degraded_blocks(
        &mut self,
        doc_idx: usize,
        next_degraded: HashSet<usize>,
        new_ranges: Vec<BlockLineRange>,
        newly_degraded: &[usize],
        reason: &str,
    ) {
        let df = &self.pkg.doc_files[doc_idx];
        self.degraded_blocks.insert(doc_idx, next_degraded);
        self.cur_ranges[doc_idx] = new_ranges;
        self.doc_degraded
            .insert(doc_idx, ExportWarningCode::RenderBlockDegraded);
        append_export_warning(
            &mut self.warnings,
            ExportWarningCode::RenderBlockDegraded,
            MSG_RENDER_BLOCK_DEGRADED,
            &df.document_id,
        );
        for &b_idx in newly_degraded {
            let (block_id, block_type) = df
                .prepared_blocks
                .get(b_idx)
                .map(|b| (b.id.clone(), b.block_type.clone()))
                .unwrap_or_default();
            self.degradations.push(DegradationDiagnostic {
                code: ExportWarningCode::RenderBlockDegraded,
                document_id: df.document_id.clone(),
                doc_rel_path: df.rel_path.clone(),
                block_idx: b_idx as isize,
                block_id,
                block_type,
                reason: reason.to_string(),
            });
        }
    }
}
