//! Safe deterministic `.reqif` and `.reqifz` archive reader/writer mirroring
//! `transfer/reqif/package_zip.go`.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Write};

use kdoc_transfer::{
    TransferError, ZIP_BOMB_RATIO_THRESHOLD, deterministic_zip_options, is_zip_symlink,
    posix_path_base, posix_path_ext, read_zip_entry_bounded,
};
use zip::{ZipArchive, ZipWriter};

use crate::ReqIFError;
use crate::model::Document;
use crate::xml_decode::{DecodeOptions, decode_xml};
use crate::xml_encode::{EncodeOptions, encode_xml};

pub const DEFAULT_MAX_PACKAGE_COMPRESSED_BYTES: usize = 50 << 20;
pub const DEFAULT_MAX_PACKAGE_UNCOMPRESSED_BYTES: u64 = 200 << 20;
pub const DEFAULT_MAX_PACKAGE_ENTRIES: usize = 2000;
pub const DEFAULT_MAX_PACKAGE_EXPANSION_RATIO: u64 = 20;

/// Unpacked `.reqif` or `.reqifz` ReqIF exchange bundle.
#[derive(Debug, Clone, Default)]
pub struct Package {
    pub reqif_name: String,
    pub document: Document,
    pub additional_documents: BTreeMap<String, Document>,
    pub files: HashMap<String, Vec<u8>>,
}

/// Configures `.reqif`/`.reqifz` parsing and decompression bounds.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReadPackageOptions {
    pub max_compressed_bytes: usize,
    pub max_uncompressed_bytes: u64,
    pub max_entries: usize,
    pub max_expansion_ratio: u64,
    pub xml_options: DecodeOptions,
}

impl ReadPackageOptions {
    pub fn with_defaults(self) -> Self {
        Self {
            max_compressed_bytes: if self.max_compressed_bytes == 0 {
                DEFAULT_MAX_PACKAGE_COMPRESSED_BYTES
            } else {
                self.max_compressed_bytes
            },
            max_uncompressed_bytes: if self.max_uncompressed_bytes == 0 {
                DEFAULT_MAX_PACKAGE_UNCOMPRESSED_BYTES
            } else {
                self.max_uncompressed_bytes
            },
            max_entries: if self.max_entries == 0 {
                DEFAULT_MAX_PACKAGE_ENTRIES
            } else {
                self.max_entries
            },
            max_expansion_ratio: if self.max_expansion_ratio == 0 {
                DEFAULT_MAX_PACKAGE_EXPANSION_RATIO
            } else {
                self.max_expansion_ratio
            },
            xml_options: self.xml_options.with_defaults(),
        }
    }
}

/// Reports whether `data` starts with a ZIP local-header or empty-archive signature.
pub fn is_zip_archive(data: &[u8]) -> bool {
    data.len() >= 4
        && (data.starts_with(&[b'P', b'K', 0x03, 0x04])
            || data.starts_with(&[b'P', b'K', 0x05, 0x06]))
}

