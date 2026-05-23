//! Extract a [`ParsedGetMap`] from an OGC API - Maps GetMap request. The
//! parser only does shape parsing (`u32`, `f64`, hex colour); semantic checks
//! (allowlists, bounds, axis-aware bbox, defaults) live in
//! [`crate::prepare::resolve_get_map`].

use std::collections::BTreeMap;

use mars_ows_common::Kvp;
use mars_ows_common::dimension::{DimensionParseError, parse_ogc_dimensions};
use mars_ows_common::viewport::{parse_bgcolor_hex, parse_transparent_bool};
use mars_style::Colour;
use mars_types::{DimensionName, DimensionValue, ImageFormat};

use crate::OgcMapsError;

/// reserved query keys at the GetMap endpoint - these MUST NOT be collected as
/// custom dimensions. `subset` is reserved-but-rejected (interval subsetting
/// is deferred). mirrors the allowlist semantics of `parse_ogc_dimensions`.
const RESERVED_QUERY_KEYS: &[&str] = &[
    "bbox",
    "bbox-crs",
    "crs",
    "width",
    "height",
    "f",
    "transparent",
    "bgcolor",
    "subset",
    "collections",
    "styles",
];

/// Option-heavy GetMap shape produced by the parser. The resolver applies
/// allowlist / gating / CRS lookup / bbox math against an [`crate::OgcMapsConfig`]
/// and emits a validated [`crate::ResolvedGetMap`].
///
/// `collections` carries one entry for the per-collection URL form
/// (`/collections/{id}/map`) and N entries (in wire order) for the
/// dataset-level form (`/map?collections=a,b,c`). order is the drawing /
/// z-order so the runtime renders the last entry on top, mirroring WMS
/// `LAYERS=` semantics.
#[derive(Debug, Clone)]
pub struct ParsedGetMap {
    pub collections: Vec<String>,
    /// `Some` when the request came in via the styled-variant URL
    /// (`.../styles/{styleId}/map`); `None` on the default-style URL.
    /// Applied uniformly to every entry in `collections` at resolve time.
    pub style: Option<String>,
    pub bbox: Option<String>,
    pub bbox_crs: Option<String>,
    pub crs: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<ImageFormat>,
    pub transparent: bool,
    pub bgcolor: Option<Colour>,
    /// dimension axes parsed off the query (`datetime`, `elevation`, custom).
    /// validation against the layer's declared axes happens at the runtime
    /// layer; this parser only enforces shape.
    pub dimensions: BTreeMap<DimensionName, DimensionValue>,
}

/// Parse the dataset-level `?collections=a,b,c` KVP into an order-preserving
/// list. Empty values, missing keys, or all-whitespace tokens surface as
/// `MissingParam("collections")`; a wholly-empty token between commas
/// surfaces as `InvalidParam`.
pub fn parse_collections_kvp(query: &Kvp) -> Result<Vec<String>, OgcMapsError> {
    let raw = query
        .get("collections")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or(OgcMapsError::MissingParam("collections"))?;
    let mut out = Vec::new();
    for tok in raw.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            return Err(OgcMapsError::InvalidParam {
                name: "collections",
                reason: "empty collection id between commas".into(),
            });
        }
        out.push(t.to_owned());
    }
    Ok(out)
}

/// Parse a GetMap request. `collections` lists the layers in z-order (length
/// 1 for the per-collection URL, N for the dataset-level URL) and `style`
/// comes from the captured URL segment; everything else from the parsed KVP
/// query.
pub fn parse_get_map(
    collections: &[&str],
    style: Option<&str>,
    query: &Kvp,
) -> Result<ParsedGetMap, OgcMapsError> {
    if collections.is_empty() {
        return Err(OgcMapsError::MissingParam("collections"));
    }
    if collections.iter().any(|c| c.is_empty()) {
        return Err(OgcMapsError::MissingParam("collectionId"));
    }
    // `subset=` is reserved-but-rejected; interval subsetting is deferred.
    if let Some(raw) = nonempty(query, "subset") {
        return Err(OgcMapsError::InvalidParam {
            name: "subset",
            reason: format!("interval subsetting is deferred (got `{raw}`)"),
        });
    }
    // reject interval / range form `start/end` on datetime up front: ogc api
    // maps requires a single instant, and the shared scalar parser would
    // surface this as an opaque ISO 8601 parse failure otherwise.
    if let Some(raw) = query.get("datetime").map(|s| s.trim())
        && raw.contains('/')
    {
        return Err(OgcMapsError::InvalidParam {
            name: "datetime",
            reason: "interval/range form `start/end` is not supported; provide a single ISO 8601 instant".into(),
        });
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
    let dimensions = parse_ogc_dimensions::<DimensionParseError>(query, RESERVED_QUERY_KEYS).map_err(map_dim_error)?;
    Ok(ParsedGetMap {
        collections: collections.iter().map(|s| (*s).to_owned()).collect(),
        style: style.filter(|s| !s.is_empty()).map(str::to_owned),
        bbox: nonempty(query, "bbox"),
        bbox_crs: nonempty(query, "bbox-crs"),
        crs: nonempty(query, "crs"),
        width: parse_optional_u32(query, "width")?,
        height: parse_optional_u32(query, "height")?,
        format,
        transparent,
        bgcolor,
        dimensions,
    })
}

/// Map a shared dimension parse failure into the maps-side `InvalidParam`.
/// `InvalidParam.name` is `&'static str`; the dynamic axis name + raw value
/// from `DimensionParseError` flow into `reason` so client diagnostics keep
/// the original locator + value + cause without losing the static-name
/// guarantee on the variant.
fn map_dim_error(e: DimensionParseError) -> OgcMapsError {
    let name: &'static str = match e.name.as_str() {
        "datetime" => "datetime",
        "elevation" => "elevation",
        _ => "dimension",
    };
    OgcMapsError::InvalidParam {
        name,
        reason: format!("axis `{}` value '{}': {}", e.name, e.value, e.reason),
    }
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
