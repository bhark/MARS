//! WMTS `GetFeatureInfo` KVP extraction. Produces an Option-heavy
//! [`super::super::prepare::ParsedGetFeatureInfo`] consumed by
//! [`crate::prepare::resolve_get_feature_info`]; the inner tile fields
//! flow through the same `ParsedGetTile` path GetTile uses, so the tile
//! geometry resolver stays the single source of truth.

use mars_ows_common::nonempty;
use mars_types::ImageFormat;

use super::common::{Kvp, parse_kvp, parse_optional_u32};
use crate::prepare::{ParsedGetFeatureInfo, ParsedGetTile, ResolvedGetFeatureInfo, resolve_get_feature_info};
use crate::{WmtsConfig, WmtsError};

/// Parse a `GetFeatureInfo` query-string into a [`ResolvedGetFeatureInfo`].
pub fn parse_get_feature_info(query: &str, cfg: &WmtsConfig) -> Result<ResolvedGetFeatureInfo, WmtsError> {
    let kvp = parse_kvp(query);
    let parsed = parse_kvp_get_feature_info(&kvp)?;
    resolve_get_feature_info(parsed, cfg)
}

pub(super) fn resolve_get_feature_info_from_kvp(
    kvp: &Kvp,
    cfg: &WmtsConfig,
) -> Result<ResolvedGetFeatureInfo, WmtsError> {
    let parsed = parse_kvp_get_feature_info(kvp)?;
    resolve_get_feature_info(parsed, cfg)
}

fn parse_kvp_get_feature_info(kvp: &Kvp) -> Result<ParsedGetFeatureInfo, WmtsError> {
    Ok(ParsedGetFeatureInfo {
        tile: ParsedGetTile {
            version: nonempty(kvp, "version"),
            layer: nonempty(kvp, "layer"),
            format: nonempty(kvp, "format").map(|s| parse_format_mime(&s)).transpose()?,
            tilematrixset: nonempty(kvp, "tilematrixset"),
            tilematrix: nonempty(kvp, "tilematrix"),
            tilecol: parse_optional_u32(kvp, "tilecol")?,
            tilerow: parse_optional_u32(kvp, "tilerow")?,
        },
        i: parse_optional_u32(kvp, "i")?,
        j: parse_optional_u32(kvp, "j")?,
        info_format: nonempty(kvp, "infoformat"),
        feature_count: parse_optional_u32(kvp, "featurecount")?,
    })
}

fn parse_format_mime(raw: &str) -> Result<ImageFormat, WmtsError> {
    ImageFormat::from_mime(raw).ok_or_else(|| WmtsError::InvalidParam {
        name: "format",
        reason: format!("unsupported {raw}"),
    })
}
