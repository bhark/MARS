//! Crate-wide error type. One `thiserror` enum for parse / prepare / build;
//! handlers map it to RFC 7807 `application/problem+json` at the edge.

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

impl mars_ows_common::OwsParseError for OgcStylesError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}
