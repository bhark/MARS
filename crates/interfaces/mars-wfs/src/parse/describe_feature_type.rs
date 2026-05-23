//! WFS `DescribeFeatureType` request parsing.

use mars_ows_common::Kvp;

use crate::{WfsConfig, WfsError};

/// Parsed `DescribeFeatureType` parameters.
#[derive(Debug, Clone, Default)]
pub struct DescribeFeatureTypeParams {
    /// `typeName(s)` list. Empty means "every advertised type".
    pub type_names: Vec<String>,
    /// `outputFormat=` (default `application/gml+xml; version=3.2`).
    pub output_format: Option<String>,
}

pub(super) fn parse(kvp: &Kvp, _cfg: &WfsConfig) -> Result<DescribeFeatureTypeParams, WfsError> {
    // WFS 2.0 prefers `typeNames`, WFS 1.x used `typeName`. Accept both for
    // tolerant clients.
    let raw = kvp.get("typenames").or_else(|| kvp.get("typename"));
    let type_names = raw
        .map(|s| {
            s.split(',')
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let output_format = kvp.get("outputformat").cloned().filter(|s| !s.is_empty());
    Ok(DescribeFeatureTypeParams {
        type_names,
        output_format,
    })
}
