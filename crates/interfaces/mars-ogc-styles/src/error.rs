//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

use mars_ogc_common::problem_type_uris;

#[derive(Debug, thiserror::Error)]
pub enum OgcStylesError {
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam { name: &'static str, reason: String },
    #[error("style not found: {0}")]
    StyleNotFound(String),
    #[error("unsupported media type: {0}")]
    UnsupportedMediaType(String),
}

problem_type_uris! {
    error_enum: OgcStylesError,
    namespace: "ogc-styles",
    base: "https://mars.example/errors",
    arms {
        TYPE_URI_MISSING_PARAM = "missing-param" => Self::MissingParam(_),
        TYPE_URI_INVALID_PARAM = "invalid-param" => Self::InvalidParam { .. },
        TYPE_URI_STYLE_NOT_FOUND = "style-not-found" => Self::StyleNotFound(_),
        TYPE_URI_UNSUPPORTED_MEDIA_TYPE = "unsupported-media-type" => Self::UnsupportedMediaType(_),
    }
}

impl mars_ows_common::OwsParseError for OgcStylesError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}

impl OgcStylesError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::StyleNotFound(_) => "style_not_found",
            Self::UnsupportedMediaType(_) => "unsupported_media_type",
        }
    }
}
