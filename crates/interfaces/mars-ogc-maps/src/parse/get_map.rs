//! Extract a [`ParsedGetMap`] from an OGC API - Maps GetMap request. The
//! parser only does shape parsing (`u32`, `f64`, hex colour); semantic checks
//! (allowlists, bounds, axis-aware bbox, defaults) live in
//! [`crate::prepare::resolve_get_map`].

use mars_ows_common::Kvp;
use mars_ows_common::viewport::{parse_bgcolor_hex, parse_transparent_bool};
use mars_style::Colour;
use mars_types::ImageFormat;

use crate::OgcMapsError;

/// Option-heavy GetMap shape produced by the parser. The resolver applies
/// allowlist / gating / CRS lookup / bbox math against an [`crate::OgcMapsConfig`]
/// and emits a validated [`crate::ResolvedGetMap`].
#[derive(Debug, Clone)]
pub struct ParsedGetMap {
    pub collection: String,
    /// `Some` when the request came in via the styled-variant URL
    /// (`.../styles/{styleId}/map`); `None` on the default-style URL.
    pub style: Option<String>,
    pub bbox: Option<String>,
    pub bbox_crs: Option<String>,
    pub crs: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<ImageFormat>,
    pub transparent: bool,
    pub bgcolor: Option<Colour>,
}

/// Parse a GetMap request. `collection` and `style` come from the captured
/// URL segments; everything else from the parsed KVP query.
pub fn parse_get_map(collection: &str, style: Option<&str>, query: &Kvp) -> Result<ParsedGetMap, OgcMapsError> {
    if collection.is_empty() {
        return Err(OgcMapsError::MissingParam("collectionId"));
    }
    let format = match nonempty(query, "f") {
        None => None,
        Some(raw) => Some(parse_format(&raw)?),
    };
    let bgcolor = match nonempty(query, "bgcolor") {
        Some(raw) => Some(parse_bgcolor_hex::<OgcMapsError>(&raw, "bgcolor")?),
        None => None,
    };
    let transparent = match nonempty(query, "transparent") {
        Some(raw) => parse_transparent_bool::<OgcMapsError>(&raw, "transparent")?,
        None => false,
    };
    Ok(ParsedGetMap {
        collection: collection.to_owned(),
        style: style.filter(|s| !s.is_empty()).map(str::to_owned),
        bbox: nonempty(query, "bbox"),
        bbox_crs: nonempty(query, "bbox-crs"),
        crs: nonempty(query, "crs"),
        width: parse_optional_u32(query, "width")?,
        height: parse_optional_u32(query, "height")?,
        format,
        transparent,
        bgcolor,
    })
}

fn nonempty(kvp: &Kvp, name: &str) -> Option<String> {
    kvp.get(name).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn parse_optional_u32(kvp: &Kvp, name: &'static str) -> Result<Option<u32>, OgcMapsError> {
    let raw = match nonempty(kvp, name) {
        Some(s) => s,
        None => return Ok(None),
    };
    raw.parse()
        .map(Some)
        .map_err(|e: std::num::ParseIntError| OgcMapsError::InvalidParam {
            name,
            reason: e.to_string(),
        })
}

/// Parse the `f=` query value. Accepts an extension (`png`, `jpeg`, ...) or
/// a wire MIME (`image/png`, ...). MIME match wins.
fn parse_format(raw: &str) -> Result<ImageFormat, OgcMapsError> {
    if let Some(fmt) = ImageFormat::from_mime(raw) {
        return Ok(fmt);
    }
    ImageFormat::from_extension(raw).ok_or_else(|| OgcMapsError::InvalidParam {
        name: "f",
        reason: format!("unsupported format `{raw}`"),
    })
}
