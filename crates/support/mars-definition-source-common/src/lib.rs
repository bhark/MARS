//! Shared tarball-unpack helper for `mars-definition-source-*` adapters.
//!
//! All object-store and HTTP backed definition-source adapters fetch a tarball
//! (`.tar` or `.tar.gz`, auto-detected via the gzip magic bytes) carrying a CUE
//! module and extract every regular file into a flat path -> bytes map. The
//! helper bounds total uncompressed size and rejects absolute / parent-escape
//! entry paths to keep hostile payloads from blowing up the operator.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::BTreeMap;
use std::io::Read;

use bytes::Bytes;
use flate2::read::GzDecoder;
use mars_definition_source::DefinitionSourceError;

// gzip magic — RFC 1952 §2.3.1. Drives auto-detect between .tar and .tar.gz.
const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

// guard against zip-bomb style payloads: stop reading entries once the
// uncompressed module exceeds this. Modules are tiny (single-digit MiB at
// worst); 64 MiB is generous.
const MAX_UNCOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

/// Returns true if `data` starts with the gzip magic bytes.
pub fn is_gzip(data: &[u8]) -> bool {
    data.len() >= 2 && data[..2] == GZIP_MAGIC
}

/// Extract a tarball (auto-detect plain vs gzip) into a flat `path -> bytes`
/// map. Skips non-regular entries (directories, symlinks); ignores empty
/// names. Bounded to 64 MiB uncompressed.
pub fn extract(data: Bytes) -> Result<BTreeMap<String, Vec<u8>>, DefinitionSourceError> {
    if is_gzip(&data) {
        let gz = GzDecoder::new(std::io::Cursor::new(data));
        read_entries(gz)
    } else {
        read_entries(std::io::Cursor::new(data))
    }
}

fn read_entries<R: Read>(reader: R) -> Result<BTreeMap<String, Vec<u8>>, DefinitionSourceError> {
    let mut archive = tar::Archive::new(reader);
    let mut total: u64 = 0;
    let mut out = BTreeMap::new();

    let entries = archive.entries().map_err(|e| DefinitionSourceError::Decode {
        what: "tar entries",
        source: Box::new(e),
    })?;

    for entry in entries {
        let mut entry = entry.map_err(|e| DefinitionSourceError::Decode {
            what: "tar entry",
            source: Box::new(e),
        })?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path_buf = entry.path().map_err(|e| DefinitionSourceError::Decode {
            what: "tar entry path",
            source: Box::new(e),
        })?;
        let normalised = normalise_tar_path(&path_buf).ok_or(DefinitionSourceError::Decode {
            what: "tar entry path rejected",
            source: Box::new(BadTarPath),
        })?;
        if normalised.is_empty() {
            continue;
        }
        let size = entry.header().size().unwrap_or(0);
        total = total.saturating_add(size);
        if total > MAX_UNCOMPRESSED_BYTES {
            return Err(DefinitionSourceError::Decode {
                what: "tar uncompressed size exceeds limit",
                source: Box::new(TarTooLarge),
            });
        }
        let mut buf = Vec::with_capacity(size as usize);
        entry.read_to_end(&mut buf).map_err(|e| DefinitionSourceError::Decode {
            what: "tar entry body",
            source: Box::new(e),
        })?;
        out.insert(normalised, buf);
    }

    Ok(out)
}

/// Normalise a tar entry path: reject absolute paths and any `..` segments,
/// strip leading `./`, return `None` on rejection. The result uses forward
/// slashes regardless of host platform.
pub fn normalise_tar_path(p: &std::path::Path) -> Option<String> {
    if p.is_absolute() {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for comp in p.components() {
        match comp {
            std::path::Component::Normal(s) => parts.push(s.to_str()?.to_string()),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

#[derive(Debug, thiserror::Error)]
#[error("tar entry path is absolute or escapes the archive root")]
struct BadTarPath;

#[derive(Debug, thiserror::Error)]
#[error("tar uncompressed size exceeds {MAX_UNCOMPRESSED_BYTES} bytes")]
struct TarTooLarge;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
