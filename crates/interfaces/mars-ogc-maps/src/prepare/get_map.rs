//! GetMap resolver. Lowers a [`crate::parse::ParsedGetMap`] into a validated
//! [`ResolvedGetMap`] carrying a [`mars_render_plan::RenderPlan`]. WMS 1.3.0 and
//! OGC API - Maps funnel into the same `Runtime::render` call after this
//! resolver, so the per-field rules here MUST mirror
//! `mars_wms::prepare::viewport::resolve_viewport` for the fields they share
//! (background derivation, axis order, bbox bound checks).

use mars_config::{Config, ServiceOp};
use mars_ows_common::viewport::parse_bbox_4tuple;
use mars_proj::{AxisOrder, axis_order, cached_transformer};
use mars_render_plan::{PerRequestOverrides, RenderPlan};
use mars_types::{Bbox, CrsCode, LayerId};

use crate::parse::{ParsedGetMap, ParsedSubset};
use crate::{OgcMapsConfig, OgcMapsError};

/// OGC API - Maps default CRS. Equivalent to EPSG:4326 but with the OGC API
/// long/lat axis order that the spec mandates as the default.
pub const CRS84_URI: &str = "http://www.opengis.net/def/crs/OGC/1.3/CRS84";

/// Fully-validated GetMap request.
#[derive(Debug, Clone)]
pub struct ResolvedGetMap {
    pub plan: RenderPlan,
}

