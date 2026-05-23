//! `GetMap` KVP extraction. Produces an Option-heavy [`ParsedGetMap`]
//! consumed by [`crate::prepare::resolve_get_map`]; this layer only does
//! tokenisation and shape parsing (u32, f64) - all semantic validation
//! (allowlists, bounds, axis-aware bbox, defaults) lives in prepare.

use std::collections::BTreeMap;

use mars_expr::Expr;
use mars_ows_common::viewport::{parse_bgcolor_hex, parse_transparent_bool};
use mars_style::Colour;
use mars_types::{DimensionName, DimensionValue, LayerId};

use super::common::{Kvp, nonempty, parse_kvp, parse_optional_u32};
use crate::prepare::viewport::ParsedViewport;
use crate::prepare::{ParsedGetMap, ResolvedGetMap, resolve_get_map};
use crate::{WmsConfig, WmsError, WmsVersion};

/// Parse a `GetMap` query-string and resolve it. Public facade used by the
/// dispatcher; tests; bins. Returns the runtime `RenderPlan` directly for
/// callers that don't care about EXCEPTIONS. Defaults to WMS 1.3.0 semantics
/// for backward compatibility with callers that haven't yet threaded a
/// negotiated [`WmsVersion`] in.
pub fn parse_get_map(query: &str, cfg: &WmsConfig) -> Result<mars_runtime::RenderPlan, WmsError> {
    let kvp = parse_kvp(query);
    let version = super::version::negotiate_version(&kvp)?;
    let parsed = parse_get_map_kvp(&kvp, version)?;
    Ok(resolve_get_map(parsed, cfg, version)?.plan)
}

/// Parse + resolve in one step; used by the dispatcher when it needs both
/// the plan and EXCEPTIONS.
pub(super) fn resolve_get_map_from_kvp(
    kvp: &Kvp,
    cfg: &WmsConfig,
    version: WmsVersion,
) -> Result<ResolvedGetMap, WmsError> {
    let parsed = parse_get_map_kvp(kvp, version)?;
    resolve_get_map(parsed, cfg, version)
}

/// KVP -> [`ParsedGetMap`]. Only fails on shape errors (e.g. `width=abc`
/// not a u32). Required-field and allowlist checks happen in prepare.
fn parse_get_map_kvp(kvp: &Kvp, version: WmsVersion) -> Result<ParsedGetMap, WmsError> {
    Ok(ParsedGetMap {
        viewport: parse_viewport(kvp, version)?,
        exceptions: nonempty(kvp, "exceptions"),
    })
}

/// Shared viewport-KVP extractor used by GetMap (here) and GetFeatureInfo.
/// Reads the version-appropriate CRS key (`crs` for 1.3.0, `srs` for 1.1.1)
/// so the downstream prepare layer sees a single normalised field.
pub(crate) fn parse_viewport(kvp: &Kvp, version: WmsVersion) -> Result<ParsedViewport, WmsError> {
    Ok(ParsedViewport {
        layers: parse_layers(kvp),
        crs: parse_crs(kvp, version),
        bbox: nonempty(kvp, "bbox"),
        width: parse_optional_u32(kvp, "width")?,
        height: parse_optional_u32(kvp, "height")?,
        format: nonempty(kvp, "format"),
        dpi: parse_optional_dpi(kvp)?,
        bgcolor: parse_bgcolor(kvp)?,
        transparent: parse_transparent(kvp)?,
        filter: parse_filter(kvp)?,
        buffer_px: parse_optional_u32(kvp, "buffer")?.unwrap_or(0),
        styles: parse_styles(kvp),
        dimensions: parse_dimensions(kvp)?,
    })
}

/// 1.1.1 used `SRS=`; 1.3.0 uses `CRS=`. Be permissive when both are
/// supplied: prefer the version-correct key, fall back to the other so
/// mildly malformed clients still get through.
fn parse_crs(kvp: &Kvp, version: WmsVersion) -> Option<String> {
    let (primary, fallback) = match version {
        WmsVersion::V111 => ("srs", "crs"),
        WmsVersion::V130 => ("crs", "srs"),
    };
    nonempty(kvp, primary).or_else(|| nonempty(kvp, fallback))
}

fn parse_layers(kvp: &Kvp) -> Option<Vec<LayerId>> {
    let raw = kvp.get("layers").filter(|s| !s.is_empty())?;
    Some(raw.split(',').filter(|s| !s.is_empty()).map(LayerId::new).collect())
}

/// WMS 1.3.0 STYLES: a comma-separated list aligned 1:1 with LAYERS. Empty
/// tokens mean "default for this layer"; an entirely empty `STYLES=` (no
/// value) is the all-defaults shorthand and collapses to `None` here so
/// resolve treats it identically to an omitted param. Preserves leading
/// and trailing empty tokens so `STYLES=,name,` round-trips to
/// `[None, Some("name"), None]` per spec.
fn parse_styles(kvp: &Kvp) -> Option<Vec<Option<String>>> {
    let raw = kvp.get("styles")?;
    if raw.is_empty() {
        return None;
    }
    Some(
        raw.split(',')
            .map(|s| if s.is_empty() { None } else { Some(s.to_owned()) })
            .collect(),
    )
}

