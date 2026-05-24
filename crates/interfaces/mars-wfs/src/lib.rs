//! WFS 2.0 interface adapter.
//!
//! Covers `GetCapabilities`, `DescribeFeatureType`, `GetFeature`,
//! `GetPropertyValue`, `ListStoredQueries`, and `DescribeStoredQueries`.
//! Transactional `WFS-T` operations are explicitly out of scope.
//!
//! The crate is pure protocol: KVP parsing, capabilities / XSD emit, and
//! WKB-to-GeoJSON / WKB-to-GML encoders. Live feature retrieval is delegated
//! to `mars-features` adapters by the HTTP edge.

#![forbid(unsafe_code)]

pub mod capabilities;
pub mod describe_feature_type;
pub mod encode;
pub mod error;
pub mod exception;
pub mod namespace;
pub mod parse;
pub mod prepare;

pub use capabilities::capabilities_xml;
pub use describe_feature_type::describe_feature_type_xsd;
pub use error::WfsError;
pub use exception::exception_report;
pub use mars_config::WfsConfig;
pub use parse::{
    DescribeFeatureTypeParams, DescribeStoredQueriesParams, GetCapabilitiesParams, GetFeatureParams,
    GetPropertyValueParams, WfsRequest, parse_request, version_for_error_response,
};
pub use prepare::{ResolvedGetFeature, ResolvedLayerQuery, resolve_get_feature};

/// WFS protocol version negotiated for a single request. Only 2.0.0 is
/// implemented; 1.0.0 and 1.1.0 wire forms reject at parse time with a
/// typed error so the edge can format an exception report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WfsVersion {
    /// WFS 2.0.0. The current OGC spec; the only version the runtime serves.
    V200,
}

impl Default for WfsVersion {
    /// Defaults to 2.0.0 on bare `GetCapabilities` (server picks its highest
    /// supported version when the client did not specify one).
    fn default() -> Self {
        Self::V200
    }
}

impl WfsVersion {
    /// Wire-format version string (`"2.0.0"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V200 => "2.0.0",
        }
    }
}

/// Output format negotiated for a feature response. Resolved at parse time
/// from `outputFormat=` (or `f=` for OGC API Features parity callers); the
/// HTTP edge writes the encoder output verbatim with the matching MIME on
/// the response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputFormat {
    /// `application/geo+json`. RFC 7946 + OGC Features Part 2 alignment.
    GeoJson,
    /// `application/gml+xml;version=3.2`. WFS 2.0 SF2 default.
    Gml32,
}

impl OutputFormat {
    /// MIME string for the response `Content-Type` header.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::GeoJson => mars_ogc_common::media::MEDIA_GEOJSON,
            Self::Gml32 => mars_ogc_common::media::MEDIA_GML32,
        }
    }

    /// Resolve from a wire-format string. Accepts the canonical MIMEs and the
    /// shorthand aliases used by OGC API Features (`json`, `geojson`, `gml`).
    /// Returns `None` for unrecognised values; callers map that to
    /// [`WfsError::InvalidParam`].
    #[must_use]
    pub fn from_wire(s: &str) -> Option<Self> {
        let lc = s.trim().to_ascii_lowercase();
        match lc.as_str() {
            "application/geo+json" | "application/json" | "geojson" | "json" => Some(Self::GeoJson),
            // tolerate `version=3.2` with or without the surrounding semicolon spacing
            s if s.starts_with("application/gml+xml") && s.contains("version=3.2") => Some(Self::Gml32),
            "gml" | "gml32" | "gml3" => Some(Self::Gml32),
            _ => None,
        }
    }
}
