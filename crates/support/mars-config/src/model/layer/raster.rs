use mars_style::RasterSymbol;
use mars_types::{CrsCode, SourceCollectionId};
use serde::{Deserialize, Serialize};

/// Raster layer body. Carries the tile source binding plus per-layer
/// compositing knobs. The `locator` is opaque at this layer; the adapter
/// chosen by the bin interprets it (URL template, COG key, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RasterLayerSpec {
    /// Tile source binding.
    pub source: RasterSourceBinding,
    /// Per-layer opacity multiplier in `[0.0, 1.0]`. Defaults to `1.0`.
    #[serde(default = "default_raster_opacity")]
    pub opacity: f32,
    /// Optional symbology for typed (non-`u8`) scalar tiles: a colour ramp
    /// the runtime samples to fold raw samples into RGBA. When absent the
    /// runtime falls back to a min/max linear stretch to grayscale.
    #[serde(default)]
    pub symbol: Option<RasterSymbol>,
}

/// Tile source binding for a raster layer. Maps the layer's collection id
/// onto a backend-side locator interpreted by whichever `RasterSource`
/// adapter the bin registers for that collection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RasterSourceBinding {
    /// Logical collection identifier the bin maps to a `RasterSource` impl.
    pub collection: SourceCollectionId,
    /// Adapter that interprets [`Self::locator`]. Defaults to
    /// [`RasterBackend::Xyz`] for back-compatibility with single-adapter
    /// configs written before COG support landed.
    #[serde(default)]
    pub backend: RasterBackend,
    /// Opaque backend locator. Format depends on `backend`:
    /// XYZ takes a slippy-map URL template (`{z}/{x}/{y}`); COG and PMTiles
    /// take an object-store URI (`s3://`, `gs://`, `file://`, `https://`);
    /// MBTiles takes a `file://` URI to a local `.mbtiles` archive.
    pub locator: String,
    /// Native CRS of the source tiles.
    pub source_crs: CrsCode,
    /// Tile edge length in pixels. Defaults to 256 (slippy-map convention).
    #[serde(default = "default_raster_tile_size")]
    pub tile_size: u32,
    /// Inclusive maximum zoom level the source publishes.
    pub max_level: u32,
}

/// Raster backend discriminator. Each variant maps to one adapter crate
/// in `crates/adapters/`. The wire form is a lowercase string so YAML
/// reads naturally (`backend: cog`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum RasterBackend {
    /// HTTP slippy-map XYZ tile template (`mars-source-xyz`). Default for
    /// back-compatibility.
    #[default]
    Xyz,
    /// Cloud Optimized GeoTIFF (`mars-source-cog`). Range-reads tiles from
    /// any `object_store` backend (S3 / GCS / Azure / file / HTTPS).
    Cog,
    /// MBTiles 1.3 single-file SQLite archive (`mars-source-mbtiles`). Reads
    /// pre-encoded tile blobs from a local `.mbtiles` file via `file://`.
    Mbtiles,
    /// PMTiles v3 single-file archive (`mars-source-pmtiles`). Range-reads
    /// tile bodies from any `object_store` backend (S3 / GCS / Azure / file /
    /// HTTPS) — no full-file pull.
    Pmtiles,
}

fn default_raster_opacity() -> f32 {
    1.0
}

fn default_raster_tile_size() -> u32 {
    256
}
