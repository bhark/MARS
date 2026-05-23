//! WFS `GetFeature` request parsing.

use mars_expr::Expr;
use mars_ows_common::{Kvp, parse_optional_u32};
use mars_types::CrsCode;

use super::common::resolve_output_format;
use super::cql_or_fes::{self, FilterSource};
use crate::{OutputFormat, WfsConfig, WfsError};

/// Parsed `GetFeature` parameters. Resolution against `Config` (layer lookup,
/// gating, attribute projection validation) happens in the prepare layer.
#[derive(Debug, Clone)]
pub struct GetFeatureParams {
    /// One or more layer names from `typeNames=`. WFS 2.0 mandates at least
    /// one; the parse layer enforces this.
    pub type_names: Vec<String>,
    /// Negotiated output format (after applying `outputFormat=` and
    /// `cfg.default_format`).
    pub output_format: OutputFormat,
    /// Optional cap on rows returned (`count=`). `None` -> apply
    /// `cfg.count_default`. Adapter caps via `cfg.max_features`.
    pub count: Option<u32>,
    /// `startIndex=` for OFFSET paging.
    pub start_index: u32,
    /// Output SRS (`srsName=`). Empty -> binding's native CRS.
    pub srs_name: Option<CrsCode>,
    /// BBOX envelope (`bbox=xmin,ymin,xmax,ymax[,crs]`).
    pub bbox: Option<BboxParam>,
    /// Filter expression, parsed from either CQL2-text or Fes XML.
    pub filter: Option<Expr>,
    /// Source the filter came from. Surfaced so logs / error messages can
    /// attribute parse failures to the right wire shape.
    pub filter_source: Option<FilterSource>,
    /// Sort directives from `sortBy=`. Single sort key per WFS 2.0 §7.9.3.6.
    pub sort_by: Vec<SortDirective>,
    /// Optional `propertyName=` projection (one list per `typeNames` entry).
    pub property_names: Vec<Vec<String>>,
    /// `resultType=hits|results`. `Hits` skips emitting rows and returns only
    /// `numberMatched`; `Results` emits both.
    pub result_type: ResultType,
}

/// Parsed `bbox=` envelope plus its CRS.
#[derive(Debug, Clone, PartialEq)]
pub struct BboxParam {
    /// `[xmin, ymin, xmax, ymax]`.
    pub coords: [f64; 4],
    /// CRS the envelope is expressed in. `None` -> caller resolves against
    /// the layer's native CRS.
    pub crs: Option<CrsCode>,
}

/// One sort directive. WFS 2.0 wire form is `prop` or `prop D` (descending),
/// `prop A` (ascending - the default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortDirective {
    /// Property name.
    pub property: String,
    /// True for descending.
    pub descending: bool,
}

/// `resultType=` selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultType {
    /// Default - emit rows.
    #[default]
    Results,
    /// Skip rows; emit metadata only.
    Hits,
}

pub(super) fn parse(kvp: &Kvp, cfg: &WfsConfig) -> Result<GetFeatureParams, WfsError> {
    let raw = kvp
        .get("typenames")
        .or_else(|| kvp.get("typename"))
        .filter(|s| !s.is_empty())
        .ok_or(WfsError::MissingParam("typeNames"))?;
    let type_names: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if type_names.is_empty() {
        return Err(WfsError::MissingParam("typeNames"));
    }

    let output_format = resolve_output_format(kvp, cfg)?;
    let count = parse_optional_u32::<WfsError>(kvp, "count")?;
    let start_index = parse_optional_u32::<WfsError>(kvp, "startindex")?.unwrap_or(0);
    let srs_name = kvp
        .get("srsname")
        .filter(|s| !s.is_empty())
        .map(|s| CrsCode::new(s.as_str()));
    let bbox = parse_bbox(kvp)?;
    let (filter, filter_source) = match cql_or_fes::parse_optional_filter(kvp)? {
        Some((expr, src)) => (Some(expr), Some(src)),
        None => (None, None),
    };
    let sort_by = parse_sort_by(kvp);
    let property_names = parse_property_names(kvp, type_names.len());
    let result_type = parse_result_type(kvp)?;

    Ok(GetFeatureParams {
        type_names,
        output_format,
        count,
        start_index,
        srs_name,
        bbox,
        filter,
        filter_source,
        sort_by,
        property_names,
        result_type,
    })
}

fn parse_bbox(kvp: &Kvp) -> Result<Option<BboxParam>, WfsError> {
    let Some(raw) = kvp.get("bbox").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if !(parts.len() == 4 || parts.len() == 5) {
        return Err(WfsError::InvalidParam {
            name: "bbox",
            reason: "expected 4 or 5 comma-separated values".into(),
        });
    }
    let mut coords = [0.0_f64; 4];
    for (i, p) in parts.iter().take(4).enumerate() {
        coords[i] = p
            .parse()
            .map_err(|e: std::num::ParseFloatError| WfsError::InvalidParam {
                name: "bbox",
                reason: e.to_string(),
            })?;
    }
    let crs = parts
        .get(4)
        .filter(|s| !s.is_empty())
        .map(|s| CrsCode::new((*s).to_string()));
    Ok(Some(BboxParam { coords, crs }))
}

fn parse_sort_by(kvp: &Kvp) -> Vec<SortDirective> {
    let Some(raw) = kvp.get("sortby").filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    raw.split(',')
        .filter_map(|part| {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                return None;
            }
            // wfs 2.0 §7.9.3.6: `<propName>[ <A|D>]`
            let mut tokens = trimmed.split_whitespace();
            let prop = tokens.next()?.to_owned();
            let direction = tokens.next().unwrap_or("A");
            let descending = direction.eq_ignore_ascii_case("D");
            Some(SortDirective {
                property: prop,
                descending,
            })
        })
        .collect()
}

fn parse_property_names(kvp: &Kvp, type_count: usize) -> Vec<Vec<String>> {
    let Some(raw) = kvp.get("propertyname").filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    // WFS 2.0 supports per-typename groups via `(...)` wrappers. We accept
    // either a flat csv list (applied to a single typeName) or one group per
    // typeName as `(a,b),(c,d)`. Anything else is tolerantly read as the flat
    // form so the prepare layer can produce a meaningful error.
    if raw.starts_with('(') {
        let mut groups: Vec<Vec<String>> = Vec::new();
        for group in raw.split(',').collect::<Vec<_>>().chunks(type_count.max(1)) {
            let combined: Vec<String> = group
                .iter()
                .map(|g| g.trim_matches(|c: char| c == '(' || c == ')').to_owned())
                .collect();
            groups.push(combined);
        }
        return groups;
    }
    vec![raw.split(',').map(|s| s.trim().to_owned()).collect()]
}

fn parse_result_type(kvp: &Kvp) -> Result<ResultType, WfsError> {
    match kvp.get("resulttype").map(String::as_str) {
        None | Some("") => Ok(ResultType::default()),
        Some(s) if s.eq_ignore_ascii_case("results") => Ok(ResultType::Results),
        Some(s) if s.eq_ignore_ascii_case("hits") => Ok(ResultType::Hits),
        Some(other) => Err(WfsError::InvalidParam {
            name: "resultType",
            reason: format!("expected results|hits, got {other}"),
        }),
    }
}
