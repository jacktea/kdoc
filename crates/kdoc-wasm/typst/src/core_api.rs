//! Pure-Rust facade backing `kdoc-typst-wasm` (zero bundled CJK fonts,
//! on-demand font injection via `FontCollection::push_font_bytes`).

use std::sync::Arc;

use kdoc_transfer::{
    DocumentContent, ExportAsset, ExportDrawing, ExportWarning, MemoryResolver,
    build_single_document_bundle,
};
use kdoc_typst::{
    CompileLimits, CompileOptions, DegradationDiagnostic, FontCollection, Options, SourceFile,
    StructuredDiagnostic, Theme, compile_bundle_to_pdf, compile_typst_source, parse_theme_json,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypstAssetInput {
    pub asset_id: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub data_base64: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TypstDrawingInput {
    pub drawing_id: String,
    pub version: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub width_px: i32,
    #[serde(default)]
    pub height_px: i32,
    #[serde(default)]
    pub svg_base64: String,
    #[serde(default)]
    pub png_base64: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KdocPdfInput {
    pub document_id: String,
    #[serde(default)]
    pub locale: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub revision: Option<i64>,
    pub body: Value,
    #[serde(default)]
    pub assets: Vec<TypstAssetInput>,
    #[serde(default)]
    pub drawings: Vec<TypstDrawingInput>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KdocPdfOptions {
    #[serde(default)]
    pub strict_mode: bool,
    #[serde(default)]
    pub cover_date: String,
    #[serde(default)]
    pub theme: Option<Value>,
    #[serde(default)]
    pub limits: Option<CompileLimits>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraFileInput {
    pub rel_path: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfCompileMeta {
    pub page_count: usize,
    pub warnings: Vec<ExportWarning>,
    pub compiler_diagnostics: Vec<StructuredDiagnostic>,
    pub degradations: Vec<DegradationDiagnostic>,
    pub uses_native_mitex: bool,
}

/// Stateful PDF engine retaining parsed `FontCollection` across compiles.
pub struct TypstEngineCore {
    fonts: Arc<FontCollection>,
}

impl Default for TypstEngineCore {
    fn default() -> Self {
        Self::new()
    }
}

impl TypstEngineCore {
    pub fn new() -> Self {
        Self {
            fonts: Arc::new(FontCollection::new()),
        }
    }

    pub fn register_font(&mut self, bytes: Vec<u8>) -> usize {
        let mut next = FontCollection::new();
        for idx in 0..self.fonts.font_count() {
            if let Some(f) = self.fonts.font(idx) {
                next.push_font_bytes(f.data().as_slice().to_vec());
            }
        }
        let added = next.push_font_bytes(bytes);
        if added > 0 {
            self.fonts = Arc::new(next);
        }
        added
    }

    pub fn clear_fonts(&mut self) {
        self.fonts = Arc::new(FontCollection::new());
    }

    pub fn font_count(&self) -> usize {
        self.fonts.font_count()
    }

    pub fn loaded_font_families(&self) -> Vec<String> {
        self.fonts.family_names()
    }

    pub fn compile_kdoc_to_pdf(
        &self,
        input_json: &str,
        options_json: Option<&str>,
    ) -> Result<(Vec<u8>, PdfCompileMeta), String> {
        let input: KdocPdfInput = serde_json::from_str(input_json).map_err(|e| e.to_string())?;
        let opts: KdocPdfOptions = match options_json {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
            _ => KdocPdfOptions::default(),
        };

        let mut resolver = MemoryResolver::default();
        for a in input.assets {
            let data = decode_b64(&a.data_base64)?;
            resolver.assets.insert(
                a.asset_id.clone(),
                ExportAsset {
                    asset_id: a.asset_id,
                    filename: a.filename,
                    media_type: a.media_type,
                    byte_size: data.len() as i64,
                    data,
                    ..Default::default()
                },
            );
        }
        for d in input.drawings {
            let svg_data = decode_b64(&d.svg_base64)?;
            let png_data = decode_b64(&d.png_base64)?;
            resolver.drawings.insert(
                (d.drawing_id.clone(), d.version),
                ExportDrawing {
                    drawing_id: d.drawing_id,
                    version: d.version,
                    title: d.title,
                    width_px: d.width_px,
                    height_px: d.height_px,
                    svg_data,
                    png_data,
                    schema_data: Vec::new(),
                    zip_svg_path: String::new(),
                    metadata_only: false,
                },
            );
        }

        let theme: Option<Theme> = match opts.theme {
            Some(v) => {
                let raw = serde_json::to_vec(&v).map_err(|e| e.to_string())?;
                Some(parse_theme_json(&raw).map_err(|e| e.to_string())?)
            }
            None => None,
        };

        let doc = DocumentContent {
            document_id: input.document_id.clone(),
            locale: if input.locale.is_empty() {
                "zh-CN".to_string()
            } else {
                input.locale
            },
            title: input.title,
            slug: if input.slug.is_empty() {
                input.document_id
            } else {
                input.slug
            },
            revision: input.revision,
            body: input.body,
        };
        let mut bundle = build_single_document_bundle(&doc, &resolver).map_err(|e| e.to_string())?;
        let mut gen_opts = Options {
            single_document: true,
            theme: theme.as_ref(),
            cover_date: opts.cover_date.clone(),
            strict_mode: opts.strict_mode,
            ..Default::default()
        };
        let compile_opts = CompileOptions {
            strict_mode: opts.strict_mode,
            cover_date: opts.cover_date,
            limits: opts.limits.unwrap_or_default(),
        };
        let res = compile_bundle_to_pdf(&mut bundle, &mut gen_opts, Arc::clone(&self.fonts), &compile_opts)
            .map_err(|e| e.to_string())?;
        Ok((
            res.pdf,
            PdfCompileMeta {
                page_count: res.page_count,
                warnings: res.warnings,
                compiler_diagnostics: res.compiler_diagnostics,
                degradations: res.degradations,
                uses_native_mitex: res.uses_native_mitex,
            },
        ))
    }

    pub fn compile_typst_source_to_pdf(
        &self,
        main_typst: &str,
        extra_files_json: Option<&str>,
        options_json: Option<&str>,
    ) -> Result<(Vec<u8>, PdfCompileMeta), String> {
        let extras: Vec<ExtraFileInput> = match extra_files_json {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
            _ => Vec::new(),
        };
        let mut files = Vec::with_capacity(extras.len());
        for f in extras {
            files.push(SourceFile {
                rel_path: f.rel_path,
                data: decode_b64(&f.data_base64)?,
            });
        }
        let opts: KdocPdfOptions = match options_json {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(raw).map_err(|e| e.to_string())?,
            _ => KdocPdfOptions::default(),
        };
        let res = compile_typst_source(
            main_typst,
            &files,
            Arc::clone(&self.fonts),
            &CompileOptions {
                strict_mode: opts.strict_mode,
                cover_date: opts.cover_date,
                limits: opts.limits.unwrap_or_default(),
            },
        )
        .map_err(|e| e.to_string())?;
        Ok((
            res.pdf,
            PdfCompileMeta {
                page_count: res.page_count,
                warnings: res.warnings,
                compiler_diagnostics: res.compiler_diagnostics,
                degradations: res.degradations,
                uses_native_mitex: res.uses_native_mitex,
            },
        ))
    }
}

fn decode_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub(crate) fn decode_b64(input: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = decode_val(chunk[0]).ok_or("invalid base64 char")?;
        let b = decode_val(chunk[1]).ok_or("invalid base64 char")?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = decode_val(chunk[2]).ok_or("invalid base64 char")?;
            out.push(((b & 0x0f) << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = decode_val(chunk[3]).ok_or("invalid base64 char")?;
                out.push(((c & 0x03) << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return Err("invalid base64 padding".to_string());
        }
    }
    Ok(out)
}
