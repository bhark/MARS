//! `GetMap` query-parameter shape used by utoipa to document the
//! `/collections/{id}/map[/styles/{id}/map]` endpoints in the OpenAPI doc.
//! Wire form only; no runtime decoding goes through this struct.

use serde::Deserialize;
use utoipa::ToSchema;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub struct GetMapQuery {
    /// 4-tuple bounding box. Axis order obeys `bbox-crs` (or `crs` when
    /// `bbox-crs` is omitted): geographic CRSes use `lat,lon`; projected
    /// CRSes and CRS84 use `east,north`.
    pub bbox: String,
    /// CRS the `bbox` coordinates are in. Defaults to `crs` when omitted.
    /// Reprojection across CRSes is deferred; for now `bbox-crs` must equal
    /// `crs` when both are set.
    pub bbox_crs: Option<String>,
    /// Output CRS. Defaults to OGC CRS84 (`-180..180, -90..90`).
    pub crs: Option<String>,
    /// Output image width in pixels.
    pub width: u32,
    /// Output image height in pixels.
    pub height: u32,
    /// Output format. Either an extension (`png`, `jpeg`, `webp`) or a wire
    /// MIME (`image/png`). When omitted the server picks its configured
    /// default.
    pub f: Option<String>,
    /// When `true`, omit the canvas background and render only the layer.
    /// Default `false` (opaque white background).
    pub transparent: Option<bool>,
    /// Background colour as `0xRRGGBB`. Wins over `transparent` when both
    /// are set.
    pub bgcolor: Option<String>,
}
