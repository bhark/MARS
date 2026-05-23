//! Extract a [`ParsedGetMap`] from an OGC API - Maps GetMap request. The
//! parser only does shape parsing (`u32`, `f64`, hex colour); semantic checks
//! (allowlists, bounds, axis-aware bbox, defaults) live in
//! [`crate::prepare::resolve_get_map`].

use std::collections::BTreeMap;

use mars_expr::Expr;
use mars_expr::cql2::{parse_cql2_json, parse_cql2_text};
use mars_ows_common::Kvp;
use mars_ows_common::dimension::{DimensionParseError, parse_ogc_dimensions};
use mars_ows_common::viewport::{parse_bgcolor_hex, parse_transparent_bool};
use mars_style::Colour;
use mars_types::{DimensionName, DimensionValue, ImageFormat};

use crate::OgcMapsError;

/// reserved query keys at the GetMap endpoint - these MUST NOT be collected as
/// custom dimensions. mirrors the allowlist semantics of `parse_ogc_dimensions`.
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
    "subset-crs",
    "filter",
    "filter-lang",
    "filter-crs",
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
    /// OGC API - Maps `spatial-subsetting` alternative to `bbox=`. Exactly two
    /// axes, one per spatial dimension of the request CRS. Resolver maps the
    /// axis labels to canonical east/north + reprojects via `subset-crs` when
    /// supplied. Mutually exclusive with `bbox=`.
    pub subset: Option<ParsedSubset>,
    pub subset_crs: Option<String>,
    /// Per-request CQL2 filter parsed from `filter=` (cql2-text default;
    /// cql2-json when `filter-lang=cql2-json` is supplied). Runtime applies it
    /// post-spatial-index, pre-class-resolution against each candidate row.
    pub filter: Option<Expr>,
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

/// `subset=Axis(low:high),Axis(low:high)` after shape parsing. axis labels
/// stay in wire form here; canonical east/north resolution + range validation
/// happens in the prepare layer.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedSubset {
    pub axes: [(String, f64, f64); 2],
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
pub fn parse_get_map(collections: &[&str], style: Option<&str>, query: &Kvp) -> Result<ParsedGetMap, OgcMapsError> {
    if collections.is_empty() {
        return Err(OgcMapsError::MissingParam("collections"));
    }
    if collections.iter().any(|c| c.is_empty()) {
        return Err(OgcMapsError::MissingParam("collectionId"));
    }
    let subset = match nonempty(query, "subset") {
        Some(raw) => Some(parse_subset(&raw)?),
        None => None,
    };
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
    let crs_raw = nonempty(query, "crs");
    let filter = parse_filter(query, crs_raw.as_deref())?;
    let dimensions = parse_ogc_dimensions::<DimensionParseError>(query, RESERVED_QUERY_KEYS).map_err(map_dim_error)?;
    Ok(ParsedGetMap {
        collections: collections.iter().map(|s| (*s).to_owned()).collect(),
        style: style.filter(|s| !s.is_empty()).map(str::to_owned),
        bbox: nonempty(query, "bbox"),
        bbox_crs: nonempty(query, "bbox-crs"),
        crs: crs_raw,
        subset,
        subset_crs: nonempty(query, "subset-crs"),
        filter,
        width: parse_optional_u32(query, "width")?,
        height: parse_optional_u32(query, "height")?,
        format,
        transparent,
        bgcolor,
        dimensions,
    })
}

/// Parse the OGC API - Features Part 3 `filter` triplet
/// (`filter`, `filter-lang`, `filter-crs`) into an `Expr`. Accepts
/// `cql2-text` (default) and `cql2-json`; both parsers produce the same AST
/// so the downstream runtime path is unchanged. `filter-crs` is constrained
/// to the request CRS for now; cross-CRS geometry-literal reprojection is a
/// follow-up.
fn parse_filter(query: &Kvp, crs_raw: Option<&str>) -> Result<Option<Expr>, OgcMapsError> {
    let raw = match nonempty(query, "filter") {
        Some(s) => s,
        None => return Ok(None),
    };
    let lang = nonempty(query, "filter-lang").unwrap_or_else(|| "cql2-text".to_owned());
    if let Some(filter_crs) = nonempty(query, "filter-crs") {
        let crs = crs_raw.unwrap_or(crate::prepare::CRS84_URI);
        if !filter_crs.eq_ignore_ascii_case(crs) {
            return Err(OgcMapsError::InvalidParam {
                name: "filter-crs",
                reason: "filter-crs must equal crs (geometry-literal reprojection deferred)".into(),
            });
        }
    }
    let parsed = match lang.as_str() {
        "cql2-text" => parse_cql2_text(&raw),
        "cql2-json" => parse_cql2_json(&raw),
        other => {
            return Err(OgcMapsError::InvalidParam {
                name: "filter-lang",
                reason: format!("unsupported filter-lang `{other}`; supported: cql2-text, cql2-json"),
            });
        }
    };
    parsed.map(Some).map_err(|e| OgcMapsError::InvalidParam {
        name: "filter",
        reason: e.to_string(),
    })
}

/// Tokenise `subset=Axis(low:high),Axis(low:high)`. Whitespace-tolerant,
/// returns a typed `InvalidParam("subset", ..)` on any structural error.
/// Exactly two axis entries are required; the prepare layer maps the labels
/// to canonical east/north + validates the ranges.
fn parse_subset(raw: &str) -> Result<ParsedSubset, OgcMapsError> {
    let inv = |reason: String| OgcMapsError::InvalidParam { name: "subset", reason };
    let mut s = raw.trim();
    let mut axes: Vec<(String, f64, f64)> = Vec::with_capacity(2);
    while !s.is_empty() {
        let open = s.find('(').ok_or_else(|| inv(format!("missing `(` in `{s}`")))?;
        let close = s.find(')').ok_or_else(|| inv(format!("missing `)` in `{s}`")))?;
        if close <= open {
            return Err(inv(format!("malformed parens in `{s}`")));
        }
        let name = s[..open].trim().to_owned();
        if name.is_empty() {
            return Err(inv("missing axis name before `(`".into()));
        }
        let inner = &s[open + 1..close];
        let (lo, hi) = inner
            .split_once(':')
            .ok_or_else(|| inv(format!("axis `{name}`: range must be `low:high`")))?;
        let low: f64 = lo
            .trim()
            .parse()
            .map_err(|e: std::num::ParseFloatError| inv(format!("axis `{name}` low: {e}")))?;
        let high: f64 = hi
            .trim()
            .parse()
            .map_err(|e: std::num::ParseFloatError| inv(format!("axis `{name}` high: {e}")))?;
        if !low.is_finite() || !high.is_finite() {
            return Err(inv(format!("axis `{name}` range must be finite")));
        }
        axes.push((name, low, high));
        s = s[close + 1..].trim_start();
        if let Some(rest) = s.strip_prefix(',') {
            s = rest.trim_start();
        } else if !s.is_empty() {
            return Err(inv(format!("unexpected trailing `{s}` after axis subset")));
        }
        if axes.len() > 2 {
            return Err(inv("more than two axis subsets supplied".into()));
        }
    }
    let axes: [(String, f64, f64); 2] = axes
        .try_into()
        .map_err(|v: Vec<_>| inv(format!("expected exactly two axis subsets, got {}", v.len())))?;
    Ok(ParsedSubset { axes })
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
