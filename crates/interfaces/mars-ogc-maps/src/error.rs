//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_config::ServiceOp;
use mars_ogc_common::problem_type_uris;
use mars_types::LayerId;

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

problem_type_uris! {
    error_enum: OgcMapsError,
    namespace: "ogc-maps",
    base: "https://mars.example/errors",
    arms {
        TYPE_URI_MISSING_PARAM = "missing-param" => Self::MissingParam(_),
        TYPE_URI_INVALID_PARAM = "invalid-param" => Self::InvalidParam { .. },
        TYPE_URI_COLLECTION_NOT_FOUND = "collection-not-found" => Self::CollectionNotFound(_),
        TYPE_URI_STYLE_NOT_FOUND = "style-not-found" => Self::StyleNotFound { .. },
        TYPE_URI_UNSUPPORTED_MEDIA_TYPE = "unsupported-media-type" => Self::UnsupportedMediaType(_),
        TYPE_URI_OPERATION_NOT_PERMITTED = "operation-not-permitted" => Self::OperationNotPermitted { .. },
        TYPE_URI_TOO_MANY_COLLECTIONS = "too-many-collections" => Self::TooManyCollections { .. },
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

impl OgcMapsError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::CollectionNotFound(_) => "collection_not_found",
            Self::StyleNotFound { .. } => "style_not_found",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
            Self::OperationNotPermitted { .. } => "operation_not_permitted",
            Self::TooManyCollections { .. } => "too_many_collections",
        }
    }
}
