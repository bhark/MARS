//! Feature-collection encoders shared by MARS feature-serving protocols
//! (WFS 2.0, OGC API - Features 1.0). Both encoders take an iterator of
//! `RowBytes` and write a complete document streamed against the caller's
//! `Write` sink.
//!
//! Reprojection is **not** performed here: callers feed `RowBytes` whose
//! geometry is already in `crs_out`. `mars-proj::transform_wkb` handles the
//! reprojection upstream when the request CRS differs from the binding's
//! native CRS.

pub mod geojson;
pub mod gml32;
mod wkb;

pub use geojson::{write_feature as write_feature_geojson, write_feature_collection_geojson};
pub use gml32::{write_feature as write_feature_gml32, write_feature_collection_gml32};

/// Errors raised by the encoders.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    /// WKB parsing failed (truncated bytes, unsupported flags, etc.).
    #[error("WKB parse: {0}")]
    InvalidWkb(String),
    /// Output sink error.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// JSON serialisation error.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// XML emit error.
    #[error("xml: {0}")]
    Xml(String),
}

#[cfg(test)]
mod tests;
