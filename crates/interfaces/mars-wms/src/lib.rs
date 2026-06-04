//! WMS 1.1.1 and 1.3.0 interface adapter.
//!
//! Covers `GetMap`, `GetCapabilities`, `GetFeatureInfo`, and
//! `GetLegendGraphic`. `SLD_BODY=` is parsed inline and resolved against
//! advertised, named classes (NamedStyle references and UserStyle names);
//! UserStyle bodies with inline symbolizers are rejected because runtime
//! class-membership sidecars are baked at compile time. `SLD=` (URL form)
//! requires an out-of-band fetch with SSRF gating and is not yet wired -
//! it surfaces as `NotImplemented` so capability docs and clients see a
//! stable, typed shape.

#![forbid(unsafe_code)]

mod capabilities;
mod describe_layer;
mod exception;
mod feature_info;
mod parse;
mod prepare;

use std::collections::BTreeMap;

use mars_config::{Config, ServiceOp};
use mars_types::{CrsCode, ImageFormat, LayerId};

pub use capabilities::{capabilities_xml, update_sequence};
pub use describe_layer::{LayerKind, ResolvedDescribeLayer, SldVersion, describe_layer_xml};
pub use exception::{
    UpdateSequenceOutcome, compare_update_sequence, service_exception_report, update_sequence_exception,
};
pub use feature_info::{GfiTemplates, format_feature_info};
pub use parse::{
    GetCapabilitiesParams, parse_get_feature_info, parse_get_legend_graphic, parse_get_map, parse_request,
    version_for_error_response,
};
pub use prepare::{ResolvedGetFeatureInfo, ResolvedGetLegend, ResolvedGetMap};

#[derive(Debug, thiserror::Error)]
pub enum WmsError {
    #[error("missing parameter: {0}")]
    MissingParam(&'static str),
    #[error("invalid parameter `{name}`: {reason}")]
    InvalidParam { name: &'static str, reason: String },
    #[error("not implemented: {what}")]
    NotImplemented { what: String },
    #[error("layer `{layer}` does not permit operation {op}", op = op.as_str())]
    OperationNotPermitted { layer: LayerId, op: ServiceOp },
    #[error("style `{style}` not defined for layer `{layer}`")]
    StyleNotDefined { layer: LayerId, style: String },
    #[error("invalid dimension value for `{name}`: '{value}' ({reason})")]
    InvalidDimensionValue {
        name: String,
        value: String,
        reason: String,
    },
}

impl mars_ows_common::OwsParseError for WmsError {
    fn missing(name: &'static str) -> Self {
        Self::MissingParam(name)
    }
    fn invalid(name: &'static str, reason: String) -> Self {
        Self::InvalidParam { name, reason }
    }
}

impl WmsError {
    /// Bounded-cardinality snake_case variant name suitable as a metric
    /// label value. Stable wire surface for dashboards.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingParam(_) => "missing_param",
            Self::InvalidParam { .. } => "invalid_param",
            Self::NotImplemented { .. } => "not_implemented",
            Self::OperationNotPermitted { .. } => "operation_not_permitted",
            Self::StyleNotDefined { .. } => "style_not_defined",
            Self::InvalidDimensionValue { .. } => "invalid_dimension_value",
        }
    }
}

/// hard upper bound on image dimensions to prevent oom from malicious
/// width / height parameters.
const DEFAULT_MAX_IMAGE_DIMENSION: u32 = 8192;

/// hard upper bound on `width * height` per request. tighter than
/// `max_image_dimension²` so a 8192×8192 single-axis-max stays legal but a
/// `width = 8192, height = 8192` request (256 MiB raw) trips this first.
/// 16M ≈ 4096² ≈ 64 MiB raw pixmap.
const DEFAULT_MAX_PIXELS: u64 = 16_000_000;

/// hard upper bound on layers per request to prevent excessive allocation
/// and artifact fetches.
const DEFAULT_MAX_LAYERS: usize = 100;

/// hard upper bound on absolute bbox coordinates to prevent infinite cell
/// enumeration from astronomical values.
const DEFAULT_MAX_BBOX_COORD: f64 = 1e9;