fn parse_optional_dpi(kvp: &Kvp) -> Result<Option<f64>, WmsError> {
    let raw = match kvp.get("dpi").or_else(|| kvp.get("map_resolution")) {
        Some(s) if !s.is_empty() => s,
        _ => return Ok(None),
    };
    let dpi: f64 = raw
        .parse()
        .map_err(|e: std::num::ParseFloatError| WmsError::InvalidParam {
            name: "dpi",
            reason: e.to_string(),
        })?;
    Ok(Some(dpi))
}

/// WMS 1.3.0 `BGCOLOR`: lowercase `0xrrggbb` (6 hex digits). Strict per
/// spec: not the mars-style `#rrggbb`, no alpha. Empty/absent → None.
fn parse_bgcolor(kvp: &Kvp) -> Result<Option<Colour>, WmsError> {
    match kvp.get("bgcolor") {
        Some(s) if !s.trim().is_empty() => parse_bgcolor_hex::<WmsError>(s, "bgcolor").map(Some),
        _ => Ok(None),
    }
}

/// Per-request feature filter. Accepts `FILTER=` (WMS 1.3.0) and
/// `CQL_FILTER=` (the de-facto GeoServer alias). When both are present the
/// version-correct `FILTER=` wins. Parses through `mars_expr::parse`; a
/// parse failure surfaces as an `InvalidParam` carrying the underlying
/// reason so authors can correct their syntax.
fn parse_filter(kvp: &Kvp) -> Result<Option<Expr>, WmsError> {
    let raw = match kvp.get("filter").or_else(|| kvp.get("cql_filter")) {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => return Ok(None),
    };
    mars_expr::parse(raw).map(Some).map_err(|e| WmsError::InvalidParam {
        name: "filter",
        reason: e.to_string(),
    })
}

/// WMS `TIME=`, `ELEVATION=`, `DIM_<name>=` KVPs into a typed map. Keys
/// arrive lowercased from [`super::common::parse_kvp`] so this scan stays
/// case-insensitive per WMS convention. Empty values are skipped (treated
/// as absent). Time accepts a single ISO 8601 instant only - range and
/// interval forms are deferred and surface as `InvalidDimensionValue`
/// only when supplied with an unparseable shape.
fn parse_dimensions(kvp: &Kvp) -> Result<BTreeMap<DimensionName, DimensionValue>, WmsError> {
    let mut out = BTreeMap::new();
    for (key, raw) in kvp {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (name, locator) = if key == "time" {
            (DimensionName::Time, "TIME")
        } else if key == "elevation" {
            (DimensionName::Elevation, "ELEVATION")
        } else if let Some(suffix) = key.strip_prefix("dim_") {
            if suffix.is_empty() {
                return Err(WmsError::InvalidDimensionValue {
                    name: "DIM_".into(),
                    value: raw.into(),
                    reason: "DIM_ prefix requires a non-empty name".into(),
                });
            }
            (DimensionName::Custom(suffix.to_owned()), "DIM")
        } else {
            continue;
        };
        let value = parse_dimension_value(&name, raw, locator)?;
        out.insert(name, value);
    }
    Ok(out)
}

fn parse_dimension_value(name: &DimensionName, raw: &str, locator: &'static str) -> Result<DimensionValue, WmsError> {
    match name {
        DimensionName::Time => mars_config::parse_iso8601_to_ms(raw)
            .map(DimensionValue::Instant)
            .map_err(|e| WmsError::InvalidDimensionValue {
                name: locator.into(),
                value: raw.into(),
                reason: e.to_string(),
            }),
        DimensionName::Elevation => {
            let v: f64 = raw
                .parse()
                .map_err(|e: std::num::ParseFloatError| WmsError::InvalidDimensionValue {
                    name: locator.into(),
                    value: raw.into(),
                    reason: e.to_string(),
                })?;
            DimensionValue::number(v).map_err(|e| WmsError::InvalidDimensionValue {
                name: locator.into(),
                value: raw.into(),
                reason: e.to_string(),
            })
        }
        DimensionName::Custom(_) => Ok(DimensionValue::Text(raw.to_owned())),
    }
}

/// WMS 1.3.0 `TRANSPARENT`: case-insensitive `TRUE`/`FALSE`. Empty/absent
/// → false (spec default). Anything else is a parse error.
fn parse_transparent(kvp: &Kvp) -> Result<bool, WmsError> {
    match kvp.get("transparent") {
        Some(s) if !s.trim().is_empty() => parse_transparent_bool::<WmsError>(s, "transparent"),
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests;
