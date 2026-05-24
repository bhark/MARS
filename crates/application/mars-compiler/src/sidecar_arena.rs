//! Append-only on-disk arena for pass-1 sidecar entries.
//!
//! Pass 1 records `(FeatureId, HilbertKey)` for every unfiltered row; pass
//! 2 hands the same set to [`crate::sidecar::encode_sidecar`]. The arena
//! avoids a second transient copy by writing directly to disk in pass 1 and
//! reading sequentially in pass 2.
//!
//! On-disk record (little-endian): `kind u8` is encoded once in the header
//! file; each record carries the kind-appropriate body plus the 8-byte
//! hilbert key. For variable-width kinds (`String`) a u32 length precedes
//! the body. For fixed-width kinds (`I64`, `Uuid`) the body is 8 or 16 bytes
//! respectively.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mars_types::{FeatureId, FeatureIdKind, HilbertKey};
use tempfile::TempDir;

use crate::CompilerError;

fn io_err(what: &'static str, source: std::io::Error) -> CompilerError {
    CompilerError::Spill { what, source }
}

/// Write side of the arena. Buffered and append-only.
pub struct SidecarArenaWriter {
    file: BufWriter<File>,
    path: PathBuf,
    dir: Arc<TempDir>,
    count: u64,
    kind: FeatureIdKind,
}

impl SidecarArenaWriter {
    /// Allocate a fresh arena under `parent_dir`. Parent must exist.
    pub fn new(parent_dir: &Path, kind: FeatureIdKind) -> Result<Self, CompilerError> {
        std::fs::create_dir_all(parent_dir).map_err(|source| io_err("sidecar_arena: create parent dir", source))?;
        let dir = tempfile::Builder::new()
            .prefix("sidecar-arena-")
            .tempdir_in(parent_dir)
            .map_err(|source| io_err("sidecar_arena: create scratch dir", source))?;
        let path = dir.path().join("entries.bin");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|source| io_err("sidecar_arena: create file", source))?;
        Ok(Self {
            file: BufWriter::new(file),
            path,
            dir: Arc::new(dir),
            count: 0,
            kind,
        })
    }

    /// Append one entry. Order matches `Vec::push`. The id's variant must
    /// match the arena's declared kind.
    pub fn push(&mut self, id: &FeatureId, key: HilbertKey) -> Result<(), CompilerError> {
        if id.kind() != self.kind {
            return Err(CompilerError::InvariantViolation {
                what: "sidecar_arena: id kind does not match arena kind",
            });
        }
        match id {
            FeatureId::I64(v) => {
                self.file
                    .write_all(&v.to_le_bytes())
                    .map_err(|source| io_err("sidecar_arena: write i64", source))?;
            }
            FeatureId::Uuid(u) => {
                self.file
                    .write_all(u.as_bytes())
                    .map_err(|source| io_err("sidecar_arena: write uuid", source))?;
            }
            FeatureId::String(s) => {
                let len: u32 = s.len().try_into().map_err(|_| CompilerError::InvariantViolation {
                    what: "sidecar_arena: string id length exceeds u32",
                })?;
                self.file
                    .write_all(&len.to_le_bytes())
                    .map_err(|source| io_err("sidecar_arena: write string len", source))?;
                self.file
                    .write_all(s.as_bytes())
                    .map_err(|source| io_err("sidecar_arena: write string body", source))?;
            }
        }
        self.file
            .write_all(&key.get().to_le_bytes())
            .map_err(|source| io_err("sidecar_arena: write hilbert", source))?;
        self.count = self.count.saturating_add(1);
        Ok(())
    }

    /// Finalise into a read-only arena. Flushes the buffer and hands the
    /// scratch dir's `Arc` to the arena so the file outlives this writer.
    pub fn finish(mut self) -> Result<SidecarArena, CompilerError> {
        self.file
            .flush()
            .map_err(|source| io_err("sidecar_arena: flush", source))?;
        Ok(SidecarArena {
            path: self.path,
            _dir: self.dir,
            count: self.count,
            kind: self.kind,
        })
    }
}

/// Read side of the arena. Sequentially iterable; cheap to clone (shared
/// scratch dir via `Arc`).
#[derive(Clone)]
pub struct SidecarArena {
    path: PathBuf,
    // RAII: keeps the scratch dir alive as long as any arena clone exists.
    _dir: Arc<TempDir>,
    count: u64,
    kind: FeatureIdKind,
}

impl std::fmt::Debug for SidecarArena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SidecarArena")
            .field("count", &self.count)
            .field("kind", &self.kind)
            .field("path", &self.path)
            .finish()
    }
}

impl PartialEq for SidecarArena {
    fn eq(&self, other: &Self) -> bool {
        // arenas are anonymous on-disk scratch; identity is path-based and
        // not meaningfully comparable across instances. matches the way
        // PagePlan equality is used in tests (rebuild fixtures construct
        // their own plans, not compare across runs).
        self.path == other.path && self.count == other.count && self.kind == other.kind
    }
}

impl SidecarArena {
    /// Number of records appended.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.count
    }

    /// True if no records were appended.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    #[must_use]
    pub fn kind(&self) -> FeatureIdKind {
        self.kind
    }

    /// Drain the arena into an owned `Vec`. Used by pass 2 to feed
    /// [`crate::sidecar::encode_sidecar`], which sorts and encodes. The
    /// arena's record set is held only once at peak (no clone).
    pub fn drain_into_vec(&self) -> Result<Vec<(FeatureId, HilbertKey)>, CompilerError> {
        let file = File::open(&self.path).map_err(|source| io_err("sidecar_arena: open file", source))?;
        let mut r = BufReader::new(file);
        let n = usize::try_from(self.count).map_err(|_| CompilerError::InvariantViolation {
            what: "sidecar_arena: count exceeds usize",
        })?;
        let mut out: Vec<(FeatureId, HilbertKey)> = Vec::with_capacity(n);
        for _ in 0..n {
            let id = read_id(&mut r, self.kind)?;
            let mut kbuf = [0u8; 8];
            r.read_exact(&mut kbuf)
                .map_err(|source| io_err("sidecar_arena: read hilbert", source))?;
            out.push((id, HilbertKey::new(u64::from_le_bytes(kbuf))));
        }
        Ok(out)
    }
}

fn read_id<R: Read>(r: &mut R, kind: FeatureIdKind) -> Result<FeatureId, CompilerError> {
    match kind {
        FeatureIdKind::I64 => {
            let mut buf = [0u8; 8];
            r.read_exact(&mut buf)
                .map_err(|source| io_err("sidecar_arena: read i64", source))?;
            Ok(FeatureId::I64(i64::from_le_bytes(buf)))
        }
        FeatureIdKind::Uuid => {
            let mut buf = [0u8; 16];
            r.read_exact(&mut buf)
                .map_err(|source| io_err("sidecar_arena: read uuid", source))?;
            Ok(FeatureId::Uuid(uuid::Uuid::from_bytes(buf)))
        }
        FeatureIdKind::String => {
            let mut lbuf = [0u8; 4];
            r.read_exact(&mut lbuf)
                .map_err(|source| io_err("sidecar_arena: read string len", source))?;
            let len = u32::from_le_bytes(lbuf) as usize;
            let mut body = vec![0u8; len];
            r.read_exact(&mut body)
                .map_err(|source| io_err("sidecar_arena: read string body", source))?;
            let s = String::from_utf8(body).map_err(|_| CompilerError::InvariantViolation {
                what: "sidecar_arena: invalid utf-8 in string id",
            })?;
            Ok(FeatureId::String(s))
        }
    }
}

#[cfg(test)]
mod tests;
