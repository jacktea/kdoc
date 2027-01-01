//! Virtual Typst sandbox file staging, path deduplication, and media registry.

use std::collections::{HashMap, HashSet};

use kdoc_transfer::{
    ExportAsset, ExportBundle, ExportWarningCode, NameDeduplicator, ResolvedBlock,
    drawing_zip_svg_path, sanitize_asset_filename, validate_drawing_svg,
};

use crate::escape::{posix_clean, posix_ext, posix_join};
use crate::media::{attachment_fallback_ext, ext_for_asset, prepare_sandbox_asset};
use crate::theme::CustomTemplate;
use crate::{EMBEDDED_TEMPLATE};
#[cfg(feature = "native-mitex")]
use crate::EMBEDDED_MITEX_PRELUDE;

use super::SourceFile;

#[derive(Debug, Clone)]
pub(crate) struct StagedAttachmentEntry {
    pub rel_path: String,
    pub filename: String,
    pub media_type: String,
}

pub(crate) struct SandboxStager {
    sandbox_paths: HashSet<String>,
    files: Vec<SourceFile>,
    asset_files: HashMap<String, String>,
    attachment_files: HashMap<String, String>,
    attached_paths: HashSet<String>,
    staged_attachments: Vec<StagedAttachmentEntry>,
    embedded_docs: HashSet<String>,
    unembedded_docs: HashSet<String>,
    drawing_files: HashMap<String, String>,
    mermaid_files: HashMap<String, String>,
}

impl SandboxStager {
    pub(crate) fn new() -> Self {
        let mut sandbox_paths = HashSet::new();
        sandbox_paths.insert("template.typ".to_string());
        Self {
            sandbox_paths,
            files: Vec::new(),
            asset_files: HashMap::new(),
            attachment_files: HashMap::new(),
            attached_paths: HashSet::new(),
            staged_attachments: Vec::new(),
            embedded_docs: HashSet::new(),
            unembedded_docs: HashSet::new(),
            drawing_files: HashMap::new(),
            mermaid_files: HashMap::new(),
        }
    }

    pub(crate) fn push_file(&mut self, rel_path: String, data: Vec<u8>) {
        self.files.push(SourceFile { rel_path, data });
    }

    pub(crate) fn into_files(self) -> Vec<SourceFile> {
        self.files
    }

    pub(crate) fn staged_attachments(&self) -> &[StagedAttachmentEntry] {
        &self.staged_attachments
    }

    pub(crate) fn asset_path(&self, asset_id: &str) -> Option<&str> {
        self.asset_files
            .get(asset_id)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn drawing_path(&self, key: &str) -> Option<&str> {
        self.drawing_files
            .get(key)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn mermaid_path(&self, sha: &str) -> Option<&str> {
        self.mermaid_files
            .get(sha)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn is_attachment_fully_embedded(&self, doc_id: &str) -> bool {
        self.embedded_docs.contains(doc_id) && !self.unembedded_docs.contains(doc_id)
    }

    pub(crate) fn dedup_sandbox_path(&mut self, rel: &str) -> String {
        let mut clean = posix_clean(rel.trim_start_matches('/'));
        if clean == "." || clean.starts_with("..") {
            clean = "assets/asset.bin".to_string();
        }
        if self.sandbox_paths.insert(clean.clone()) {
            return clean;
        }
        let ext = posix_ext(&clean).to_string();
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

    pub(crate) fn stage_template_files(&mut self, custom_template: Option<&CustomTemplate>) {
        if let Some(ct) = custom_template {
            self.push_file(
                "template-base.typ".to_string(),
                EMBEDDED_TEMPLATE.as_bytes().to_vec(),
            );
            self.push_file("template.typ".to_string(), ct.source.as_bytes().to_vec());
            self.sandbox_paths.insert("template-base.typ".to_string());
            for asset in &ct.assets {
                let clean_rel = posix_clean(&asset.rel_path.trim().replace('\\', "/"));
                self.sandbox_paths.insert(clean_rel.clone());
                self.push_file(clean_rel, asset.data.clone());
            }
        } else {
            self.push_file(
                "template.typ".to_string(),
                EMBEDDED_TEMPLATE.as_bytes().to_vec(),
            );
        }
    }

    #[cfg(feature = "native-mitex")]
    pub(crate) fn stage_mitex_prelude(&mut self) {
        if self.sandbox_paths.insert("mitex-prelude.typ".to_string()) {
            self.push_file(
                "mitex-prelude.typ".to_string(),
                EMBEDDED_MITEX_PRELUDE.as_bytes().to_vec(),
            );
        }
    }

    pub(crate) fn stage_bundle_assets(&mut self, bundle: &ExportBundle) {
        for asset_id in &bundle.asset_order {
            let Some((zip_path, media_type, raw_data)) = bundle.assets.get(asset_id).map(|a| {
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
                let rel = self.dedup_sandbox_path(&rel);
                self.asset_files.insert(asset_id.clone(), rel.clone());
                self.push_file(rel, data);
            }
        }
    }

    pub(crate) fn stage_bundle_mermaids(&mut self, bundle: &ExportBundle) {
        for sha in &bundle.mermaid_render_order {
            let Some((media_type, data)) = bundle
                .mermaid_renders
                .get(sha)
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
                let rel = self.dedup_sandbox_path(&rel);
                self.mermaid_files.insert(sha.clone(), rel.clone());
                self.push_file(rel, bytes);
            }
        }
    }

    pub(crate) fn stage_bundle_drawings(&mut self, bundle: &ExportBundle) {
        for dr_key in &bundle.drawing_order {
            let Some(dr) = bundle.drawings.get(dr_key) else {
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
                let rel = self.dedup_sandbox_path(&rel);
                self.drawing_files.insert(dr_key.clone(), rel.clone());
                self.push_file(rel, bytes);
                continue;
            }
            if !dr.png_data.is_empty() {
                let png_path = if let Some(stem) = svg_path.strip_suffix(".svg") {
                    format!("{stem}.png")
                } else {
                    format!("{svg_path}.png")
                };
                if let Some((rel, bytes)) =
                    prepare_sandbox_asset(&png_path, "image/png", &dr.png_data)
                {
                    let rel = self.dedup_sandbox_path(&rel);
                    self.drawing_files.insert(dr_key.clone(), rel.clone());
                    self.push_file(rel, bytes);
                }
            }
        }
    }

    pub(crate) fn stage_cover_asset(
        &mut self,
        bundle: &mut ExportBundle,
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
            bundle.add_warning(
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
            bundle.add_warning(
                ExportWarningCode::ImageUnavailable,
                &format!("{kind_label} asset invalid or unsupported during PDF export"),
                "",
            );
            return String::new();
        };
        let deduped = self.dedup_sandbox_path(&clean_rel);
        self.push_file(deduped.clone(), data);
        deduped
    }

    pub(crate) fn stage_attachments(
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
                            self.push_file(rel.clone(), data);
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
}
