//! WFS `GetCapabilities` request parsing. The request is essentially empty;
//! the parser only surfaces optional `sections=` / `acceptFormats=` filters
//! for completeness.

use mars_ows_common::Kvp;

use crate::{WfsConfig, WfsError};

/// Parsed `GetCapabilities` parameters. Both filters are pass-through to the
/// builder, which may ignore them in phase 1.
#[derive(Debug, Clone, Default)]
pub struct GetCapabilitiesParams {
    /// Optional `sections=` list (`ServiceIdentification`, `ServiceProvider`,
    /// `OperationsMetadata`, `FeatureTypeList`, `Filter_Capabilities`).
    pub sections: Vec<String>,
    /// Optional `acceptFormats=` list (MIME types).
    pub accept_formats: Vec<String>,
}

pub(super) fn parse(kvp: &Kvp, _cfg: &WfsConfig) -> Result<GetCapabilitiesParams, WfsError> {
    let sections = split_csv(kvp.get("sections"));
    let accept_formats = split_csv(kvp.get("acceptformats"));
    Ok(GetCapabilitiesParams {
        sections,
        accept_formats,
    })
}

fn split_csv(raw: Option<&String>) -> Vec<String> {
    raw.map(|s| {
        s.split(',')
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty())
            .collect()
    })
    .unwrap_or_default()
}