/// Per-request configuration distilled from the service [`Config`]. The edge
/// builds this once at startup and passes it by reference per request.
#[derive(Debug, Clone)]
pub struct WmsConfig {
    /// CRSes the runtime accepts on the wire (intersected with reprojection
    /// allowlist). Empty disables enforcement.
    pub allowlist_crs: Vec<CrsCode>,
    /// Output formats the runtime advertises and accepts. Empty disables
    /// enforcement.
    pub formats: Vec<ImageFormat>,
    /// maximum allowed width or height in pixels.
    pub max_image_dimension: u32,
    /// maximum allowed `width * height` per request.
    pub max_pixels: u64,
    /// maximum number of layers per getmap request.
    pub max_layers: usize,
    /// maximum absolute value of any bbox coordinate.
    pub max_bbox_coord: f64,
    /// Standardised pixel size in metres derived from `service.scale_dpi`.
    /// Drives the OGC scale-denominator calc; an in-request `&DPI=`
    /// parameter overrides this per-request.
    pub scale_pixel_size_m: f64,
    /// Resolved per-layer WMS request gating. Populated from
    /// [`mars_config::Layer::permits_op`] at config-resolve time so the
    /// request path can deny without re-traversing `Config`. Unknown layers
    /// (request names a layer not in config) are absent; [`Self::permits`]
    /// returns `true` for them so the downstream layer-existence check owns
    /// that error.
    pub layer_policies: BTreeMap<LayerId, LayerPolicy>,
    /// Advertised style/class names per layer, in capabilities-emit order.
    /// Used to validate `STYLES=` against the same set the capabilities doc
    /// publishes; an empty list means the layer advertises only the default
    /// (no explicit classes), so any non-empty STYLES token is unknown.
    pub layer_styles: BTreeMap<LayerId, Vec<String>>,
    /// Vector / raster classification per configured layer. Drives the
    /// `owsType` selection (`WFS` vs `WCS`) in `DescribeLayer` responses and
    /// also serves as the canonical "is this layer name known" set for the
    /// DescribeLayer request validator.
    pub layer_kinds: BTreeMap<LayerId, LayerKind>,
    /// Format used when a request omits `FORMAT=`. Unset preserves the
    /// strict-WMS behaviour (`MissingParam("format")`). Only honoured by the
    /// edge if also present in `formats`.
    pub default_format: Option<ImageFormat>,
    /// When true and `FORMAT=` is missing, the edge negotiates `image/webp`
    /// for requests whose `Accept` header advertises it.
    pub prefer_webp_when_accepted: bool,
}

/// Per-layer WMS operation allow/deny flags, distilled from
/// `Layer::permits_op` at startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerPolicy {
    pub get_map: bool,
    pub get_capabilities: bool,
    pub get_feature_info: bool,
    pub get_legend_graphic: bool,
}

impl WmsConfig {
    /// Derive a [`WmsConfig`] from the service config. Defaults to PNG when
    /// the YAML omits `interfaces.wms.formats`.
    #[must_use]
    pub fn from_config(cfg: &Config) -> Self {
        let allowlist_crs = cfg.reprojection.allowlist.clone();
        let wms = cfg.interfaces.wms.as_ref();
        let formats = wms
            .map(|w| {
                w.formats
                    .iter()
                    .filter_map(|f| ImageFormat::from_mime(f.as_str()))
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec![ImageFormat::Png]);
        let layer_policies = cfg
            .layers
            .iter()
            .map(|l| {
                (
                    l.name.clone(),
                    LayerPolicy {
                        get_map: l.permits_op(ServiceOp::WmsGetMap),
                        get_capabilities: l.permits_op(ServiceOp::WmsGetCapabilities),
                        get_feature_info: l.permits_op(ServiceOp::WmsGetFeatureInfo),
                        get_legend_graphic: l.permits_op(ServiceOp::WmsGetLegendGraphic),
                    },
                )
            })
            .collect();
        let layer_styles = cfg
            .layers
            .iter()
            .map(|l| (l.name.clone(), capabilities::derive_class_names(l)))
            .collect();
        let layer_kinds = cfg
            .layers
            .iter()
            .map(|l| {
                let kind = if l.raster.is_some() {
                    LayerKind::Raster
                } else {
                    LayerKind::Vector
                };
                (l.name.clone(), kind)
            })
            .collect();
        let default_format = wms
            .and_then(|w| w.default_format.as_deref())
            .and_then(ImageFormat::from_mime);
        let prefer_webp_when_accepted = wms.is_some_and(|w| w.prefer_webp_when_accepted);
        Self {
            allowlist_crs,
            formats,
            max_image_dimension: wms
                .and_then(|w| w.max_image_dimension)
                .unwrap_or(DEFAULT_MAX_IMAGE_DIMENSION),
            max_pixels: wms.and_then(|w| w.max_pixels).unwrap_or(DEFAULT_MAX_PIXELS),
            max_layers: DEFAULT_MAX_LAYERS,
            max_bbox_coord: DEFAULT_MAX_BBOX_COORD,
            scale_pixel_size_m: cfg.service.scale_pixel_size_m(),
            layer_policies,
            layer_styles,
            layer_kinds,
            default_format,
            prefer_webp_when_accepted,
        }
    }

    /// True when `layer` permits `op`. Unknown layers return `true`; the
    /// downstream layer-existence check produces the right error in that
    /// case, keeping this focused on gating semantics alone. Non-WMS ops
    /// passed here default-allow; per-protocol gating lives on each
    /// interface's own `Config::permits`.
    #[must_use]
    pub fn permits(&self, layer: &LayerId, op: ServiceOp) -> bool {
        let Some(p) = self.layer_policies.get(layer) else {
            return true;
        };
        match op {
            ServiceOp::WmsGetMap => p.get_map,
            ServiceOp::WmsGetCapabilities => p.get_capabilities,
            ServiceOp::WmsGetFeatureInfo => p.get_feature_info,
            ServiceOp::WmsGetLegendGraphic => p.get_legend_graphic,
            // not tracked in LayerPolicy (no request path uses them yet);
            // fall back to default-allow.
            _ => true,
        }
    }
}

/// WMS `EXCEPTIONS=` selection. Drives the error-response format when a
/// GetMap request fails after parsing succeeds. `Xml` is the spec default;
/// `Blank` suppresses XML and returns a transparent image of the requested
/// dimensions; `Inimage` draws the error message onto a transparent image
/// at the requested dimensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExceptionsFormat {
    /// `EXCEPTIONS=XML` (default). ServiceExceptionReport XML payload.
    #[default]
    Xml,
    /// `EXCEPTIONS=BLANK`. Empty image at the requested dimensions, 200 OK.
    Blank,
    /// `EXCEPTIONS=INIMAGE`. Error message rendered as text onto a
    /// transparent image at the requested dimensions, 200 OK.
    Inimage,
}