/// Reads either a standalone `.reqif` XML payload or a `.reqifz` ZIP package,
/// enforcing symlink, path-traversal, XXE, and ZIP-bomb protections.
pub fn read_package(data: &[u8], opts: ReadPackageOptions) -> Result<Package, ReqIFError> {
    let opts = opts.with_defaults();
    if !is_zip_archive(data) {
        let doc = decode_xml(data, opts.xml_options)?;
        return Ok(Package {
            reqif_name: "document.reqif".to_string(),
            document: doc,
            additional_documents: BTreeMap::new(),
            files: HashMap::new(),
        });
    }

    if data.len() > opts.max_compressed_bytes {
        return Err(ReqIFError::ZipBomb(format!(
            "compressed size {} exceeds limit {}",
            data.len(),
            opts.max_compressed_bytes
        )));
    }
    let mut zr = ZipArchive::new(Cursor::new(data))?;
    if zr.len() > opts.max_entries {
        return Err(ReqIFError::ZipBomb(format!(
            "entry count {} exceeds limit {}",
            zr.len(),
            opts.max_entries
        )));
    }

    let mut raw_entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut reqif_names: Vec<String> = Vec::new();
    let mut total_uncompressed: u64 = 0;

    for i in 0..zr.len() {
        let mut f = zr.by_index(i)?;
        let raw_name = f.name().to_string();
        if is_zip_symlink(&f) {
            return Err(ReqIFError::UnsafeArchivePath(format!(
                "symlink entry {raw_name:?} forbidden"
            )));
        }
        if f.is_dir() || raw_name.ends_with('/') {
            let trimmed = raw_name.trim_end_matches('/');
            if !trimmed.is_empty() {
                validate_archive_path(trimmed)?;
            }
            continue;
        }
        let clean = validate_archive_path(&raw_name)?;
        let remaining = opts.max_uncompressed_bytes.saturating_sub(total_uncompressed);
        let entry_bytes = read_zip_entry_bounded(
            &mut f,
            remaining,
            opts.max_expansion_ratio as usize,
            ZIP_BOMB_RATIO_THRESHOLD,
        )
        .map_err(|err| match err {
            TransferError::ZipEntryTooLarge { .. } | TransferError::ZipExpansionTooLarge { .. } => {
                ReqIFError::ZipBomb(err.to_string())
            }
            other => ReqIFError::InvalidReqIF(format!("read {clean:?}: {other}")),
        })?;
        total_uncompressed += entry_bytes.len() as u64;
        if clean.to_ascii_lowercase().ends_with(".reqif") {
            reqif_names.push(clean.clone());
        }
        raw_entries.insert(clean, entry_bytes);
    }

    if reqif_names.is_empty() {
        return Err(ReqIFError::InvalidReqIF(
            "archive contains no .reqif entry".to_string(),
        ));
    }
    reqif_names.sort();

    let main_name = reqif_names[0].clone();
    let main_bytes = raw_entries.remove(&main_name).unwrap_or_default();
    let main_doc = decode_xml(&main_bytes, opts.xml_options)
        .map_err(|e| ReqIFError::InvalidReqIF(format!("decode {main_name}: {e}")))?;
    let mut additional = BTreeMap::new();
    for name in &reqif_names[1..] {
        if let Some(bytes) = raw_entries.remove(name) {
            let doc = decode_xml(&bytes, opts.xml_options)
                .map_err(|e| ReqIFError::InvalidReqIF(format!("decode {name}: {e}")))?;
            additional.insert(name.clone(), doc);
        }
    }

    Ok(Package {
        reqif_name: main_name,
        document: main_doc,
        additional_documents: additional,
        files: raw_entries.into_iter().collect(),
    })
}

/// Serializes a `Document` as standalone `.reqif` XML bytes.
pub fn write_reqif(doc: &Document, opts: EncodeOptions) -> Result<Vec<u8>, ReqIFError> {
    encode_xml(doc, opts)
}

/// Serializes a `Package` into a deterministic `.reqifz` ZIP archive.
pub fn write_reqifz(pkg: &Package, opts: EncodeOptions) -> Result<Vec<u8>, ReqIFError> {
    let mut reqif_name = pkg.reqif_name.trim().to_string();
    if reqif_name.is_empty() {
        reqif_name = "document.reqif".to_string();
    }
    if !reqif_name.to_ascii_lowercase().ends_with(".reqif") {
        reqif_name.push_str(".reqif");
    }
    let clean_main = validate_archive_path(&reqif_name)?;
    let main_xml = encode_xml(&pkg.document, opts)?;

    let mut buf = Cursor::new(Vec::new());
    let mut zw = ZipWriter::new(&mut buf);
    let zip_opts = deterministic_zip_options();

    zw.start_file(&clean_main, zip_opts)?;
    zw.write_all(&main_xml)?;

    for (raw_name, doc) in &pkg.additional_documents {
        let clean = validate_archive_path(raw_name)?;
        if clean == clean_main {
            continue;
        }
        let xml = encode_xml(doc, opts)?;
        zw.start_file(&clean, zip_opts)?;
        zw.write_all(&xml)?;
    }

    let mut file_names: Vec<&String> = pkg.files.keys().collect();
    file_names.sort();
    for raw_name in file_names {
        let clean = validate_archive_path(raw_name)?;
        zw.start_file(&clean, zip_opts)?;
        zw.write_all(&pkg.files[raw_name])?;
    }

    zw.finish()?;
    Ok(buf.into_inner())
}

pub(crate) fn validate_archive_path(raw: &str) -> Result<String, ReqIFError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(ReqIFError::UnsafeArchivePath(
            "empty or NUL path".to_string(),
        ));
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(ReqIFError::UnsafeArchivePath(format!(
            "absolute path {raw:?} forbidden"
        )));
    }
    if raw.contains(':') {
        return Err(ReqIFError::UnsafeArchivePath(format!(
            "drive/scheme prefix in {raw:?} forbidden"
        )));
    }
    let normalized = raw.replace('\\', "/");
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(ReqIFError::UnsafeArchivePath(format!(
                "illegal path segment in {raw:?}"
            )));
        }
    }
    Ok(normalized)
}

