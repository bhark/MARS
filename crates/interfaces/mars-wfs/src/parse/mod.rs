//! WFS KVP request parsing.
//!
//! Per-operation parsing lives in submodules; shared KVP helpers are
//! re-exported from `mars-ows-common`. Version negotiation runs first so
//! error paths can format an exception report in the requested version.

mod common;
mod cql_or_fes;
mod describe_feature_type;
mod get_capabilities;
pub(crate) mod get_feature;
mod get_property_value;
mod stored_queries;

pub use cql_or_fes::FilterSource;
pub use describe_feature_type::DescribeFeatureTypeParams;
pub use get_capabilities::GetCapabilitiesParams;
pub use get_feature::GetFeatureParams;
pub use get_property_value::GetPropertyValueParams;
pub use stored_queries::DescribeStoredQueriesParams;

use mars_ows_common::parse_kvp;

use crate::{WfsConfig, WfsError, WfsVersion};

/// Top-level WFS request taxonomy.
#[derive(Debug, Clone)]
pub enum WfsRequest {
    /// `request=GetCapabilities`.
    GetCapabilities(GetCapabilitiesParams),
    /// `request=DescribeFeatureType`.
    DescribeFeatureType(DescribeFeatureTypeParams),
    /// `request=GetFeature`.
    GetFeature(GetFeatureParams),
    /// `request=GetPropertyValue`.
    GetPropertyValue(GetPropertyValueParams),
    /// `request=ListStoredQueries`.
    ListStoredQueries,
    /// `request=DescribeStoredQueries`.
    DescribeStoredQueries(DescribeStoredQueriesParams),
}

/// Parse any WFS KVP request, dispatching on the `request=` parameter.
/// Version is negotiated first so subsequent error paths can format the
/// exception envelope in the negotiated version.
pub fn parse_request(query: &str, cfg: &WfsConfig) -> Result<(WfsVersion, WfsRequest), WfsError> {
    let kvp = parse_kvp(query);
    common::expect_service(&kvp)?;
    let version = common::negotiate_version(&kvp)?;
    let request_name = mars_ows_common::require::<WfsError>(&kvp, "request")?;
    let request = match request_name.as_str() {
        s if s.eq_ignore_ascii_case("GetCapabilities") => {
            WfsRequest::GetCapabilities(get_capabilities::parse(&kvp, cfg)?)
        }
        s if s.eq_ignore_ascii_case("DescribeFeatureType") => {
            WfsRequest::DescribeFeatureType(describe_feature_type::parse(&kvp, cfg)?)
        }
        s if s.eq_ignore_ascii_case("GetFeature") => WfsRequest::GetFeature(get_feature::parse(&kvp, cfg)?),
        s if s.eq_ignore_ascii_case("GetPropertyValue") => {
            WfsRequest::GetPropertyValue(get_property_value::parse(&kvp, cfg)?)
        }
        s if s.eq_ignore_ascii_case("ListStoredQueries") => WfsRequest::ListStoredQueries,
        s if s.eq_ignore_ascii_case("DescribeStoredQueries") => {
            WfsRequest::DescribeStoredQueries(stored_queries::parse_describe(&kvp)?)
        }
        other => {
            return Err(WfsError::NotImplemented {
                what: format!("WFS request={other}"),
            });
        }
    };
    Ok((version, request))
}

/// Lenient version negotiation for error responses. Never fails: returns the
/// closest supported version for the requested wire string, falling back to
/// the default version. Used by the HTTP edge so a request that fails to
/// parse can still be answered with a properly-versioned exception.
#[must_use]
pub fn version_for_error_response(query: &str) -> WfsVersion {
    let kvp = parse_kvp(query);
    match kvp.get("version").map(String::as_str) {
        Some("2.0.0") => WfsVersion::V200,
        _ => WfsVersion::default(),
    }
}

#[cfg(test)]
mod tests;
