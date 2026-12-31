//! Safe ZIP unpacking (symlink/path-traversal/ZIP-bomb guards + case-insensitive
//! lookup) and deterministic ZIP writing (`Deflated`, `2026-01-01 00:00:00`).

use std::collections::HashMap;
use std::io::{Cursor, Seek, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use kdoc_transfer::{TransferError, ZIP_BOMB_RATIO_THRESHOLD, read_zip_entry_bounded};

use crate::DocxError;

pub fn deterministic_zip_options() -> SimpleFileOptions {
    let dt = DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).expect("valid DOS datetime");
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(dt)
}

pub fn write_zip_entry<W: Write + Seek>(
    zw: &mut ZipWriter<W>,
    name: &str,
    data: &[u8],
) -> Result<(), DocxError> {
    zw.start_file(name, deterministic_zip_options())
        .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
    zw.write_all(data)
        .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
    Ok(())
}

/// Safely reads all non-directory entries of a `.docx` ZIP package into memory.
pub fn read_docx_entries(
    docx_bytes: &[u8],
    max_compressed_bytes: u64,
    max_uncompressed_bytes: u64,
    max_entries: usize,
    max_expansion_ratio: usize,
) -> Result<HashMap<String, Vec<u8>>, DocxError> {
    if (docx_bytes.len() as u64) > max_compressed_bytes {
        return Err(DocxError::InvalidDocx(format!(
            "compressed size {} exceeds limit {max_compressed_bytes}",
            docx_bytes.len()
        )));
    }
    let mut zr = ZipArchive::new(Cursor::new(docx_bytes))
        .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
    if zr.len() > max_entries {
        return Err(DocxError::InvalidDocx(format!(
            "entry count {} exceeds limit {max_entries}",
            zr.len()
        )));
    }

    let mut entries = HashMap::with_capacity(zr.len());
    let mut total_uncompressed: u64 = 0;

    for i in 0..zr.len() {
        let mut file = zr
            .by_index(i)
            .map_err(|e| DocxError::InvalidDocx(e.to_string()))?;
        if file
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000)
        {
            return Err(DocxError::InvalidDocx(format!(
                "symlink entry {:?} forbidden",
                file.name()
            )));
        }
        let raw_name = file.name().to_string();
        let normalized = raw_name.replace('\\', "/");
        if normalized.starts_with('/') {
            return Err(DocxError::InvalidDocx(format!(
                "unsafe entry path {raw_name:?}"
            )));
        }
        let clean = normalized.trim_start_matches('/');
        if clean.is_empty() || clean.contains("..") {
            return Err(DocxError::InvalidDocx(format!(
                "unsafe entry path {raw_name:?}"
            )));
        }
        if file.is_dir() || clean.ends_with('/') {
            continue;
        }
        let remaining = max_uncompressed_bytes.saturating_sub(total_uncompressed);
        let data = match read_zip_entry_bounded(
            &mut file,
            remaining,
            max_expansion_ratio,
            ZIP_BOMB_RATIO_THRESHOLD,
        ) {
            Ok(d) => d,
            Err(TransferError::ZipEntryTooLarge { .. }) => {
                return Err(DocxError::InvalidDocx(format!(
                    "uncompressed size exceeds limit {max_uncompressed_bytes}"
                )));
            }
            Err(TransferError::ZipExpansionTooLarge { .. }) => {
                return Err(DocxError::InvalidDocx(format!(
                    "entry {clean:?} exceeds max expansion ratio {max_expansion_ratio}:1"
                )));
            }
            Err(err) => {
                return Err(DocxError::InvalidDocx(format!("read {clean:?}: {err}")));
            }
        };
        total_uncompressed = total_uncompressed.saturating_add(data.len() as u64);
        entries.insert(clean.to_string(), data);
    }
    Ok(entries)
}

/// Exact lookup followed by ASCII case-insensitive fallback (for clients like
/// `word/_rels/Document.xml.rels`).
pub fn lookup_zip_entry<'a>(
    entries: &'a HashMap<String, Vec<u8>>,
    target: &str,
) -> Option<&'a [u8]> {
    if let Some(exact) = entries.get(target) {
        return Some(exact.as_slice());
    }
    entries
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(target))
        .map(|(_, v)| v.as_slice())
}
