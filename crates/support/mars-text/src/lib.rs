//! font discovery, shaping, and glyph rasterisation for MARS labels.
//!
//! - [`Fonts`] wraps `fontdb` for face discovery; `load(paths, bundle_default)`
//!   walks a list of search paths and optionally appends the vendored DejaVu Sans
//!   so goldens never depend on system fontconfig.
//! - [`measure`] shapes a single line of text via rustybuzz and reports advance,
//!   ascent, and descent in pixel space.
//! - [`rasterise`] returns an alpha mask covering the shaped run; the caller
//!   composites halo + fill (the renderer adapter handles colour).
//!
//! No async, no I/O outside font loading. Multi-line shaping is deferred
//! to v1.1; rustybuzz on a single line is enough for v1 placement.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use thiserror::Error;

mod block;
mod cache;
mod raster;
mod registry;
mod shape;

pub use block::{ShapedBlock, ShapedLine, measure_block};
pub use raster::{GlyphMask, rasterise, rasterise_glyph};
pub use registry::Fonts;
pub use shape::{GlyphLayout, ShapedRun, measure};

// re-export rustybuzz's bundled ttf-parser so the renderer adapter can
// share a single semver line.
pub use rustybuzz::ttf_parser;

/// errors produced by `mars-text`.
#[derive(Debug, Error)]
pub enum FontError {
    /// no face matched the requested family.
    #[error("font family not found: {0}")]
    FamilyNotFound(String),
    /// face data could not be loaded from the database.
    #[error("font face load failed: {0}")]
    FaceLoad(String),
    /// shaping or outline parse error.
    #[error("font face parse error: {0}")]
    FaceParse(String),
    /// I/O error while loading fonts.
    #[error("font I/O: {0}")]
    Io(#[from] std::io::Error),
}

#[cfg(test)]
mod tests;
