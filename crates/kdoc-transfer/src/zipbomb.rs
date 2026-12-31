//! Shared ZIP-bomb guard mirroring `transfer/zipbomb.go`.
//! Never pre-allocates the entry's declared uncompressed size before proving
//! it stays within both `max_bytes` and the expansion-ratio cap.

use std::io::{Read, Write};

use zip::read::ZipFile;

use crate::types::TransferError;

/// Keeps tiny archives from tripping the ratio guard merely because ZIP
/// metadata inflates a few hundred bytes.
pub const ZIP_BOMB_RATIO_THRESHOLD: u64 = 64 << 10;
const ZIP_ENTRY_COPY_CHUNK: usize = 32 << 10;

/// Streams one ZIP entry into memory, aborting as soon as the effective
/// allowance (`min(max_bytes, ratio_threshold + max_ratio * compressed_size)`)
/// is exceeded.
pub fn read_zip_entry_bounded<R: Read>(
    file: &mut ZipFile<'_, R>,
    max_bytes: u64,
    max_ratio: usize,
    ratio_threshold: u64,
) -> Result<Vec<u8>, TransferError> {
    let entry_name = file.name().to_string();
    let threshold = if ratio_threshold == 0 {
        ZIP_BOMB_RATIO_THRESHOLD
    } else {
        ratio_threshold
    };
    let compressed = file.compressed_size();
    let mut allowance = max_bytes;
    let mut ratio_bound = false;
    if max_ratio > 0 && compressed > 0 {
        let ratio_cap = u128::from(threshold)
            .saturating_add((max_ratio as u128).saturating_mul(u128::from(compressed)));
        if ratio_cap < u128::from(allowance) {
            allowance = ratio_cap as u64;
            ratio_bound = true;
        }
    }

    match read_stream_bounded(file, allowance) {
        Ok(bytes) => Ok(bytes),
        Err(StreamBoundError::LimitExceeded) => {
            if ratio_bound {
                Err(TransferError::ZipExpansionTooLarge { entry: entry_name })
            } else {
                Err(TransferError::ZipEntryTooLarge { entry: entry_name })
            }
        }
        Err(StreamBoundError::Io(e)) => Err(TransferError::Io(format!("{e}: entry {entry_name:?}"))),
    }
}

/// Streams one ZIP entry into `dst` without holding the full entry in memory.
/// When `max_bytes` is `None`, total size is unbounded unless the expansion-ratio
/// cap triggers first.
pub fn copy_zip_entry_bounded<R: Read, W: Write>(
    dst: &mut W,
    file: &mut ZipFile<'_, R>,
    max_bytes: Option<u64>,
    max_ratio: usize,
    ratio_threshold: u64,
) -> Result<u64, TransferError> {
    let entry_name = file.name().to_string();
    let threshold = if ratio_threshold == 0 {
        ZIP_BOMB_RATIO_THRESHOLD
    } else {
        ratio_threshold
    };
    let compressed = file.compressed_size();

    let mut allowance = max_bytes;
    let mut ratio_bound = false;
    if max_ratio > 0 && compressed > 0 {
        let ratio_cap_u128 = u128::from(threshold)
            .saturating_add((max_ratio as u128).saturating_mul(u128::from(compressed)));
        let ratio_cap = ratio_cap_u128.min(u128::from(u64::MAX)) as u64;
        if allowance.is_none_or(|a| ratio_cap < a) {
            allowance = Some(ratio_cap);
            ratio_bound = true;
        }
    }

    let mut buf = [0u8; ZIP_ENTRY_COPY_CHUNK];
    let Some(cap) = allowance else {
        return std::io::copy(file, dst)
            .map_err(|e| TransferError::Io(format!("{e}: entry {entry_name:?}")));
    };

    let mut written: u64 = 0;
    loop {
        let rem = cap.saturating_sub(written);
        let to_read = if rem < buf.len() as u64 {
            (rem as usize).saturating_add(1).min(buf.len())
        } else {
            buf.len()
        };
        let n = file
            .read(&mut buf[..to_read])
            .map_err(|e| TransferError::Io(format!("{e}: entry {entry_name:?}")))?;
        if n == 0 {
            return Ok(written);
        }
        if (n as u64) > cap.saturating_sub(written) {
            return if ratio_bound {
                Err(TransferError::ZipExpansionTooLarge { entry: entry_name })
            } else {
                Err(TransferError::ZipEntryTooLarge { entry: entry_name })
            };
        }
        dst.write_all(&buf[..n])?;
        written += n as u64;
    }
}

enum StreamBoundError {
    LimitExceeded,
    Io(std::io::Error),
}

fn read_stream_bounded<R: Read>(reader: &mut R, allowance: u64) -> Result<Vec<u8>, StreamBoundError> {
    let mut out = Vec::new();
    let mut remaining = allowance.saturating_add(1);
    let mut buf = [0u8; ZIP_ENTRY_COPY_CHUNK];
    while remaining > 0 {
        let chunk = remaining.min(buf.len() as u64) as usize;
        let n = reader.read(&mut buf[..chunk]).map_err(StreamBoundError::Io)?;
        if n == 0 {
            if (out.len() as u64) > allowance {
                return Err(StreamBoundError::LimitExceeded);
            }
            return Ok(out);
        }
        out.extend_from_slice(&buf[..n]);
        remaining = remaining.saturating_sub(n as u64);
    }
    Err(StreamBoundError::LimitExceeded)
}
