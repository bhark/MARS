//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_ogc_common::problem_type_uris;
use mars_types::LayerId;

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

problem_type_uris! {
    error_enum: OgcTilesError,
    namespace: "ogc-tiles",
    base: "https://mars.example/errors",
    arms {
        TYPE_URI_MISSING_PARAM = "missing-param" => Self::MissingParam(_),
        TYPE_URI_INVALID_PARAM = "invalid-param" => Self::InvalidParam { .. },
        TYPE_URI_COLLECTION_NOT_FOUND = "collection-not-found" => Self::CollectionNotFound(_),
        TYPE_URI_TILE_MATRIX_SET_NOT_FOUND = "tile-matrix-set-not-found" => Self::TileMatrixSetNotFound(_),
        TYPE_URI_UNSUPPORTED_MEDIA_TYPE = "unsupported-media-type" => Self::UnsupportedMediaType(_),
        TYPE_URI_NOT_IMPLEMENTED = "not-implemented" => Self::NotImplemented { .. },
        TYPE_URI_OPERATION_NOT_PERMITTED = "operation-not-permitted" => Self::OperationNotPermitted { .. },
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

impl OgcTilesError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::CollectionNotFound(_) => "collection_not_found",
            Self::TileMatrixSetNotFound(_) => "tile_matrix_set_not_found",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
            Self::NotImplemented { .. } => "not_implemented",
            Self::OperationNotPermitted { .. } => "operation_not_permitted",
        }
    }
}
