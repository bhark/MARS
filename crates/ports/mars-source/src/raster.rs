//! Raster read port: tile-pyramid binding and one-tile read trait.
//!
//! Sits beside [`crate::Source`] so each adapter advertises the kind of
//! data it produces without one trait pretending to cover both.

use async_trait::async_trait;
use bytes::Bytes;
use mars_types::CrsCode;

use crate::{SourceCollectionId, SourceError};

/// Raster-side binding: identifies a pyramidal tile source and its native
/// addressing. Concrete adapters extend the locator semantics (XYZ URL
/// template, COG byte ranges, WMTS endpoint) - the port keeps the field
/// set minimal so the dispatch can remain backend-agnostic.
#[derive(Debug, Clone, PartialEq)]
pub struct RasterBinding {
    /// Logical collection name.
    pub collection: SourceCollectionId,
    /// Opaque backend-side locator (e.g. URL template, object-store prefix,
    /// COG key). Format is defined by the adapter.
    pub locator: String,
    /// Native source CRS of the underlying pyramid.
    pub source_crs: CrsCode,
    /// Native tile edge in pixels (typically 256 or 512). Adapters that
    /// produce variable-size tiles report their advertised default here.
    pub tile_size: u32,
    /// Maximum zoom level published by the source (inclusive).
    pub max_level: u32,
}

/// One raster tile pulled from a raster source. Either a pre-encoded image
/// (PNG / JPEG / WebP) ready for the runtime's image decoder, or a typed
/// scalar array the runtime must fold into RGBA via a colour ramp.
///
/// XYZ/WMTS-style sources deliver `Encoded`; COG and similar typed-pixel
/// sources deliver `Scalar` whenever the underlying samples cannot be
/// losslessly carried in an 8-bit-per-channel image (u16 elevation, f32
/// DEM, etc.). The split keeps the typed numbers out of a PNG roundtrip
/// so the runtime can apply a `RasterSymbol` colour ramp against the
/// source values, not a quantised 8-bit proxy.
#[derive(Debug, Clone)]
pub enum RasterTile {
    /// Pre-encoded image payload as the source delivered it.
    Encoded {
        /// Encoded tile bytes.
        bytes: Bytes,
        /// IANA media type of the encoded payload, e.g. `"image/png"`.
        content_type: &'static str,
    },
    /// Decoded, typed scalar samples. The runtime applies a `RasterSymbol`
    /// (or a sensible default) to materialise an RGBA tile.
    Scalar {
        /// Tile width in pixels.
        width: u32,
        /// Tile height in pixels.
        height: u32,
        /// Band count (chunky / interleaved layout: `samples.len() == width
        /// * height * bands`).
        bands: u32,
        /// Typed sample buffer.
        samples: TileSamples,
        /// Optional nodata sentinel: pixels whose first band equals this
        /// value are treated as transparent by the runtime.
        nodata: Option<f64>,
    },
}

/// Typed scalar sample buffer carried by [`RasterTile::Scalar`]. One arm
/// per sample-type the upstream readers actually emit; surface-area is
/// deliberately small so the runtime's fold-to-RGBA stays exhaustive.
///
/// Chunky / interleaved layout: bands are interleaved per pixel
/// (`[r0,g0,b0, r1,g1,b1, ...]`), matching the layout every COG writer
/// produces by default.
#[derive(Debug, Clone)]
pub enum TileSamples {
    /// 8-bit unsigned.
    U8(Vec<u8>),
    /// 16-bit unsigned.
    U16(Vec<u16>),
    /// 16-bit signed.
    I16(Vec<i16>),
    /// 32-bit unsigned.
    U32(Vec<u32>),
    /// 32-bit signed.
    I32(Vec<i32>),
    /// 32-bit IEEE-754 float.
    F32(Vec<f32>),
    /// 64-bit IEEE-754 float.
    F64(Vec<f64>),
}

impl TileSamples {
    /// Number of samples in the buffer (pixels * bands).
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::U8(v) => v.len(),
            Self::U16(v) => v.len(),
            Self::I16(v) => v.len(),
            Self::U32(v) => v.len(),
            Self::I32(v) => v.len(),
            Self::F32(v) => v.len(),
            Self::F64(v) => v.len(),
        }
    }

    /// True if the buffer carries no samples.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Convenience: short label of the underlying sample type. Useful for
    /// diagnostics ("unsupported sample type {kind}").
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::U8(_) => "u8",
            Self::U16(_) => "u16",
            Self::I16(_) => "i16",
            Self::U32(_) => "u32",
            Self::I32(_) => "i32",
            Self::F32(_) => "f32",
            Self::F64(_) => "f64",
        }
    }
}

/// Read-side port for raster pyramids. Sits beside [`crate::Source`] so each
/// adapter advertises the kind of data it produces without one trait
/// pretending to cover both.
#[async_trait]
pub trait RasterSource: Send + Sync + 'static {
    /// Read one tile from the bound pyramid. Coordinates are
    /// `(zoom, x, y)` in the source's native tiling scheme; the caller is
    /// responsible for mapping the request CRS / TMS to the source pyramid.
    async fn read_tile(&self, binding: &RasterBinding, z: u32, x: u32, y: u32) -> Result<RasterTile, SourceError>;
}
