use mars_types::{Bbox, ImageFormat, LayerId};
use serde::{Deserialize, Serialize};

/// Post-compile tile-export job. Each entry renders one layer's pyramid over
/// a bbox + zoom range against a declared tile-matrix-set and streams the
/// tiles into a single-file sink (MBTiles / PMTiles). Purely additive: a
/// config without `tile_export` behaves exactly as before.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TileExport {
    /// Human-readable name; lands verbatim in the sink metadata.
    pub name: String,
    /// Layer to render. Must be declared in `layers`.
    pub layer: LayerId,
    /// Tile-matrix-set id from `tile_matrix_sets`. Supplies CRS, origin, tile
    /// size, and per-level scale denominators the pyramid walk needs.
    pub tile_matrix_set: String,
    /// Extent to cover, in the TMS CRS, as `[min_x, min_y, max_x, max_y]`.
    pub bbox: [f64; 4],
    /// Inclusive zoom range `[lo, hi]`; both levels must exist in the TMS.
    pub zoom: [u32; 2],
    /// Encoded tile format. Defaults to PNG.
    #[serde(default)]
    pub format: TileExportFormat,
    /// Sink backend the pyramid is written to.
    pub sink: TileExportSink,
    /// Output file path for the sink (clobbered if it exists).
    pub output: String,
}

/// Single-file tile-archive backend a [`TileExport`] writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TileExportSink {
    /// MBTiles 1.3 (SQLite). Rows are flipped to TMS at write time.
    Mbtiles,
    /// PMTiles v3 (single-file archive). XYZ orientation.
    Pmtiles,
}

/// Encoded tile format for an export. Mirrors the renderer's [`ImageFormat`]
/// but carries a snake_case wire form so configs read naturally; the domain
/// enum derives no `JsonSchema`, so a config-local type keeps the schema gate
/// happy without leaking a derive into `mars-types`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum TileExportFormat {
    /// RGBA PNG.
    #[default]
    Png,
    /// 8-bit palette PNG.
    Png8,
    /// JPEG.
    Jpeg,
    /// WebP.
    Webp,
}

impl From<TileExportFormat> for ImageFormat {
    fn from(f: TileExportFormat) -> Self {
        match f {
            TileExportFormat::Png => ImageFormat::Png,
            TileExportFormat::Png8 => ImageFormat::Png8,
            TileExportFormat::Jpeg => ImageFormat::Jpeg,
            TileExportFormat::Webp => ImageFormat::Webp,
        }
    }
}

impl TileExport {
    /// Resolve `bbox` to a [`Bbox`].
    #[must_use]
    pub fn bbox(&self) -> Bbox {
        Bbox::new(self.bbox[0], self.bbox[1], self.bbox[2], self.bbox[3])
    }

    /// Inclusive `(lo, hi)` zoom bounds.
    #[must_use]
    pub fn zoom_range(&self) -> (u32, u32) {
        (self.zoom[0], self.zoom[1])
    }

    /// Renderer [`ImageFormat`] for this export.
    #[must_use]
    pub fn image_format(&self) -> ImageFormat {
        self.format.into()
    }
}
