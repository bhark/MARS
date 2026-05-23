//! WFS protocol error type. Mirrors the variant shape of `WmsError` so the
//! HTTP edge can plumb both interfaces through one error funnel.

use mars_config::ServiceOp;
use mars_types::LayerId;

/// WFS request-handling error. Sits at the protocol boundary; backend errors
/// from `mars-features` adapters cross over via `Backend`.
#[derive(Debug, thiserror::Error)]
pub enum WfsError {
    /// Required parameter was absent or empty.
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    /// Parameter present but malformed.
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam {
        /// Parameter name.
        name: &'static str,
        /// Human-readable reason the value was rejected.
        reason: String,
    },
    /// Server doesn't implement the requested behaviour yet.
    #[error("not implemented: {what}")]
    NotImplemented {
        /// Short label of the missing surface.
        what: String,
    },
    /// Requested protocol version is not in `{2.0.0}`. Carried separately so
    /// the exception envelope can emit `version="2.0.0"` regardless of what
    /// the client asked for.
    #[error("unsupported WFS version: {requested}")]
    UnsupportedVersion {
        /// Wire-format version string the client sent.
        requested: String,
    },
    /// Layer named in `typeNames=` does not exist in `Config`.
    #[error("type `{type_name}` does not exist")]
    UnknownTypeName {
        /// Wire-format `typeName` value.
        type_name: String,
    },
    /// Layer named in `typeNames=` exists but is raster-only (no vector
    /// sources). WFS only serves vector features.
    #[error("type `{type_name}` is raster-only; not eligible for WFS")]
    RasterOnlyType {
        /// Wire-format `typeName` value.
        type_name: String,
    },
    /// `request_gating` denies the requested operation for `layer`.
    #[error("layer `{layer}` does not permit operation {op}", op = op.as_str())]
    OperationNotPermitted {
        /// Layer name.
        layer: LayerId,
        /// Op the request asked for.
        op: ServiceOp,
    },
    /// `outputFormat=` value is not in the advertised set.
    #[error("unsupported output format: {format}")]
    UnsupportedFormat {
        /// Wire-format value the client sent.
        format: String,
    },
    /// CQL2-text / Fes XML filter could not be parsed.
    #[error("filter parse error: {reason}")]
    FilterParseError {
        /// Human-readable reason.
        reason: String,
    },
    /// Backend feature-source returned an error during prepare. Kept distinct
    /// from `InvalidParam` so the edge can map prepare failures separately.
    #[error("feature backend: {what}")]
    Backend {
        /// Stable short label.
        what: &'static str,
        /// Free-form reason.
        reason: String,
    },
}

impl mars_ows_common::OwsParseError for WfsError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}

impl WfsError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::NotImplemented { .. } => "not_implemented",
            Self::UnsupportedVersion { .. } => "unsupported_version",
            Self::UnknownTypeName { .. } => "unknown_type_name",
            Self::RasterOnlyType { .. } => "raster_only_type",
            Self::OperationNotPermitted { .. } => "operation_not_permitted",
            Self::UnsupportedFormat { .. } => "unsupported_format",
            Self::FilterParseError { .. } => "filter_parse_error",
            Self::Backend { .. } => "backend",
        }
    }
}
