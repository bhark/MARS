//! Parse the OGC API - Tiles `info` sub-resource. Tile coordinates and
//! dimension axes reuse [`super::get_tile::parse_tile_segments`] so the
//! geometry path stays the single source of truth; this layer adds the query
//! point (`i`, `j`), the `f=` info-format selector, and the optional
//! `featureCount`. On the info path `f` is the response format, never an
//! image format, so it is excluded from both image-format parsing and
//! dimension collection.

use mars_ows_common::parse::Kvp;

use crate::OgcTilesError;
use crate::parse::get_tile::{TileSegments, parse_tile_segments};
use crate::prepare::{ParsedGetFeatureInfo, ParsedGetTile};

/// query keys carrying info-request semantics rather than dimension axes.
const RESERVED_QUERY_KEYS: &[&str] = &["f", "i", "j", "featureCount"];

/// Build a [`ParsedGetFeatureInfo`] from the captured path segments plus the
/// query KVP.
pub fn parse_get_feature_info_path(
    collection: &str,
    tms: &str,
    tile_matrix: &str,
    tile_row: &str,
    tile_col: &str,
    kvp: &Kvp,
) -> Result<ParsedGetFeatureInfo, OgcTilesError> {
    let tile: ParsedGetTile = parse_tile_segments(
        TileSegments {
            collection,
            tms,
            tile_matrix,
            tile_row,
            tile_col,
        },
        kvp,
        None,
        RESERVED_QUERY_KEYS,
    )?;
    Ok(ParsedGetFeatureInfo {
        tile,
        i: parse_optional_u32(kvp, "i")?,
        j: parse_optional_u32(kvp, "j")?,
        info_format: kvp
            .get("f")
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .map(info_format_mime),
        feature_count: parse_optional_u32(kvp, "featureCount")?,
    })
}

/// Normalise an `f=` info-format selector into a MIME the resolver's
/// `InfoFormat::from_mime` understands. Accepts the common extension
/// shorthands (`json`, `html`, `text`/`txt`); any other value is passed
/// through unchanged so a full MIME still resolves and an unknown one fails.
fn info_format_mime(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "json" => "application/json".to_owned(),
        "html" => "text/html".to_owned(),
        "text" | "txt" => "text/plain".to_owned(),
        _ => raw.to_owned(),
    }
}

fn parse_optional_u32(kvp: &Kvp, key: &'static str) -> Result<Option<u32>, OgcTilesError> {
    match kvp.get(key) {
        None => Ok(None),
        Some(raw) => raw.parse::<u32>().map(Some).map_err(|e| OgcTilesError::InvalidParam {
            name: key,
            reason: e.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests;
