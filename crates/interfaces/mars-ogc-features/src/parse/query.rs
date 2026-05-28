//! `GET /items` query-string parsing. Lowers OGC API - Features Part 1 + 3
//! parameters into a strongly typed `ParsedItemsQuery`; resolution against
//! the live `Config` (layer existence, gating, attribute validation) lives
//! in the prepare layer.

use mars_expr::{Expr, Literal};
use mars_ows_common::{Kvp, parse_kvp};
use mars_types::CrsCode;

use crate::OgcFeaturesError;

/// Negotiated output format. Mirrors `mars_wfs::OutputFormat` but adds
/// HTML which is Features-only (the WFS layer never serves HTML).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeaturesOutputFormat {
    GeoJson,
    Gml32,
    Html,
}

impl FeaturesOutputFormat {
    /// MIME string for the `Content-Type` response header.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::GeoJson => mars_ogc_common::media::MEDIA_GEOJSON,
            Self::Gml32 => mars_ogc_common::media::MEDIA_GML32,
            Self::Html => mars_ogc_common::media::MEDIA_HTML,
        }
    }

    /// Resolve from a wire-format `f=` value. Accepts both the canonical
    /// MIMEs and the OGC Features shorthand (`json`, `geojson`, `gml`,
    /// `html`). Returns `None` for unknown values.
    #[must_use]
    pub fn from_wire(s: &str) -> Option<Self> {
        let lc = s.trim().to_ascii_lowercase();
        match lc.as_str() {
            "application/geo+json" | "application/json" | "geojson" | "json" => Some(Self::GeoJson),
            "application/gml+xml" => Some(Self::Gml32),
            s if s.starts_with("application/gml+xml") && s.contains("version=3.2") => Some(Self::Gml32),
            "gml" | "gml32" | "gml3" => Some(Self::Gml32),
            "text/html" | "html" => Some(Self::Html),
            _ => None,
        }
    }
}

/// Single sort directive parsed from `sortby=`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSortDirective {
    pub property: String,
    pub descending: bool,
}

/// `bbox=` parameter, possibly 3D (six numbers).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedBbox {
    /// Always carried as 6 floats; 2D requests pad the elevation slots with
    /// `0.0`. The prepare layer collapses to 4-float for `BboxFilter`.
    pub coords: [f64; 6],
    /// True when the wire form carried 6 numbers (3D request).
    pub is_3d: bool,
    /// CRS the bbox is expressed in. `None` -> caller falls back to
    /// `bbox-crs` or the OGC CRS84 default.
    pub crs: Option<CrsCode>,
}

/// `datetime=` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedDatetime {
    /// Single instant. RFC 3339 form (validated as non-empty only; deeper
    /// validation defers to the adapter).
    Instant(String),
    /// Closed-open interval. `..` on either side opens that bound.
    Interval { start: Option<String>, end: Option<String> },
}

/// Negotiated filter language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParsedFilterLang {
    /// `cql2-text` (default).
    #[default]
    Cql2Text,
    /// `cql2-json` per OGC 21-065 Part 3 Annex B.
    Cql2Json,
}

/// Fully-parsed items-query parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedItemsQuery {
    pub bbox: Option<ParsedBbox>,
    pub bbox_crs: Option<CrsCode>,
    pub datetime: Option<ParsedDatetime>,
    pub limit: Option<u32>,
    pub offset: u32,
    pub format: Option<FeaturesOutputFormat>,
    pub crs: Option<CrsCode>,
    pub filter: Option<Expr>,
    pub filter_lang: ParsedFilterLang,
    pub filter_crs: Option<CrsCode>,
    pub sortby: Vec<ParsedSortDirective>,
    pub properties: Vec<String>,
    /// Bare `<prop>=<value>` short-circuit pairs (OGC Features Part 1
    /// §7.15.4). Skips known reserved parameter names.
    pub eq_props: Vec<(String, Literal)>,
}

/// Reserved parameter names that must never fall into the eq_props
/// short-circuit. Order matches `RESERVED_NAMES.contains()` use sites.
const RESERVED_NAMES: &[&str] = &[
    "bbox",
    "bbox-crs",
    "datetime",
    "limit",
    "offset",
    "f",
    "crs",
    "filter",
    "filter-lang",
    "filter-crs",
    "sortby",
    "properties",
];

