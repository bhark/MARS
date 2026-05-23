//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_types::LayerId;

// stable problem+json type URIs per variant. operators can later 301 these to
// their own docs site without breaking clients that pinned the URI.
const TYPE_URI_MISSING_PARAM: &str = "https://mars.example/errors/ogc-maps/missing-param";
const TYPE_URI_INVALID_PARAM: &str = "https://mars.example/errors/ogc-maps/invalid-param";
const TYPE_URI_COLLECTION_NOT_FOUND: &str = "https://mars.example/errors/ogc-maps/collection-not-found";
const TYPE_URI_STYLE_NOT_FOUND: &str = "https://mars.example/errors/ogc-maps/style-not-found";
const TYPE_URI_UNSUPPORTED_MEDIA_TYPE: &str = "https://mars.example/errors/ogc-maps/unsupported-media-type";
const TYPE_URI_OPERATION_NOT_PERMITTED: &str = "https://mars.example/errors/ogc-maps/operation-not-permitted";
const TYPE_URI_TOO_MANY_COLLECTIONS: &str = "https://mars.example/errors/ogc-maps/too-many-collections";

#[derive(Debug, thiserror::Error)]
pub enum OgcMapsError {
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam { name: &'static str, reason: String },
    #[error("collection not found: {0}")]
    CollectionNotFound(String),
    #[error("style `{style}` not defined for collection `{collection}`")]
    StyleNotFound { collection: String, style: String },
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(String),
    #[error("layer `{layer}` does not permit operation {op}", op = op.as_str())]
    OperationNotPermitted { layer: LayerId, op: ServiceOp },
    #[error("too many collections: got {got}, max {max}")]
    TooManyCollections { got: usize, max: usize },
}

impl OgcMapsError {
    /// Stable RFC 7807 `type` URI for this variant. Per-variant constants so
    /// clients can dispatch on URI rather than parsing `detail` text.
    pub fn type_uri(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => TYPE_URI_MISSING_PARAM,
            Self::InvalidParam { .. } => TYPE_URI_INVALID_PARAM,
            Self::CollectionNotFound(_) => TYPE_URI_COLLECTION_NOT_FOUND,
            Self::StyleNotFound { .. } => TYPE_URI_STYLE_NOT_FOUND,
            Self::UnsupportedMediaType(_) => TYPE_URI_UNSUPPORTED_MEDIA_TYPE,
            Self::OperationNotPermitted { .. } => TYPE_URI_OPERATION_NOT_PERMITTED,
            Self::TooManyCollections { .. } => TYPE_URI_TOO_MANY_COLLECTIONS,
        }
    }
}

impl mars_ows_common::OwsParseError for OgcMapsError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}
