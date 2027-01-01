//! Localized callout labels mirroring `transfer/labels.go`.

/// Returns the normalized lowercase primary language subtag of a BCP-47 locale
/// (e.g. `"zh-CN"` -> `"zh"`, `"en_US"` -> `"en"`).
pub fn primary_language_subtag(locale: &str) -> String {
    let trimmed = locale.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    match trimmed.find(['-', '_']) {
        Some(idx) => trimmed[..idx].to_string(),
        None => trimmed,
    }
}

/// Reports whether `locale` resolves to Chinese (`"zh"` / `"zh-*"`).
pub fn is_chinese_locale(locale: &str) -> bool {
    primary_language_subtag(locale) == "zh"
}

fn callout_table(lang: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match lang {
        "zh" => ("说明", "提示", "警告", "重要"),
        "ja" => ("注記", "ヒント", "警告", "重要"),
        "ko" => ("참고", "팁", "경고", "중요"),
        "fr" => ("Note", "Astuce", "Avertissement", "Important"),
        "de" => ("Hinweis", "Tipp", "Warnung", "Wichtig"),
        "es" => ("Nota", "Consejo", "Advertencia", "Importante"),
        _ => ("Note", "Tip", "Warning", "Important"),
    }
}

/// Returns the localized callout title matching `@jacktea/kdoc-renderer`.
/// Empty locales default to Chinese; unrecognized locales fall back to English.
pub fn callout_label(kind: &str, locale: &str) -> &'static str {
    let lang = primary_language_subtag(locale);
    let lang = if lang.is_empty() { "zh" } else { lang.as_str() };
    let (info, tip, warning, danger) = callout_table(lang);
    match kind {
        "tip" => tip,
        "warning" => warning,
        "danger" => danger,
        _ => info,
    }
}

/// Reports whether `text` matches any localized callout title (or historical
/// export label `"信息"`/`"危险"`/`"Info"`/`"Danger"`).
pub fn is_known_callout_label(text: &str) -> bool {
    matches!(
        text.trim(),
        "信息"
            | "危险"
            | "Info"
            | "Danger"
            | "说明"
            | "提示"
            | "警告"
            | "重要"
            | "Note"
            | "Tip"
            | "Warning"
            | "Important"
            | "注記"
            | "ヒント"
            | "참고"
            | "팁"
            | "경고"
            | "중요"
            | "Astuce"
            | "Avertissement"
            | "Hinweis"
            | "Tipp"
            | "Warnung"
            | "Wichtig"
            | "Nota"
            | "Consejo"
            | "Advertencia"
    )
}
