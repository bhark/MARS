//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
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

impl mars_ows_common::OwsParseError for OgcFeaturesError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}
