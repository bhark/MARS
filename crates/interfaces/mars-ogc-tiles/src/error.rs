//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_types::LayerId;

// stable problem+json type URIs per variant. operators can later 301 these to
// their own docs site without breaking clients that pinned the URI.
const TYPE_URI_MISSING_PARAM: &str = "https://mars.example/errors/ogc-tiles/missing-param";
const TYPE_URI_INVALID_PARAM: &str = "https://mars.example/errors/ogc-tiles/invalid-param";
const TYPE_URI_COLLECTION_NOT_FOUND: &str = "https://mars.example/errors/ogc-tiles/collection-not-found";
const TYPE_URI_TILE_MATRIX_SET_NOT_FOUND: &str = "https://mars.example/errors/ogc-tiles/tile-matrix-set-not-found";
const TYPE_URI_UNSUPPORTED_MEDIA_TYPE: &str = "https://mars.example/errors/ogc-tiles/unsupported-media-type";
const TYPE_URI_NOT_IMPLEMENTED: &str = "https://mars.example/errors/ogc-tiles/not-implemented";
const TYPE_URI_OPERATION_NOT_PERMITTED: &str = "https://mars.example/errors/ogc-tiles/operation-not-permitted";

#[derive(Debug, thiserror::Error)]
pub enum OgcTilesError {
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam { name: &'static str, reason: String },
    #[error("collection not found: {0}")]
    CollectionNotFound(String),
    #[error("tile matrix set not found: {0}")]
    TileMatrixSetNotFound(String),
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(String),
    #[error("not implemented: {what}")]
    NotImplemented { what: String },
    #[error("layer `{layer}` does not permit operation {op}", op = op.as_str())]
    OperationNotPermitted { layer: LayerId, op: ServiceOp },
}

impl OgcTilesError {
    /// Stable RFC 7807 `type` URI for this variant. Per-variant constants so
    /// clients can dispatch on URI rather than parsing `detail` text.
    pub fn type_uri(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => TYPE_URI_MISSING_PARAM,
            Self::InvalidParam { .. } => TYPE_URI_INVALID_PARAM,
            Self::CollectionNotFound(_) => TYPE_URI_COLLECTION_NOT_FOUND,
            Self::TileMatrixSetNotFound(_) => TYPE_URI_TILE_MATRIX_SET_NOT_FOUND,
            Self::UnsupportedMediaType(_) => TYPE_URI_UNSUPPORTED_MEDIA_TYPE,
            Self::NotImplemented { .. } => TYPE_URI_NOT_IMPLEMENTED,
            Self::OperationNotPermitted { .. } => TYPE_URI_OPERATION_NOT_PERMITTED,
        }
    }
}

impl mars_ows_common::OwsParseError for OgcTilesError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}
