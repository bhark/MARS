//! WMS `GetCapabilities` request parsing. The only request-time input that
//! affects the response is the optional `UPDATESEQUENCE=` cache-validation
//! token; the comparison against the current value happens at the edge where
//! the manifest version is known.

use super::common::Kvp;
use crate::{WmsConfig, WmsError};

/// Parsed `GetCapabilities` parameters.
#[derive(Debug, Clone, Default)]
pub struct GetCapabilitiesParams {
    /// Client-supplied `UPDATESEQUENCE=` value, if any. Compared against the
    /// manifest-derived current value to decide between the full document and
    /// a `Current`/`Invalid` service exception.
    pub update_sequence: Option<String>,
}

pub(super) fn parse(kvp: &Kvp, _cfg: &WmsConfig) -> Result<GetCapabilitiesParams, WmsError> {
    let update_sequence = kvp
        .get("updatesequence")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    Ok(GetCapabilitiesParams { update_sequence })
}
