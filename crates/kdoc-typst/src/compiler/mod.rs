//! In-memory embedded Typst 0.15.1 compiler with structured `SourceDiagnostic`
//! bad-block degradation and native bounded worker pool (zero CLI, zero temp dirs).

mod fallback;
#[cfg(not(target_arch = "wasm32"))]
mod pool;
mod world;

use std::sync::Arc;

use kdoc_transfer::{ExportBundle, ExportWarning, ExportWarningCode};
use serde::{Deserialize, Serialize};

use crate::TypstError;
use crate::generator::{MathMode, Options, SourceFile, SourcePackage, generate};

pub use fallback::compile_source_package;
#[cfg(not(target_arch = "wasm32"))]
pub use pool::TypstCompilePool;
pub use world::{FontCollection, InMemoryWorld};

/// Resource and complexity bounds enforced before and during embedded PDF compilation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileLimits {
    pub max_total_source_bytes: usize,
    pub max_documents: usize,
    pub max_blocks_per_document: usize,
    pub max_total_asset_bytes: usize,
    pub max_pages: usize,
    pub max_fallback_rounds: usize,
    pub timeout_ms: u64,
}

impl Default for CompileLimits {
    fn default() -> Self {
        Self {
            max_total_source_bytes: 16 << 20, // 16 MiB
            max_documents: 500,
            max_blocks_per_document: 5_000,
            max_total_asset_bytes: 128 << 20, // 128 MiB
            max_pages: 1_000,
            max_fallback_rounds: 16,
            timeout_ms: 120_000,
        }
    }
}

impl CompileLimits {
    /// Checks package-level size and complexity bounds before invoking Typst layout.
    pub fn validate_package(&self, pkg: &SourcePackage) -> Result<(), TypstError> {
        if pkg.doc_files.len() > self.max_documents {
            return Err(TypstError::LimitExceeded(format!(
                "document count {} exceeds limit {}",
                pkg.doc_files.len(),
                self.max_documents
            )));
        }
        let mut source_bytes = pkg.main_typst.len();
        for df in &pkg.doc_files {
            if df.prepared_blocks.len() > self.max_blocks_per_document {
                return Err(TypstError::LimitExceeded(format!(
                    "document {:?} has {} blocks (limit {})",
                    df.document_id,
                    df.prepared_blocks.len(),
                    self.max_blocks_per_document
                )));
            }
            source_bytes = source_bytes.saturating_add(df.source.len());
        }
        if source_bytes > self.max_total_source_bytes {
            return Err(TypstError::LimitExceeded(format!(
                "total Typst source {} bytes exceeds limit {}",
                source_bytes, self.max_total_source_bytes
            )));
        }
        let asset_bytes = pkg
            .files
            .iter()
            .filter(|f| !f.rel_path.starts_with("docs/") && !f.rel_path.ends_with(".typ"))
            .fold(0usize, |acc, f| acc.saturating_add(f.data.len()));
        if asset_bytes > self.max_total_asset_bytes {
            return Err(TypstError::LimitExceeded(format!(
                "total asset size {} bytes exceeds limit {}",
                asset_bytes, self.max_total_asset_bytes
            )));
        }
        Ok(())
    }

    pub fn validate_raw(&self, main_typst: &str, extra_files: &[SourceFile]) -> Result<(), TypstError> {
        let mut source_bytes = main_typst.len();
        let mut asset_bytes = 0usize;
        for f in extra_files {
            if f.rel_path.ends_with(".typ") {
                source_bytes = source_bytes.saturating_add(f.data.len());
            } else {
                asset_bytes = asset_bytes.saturating_add(f.data.len());
            }
        }
        if source_bytes > self.max_total_source_bytes {
            return Err(TypstError::LimitExceeded(format!(
                "total Typst source {} bytes exceeds limit {}",
                source_bytes, self.max_total_source_bytes
            )));
        }
        if asset_bytes > self.max_total_asset_bytes {
            return Err(TypstError::LimitExceeded(format!(
                "total asset size {} bytes exceeds limit {}",
                asset_bytes, self.max_total_asset_bytes
            )));
        }
        Ok(())
    }
}

