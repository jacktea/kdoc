//! Word round-trip exporter emitting unlocked `.docx` with L0/L1/L2 anchors
//! and paired `ExportSnapshot` mirroring `transfer/docxroundtrip/export.go`.
//! Zero `SystemTime::now()` or `std::fs` usage; callers supply `export_id` /
//! `created_at` (with deterministic fallback when omitted).

use std::collections::{HashMap, HashSet};

use kdoc_transfer::{
    DocumentContent, ExportResolver, ImageRasterizer, ResolvedBlock, build_single_document_bundle,
    normalize_heading_level, sha256_hex, validate_kdoc_body,
};
use serde_json::{Map, Value};

use crate::DocxError;
use crate::space::export_single_document;
use crate::styles::{CoreProperties, CustomProperty, DocProperties};
use crate::writer::{RenderOptions, RoundTripRenderOptions, SectionDecoration};
use crate::xml_dom::xml_escape_text;

use super::fingerprint::compute_asset_fingerprint;
use super::model::{
    AssetFingerprint, BOOKMARK_PREFIX_BLOCK, BOOKMARK_PREFIX_SECTION, BookmarkTarget,
    DEFAULT_READONLY_MARKER, DEFAULT_REVIEW_BANNER_TEXT, ExportMode, ExportScopeFilter,
    ExportSnapshot, IncludeMode, MAX_BOOKMARK_LENGTH, PROTOCOL_VERSION, RoleKind, STYLE_ID_READONLY_HINT,
    STYLE_ID_REQ_TITLE, ScopeType, SectionMeta, SourceScope, format_core_fallback,
};

pub const DF_REQ_TITLE_STYLE_XML: &str = concat!(
    r#"<w:style w:type="paragraph" w:styleId="DFReqTitle"><w:name w:val="DFReqTitle"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="140" w:after="60"/></w:pPr><w:rPr><w:b/><w:color w:val="0F172A"/><w:sz w:val="23"/><w:szCs w:val="23"/></w:rPr></w:style>"#,
    r#"<w:style w:type="character" w:styleId="DFReadonlyHint"><w:name w:val="DFReadonlyHint"/><w:basedOn w:val="DefaultParagraphFont"/><w:rPr><w:color w:val="64748B"/><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr></w:style>"#,
);

const LOSSLESS_BLOCK_TYPES: &[&str] = &[
    "section",
    "heading",
    "paragraph",
    "bulletList",
    "orderedList",
    "listItem",
    "blockquote",
    "table",
    "tableRow",
    "tableHeader",
    "tableCell",
    "codeBlock",
    "divider",
    "image",
    "attachment",
    "hardBreak",
];

/// Request parameters for `export_roundtrip`.
pub struct ExportRequest<'a> {
    pub export_id: String,
    pub mode: ExportMode,
    pub scope_type: ScopeType,
    pub is_composite: bool,
    pub scope_id: String,
    pub title: String,
    pub locale: String,
    pub base_revision: i32,
    pub cut_tx_seq: i64,
    pub created_at: String,
    pub created_by: String,
    pub document: Value,
    pub section_meta: HashMap<String, SectionMeta>,
    pub source_scopes: HashMap<String, SourceScope>,
    pub compose_source_map: Option<Map<String, Value>>,
    pub scope_filter: Option<ExportScopeFilter>,
    pub resolver: &'a dyn ExportResolver,
    pub embed_core_fallback: Option<bool>,
    pub readonly_marker: String,
    pub mark_heading_numbers: Option<bool>,
    pub include_block_bookmarks: Option<bool>,
    pub svg_rasterizer: Option<&'a dyn ImageRasterizer>,
}

/// Output bytes and paired `ExportSnapshot` from `export_roundtrip`.
#[derive(Debug, Clone)]
pub struct ExportOutput {
    pub docx_bytes: Vec<u8>,
    pub snapshot: ExportSnapshot,
    pub filename: String,
}

