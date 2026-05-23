//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_ogc_common::problem_type_uris;
use mars_types::LayerId;

#[derive(Debug, thiserror::Error)]
pub enum OgcFeaturesError {
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam { name: &'static str, reason: String },
    #[error("collection not found: {0}")]
    CollectionNotFound(String),
    #[error("feature not found: {collection}/{feature_id}")]
    FeatureNotFound { collection: String, feature_id: String },
    #[error("collection `{collection}` is raster-only; not eligible for Features")]
    RasterOnlyCollection { collection: String },
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(String),
    #[error("filter parse error: {reason}")]
    FilterParseError { reason: String },
    #[error("not implemented: {what}")]
    NotImplemented { what: String },
    #[error("layer `{layer}` does not permit operation {op}", op = op.as_str())]
    OperationNotPermitted { layer: LayerId, op: ServiceOp },
}

// raster-only is an existence-leak-safe variant of collection-not-found, so
// both map to the same problem type URI.
problem_type_uris! {
    error_enum: OgcFeaturesError,
    namespace: "ogc-features",
    base: "https://mars.example/errors",
    arms {
        TYPE_URI_MISSING_PARAM = "missing-param" => Self::MissingParam(_),
        TYPE_URI_INVALID_PARAM = "invalid-param" => Self::InvalidParam { .. },
        TYPE_URI_COLLECTION_NOT_FOUND = "collection-not-found"
            => Self::CollectionNotFound(_) | Self::RasterOnlyCollection { .. },
        TYPE_URI_FEATURE_NOT_FOUND = "feature-not-found" => Self::FeatureNotFound { .. },
        TYPE_URI_UNSUPPORTED_MEDIA_TYPE = "unsupported-media-type" => Self::UnsupportedMediaType(_),
        TYPE_URI_FILTER_PARSE_ERROR = "filter-parse-error" => Self::FilterParseError { .. },
        TYPE_URI_NOT_IMPLEMENTED = "not-implemented" => Self::NotImplemented { .. },
        TYPE_URI_OPERATION_NOT_PERMITTED = "operation-not-permitted" => Self::OperationNotPermitted { .. },
    }
}

impl mars_ows_common::OwsParseError for OgcFeaturesError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}
