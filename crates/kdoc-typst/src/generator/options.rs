//! PDF option normalization and `main.typ` shell generation.

use kdoc_transfer::{ExportBundle, PdfPaperSize, PdfTemplate, primary_language_subtag};

use crate::escape::{root_abs_path, typst_string};
use crate::media::sanitize_typst_mime_type;
use crate::theme::{HEX_COLOR_RE, Theme, render_theme_dict};

use super::Options;
use super::sandbox::StagedAttachmentEntry;

#[derive(Debug, Clone)]
pub(crate) struct ResolvedOptions {
    pub template: String,
    pub paper: String,
    pub include_cover: bool,
    pub cover_title: String,
    pub cover_subtitle: String,
    pub cover_logo_path: String,
    pub cover_image_path: String,
    pub cover_footer: String,
    pub cover_date: String,
    pub locale: String,
    pub include_toc: bool,
    pub toc_depth: i32,
    pub number_sections: bool,
    pub page_break_per_doc: bool,
    pub header_text: String,
    pub footer_text: String,
    pub accent_color: String,
    pub theme: Option<Theme>,
    pub entry_func: String,
    pub has_base_template: bool,
}

pub(crate) fn resolve_pdf_options(bundle: &ExportBundle, opts: &Options<'_>) -> ResolvedOptions {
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

pub(crate) fn typst_lang_code(locale: &str) -> &'static str {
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

pub(crate) fn build_attachment_lines(entries: &[StagedAttachmentEntry]) -> String {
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

pub(crate) fn build_main_typst(ro: &ResolvedOptions, attachment_lines: &str, body: &str) -> String {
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
    out.push_str(&format!(
        "  cover-title: {},\n",
        typst_string(&ro.cover_title)
    ));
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
    out.push_str(&format!(
        "  cover-footer: {},\n",
        typst_string(&ro.cover_footer)
    ));
    out.push_str(&format!(
        "  cover-date: {},\n",
        typst_string(&ro.cover_date)
    ));
    out.push_str(&format!(
        "  accent-color: {},\n",
        typst_string(&ro.accent_color)
    ));
    out.push_str(&format!("  locale: {},\n", typst_string(&ro.locale)));
    out.push_str(&format!("  include-toc: {},\n", ro.include_toc));
    out.push_str(&format!("  toc-depth: {},\n", ro.toc_depth));
    out.push_str(&format!("  number-sections: {},\n", ro.number_sections));
    out.push_str(&format!(
        "  header-text: {},\n",
        typst_string(&ro.header_text)
    ));
    out.push_str(&format!(
        "  footer-text: {},\n",
        typst_string(&ro.footer_text)
    ));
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
