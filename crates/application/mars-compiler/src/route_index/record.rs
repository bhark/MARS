//! on-disk record codec for spilled runs and the merged frozen file.
//!
//! one record is `[16 B key][1 B n_routes][n_routes × (4 B level_le, 8 B
//! page_id_le)]`. callers are responsible for record-count framing (the
//! `u64 count_le` header at the start of each file) and for tracking
//! remaining records; `read_record` reads exactly one record and surfaces
//! mid-record short-reads as `io::ErrorKind::UnexpectedEof` (i.e.
//! corruption), matching the count-then-read pattern used by both
//! cursors before extraction.

use std::io::{Read, Write};

use mars_types::PageId;

use super::{KEY_BYTES, ROUTE_BYTES, RouteList};
use crate::CompilerError;

pub(super) fn write_record<W: Write>(
    w: &mut W,
    key: &[u8; KEY_BYTES],
    routes: &RouteList,
) -> Result<u64, CompilerError> {
    if routes.len() > usize::from(u8::MAX) {
        return Err(CompilerError::InvariantViolation {
            what: "route_index: more than 255 routes for a single row_key",
        });
    }
    w.write_all(key).map_err(io_err)?;
    let n = routes.len() as u8;
    w.write_all(std::slice::from_ref(&n)).map_err(io_err)?;
    for (lvl, page) in routes {
        let lvl32 = u32::try_from(*lvl).map_err(|_| CompilerError::InvariantViolation {
            what: "route_index: level index exceeds u32",
        })?;
        w.write_all(&lvl32.to_le_bytes()).map_err(io_err)?;
        w.write_all(&page.0.to_le_bytes()).map_err(io_err)?;
    }
    Ok(KEY_BYTES as u64 + 1 + routes.len() as u64 * ROUTE_BYTES)
}

pub(super) fn read_record<R: Read>(r: &mut R) -> Result<([u8; KEY_BYTES], RouteList), CompilerError> {
    let mut key_buf = [0u8; KEY_BYTES];
    r.read_exact(&mut key_buf).map_err(io_err)?;
    let mut n_buf = [0u8; 1];
    r.read_exact(&mut n_buf).map_err(io_err)?;
    let n = n_buf[0] as usize;
    let mut routes: RouteList = Vec::with_capacity(n);
    for _ in 0..n {
        let mut lvl_buf = [0u8; 4];
        r.read_exact(&mut lvl_buf).map_err(io_err)?;
        let mut page_buf = [0u8; 8];
        r.read_exact(&mut page_buf).map_err(io_err)?;
        routes.push((
            u32::from_le_bytes(lvl_buf) as usize,
            PageId(u64::from_le_bytes(page_buf)),
        ));
    }
    Ok((key_buf, routes))
}

pub(super) fn io_err(source: std::io::Error) -> CompilerError {
    CompilerError::Spill {
        what: "route_index: io",
        source,
    }
}
