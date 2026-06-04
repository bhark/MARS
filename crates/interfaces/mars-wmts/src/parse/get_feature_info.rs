//! WMTS `GetFeatureInfo` extraction for the KVP transport (`/wmts?...`) and
//! the REST resource path
//! (`.../{TileRow}/{TileCol}/{J}/{I}.{ext}`). Both produce an Option-heavy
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

/// Parse the REST-form GetFeatureInfo resource path advertised in
/// capabilities:
/// `/wmts/{Layer}/{Style}/{TileMatrixSet}/{TileMatrix}/{TileRow}/{TileCol}/{J}/{I}.{ext}`.
///
/// `TileRow`/`TileCol` identify the clicked tile; `J`/`I` are the pixel within
/// it; `ext` selects the response InfoFormat. The tile fields lower to the
/// same [`ParsedGetTile`] the KVP parser produces, so REST and KVP GFI share
/// one resolve/hit-test path and cannot drift.
#[allow(clippy::too_many_arguments)]
pub fn parse_rest_get_feature_info(
    layer: &str,
    style: &str,
    tms: &str,
    tile_matrix: &str,
    tile_row: &str,
    tile_col: &str,
    j: &str,
    i: &str,
    ext: &str,
    cfg: &WmtsConfig,
) -> Result<ResolvedGetFeatureInfo, WmtsError> {
    let parsed = parse_rest(layer, style, tms, tile_matrix, tile_row, tile_col, j, i, ext, cfg)?;
    resolve_get_feature_info(parsed, cfg)
}

#[allow(clippy::too_many_arguments)]
fn parse_rest(
    layer: &str,
    _style: &str,
    tms: &str,
    tile_matrix: &str,
    tile_row: &str,
    tile_col: &str,
    j: &str,
    i: &str,
    ext: &str,
    cfg: &WmtsConfig,
) -> Result<ParsedGetFeatureInfo, WmtsError> {
    Ok(ParsedGetFeatureInfo {
        tile: ParsedGetTile {
            version: None,
            layer: Some(layer.to_owned()),
            // gfi is a hit-test, not a render; the rest path carries no image
            // format, so default to the first enabled one to satisfy the
            // shared tile resolver. it never reaches the runtime.
            format: cfg.formats.first().copied(),
            tilematrixset: Some(tms.to_owned()),
            tilematrix: Some(tile_matrix.to_owned()),
            tilecol: Some(parse_path_u32(tile_col, "tilecol")?),
            tilerow: Some(parse_path_u32(tile_row, "tilerow")?),
        },
        i: Some(parse_path_u32(i, "i")?),
        j: Some(parse_path_u32(j, "j")?),
        info_format: Some(info_format_mime_for_ext(ext)?.to_owned()),
        feature_count: None,
    })
}

fn parse_path_u32(raw: &str, name: &'static str) -> Result<u32, WmtsError> {
    raw.parse()
        .map_err(|e: std::num::ParseIntError| WmtsError::InvalidParam {
            name,
            reason: e.to_string(),
        })
}

// reverse of capabilities `info_format_ext_for`: rest path extension -> mime.
fn info_format_mime_for_ext(ext: &str) -> Result<&'static str, WmtsError> {
    match ext {
        "txt" => Ok("text/plain"),
        "html" => Ok("text/html"),
        "json" => Ok("application/json"),
        other => Err(WmtsError::InvalidParam {
            name: "infoformat",
            reason: format!("unsupported extension `.{other}`"),
        }),
    }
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
