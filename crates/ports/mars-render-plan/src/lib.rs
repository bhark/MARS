//! Render request DTO shared between interface adapters and the runtime.
//!
//! [`RenderPlan`] is the contract every protocol adapter (WMS, WMTS, OGC API
//! Maps / Tiles) lowers its parsed request into; the runtime consumes it
//! verbatim. Lives in the port layer so interface crates need not depend on
//! the runtime application crate just to construct a request shape.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use mars_types::{Bbox, CrsCode, DimensionName, DimensionValue, ImageFormat, LayerId};

/// The render plan as produced by the interface adapter (WMS / WMTS / OGC API).
#[derive(Debug, Clone)]
pub struct RenderPlan {
    /// Layers to render in declared order.
    pub layers: Vec<LayerId>,
    /// Viewport bbox in `crs` units.
    pub bbox: Bbox,
    /// Viewport width in pixels.
    pub width: u32,
    /// Viewport height in pixels.
    pub height: u32,
    /// Request CRS.
    pub crs: CrsCode,
    /// Output image format.
    pub format: ImageFormat,
    /// Standardised pixel size in metres used to compute the scale
    /// denominator from `(bbox, width)`. WMS adapters source this from
    /// `service.scale_dpi` (default 96 dpi → ≈ 0.0002645833 m/pixel),
    /// optionally overridden per-request by `&DPI=`. WMTS adapters set
    /// it to the OGC reference [`OGC_STANDARDIZED_PIXEL_SIZE_M`] because
    /// TileMatrixSet scale denominators are spec-fixed at that value.
    pub scale_pixel_size_m: f64,
    /// Per-request KVP overrides (BGCOLOR/TRANSPARENT, BUFFER, FILTER,
    /// STYLES, TIME/ELEVATION/DIM_*). Grouped so interfaces that don't
    /// carry any of these (e.g. WMTS) can pass `Default::default()`.
    pub overrides: PerRequestOverrides,
}

/// Per-request KVP overrides extracted from the interface adapter
/// (WMS GetMap / OGC API Maps GetMap / WMS GetFeatureInfo / etc.).
/// Grouped on [`RenderPlan`] so call sites that don't carry any of these
/// fields can construct via `PerRequestOverrides::default()`.
#[derive(Debug, Clone, Default)]
pub struct PerRequestOverrides {
    /// Canvas background fill. `Some(c)` paints a solid background before
    /// any draw op; `None` leaves the canvas fully transparent. WMS adapters
    /// resolve this from `BGCOLOR` + `TRANSPARENT` per the 1.3.0 spec.
    pub background: Option<mars_style::Colour>,
    /// WMS `BUFFER=` gutter in pixels. When > 0, `width`/`height`/`bbox` are
    /// already inflated by `2*buffer_px` on each axis (the render canvas
    /// dims); the inner `(buffer_px, buffer_px, width-2*buffer_px,
    /// height-2*buffer_px)` rectangle is cropped before encode so labels and
    /// symbols rendered into the gutter bleed cleanly across the seam.
    pub buffer_px: u32,
    /// Per-request feature filter parsed from WMS `FILTER=` / `CQL_FILTER=`.
    /// Applied post-spatial-index, pre-class-resolution against each
    /// surviving slot's decoded attribute row; features that do not satisfy
    /// the predicate are dropped. `None` skips the pass entirely.
    pub filter: Option<mars_expr::Expr>,
    /// WMS `STYLES=` per-layer chosen style names, aligned 1:1 with
    /// `RenderPlan::layers`. `Some(name)` restricts the layer's class chain
    /// to that single named class; `None` falls through to default (all
    /// advertised classes participate per their scale windows). Empty vec
    /// defaults to all-None for callers that don't carry STYLES (e.g. WMTS).
    pub styles: Vec<Option<String>>,
    /// per-request dimension picks parsed from `TIME=` / `ELEVATION=` /
    /// `DIM_<name>=`. each entry is matched against the layer's available
    /// bucket set at request time per the layer's `ResolveMode`. empty map
    /// means the request omitted every axis (or the layer is dim-free) and
    /// the runtime falls back to per-axis defaults from the manifest.
    pub dimensions: BTreeMap<DimensionName, DimensionValue>,
}

/// OGC reference standardised pixel size: 0.28 mm = 90.7142857 dpi. WMTS
/// requires this exactly; WMS uses `ServiceMeta::scale_pixel_size_m`.
pub const OGC_STANDARDIZED_PIXEL_SIZE_M: f64 = 0.000_28;
