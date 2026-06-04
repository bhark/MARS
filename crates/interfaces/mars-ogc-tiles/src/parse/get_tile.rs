//! Extract a `ParsedGetTile` from a `{tileMatrix}/{tileRow}/{tileCol}` URL.
//! Format (`f=`) is optional - the resolver picks a default at the prepare
//! step. The URL template matches the OGC API - Tiles spec verbatim; there
//! is intentionally no XYZ alias.

use mars_ows_common::dimension::{DimensionParseError, parse_ogc_dimensions};
use mars_ows_common::parse::Kvp;
use mars_types::ImageFormat;

use crate::OgcTilesError;
use crate::prepare::ParsedGetTile;

/// reserved query keys at the GetTile endpoint that must not be collected as
/// custom dimensions. mirrors the explicit allowlist semantics of
/// `parse_ogc_dimensions`.
const RESERVED_QUERY_KEYS: &[&str] = &["f"];

/// Captured URL path segments shared by GetTile and the `info` sub-resource.
pub(crate) struct TileSegments<'a> {
    pub collection: &'a str,
    pub tms: &'a str,
    pub tile_matrix: &'a str,
    pub tile_row: &'a str,
    pub tile_col: &'a str,
}

/// Parse a GetTile resource-path request. The router strips the prefix and
/// hands the captured segments. `kvp` carries the full query string: `f` is
/// the optional format selector; every other entry is collected as a
/// dimension axis (`datetime`, `elevation`, or a custom name).
pub fn parse_get_tile_path(
    collection: &str,
    tms: &str,
    tile_matrix: &str,
    tile_row: &str,
    tile_col: &str,
    kvp: &Kvp,
) -> Result<ParsedGetTile, OgcTilesError> {
    // `f` selects the image format here; the info sub-resource reuses
    // `parse_tile_segments` directly with its own reserved set so its `f`
    // (info-format) never reaches the image-format parser.
    let format = match kvp.get("f").map(String::as_str) {
        None | Some("") => None,
        Some(raw) => Some(parse_format(raw)?),
    };
    parse_tile_segments(
        TileSegments {
            collection,
            tms,
            tile_matrix,
            tile_row,
            tile_col,
        },
        kvp,
        format,
        RESERVED_QUERY_KEYS,
    )
}

/// Shared tile-coordinate + dimension parse used by GetTile and the `info`
/// sub-resource. `format` is the pre-resolved image format (always `None` on
/// the info path); `reserved` lists query keys excluded from dimension
/// collection.
pub(crate) fn parse_tile_segments(
    seg: TileSegments<'_>,
    kvp: &Kvp,
    format: Option<ImageFormat>,
    reserved: &[&str],
) -> Result<ParsedGetTile, OgcTilesError> {
    let TileSegments {
        collection,
        tms,
        tile_matrix,
        tile_row,
        tile_col,
    } = seg;
    if collection.is_empty() {
        return Err(OgcTilesError::MissingParam("collectionId"));
    }
    if tms.is_empty() {
        return Err(OgcTilesError::MissingParam("tileMatrixSetId"));
    }
    let row: u32 = tile_row
        .parse()
        .map_err(|e: std::num::ParseIntError| OgcTilesError::InvalidParam {
            name: "tileRow",
            reason: e.to_string(),
        })?;
    let col: u32 = tile_col
        .parse()
        .map_err(|e: std::num::ParseIntError| OgcTilesError::InvalidParam {
            name: "tileCol",
            reason: e.to_string(),
        })?;
    // reject interval / range form `start/end` on datetime up front: ogc api
    // tiles requires a single instant, and the shared scalar parser would
    // surface this as an opaque ISO 8601 parse failure otherwise.
    if let Some(raw) = kvp.get("datetime").map(|s| s.trim())
        && raw.contains('/')
    {
        return Err(OgcTilesError::InvalidParam {
            name: "datetime",
            reason: "interval/range form `start/end` is not supported; provide a single ISO 8601 instant".into(),
        });
    }
    let dimensions = parse_ogc_dimensions::<DimensionParseError>(kvp, reserved).map_err(map_dim_error)?;
    Ok(ParsedGetTile {
        collection: collection.to_owned(),
        tilematrixset: tms.to_owned(),
        tilematrix: tile_matrix.to_owned(),
        tilecol: col,
        tilerow: row,
        format,
        dimensions,
    })
}

/// Parse the `f=` query value. Accepts either an extension (`png`, `jpg`,
/// `jpeg`, `webp`) or a wire MIME (`image/png`, ...). MIME match wins.
fn parse_format(raw: &str) -> Result<ImageFormat, OgcTilesError> {
    if let Some(fmt) = ImageFormat::from_mime(raw) {
        return Ok(fmt);
    }
    ImageFormat::from_extension(raw).ok_or_else(|| OgcTilesError::InvalidParam {
        name: "f",
        reason: format!("unsupported format `{raw}`"),
    })
}

/// Map a shared dimension parse failure into the tiles-side `InvalidParam`.
/// `InvalidParam.name` is `&'static str`; the dynamic axis name + raw value
/// from `DimensionParseError` flow into `reason` so client diagnostics keep
/// the original locator + value + cause without losing the static-name
/// guarantee on the variant.
fn map_dim_error(e: DimensionParseError) -> OgcTilesError {
    let name: &'static str = match resolve_dimension_locator(&e.name) {
        Some(static_name) => static_name,
        None => "dimension",
    };
    OgcTilesError::InvalidParam {
        name,
        reason: format!("axis `{}` value '{}': {}", e.name, e.value, e.reason),
    }
}

/// recognise the well-known axis locators so the static `name` on
/// `OgcTilesError::InvalidParam` is informative for the canonical axes.
fn resolve_dimension_locator(locator: &str) -> Option<&'static str> {
    match locator {
        "datetime" => Some("datetime"),
        "elevation" => Some("elevation"),
        _ => None,
    }
}