/// Parse a raw query string into a `ParsedItemsQuery`.
pub fn parse_items_query(query: &str) -> Result<ParsedItemsQuery, OgcFeaturesError> {
    let kvp = parse_kvp(query);
    let bbox = parse_bbox(&kvp)?;
    let bbox_crs = kvp
        .get("bbox-crs")
        .filter(|s| !s.is_empty())
        .map(|s| CrsCode::new(s.as_str()));
    let datetime = parse_datetime(&kvp)?;
    let limit = parse_u32(&kvp, "limit")?;
    let offset = parse_u32(&kvp, "offset")?.unwrap_or(0);
    let format = match kvp.get("f").map(String::as_str) {
        None | Some("") => None,
        Some(raw) => Some(
            FeaturesOutputFormat::from_wire(raw).ok_or_else(|| OgcFeaturesError::InvalidParam {
                name: "f",
                reason: format!("unsupported format `{raw}`"),
            })?,
        ),
    };
    let crs = kvp
        .get("crs")
        .filter(|s| !s.is_empty())
        .map(|s| CrsCode::new(s.as_str()));
    let filter_lang = parse_filter_lang(&kvp)?;
    let filter_crs = kvp
        .get("filter-crs")
        .filter(|s| !s.is_empty())
        .map(|s| CrsCode::new(s.as_str()));
    let filter = match (kvp.get("filter").filter(|s| !s.is_empty()), filter_lang) {
        (None, _) => None,
        (Some(raw), ParsedFilterLang::Cql2Text) => Some(
            mars_expr::cql2::parse_cql2_text(raw)
                .map_err(|e| OgcFeaturesError::FilterParseError { reason: e.to_string() })?,
        ),
        (Some(raw), ParsedFilterLang::Cql2Json) => Some(
            mars_expr::cql2::parse_cql2_json(raw)
                .map_err(|e| OgcFeaturesError::FilterParseError { reason: e.to_string() })?,
        ),
    };
    let sortby = parse_sortby(&kvp)?;
    let properties = kvp
        .get("properties")
        .filter(|s| !s.is_empty())
        .map(|raw| {
            raw.split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let eq_props = parse_eq_props(&kvp);
    Ok(ParsedItemsQuery {
        bbox,
        bbox_crs,
        datetime,
        limit,
        offset,
        format,
        crs,
        filter,
        filter_lang,
        filter_crs,
        sortby,
        properties,
        eq_props,
    })
}

fn parse_bbox(kvp: &Kvp) -> Result<Option<ParsedBbox>, OgcFeaturesError> {
    let Some(raw) = kvp.get("bbox").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    let is_3d = match parts.len() {
        4 => false,
        6 => true,
        n => {
            return Err(OgcFeaturesError::InvalidParam {
                name: "bbox",
                reason: format!("expected 4 or 6 comma-separated values, got {n}"),
            });
        }
    };
    let mut coords = [0.0_f64; 6];
    for (i, p) in parts.iter().enumerate() {
        coords[i] = p
            .parse()
            .map_err(|e: std::num::ParseFloatError| OgcFeaturesError::InvalidParam {
                name: "bbox",
                reason: e.to_string(),
            })?;
    }
    Ok(Some(ParsedBbox {
        coords,
        is_3d,
        crs: None,
    }))
}

fn parse_datetime(kvp: &Kvp) -> Result<Option<ParsedDatetime>, OgcFeaturesError> {
    let Some(raw) = kvp.get("datetime").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    // single instant vs interval per ogc 17-069 §6.6.4: interval uses `/` as
    // separator; either side can be `..` to open the bound.
    if let Some((lhs, rhs)) = trimmed.split_once('/') {
        let start = if lhs == ".." || lhs.is_empty() {
            None
        } else {
            Some(lhs.to_owned())
        };
        let end = if rhs == ".." || rhs.is_empty() {
            None
        } else {
            Some(rhs.to_owned())
        };
        if start.is_none() && end.is_none() {
            return Err(OgcFeaturesError::InvalidParam {
                name: "datetime",
                reason: "interval cannot be open on both sides".into(),
            });
        }
        return Ok(Some(ParsedDatetime::Interval { start, end }));
    }
    Ok(Some(ParsedDatetime::Instant(trimmed.to_owned())))
}

fn parse_u32(kvp: &Kvp, name: &'static str) -> Result<Option<u32>, OgcFeaturesError> {
    let Some(raw) = kvp.get(name).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    raw.parse()
        .map(Some)
        .map_err(|e: std::num::ParseIntError| OgcFeaturesError::InvalidParam {
            name,
            reason: e.to_string(),
        })
}

fn parse_filter_lang(kvp: &Kvp) -> Result<ParsedFilterLang, OgcFeaturesError> {
    match kvp.get("filter-lang").map(String::as_str) {
        None | Some("") | Some("cql2-text") => Ok(ParsedFilterLang::Cql2Text),
        Some("cql2-json") => Ok(ParsedFilterLang::Cql2Json),
        Some(other) => Err(OgcFeaturesError::InvalidParam {
            name: "filter-lang",
            reason: format!("expected cql2-text|cql2-json, got `{other}`"),
        }),
    }
}

fn parse_sortby(kvp: &Kvp) -> Result<Vec<ParsedSortDirective>, OgcFeaturesError> {
    let Some(raw) = kvp.get("sortby").filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        // ogc form: `[+|-]<property>`. unsigned -> ascending.
        let (descending, name) = match trimmed.as_bytes().first() {
            Some(b'-') => (true, &trimmed[1..]),
            Some(b'+') => (false, &trimmed[1..]),
            _ => (false, trimmed),
        };
        if name.is_empty() {
            return Err(OgcFeaturesError::InvalidParam {
                name: "sortby",
                reason: format!("malformed sort term `{trimmed}`"),
            });
        }
        out.push(ParsedSortDirective {
            property: name.to_owned(),
            descending,
        });
    }
    Ok(out)
}

fn parse_eq_props(kvp: &Kvp) -> Vec<(String, Literal)> {
    let mut out = Vec::new();
    for (k, v) in kvp {
        if RESERVED_NAMES.contains(&k.as_str()) {
            continue;
        }
        if v.is_empty() {
            continue;
        }
        out.push((k.clone(), classify_literal(v)));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn classify_literal(raw: &str) -> Literal {
    if raw.eq_ignore_ascii_case("true") {
        return Literal::Bool(true);
    }
    if raw.eq_ignore_ascii_case("false") {
        return Literal::Bool(false);
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Literal::Int(n);
    }
    if let Ok(f) = raw.parse::<f64>() {
        return Literal::Float(f);
    }
    Literal::String(raw.to_owned())
}
