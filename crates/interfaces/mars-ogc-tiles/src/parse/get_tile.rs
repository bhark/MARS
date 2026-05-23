//! Extract a `ParsedGetTile` from a `{tileMatrix}/{tileRow}/{tileCol}` URL.
//! Format (`f=`) is optional - the resolver picks a default at the prepare
//! step. The URL template matches the OGC API - Tiles spec verbatim; there
//! is intentionally no XYZ alias.

use mars_types::ImageFormat;

use crate::OgcTilesError;
use crate::prepare::ParsedGetTile;

/// Parse a GetTile resource-path request. The router strips the prefix and
/// hands the captured segments; `f` is the optional query parameter that
/// selects the output format when set.
pub fn parse_get_tile_path(
    collection: &str,
    tms: &str,
    tile_matrix: &str,
    tile_row: &str,
    tile_col: &str,
    f: Option<&str>,
) -> Result<ParsedGetTile, OgcTilesError> {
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
    let format = match f {
        None | Some("") => None,
        Some(raw) => Some(parse_format(raw)?),
    };
    Ok(ParsedGetTile {
        collection: collection.to_owned(),
        tilematrixset: tms.to_owned(),
        tilematrix: tile_matrix.to_owned(),
        tilecol: col,
        tilerow: row,
        format,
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