/// Builds an unlocked OOXML `.docx` document with L0/L1/L2 redundant anchors
/// and returns its paired `ExportSnapshot`.
pub fn export_roundtrip(req: &ExportRequest<'_>) -> Result<ExportOutput, DocxError> {
    if !req.document.is_object() {
        return Err(DocxError::RoundTrip("document must be an object".to_string()));
    }
    validate_kdoc_body(&req.document)?;
    if let Some(block_id) = find_unexpanded_document_include(&req.document) {
        return Err(DocxError::RoundTrip(format!(
            "document contains unexpanded documentInclude block: {block_id}"
        )));
    }

    let mode = req.mode;
    if mode != ExportMode::Collaboration && mode != ExportMode::Review {
        return Err(DocxError::RoundTrip(format!(
            "unsupported docx export mode {:?}",
            mode.as_str()
        )));
    }

    let mut is_composite = req.is_composite || req.source_scopes.len() > 1;
    if !is_composite {
        for src in req.source_scopes.values() {
            if (!src.include_mode.is_empty() && src.include_mode != IncludeMode::Own)
                || (!src.spec_id.is_empty()
                    && !req.scope_id.is_empty()
                    && src.spec_id != req.scope_id)
            {
                is_composite = true;
                break;
            }
        }
    }

    let locale = if req.locale.trim().is_empty() {
        "zh-CN".to_string()
    } else {
        req.locale.trim().to_string()
    };
    let created_at = if req.created_at.trim().is_empty() {
        "1970-01-01T00:00:00Z".to_string()
    } else {
        req.created_at.trim().to_string()
    };
    let export_id = if req.export_id.trim().is_empty() {
        deterministic_export_id(&req.scope_id, req.base_revision, &req.document)
    } else {
        req.export_id.trim().to_string()
    };
    let readonly_marker = if req.readonly_marker.trim().is_empty() {
        DEFAULT_READONLY_MARKER.to_string()
    } else {
        req.readonly_marker.trim().to_string()
    };
    let embed_core_fallback = req.embed_core_fallback.unwrap_or(true);
    let mark_heading_numbers = req.mark_heading_numbers.unwrap_or(true);
    let include_block_bookmarks = req.include_block_bookmarks.unwrap_or(true);
    let title = if req.title.trim().is_empty() {
        "Specification Export".to_string()
    } else {
        req.title.trim().to_string()
    };

    let doc_content = DocumentContent {
        document_id: if req.scope_id.trim().is_empty() {
            "rt-doc".to_string()
        } else {
            req.scope_id.clone()
        },
        locale: locale.clone(),
        title: title.clone(),
        slug: String::new(),
        revision: Some(i64::from(req.base_revision)),
        body: req.document.clone(),
    };
    let mut bundle = build_single_document_bundle(&doc_content, req.resolver)?;

    let mut section_bookmarks: HashMap<String, String> = HashMap::new();
    let mut block_bookmarks: HashMap<String, String> = HashMap::new();
    let mut bookmark_map: HashMap<String, BookmarkTarget> = HashMap::new();
    let mut used_bookmarks: HashSet<String> = HashSet::new();

    let mut claim_token = |prefix: &str, seed: &str| -> String {
        let hex = sha256_hex(format!("{prefix}:{seed}").as_bytes());
        let mut len = 10;
        while len <= hex.len() {
            let cand = format!("{prefix}{}", &hex[..len]);
            if cand.len() > MAX_BOOKMARK_LENGTH {
                break;
            }
            if used_bookmarks.insert(cand.clone()) {
                return cand;
            }
            len += 2;
        }
        let mut i = 2usize;
        loop {
            let suffix = format!("_{i}");
            let max_hash = MAX_BOOKMARK_LENGTH.saturating_sub(prefix.len() + suffix.len()).min(hex.len());
            let cand = format!("{prefix}{}{suffix}", &hex[..max_hash]);
            if used_bookmarks.insert(cand.clone()) {
                return cand;
            }
            i += 1;
        }
    };

    let mut section_meta_map: HashMap<String, SectionMeta> = HashMap::new();
    let mut degraded_ids: Vec<String> = Vec::new();

    fn collect_degraded(blocks: &[Value], out: &mut Vec<String>) {
        for raw in blocks {
            let Some(obj) = raw.as_object() else {
                continue;
            };
            let typ = obj.get("type").and_then(Value::as_str).unwrap_or_default();
            let id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
            if !LOSSLESS_BLOCK_TYPES.contains(&typ) && !id.is_empty() {
                out.push(id.to_string());
            }
            if let Some(children) = obj.get("content").and_then(Value::as_array) {
                collect_degraded(children, out);
            }
        }
    }

    let mut first_section_id = String::new();
    if let Some(top) = req.document.get("content").and_then(Value::as_array) {
        for raw in top {
            let Some(obj) = raw.as_object() else {
                continue;
            };
            let typ = obj.get("type").and_then(Value::as_str).unwrap_or_default();
            let id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
            if typ == "section" && !id.is_empty() {
                if first_section_id.is_empty() {
                    first_section_id = id.to_string();
                }
                let bm = claim_token(BOOKMARK_PREFIX_SECTION, id);
                section_bookmarks.insert(id.to_string(), bm.clone());
                bookmark_map.insert(
                    bm,
                    BookmarkTarget {
                        kind: "section".to_string(),
                        target_id: id.to_string(),
                        section_id: id.to_string(),
                    },
                );

                let mut meta = req.section_meta.get(id).cloned().unwrap_or_default();
                if meta.section_id.is_empty() {
                    meta.section_id = id.to_string();
                }
                if meta.object_id.is_empty() {
                    meta.object_id = id.to_string();
                }
                if meta.role_kind.is_empty() {
                    meta.role_kind = infer_section_role(raw);
                }
                if !meta.source_id.is_empty()
                    && let Some(src) = req.source_scopes.get(&meta.source_id)
                {
                    if meta.source_spec_id.is_empty() && !src.spec_id.is_empty() {
                        meta.source_spec_id = src.spec_id.clone();
                    }
                    if meta.include_mode.is_empty() {
                        meta.include_mode = src.include_mode.clone();
                    }
                    if src.include_mode == IncludeMode::Pinned {
                        meta.read_only = true;
                    }
                }
                if meta.source_spec_id.is_empty() {
                    meta.source_spec_id = req.scope_id.clone();
                }
                if meta.include_mode == IncludeMode::Pinned {
                    meta.read_only = true;
                }
                if meta.role_kind == RoleKind::Heading && meta.hierarchy_depth <= 0 {
                    meta.hierarchy_depth = infer_heading_depth(raw);
                }
                section_meta_map.insert(id.to_string(), meta);

                if include_block_bookmarks
                    && let Some(children) = obj.get("content").and_then(Value::as_array)
                {
                    for child in children {
                        if let Some(cid) = child
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            let seed = format!("{id}/{cid}");
                            let cbm = claim_token(BOOKMARK_PREFIX_BLOCK, &seed);
                            block_bookmarks.insert(cid.to_string(), cbm.clone());
                            bookmark_map.insert(
                                cbm,
                                BookmarkTarget {
                                    kind: "block".to_string(),
                                    target_id: cid.to_string(),
                                    section_id: id.to_string(),
                                },
                            );
                        }
                    }
                }
                if let Some(children) = obj.get("content").and_then(Value::as_array) {
                    collect_degraded(children, &mut degraded_ids);
                }
            } else {
                collect_degraded(std::slice::from_ref(raw), &mut degraded_ids);
            }
        }
    }

    let mut marker_set: HashSet<String> = HashSet::new();
    let mut readonly_markers: Vec<String> = Vec::new();
    let mut add_marker = |s: &str| {
        let trimmed = s.trim();
        if !trimmed.is_empty() && marker_set.insert(trimmed.to_string()) {
            readonly_markers.push(trimmed.to_string());
        }
    };
    if mode == ExportMode::Review {
        add_marker(DEFAULT_REVIEW_BANNER_TEXT);
        add_marker(&readonly_marker);
    }
    for meta in section_meta_map.values() {
        if meta.role_kind.is_item_title_role()
            && (meta.read_only
                || meta.include_mode == IncludeMode::Pinned
                || mode == ExportMode::Review)
        {
            add_marker(&readonly_marker);
            break;
        }
    }

    // Asset fingerprints (pure Rust + optional host SVG rasterizer).
    let mut asset_fingerprints: HashMap<String, AssetFingerprint> = HashMap::new();
    let asset_ids: Vec<String> = bundle.assets.keys().cloned().collect();
    for asset_id in asset_ids {
        let Some(asset) = bundle.assets.get_mut(&asset_id) else {
            continue;
        };
        let data = if !asset.data.is_empty() {
            asset.data.clone()
        } else {
            asset.load_bytes().unwrap_or_default()
        };
        if !data.is_empty() {
            let fp = compute_asset_fingerprint(&data, &asset.media_type, req.svg_rasterizer);
            asset_fingerprints.insert(asset_id, fp);
        }
    }
    for (key, drawing) in &bundle.drawings {
        if !drawing.png_data.is_empty() {
            asset_fingerprints.insert(
                format!("drawing:{key}"),
                compute_asset_fingerprint(&drawing.png_data, "image/png", req.svg_rasterizer),
            );
        } else if !drawing.svg_data.is_empty() {
            asset_fingerprints.insert(
                format!("drawing:{key}"),
                compute_asset_fingerprint(&drawing.svg_data, "image/svg+xml", req.svg_rasterizer),
            );
        }
    }

    let meta_ref = &section_meta_map;
    let first_id_ref = &first_section_id;
    let marker_ref = &readonly_marker;
    let decorator = move |sec: &ResolvedBlock| -> SectionDecoration {
        let mut dec = SectionDecoration::default();
        let mut prefix = String::new();
        if mode == ExportMode::Review && sec.id == *first_id_ref {
            prefix.push_str(&render_review_banner_xml(DEFAULT_REVIEW_BANNER_TEXT));
        }
        if let Some(meta) = meta_ref.get(&sec.id) {
            if meta.role_kind == RoleKind::Heading {
                if !section_starts_with_heading(&sec.content) {
                    let depth = meta.hierarchy_depth.clamp(1, 6);
                    let heading_text = meta.title.trim();
                    if !heading_text.is_empty() {
                        prefix.push_str(&format!(
                            r#"<w:p><w:pPr><w:pStyle w:val="Heading{depth}"/></w:pPr><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                            xml_escape_text(heading_text)
                        ));
                    }
                }
            } else if meta.role_kind.is_item_title_role() {
                let nest = meta.req_nesting_level.max(0);
                dec.extra_indent_twips = nest * 360;
                dec.suppress_heading_numbering = true;
                let title_text = format_item_title(&meta.foreign_key, &meta.title);
                let show_ro = meta.read_only
                    || meta.include_mode == IncludeMode::Pinned
                    || mode == ExportMode::Review;
                if !title_text.is_empty() || show_ro {
                    prefix.push_str(&render_req_title_paragraph_xml(
                        &title_text,
                        dec.extra_indent_twips,
                        show_ro,
                        marker_ref,
                    ));
                }
            } else if meta.role_kind == RoleKind::Information {
                dec.suppress_heading_numbering = true;
            }
        }
        dec.prefix_xml = prefix;
        dec
    };

    let custom_props = vec![
        CustomProperty {
            name: "df_rt_version".to_string(),
            value: PROTOCOL_VERSION.to_string(),
        },
        CustomProperty {
            name: "df_rt_export_id".to_string(),
            value: export_id.clone(),
        },
        CustomProperty {
            name: "df_rt_scope_type".to_string(),
            value: "specification".to_string(),
        },
        CustomProperty {
            name: "df_rt_is_composite".to_string(),
            value: is_composite.to_string(),
        },
        CustomProperty {
            name: "df_rt_scope_id".to_string(),
            value: req.scope_id.clone(),
        },
        CustomProperty {
            name: "df_rt_base_rev".to_string(),
            value: req.base_revision.to_string(),
        },
        CustomProperty {
            name: "df_rt_mode".to_string(),
            value: mode.as_str().to_string(),
        },
    ];
    let core_props = embed_core_fallback.then(|| CoreProperties {
        title: title.clone(),
        creator: if req.created_by.trim().is_empty() {
            "DocFabric".to_string()
        } else {
            req.created_by.trim().to_string()
        },
        description: format!("{title} {}", format_core_fallback(&export_id)),
        created: created_at.clone(),
        modified: created_at.clone(),
    });

    let opts = RenderOptions {
        doc_props: Some(DocProperties {
            core: core_props,
            custom: custom_props,
        }),
        round_trip: Some(RoundTripRenderOptions {
            extra_styles_xml: DF_REQ_TITLE_STYLE_XML.to_string(),
            mark_heading_numbers,
            section_bookmarks,
            block_bookmarks,
            section_decorator: Some(&decorator),
        }),
        svg_rasterizer: req.svg_rasterizer,
        ..RenderOptions::default()
    };

    let exp_res = export_single_document(&mut bundle, &opts)?;
    degraded_ids.sort();

    let snapshot = ExportSnapshot {
        export_id,
        protocol_version: PROTOCOL_VERSION,
        source_format: "docx".to_string(),
        export_mode: mode,
        scope_type: ScopeType::Specification,
        is_composite,
        scope_id: req.scope_id.clone(),
        base_revision: req.base_revision,
        cut_tx_seq: req.cut_tx_seq,
        created_at,
        created_by: req.created_by.clone(),
        source_scopes: req.source_scopes.clone(),
        compose_source_map: req.compose_source_map.clone(),
        scope_filter: req.scope_filter.clone(),
        bookmark_map,
        section_meta: section_meta_map,
        base_document: Some(req.document.clone()),
        asset_fingerprints,
        readonly_markers,
        degraded_block_ids: degraded_ids,
    };

    Ok(ExportOutput {
        docx_bytes: exp_res.data,
        snapshot,
        filename: exp_res.filename,
    })
}