/// Structured compiler diagnostic mapped directly from `typst::diag::SourceDiagnostic`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredDiagnostic {
    pub severity: String,
    pub path: Option<String>,
    pub line: Option<usize>,
    pub message: String,
    pub hints: Vec<String>,
}

/// Internal record of a bounded fallback degradation action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DegradationDiagnostic {
    pub code: ExportWarningCode,
    pub document_id: String,
    pub doc_rel_path: String,
    pub block_idx: isize,
    pub block_id: String,
    pub block_type: String,
    pub reason: String,
}

/// Runtime options for embedded Typst PDF compilation.
#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    pub strict_mode: bool,
    pub cover_date: String,
    pub limits: CompileLimits,
}

/// Output from an embedded Typst PDF compilation.
#[derive(Debug, Clone)]
pub struct CompileResult {
    pub pdf: Vec<u8>,
    pub page_count: usize,
    pub warnings: Vec<ExportWarning>,
    pub compiler_diagnostics: Vec<StructuredDiagnostic>,
    pub degradations: Vec<DegradationDiagnostic>,
    pub uses_native_mitex: bool,
}

/// Generates a `SourcePackage` with native Rust `mitex` translation enabled and
/// compiles it directly to PDF bytes in memory.
pub fn compile_bundle_to_pdf(
    bundle: &mut ExportBundle,
    gen_opts: &mut Options<'_>,
    fonts: Arc<FontCollection>,
    compile_opts: &CompileOptions,
) -> Result<CompileResult, TypstError> {
    let prev_mode = gen_opts.math_mode;
    gen_opts.math_mode = MathMode::NativeMitex;
    let pkg = generate(bundle, gen_opts);
    gen_opts.math_mode = prev_mode;
    let pkg = pkg?;
    let mut effective_opts = compile_opts.clone();
    if effective_opts.cover_date.is_empty() {
        effective_opts.cover_date = gen_opts.cover_date.clone();
    }
    if gen_opts.strict_mode {
        effective_opts.strict_mode = true;
    }
    compile_source_package(&pkg, fonts, &effective_opts)
}

/// Compiles arbitrary in-memory Typst source and virtual assets directly to PDF bytes.
pub fn compile_typst_source(
    main_typst: &str,
    extra_files: &[SourceFile],
    fonts: Arc<FontCollection>,
    compile_opts: &CompileOptions,
) -> Result<CompileResult, TypstError> {
    compile_opts.limits.validate_raw(main_typst, extra_files)?;
    let world = InMemoryWorld::from_files(
        "main.typ",
        main_typst,
        extra_files,
        fonts,
        &compile_opts.cover_date,
    );
    let warned = typst::compile::<typst_layout::PagedDocument>(&world);
    let mut compiler_diagnostics = world.convert_diagnostics(&warned.warnings, "warning");
    let paged = match warned.output {
        Ok(doc) => doc,
        Err(errs) => {
            compiler_diagnostics.extend(world.convert_diagnostics(&errs, "error"));
            let summary = compiler_diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .map(format_diag)
                .collect::<Vec<_>>()
                .join("; ");
            return Err(TypstError::CompileFailed(summary));
        }
    };
    let page_count = paged.pages().len();
    if page_count > compile_opts.limits.max_pages {
        return Err(TypstError::LimitExceeded(format!(
            "PDF page count {page_count} exceeds limit {}",
            compile_opts.limits.max_pages
        )));
    }
    let pdf = typst_pdf::pdf(&paged, &typst_pdf::PdfOptions::default()).map_err(|errs| {
        let diags = world.convert_diagnostics(&errs, "error");
        let summary = diags.iter().map(format_diag).collect::<Vec<_>>().join("; ");
        TypstError::CompileFailed(summary)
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
        warnings: Vec::new(),
        compiler_diagnostics,
        degradations: Vec::new(),
        uses_native_mitex: false,
    })
}

pub(crate) fn format_diag(d: &StructuredDiagnostic) -> String {
    match (d.path.as_deref(), d.line) {
        (Some(p), Some(l)) => format!("{p}:{l}: {}", d.message),
        (Some(p), None) => format!("{p}: {}", d.message),
        _ => d.message.clone(),
    }
}
