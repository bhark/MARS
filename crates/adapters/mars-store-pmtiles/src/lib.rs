//! PMTiles v3 sink. Writes a single-file tile archive (HTTP-range readable,
//! CDN-friendly) via the `pmtiles` crate's streaming writer.
//!
//! Spec: <https://github.com/protomaps/PMTiles/blob/main/spec/v3/spec.md>
//!
//! PMTiles addresses tiles in XYZ orientation; callers handing TMS rows must
//! flip first.

#![forbid(unsafe_code)]

mod sink;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

pub use sink::{PmtilesSink, PmtilesSinkOptions};