pub(crate) fn is_external_media_uri(ref_str: &str) -> bool {
    let lower = ref_str.trim().to_ascii_lowercase();
    ["http:", "https:", "data:", "javascript:", "vbscript:", "file:", "ftp:", "//"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Validates an `<xhtml:object data="...">` relative path against
/// `base_reqif_path` inside a `.reqifz` archive.
pub fn resolve_media_path(base_reqif_path: &str, ref_str: &str) -> Result<String, ReqIFError> {
    let trimmed = ref_str.trim();
    if trimmed.is_empty() {
        return Err(ReqIFError::UnsafeMediaPath("empty media path".to_string()));
    }
    if trimmed.contains('\0') {
        return Err(ReqIFError::UnsafeMediaPath(
            "NUL byte in media path".to_string(),
        ));
    }
    if is_external_media_uri(trimmed) {
        return Err(ReqIFError::UnsafeMediaPath(format!(
            "external URI {trimmed:?} forbidden"
        )));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return Err(ReqIFError::UnsafeMediaPath(format!(
            "absolute path {trimmed:?} forbidden"
        )));
    }
    if trimmed.contains('\\') || trimmed.contains(':') {
        return Err(ReqIFError::UnsafeMediaPath(format!(
            "illegal separator or drive prefix in {trimmed:?}"
        )));
    }
    for seg in trimmed.split('/') {
        if seg == ".." || seg.is_empty() || seg == "." {
            return Err(ReqIFError::UnsafeMediaPath(format!(
                "traversal segment in {trimmed:?}"
            )));
        }
    }

    let mut dir_parts: Vec<&str> = Vec::new();
    let base_norm = base_reqif_path.replace('\\', "/");
    if !base_norm.is_empty() {
        let mut base_segs: Vec<&str> = base_norm
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if !base_segs.is_empty() {
            base_segs.pop(); // remove filename
        }
        for s in base_segs {
            if s == ".." {
                dir_parts.pop();
            } else {
                dir_parts.push(s);
            }
        }
    }
    for s in trimmed.split('/') {
        dir_parts.push(s);
    }
    let joined = dir_parts.join("/");
    if joined.is_empty()
        || joined == "."
        || joined.starts_with('/')
        || joined.starts_with("..")
        || joined.contains("/../")
    {
        return Err(ReqIFError::UnsafeMediaPath(format!(
            "resolved path {trimmed:?} escapes archive root"
        )));
    }
    Ok(joined)
}

/// Restricts a media filename strictly to `[A-Za-z0-9._-]` (max 96 bytes).
pub fn sanitize_media_filename(raw: &str, fallback_stem: &str, fallback_ext: &str) -> String {
    let norm = raw.trim().replace('\\', "/");
    let base = posix_path_base(&norm);
    let ext = posix_path_ext(base);
    let stem = base.strip_suffix(ext).unwrap_or(base);
    let mut clean_ext = sanitize_ascii_ext(ext);
    if clean_ext.is_empty() {
        clean_ext = sanitize_ascii_ext(fallback_ext);
    }
    let mut clean_stem = sanitize_ascii_stem(stem);
    if clean_stem.is_empty() {
        clean_stem = sanitize_ascii_stem(fallback_stem);
    }
    if clean_stem.is_empty() {
        clean_stem = "asset".to_string();
    }
    const MAX_LEN: usize = 96;
    if clean_stem.len() + clean_ext.len() > MAX_LEN {
        let max_stem = MAX_LEN.saturating_sub(clean_ext.len()).max(1);
        clean_stem = clean_stem[..max_stem]
            .trim_end_matches(['.', '_', '-'])
            .to_string();
        if clean_stem.is_empty() {
            clean_stem = "asset".to_string();
        }
    }
    format!("{clean_stem}{clean_ext}")
}

fn sanitize_ascii_stem(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
            out.push(b as char);
        } else {
            out.push('_');
        }
    }
    let mut trimmed = out.trim_matches(['.', '_', '-']).to_string();
    while trimmed.contains("..") {
        trimmed = trimmed.replace("..", ".");
    }
    match trimmed.to_ascii_uppercase().as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "LPT1" | "LPT2"
        | "LPT3" | "LPT4" => {
            trimmed.push('_');
        }
        _ => {}
    }
    trimmed
}

fn sanitize_ascii_ext(ext: &str) -> String {
    let e = ext.trim().to_ascii_lowercase();
    if e.is_empty() || e == "." {
        return String::new();
    }
    let body = e.strip_prefix('.').unwrap_or(&e);
    let mut out = String::with_capacity(body.len() + 1);
    out.push('.');
    for b in body.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
        }
    }
    if out.len() <= 1 {
        String::new()
    } else {
        out
    }
}