fn render_review_banner_xml(text: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="140"/><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="6" w:color="CBD5E1"/></w:pBdr><w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{STYLE_ID_READONLY_HINT}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
        xml_escape_text(text)
    )
}

fn render_req_title_paragraph_xml(
    title: &str,
    indent_twips: i32,
    show_read_only: bool,
    readonly_marker: &str,
) -> String {
    let mut out = format!(r#"<w:p><w:pPr><w:pStyle w:val="{STYLE_ID_REQ_TITLE}"/>"#);
    if indent_twips > 0 {
        out.push_str(&format!(r#"<w:ind w:left="{indent_twips}"/>"#));
    }
    if show_read_only {
        out.push_str(r#"<w:shd w:val="clear" w:color="auto" w:fill="F1F5F9"/>"#);
    }
    out.push_str("</w:pPr>");
    if !title.is_empty() {
        out.push_str(&format!(
            r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
            xml_escape_text(title)
        ));
    }
    if show_read_only && !readonly_marker.is_empty() {
        let sep = if title.is_empty() { "" } else { " " };
        out.push_str(&format!(
            r#"<w:r><w:rPr><w:rStyle w:val="{STYLE_ID_READONLY_HINT}"/></w:rPr><w:t xml:space="preserve">{sep}{}</w:t></w:r>"#,
            xml_escape_text(readonly_marker)
        ));
    }
    out.push_str("</w:p>");
    out
}

fn format_item_title(foreign_key: &str, title: &str) -> String {
    let fk = foreign_key.trim();
    let t = title.trim();
    if !fk.is_empty() && !t.is_empty() {
        format!("[{fk}] {t}")
    } else if !fk.is_empty() {
        format!("[{fk}]")
    } else {
        t.to_string()
    }
}

fn infer_section_role(sec: &Value) -> RoleKind {
    if sec
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|f| f.get("type"))
        .and_then(Value::as_str)
        == Some("heading")
    {
        RoleKind::Heading
    } else {
        RoleKind::Information
    }
}

fn infer_heading_depth(sec: &Value) -> i32 {
    if let Some(first) = sec
        .get("content")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        && first.get("type").and_then(Value::as_str) == Some("heading")
    {
        let level_val = first.get("attrs").and_then(|a| a.get("level"));
        return normalize_heading_level(level_val) as i32;
    }
    1
}

fn section_starts_with_heading(blocks: &[ResolvedBlock]) -> bool {
    blocks.first().is_some_and(|b| b.block_type == "heading")
}

fn find_unexpanded_document_include(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some("documentInclude") {
                return Some(
                    map.get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("documentInclude")
                        .to_string(),
                );
            }
            if let Some(ch) = map.get("content") {
                return find_unexpanded_document_include(ch);
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_unexpanded_document_include(item) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn deterministic_export_id(scope_id: &str, base_rev: i32, doc: &Value) -> String {
    let serialized = serde_json::to_vec(doc).unwrap_or_default();
    let mut seed = Vec::with_capacity(scope_id.len() + 16 + serialized.len());
    seed.extend_from_slice(scope_id.as_bytes());
    seed.push(b':');
    seed.extend_from_slice(base_rev.to_string().as_bytes());
    seed.push(b':');
    seed.extend_from_slice(&serialized);
    let hex = sha256_hex(&seed);
    format!("exp-{}", &hex[..16])
}
