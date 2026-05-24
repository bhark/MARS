use serde::Serialize;
use thiserror::Error;

/// Fatal errors from [`crate::parse_sld`]. Recoverable / lossy issues are
/// reported via [`SldWarning`] instead.
#[derive(Debug, Error)]
pub enum SldError {
    #[error("xml: {0}")]
    Xml(#[from] quick_xml::DeError),

    #[error("expression: {0}")]
    Expr(String),

    #[error("invalid colour `{0}`")]
    InvalidColour(String),

    #[error("invalid attribute identifier `{0}`")]
    InvalidIdent(String),

    /// Known SLD/SE feature the importer does not yet support. The `what`
    /// payload carries a stable identifier (e.g. `"RasterSymbolizer"`,
    /// `"fes:BBOX"`) so callers can branch on it. The library only returns
    /// this when a caller opts into strict mode; lenient parsing demotes
    /// the same case to an [`SldWarning`] and drops the offending element.
    #[error("unsupported SLD feature: {what}")]
    Unsupported { what: String },

    /// ogc:Function call whose name is outside the importer's curated
    /// vocabulary. Distinguished from [`SldError::Unsupported`] so callers
    /// (and downstream policy) can treat function-vocab gaps differently
    /// from structurally-unsupported features.
    #[error("unsupported ogc:Function `{name}`")]
    UnsupportedFunction { name: String },

    /// Structural problems past the parse layer (e.g. `Mark` without a
    /// `WellKnownName`). Not the right place for unsupported-feature signals.
    #[error("malformed SLD: {0}")]
    Malformed(String),
}

/// Non-fatal note emitted during import. `kind` is a stable tag callers can
/// match against (e.g. `"stroke-dashoffset-dropped"`,
/// `"graphic-fill-degraded"`); `element_path` localises the warning inside
/// the source document; `message` is a human-readable explanation.
#[derive(Debug, Clone, Serialize)]
pub struct SldWarning {
    pub kind: &'static str,
    pub message: String,
    pub element_path: String,
}
