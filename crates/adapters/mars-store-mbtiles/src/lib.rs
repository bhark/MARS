//! MBTiles 1.3 sink. Writes a SQLite file with the canonical `metadata`
//! and `tiles` tables; tile rows are flipped to TMS at insert time when the
//! caller declares an XYZ axis.
//!
//! Reference: <https://github.com/mapbox/mbtiles-spec/blob/master/1.3/spec.md>
//!
//! Single-file output; no async. Callers running on tokio should wrap
//! `put_tile` / `finish` in `spawn_blocking` or use the dedicated blocking
//! pool.

#![forbid(unsafe_code)]

mod sink;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

pub use sink::{MbtilesSink, MbtilesSinkOptions};