/// INFO_FORMAT= selection for GetFeatureInfo responses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfoFormat {
    /// `text/plain`. Newline-separated `layer | user_id | k=v ...` lines.
    TextPlain,
    /// `text/html`. Per-layer tables with one row per feature.
    TextHtml,
    /// `application/json`. `{ "features": [{ "layer", "id", "attrs" }] }`.
    ApplicationJson,
    /// `application/vnd.ogc.gml/3.1.1`. GML 3.1.1 FeatureCollection, one
    /// member per hit. Required for QGIS / desktop-GIS identify parity.
    Gml,
    /// `application/vnd.ogc.fg+json`. OGC JSON-FG FeatureCollection: a GeoJSON
    /// profile that adds `conformsTo` / `featureType` members.
    JsonFg,
}

impl InfoFormat {
    /// MIME string for the response `Content-Type` header.
    #[must_use]
    pub fn mime(self) -> &'static str {
        match self {
            Self::TextPlain => "text/plain; charset=utf-8",
            Self::TextHtml => "text/html; charset=utf-8",
            Self::ApplicationJson => "application/json",
            Self::Gml => "application/vnd.ogc.gml/3.1.1; charset=utf-8",
            Self::JsonFg => "application/vnd.ogc.fg+json",
        }
    }
}

/// Hard upper bound on `FEATURE_COUNT=` to prevent runaway responses on
/// dense pages.
pub const MAX_FEATURE_COUNT: u32 = 1000;

/// Top-level WMS request taxonomy.
#[derive(Debug)]
pub enum WmsRequest {
    /// `request=GetMap` with a fully-resolved request (render plan plus
    /// EXCEPTIONS= selection).
    GetMap(ResolvedGetMap),
    /// `request=GetFeatureInfo` with the fully-resolved hit-test inputs.
    GetFeatureInfo(ResolvedGetFeatureInfo),
    /// `request=GetLegendGraphic` with the fully-resolved legend plan.
    GetLegendGraphic(ResolvedGetLegend),
    /// `request=GetCapabilities` carrying the optional `UPDATESEQUENCE=`
    /// cache-validation token.
    GetCapabilities(GetCapabilitiesParams),
    /// `request=DescribeLayer` (OGC SLD profile) with the resolved layer
    /// list and selected SLD response shape.
    DescribeLayer(ResolvedDescribeLayer),
}

/// WMS protocol version negotiated for a single request. Drives the
/// version-dependent wire forks (parameter names, BBOX axis order,
/// Capabilities XML shape, ServiceExceptionReport root attribute).
///
/// 1.1.1 is the legacy form QGIS / ArcGIS / OpenLayers clients still default
/// to in many configurations; 1.3.0 is the current OGC spec. The protocol
/// difference is purely wire-format: the internal `RenderPlan` consumed by
/// the runtime is version-agnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WmsVersion {
    /// WMS 1.1.1. SRS parameter, BBOX always east/north on the wire,
    /// `<WMT_MS_Capabilities>` root, X/Y for GetFeatureInfo.
    V111,
    /// WMS 1.3.0. CRS parameter, BBOX axis order obeys the CRS declaration,
    /// `<WMS_Capabilities>` root, I/J for GetFeatureInfo.
    V130,
}

impl Default for WmsVersion {
    /// Defaults to 1.3.0 when the wire omits a version (per OGC convention:
    /// servers pick their highest supported version on bare GetCapabilities).
    fn default() -> Self {
        Self::V130
    }
}

impl WmsVersion {
    /// Wire-format version string (`"1.1.1"` / `"1.3.0"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V111 => "1.1.1",
            Self::V130 => "1.3.0",
        }
    }
}

/// Layer IDs the WMS interface considers queryable. Used by the dispatcher to
/// reject `QUERY_LAYERS=` entries that name non-queryable layers per
/// capabilities.
pub fn queryable_layer_ids(cfg: &Config) -> Vec<LayerId> {
    cfg.layers
        .iter()
        .filter(|l| l.wms.enable_get_feature_info)
        .map(|l| l.name.clone())
        .collect()
}

#[cfg(test)]
mod policy_tests;
