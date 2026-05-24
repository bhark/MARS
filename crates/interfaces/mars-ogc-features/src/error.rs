//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_ogc_common::problem_type_uris;
use mars_types::{FeatureIdKind, LayerId};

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
    #[error("invalid feature id for collection `{collection}`: {raw:?} does not match expected kind {expected_kind:?}")]
    InvalidFeatureId {
        collection: String,
        raw: String,
        expected_kind: FeatureIdKind,
    },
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
        TYPE_URI_INVALID_FEATURE_ID = "invalid-feature-id" => Self::InvalidFeatureId { .. },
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

impl OgcFeaturesError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::CollectionNotFound(_) => "collection_not_found",
            Self::FeatureNotFound { .. } => "feature_not_found",
            Self::InvalidFeatureId { .. } => "invalid_feature_id",
            Self::RasterOnlyCollection { .. } => "raster_only_collection",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
            Self::FilterParseError { .. } => "filter_parse_error",
            Self::NotImplemented { .. } => "not_implemented",
            Self::OperationNotPermitted { .. } => "operation_not_permitted",
        }
    }
}