/// Resolve a parsed request against the runtime config. Maps every failure
/// (gating, unknown layer / style, bad geometry, denied format) to an
/// [`OgcMapsError`] variant the edge translates to RFC 7807.
pub fn resolve_get_map(
    parsed: ParsedGetMap,
    ogc_cfg: &OgcMapsConfig,
    cfg: &Config,
) -> Result<ResolvedGetMap, OgcMapsError> {
    // collections: count cap, existence, gating, optional dataset-style
    // allowlist. one pass per collection in wire order; fail-fast on the
    // first offender so a problem+json response names a single concrete
    // cause.
    if parsed.collections.is_empty() {
        return Err(OgcMapsError::MissingParam("collections"));
    }
    if parsed.collections.len() > ogc_cfg.max_collections {
        return Err(OgcMapsError::TooManyCollections {
            got: parsed.collections.len(),
            max: ogc_cfg.max_collections,
        });
    }
    let mut layer_ids: Vec<LayerId> = Vec::with_capacity(parsed.collections.len());
    let mut styles: Vec<Option<String>> = Vec::with_capacity(parsed.collections.len());
    for name in &parsed.collections {
        let layer_id = LayerId::new(name.clone());
        if !cfg.layers.iter().any(|l| l.name == layer_id) {
            return Err(OgcMapsError::CollectionNotFound(name.clone()));
        }
        if !ogc_cfg.permits(&layer_id, ServiceOp::OgcMapsGetMap) {
            return Err(OgcMapsError::OperationNotPermitted {
                layer: layer_id,
                op: ServiceOp::OgcMapsGetMap,
            });
        }
        let style = match &parsed.style {
            None => None,
            Some(want) => {
                let advertised = ogc_cfg.layer_styles.get(&layer_id).map(Vec::as_slice).unwrap_or(&[]);
                if !advertised.iter().any(|s| s == want) {
                    return Err(OgcMapsError::StyleNotFound {
                        collection: name.clone(),
                        style: want.clone(),
                    });
                }
                Some(want.clone())
            }
        };
        layer_ids.push(layer_id);
        styles.push(style);
    }

    // format: explicit > configured default > first configured. once chosen,
    // must be in the configured set (when non-empty).
    let format = match parsed
        .format
        .or(ogc_cfg.default_format)
        .or(ogc_cfg.formats.first().copied())
    {
        Some(f) => f,
        None => return Err(OgcMapsError::MissingParam("f")),
    };
    if !ogc_cfg.formats.is_empty() && !ogc_cfg.formats.contains(&format) {
        return Err(OgcMapsError::UnsupportedMediaType(format.mime().to_owned()));
    }

    // dimensions
    let width = parsed.width.ok_or(OgcMapsError::MissingParam("width"))?;
    let height = parsed.height.ok_or(OgcMapsError::MissingParam("height"))?;
    if width == 0 || height == 0 {
        return Err(OgcMapsError::InvalidParam {
            name: "width|height",
            reason: "must be > 0".into(),
        });
    }
    if width > ogc_cfg.max_image_dimension || height > ogc_cfg.max_image_dimension {
        return Err(OgcMapsError::InvalidParam {
            name: "width|height",
            reason: format!("max dimension is {}, got {width}x{height}", ogc_cfg.max_image_dimension),
        });
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > ogc_cfg.max_pixels {
        return Err(OgcMapsError::InvalidParam {
            name: "width|height",
            reason: format!(
                "max pixels per request is {}, got {pixels} ({width}x{height})",
                ogc_cfg.max_pixels
            ),
        });
    }

    // crs / bbox-crs / subset / subset-crs. default to CRS84 per spec when
    // omitted. one and only one of bbox= / subset= must drive the viewport;
    // either side is parsed in its declared CRS axis order, then reprojected
    // into `crs` when the two differ.
    let crs_raw = parsed.crs.as_deref().unwrap_or(CRS84_URI);
    let crs = CrsCode::new(crs_raw);
    if parsed.bbox.is_some() && parsed.subset.is_some() {
        return Err(OgcMapsError::InvalidParam {
            name: "subset",
            reason: "`bbox=` and `subset=` are mutually exclusive".into(),
        });
    }
    let bbox = match (&parsed.bbox, &parsed.subset) {
        (Some(bbox_raw), None) => {
            let bbox_crs_raw = parsed.bbox_crs.as_deref().unwrap_or(crs_raw);
            let bbox_crs = CrsCode::new(bbox_crs_raw);
            let in_source = resolve_bbox(bbox_raw, &bbox_crs, ogc_cfg.max_bbox_coord)?;
            if crs_raw.eq_ignore_ascii_case(bbox_crs_raw) {
                in_source
            } else {
                reproject_bbox(in_source, &bbox_crs, &crs, ogc_cfg.max_bbox_coord)?
            }
        }
        (None, Some(subset)) => {
            let subset_crs_raw = parsed.subset_crs.as_deref().unwrap_or(crs_raw);
            let subset_crs = CrsCode::new(subset_crs_raw);
            let in_source = resolve_subset_bbox(subset, ogc_cfg.max_bbox_coord)?;
            if crs_raw.eq_ignore_ascii_case(subset_crs_raw) {
                in_source
            } else {
                reproject_bbox(in_source, &subset_crs, &crs, ogc_cfg.max_bbox_coord)?
            }
        }
        (None, None) => return Err(OgcMapsError::MissingParam("bbox")),
        (Some(_), Some(_)) => unreachable!("checked above"),
    };

    // background derivation matches the wms 1.3.0 rule: bgcolor wins when
    // set; otherwise white if opaque, fully transparent (None) if transparent.
    let background = match (parsed.bgcolor, parsed.transparent) {
        (Some(c), _) => Some(c),
        (None, false) => Some(mars_style::Colour::rgb(0xff, 0xff, 0xff)),
        (None, true) => None,
    };

    // axis-name + bucket validation against the manifest's dimension
    // metadata lives at the runtime layer: this crate sits in interfaces/
    // and the hex rules forbid a mars-runtime coupling here. unknown axes
    // surface as a typed runtime error the http edge maps to 400.
    Ok(ResolvedGetMap {
        plan: RenderPlan {
            layers: layer_ids,
            bbox,
            width,
            height,
            crs,
            format,
            scale_pixel_size_m: cfg.service.scale_pixel_size_m(),
            overrides: PerRequestOverrides {
                background,
                filter: parsed.filter,
                buffer_px: 0,
                styles,
                dimensions: parsed.dimensions,
            },
        },
    })
}

/// Apply axis order: geographic CRSes (NorthEast) ship as
/// `miny,minx,maxy,maxx`; projected CRSes use east/north and the natural
/// `minx,miny,maxx,maxy`. CRS84 is forced east/north regardless of the wire
/// form (handled by [`axis_order`]).
fn resolve_bbox(raw: &str, crs: &CrsCode, max_coord: f64) -> Result<Bbox, OgcMapsError> {
    let nums = parse_bbox_4tuple::<OgcMapsError>(raw, "bbox")?;
    let order = axis_order(crs).map_err(|e| OgcMapsError::InvalidParam {
        name: "crs",
        reason: format!("axis order lookup failed: {e}"),
    })?;
    let (min_x, min_y, max_x, max_y) = match order {
        AxisOrder::NorthEast => (nums[1], nums[0], nums[3], nums[2]),
        AxisOrder::EastNorth => (nums[0], nums[1], nums[2], nums[3]),
    };
    for v in [min_x, min_y, max_x, max_y] {
        if v.abs() > max_coord {
            return Err(OgcMapsError::InvalidParam {
                name: "bbox",
                reason: format!("coordinate magnitude exceeds {max_coord}"),
            });
        }
    }
    if !(max_x > min_x && max_y > min_y) {
        return Err(OgcMapsError::InvalidParam {
            name: "bbox",
            reason: "max must exceed min on both axes".into(),
        });
    }
    Ok(Bbox::new(min_x, min_y, max_x, max_y))
}

/// Canonical horizontal axis: east/west vs north/south. Wire axis names from
/// `subset=` are resolved against this so the (low, high) ranges land in the
/// right Bbox slot regardless of CRS-specific labelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HorizontalAxis {
    EastWest,
    NorthSouth,
}

