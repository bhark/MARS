//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

// stable problem+json type URIs per variant. operators can later 301 these to
// their own docs site without breaking clients that pinned the URI.
const TYPE_URI_MISSING_PARAM: &str = "https://mars.example/errors/ogc-styles/missing-param";
const TYPE_URI_INVALID_PARAM: &str = "https://mars.example/errors/ogc-styles/invalid-param";
const TYPE_URI_STYLE_NOT_FOUND: &str = "https://mars.example/errors/ogc-styles/style-not-found";
const TYPE_URI_UNSUPPORTED_MEDIA_TYPE: &str = "https://mars.example/errors/ogc-styles/unsupported-media-type";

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

impl OgcStylesError {
    /// Stable RFC 7807 `type` URI for this variant. Per-variant constants so
    /// clients can dispatch on URI rather than parsing `detail` text.
    pub fn type_uri(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => TYPE_URI_MISSING_PARAM,
            Self::InvalidParam { .. } => TYPE_URI_INVALID_PARAM,
            Self::StyleNotFound(_) => TYPE_URI_STYLE_NOT_FOUND,
            Self::UnsupportedMediaType(_) => TYPE_URI_UNSUPPORTED_MEDIA_TYPE,
        }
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