/// Map a raw axis label off the wire to its canonical horizontal direction.
/// Accepts the common aliases (geographic + projected) used by OGC clients;
/// returns `None` for anything unrecognised so the resolver can 400 cleanly.
fn canonical_axis(label: &str) -> Option<HorizontalAxis> {
    match label.trim().to_ascii_lowercase().as_str() {
        "lat" | "latitude" | "n" | "north" | "northing" | "y" => Some(HorizontalAxis::NorthSouth),
        "lon" | "long" | "longitude" | "e" | "east" | "easting" | "x" => Some(HorizontalAxis::EastWest),
        _ => None,
    }
}

/// Build a same-CRS `Bbox` from a [`ParsedSubset`]. Canonicalises axis names,
/// rejects duplicates / missing directions / degenerate or oversized ranges.
/// Reprojection (when `subset-crs != crs`) is layered on top by the caller.
fn resolve_subset_bbox(subset: &ParsedSubset, max_coord: f64) -> Result<Bbox, OgcMapsError> {
    let mut ew: Option<(f64, f64)> = None;
    let mut ns: Option<(f64, f64)> = None;
    for (label, low, high) in &subset.axes {
        let canon = canonical_axis(label).ok_or_else(|| OgcMapsError::InvalidParam {
            name: "subset",
            reason: format!("unknown axis `{label}`"),
        })?;
        if high <= low {
            return Err(OgcMapsError::InvalidParam {
                name: "subset",
                reason: format!("axis `{label}` low must be < high"),
            });
        }
        match canon {
            HorizontalAxis::EastWest => {
                if ew.is_some() {
                    return Err(OgcMapsError::InvalidParam {
                        name: "subset",
                        reason: "two east/west axes; need one east/west and one north/south".into(),
                    });
                }
                ew = Some((*low, *high));
            }
            HorizontalAxis::NorthSouth => {
                if ns.is_some() {
                    return Err(OgcMapsError::InvalidParam {
                        name: "subset",
                        reason: "two north/south axes; need one east/west and one north/south".into(),
                    });
                }
                ns = Some((*low, *high));
            }
        }
    }
    let (ew_lo, ew_hi) = ew.ok_or_else(|| OgcMapsError::InvalidParam {
        name: "subset",
        reason: "missing east/west axis".into(),
    })?;
    let (ns_lo, ns_hi) = ns.ok_or_else(|| OgcMapsError::InvalidParam {
        name: "subset",
        reason: "missing north/south axis".into(),
    })?;
    for v in [ew_lo, ew_hi, ns_lo, ns_hi] {
        if v.abs() > max_coord {
            return Err(OgcMapsError::InvalidParam {
                name: "subset",
                reason: format!("coordinate magnitude exceeds {max_coord}"),
            });
        }
    }
    Ok(Bbox::new(ew_lo, ns_lo, ew_hi, ns_hi))
}

/// Reproject `bbox` from `from` to `to` via the per-thread transformer cache.
/// Re-validates the result against `max_coord` + `max > min` so the downstream
/// runtime sees the same invariants a same-CRS bbox would. PROJ errors surface
/// as `InvalidParam { name: "bbox-crs", .. }`.
pub(crate) fn reproject_bbox(bbox: Bbox, from: &CrsCode, to: &CrsCode, max_coord: f64) -> Result<Bbox, OgcMapsError> {
    let transformer = cached_transformer(from, to).map_err(|e| OgcMapsError::InvalidParam {
        name: "bbox-crs",
        reason: format!("transformer {from} -> {to}: {e}"),
    })?;
    let out = transformer
        .transform_bbox(bbox)
        .map_err(|e| OgcMapsError::InvalidParam {
            name: "bbox-crs",
            reason: format!("reprojection {from} -> {to}: {e}"),
        })?;
    for v in [out.min_x, out.min_y, out.max_x, out.max_y] {
        if !v.is_finite() || v.abs() > max_coord {
            return Err(OgcMapsError::InvalidParam {
                name: "bbox-crs",
                reason: format!("reprojected coordinate magnitude exceeds {max_coord}"),
            });
        }
    }
    if !(out.max_x > out.min_x && out.max_y > out.min_y) {
        return Err(OgcMapsError::InvalidParam {
            name: "bbox-crs",
            reason: "reprojected bbox degenerate (max <= min)".into(),
        });
    }
    Ok(out)
}
