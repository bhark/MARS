//! CPU rasteriser. tiny-skia rasterisation, PNG, JPEG and WebP encoding.

#![forbid(unsafe_code)]

mod canvas;
mod composite;
mod decoded_image;
mod encode;
mod fill;

/// `#[doc(hidden)]` re-export of the demultiply helper for benches. not part
/// of the public api; usable only inside this crate's `benches/` targets.
#[doc(hidden)]
pub use encode::demultiply_into as __bench_demultiply_into;
mod label;
mod ops;
mod path;
mod path_offset;
mod pattern;
mod polyline;
mod pool;
mod prepare;
mod raster;
mod raster_symbol;
mod stroke;
mod surface;
mod symbol;

use std::sync::Arc;

use mars_observability::Metrics;
use mars_render_port::{
    Canvas, DrawOp, EmptyImageRegistry, EncodeError, Encoder, ImageFormat, ImageRegistry, Pixmap, RenderError,
    Renderer, Surface, TextMetrics, dispatch_ops,
};
use mars_style::ResolvedLabelStyle;
use mars_text::{FontError, Fonts};

use crate::surface::TinySkiaSurface;

/// CPU rasteriser. Stamps geometry via tiny-skia and shapes / rasterises
/// label runs via [`mars_text`]. The font registry is shared with the
/// runtime collision pass so both agree on glyph metrics. The image
/// registry resolves `FillPaint::Image { name }` and `DrawOp::Raster`
/// references when the manifest bundled an image pack. When `metrics` is
/// set, every `Surface` draw call emits to
/// `mars_render_paint_subsystem_seconds`; when unset (tests, benches) the
/// renderer skips the timer to keep call overhead zero.
#[derive(Debug)]
pub struct TinySkiaRenderer {
    fonts: Arc<Fonts>,
    images: Arc<dyn ImageRegistry>,
    metrics: Option<Metrics>,
}

impl TinySkiaRenderer {
    /// Construct with the supplied font registry. Image resolution falls
    /// through to [`EmptyImageRegistry`]; styles referencing an image will
    /// surface [`RenderError::ImageNotFound`]. No paint-subsystem metrics.
    #[must_use]
    pub fn new(fonts: Arc<Fonts>) -> Self {
        Self {
            fonts,
            images: Arc::new(EmptyImageRegistry),
            metrics: None,
        }
    }

    /// Construct with both registries. Production wiring uses this; tests
    /// and call sites with no image pack can keep using [`Self::new`].
    #[must_use]
    pub fn with_images(fonts: Arc<Fonts>, images: Arc<dyn ImageRegistry>) -> Self {
        Self {
            fonts,
            images,
            metrics: None,
        }
    }

    /// Production-wired constructor: font + image registries plus a metrics
    /// handle for per-`Surface`-method timing.
    #[must_use]
    pub fn with_metrics(fonts: Arc<Fonts>, images: Arc<dyn ImageRegistry>, metrics: Metrics) -> Self {
        Self {
            fonts,
            images,
            metrics: Some(metrics),
        }
    }
}

impl Renderer for TinySkiaRenderer {
    fn render(&self, canvas: Canvas, ops: &[DrawOp]) -> Result<Pixmap, RenderError> {
        if canvas.width == 0 || canvas.height == 0 {
            return Err(RenderError::Backend("canvas has zero dimension".into()));
        }

        let mut surface: Box<dyn Surface> = Box::new(TinySkiaSurface::new(
            canvas.width,
            canvas.height,
            self.fonts.clone(),
            self.images.clone(),
            self.metrics.clone(),
        )?);

        if let Some(bg) = canvas.background {
            surface.fill_background(bg);
        }

        dispatch_ops(surface.as_mut(), ops)?;

        Ok(surface.finish())
    }

    fn composite(&self, canvas: Canvas, layers: &[&Pixmap]) -> Result<Pixmap, RenderError> {
        composite::composite_layers(canvas, layers)
    }

    fn measure_text(&self, text: &str, style: &ResolvedLabelStyle) -> Result<TextMetrics, RenderError> {
        let block = mars_text::measure_block(text, style, &self.fonts).map_err(font_err_to_render)?;
        Ok(TextMetrics {
            advance_x: block.block_width,
            ascent: block.ascent,
            descent: block.descent,
        })
    }
}

fn font_err_to_render(e: FontError) -> RenderError {
    RenderError::Backend(format!("font: {e}"))
}

/// PNG encoder tuning. `Fast` keeps the upstream `png` crate's fdeflate
/// fast path paired with `Filter::Adaptive` - sub-ms encode for typical
/// tile sizes, larger payload. `Balanced` and `Compact` switch to
/// `Filter::NoFilter` (which the `Adaptive` heuristic cannot select but
/// is the best filter for vector-rendered map content with long
/// constant-colour runs) and crank deflate, trading encode CPU for
/// smaller bodies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compression {
    /// FdeflateUltraFast + Adaptive filter. Lowest encode latency.
    #[default]
    Fast,
    /// Deflate level 6 + `Filter::NoFilter`. Noticeably smaller payloads;
    /// encode CPU rises with image size and edge density.
    Balanced,
    /// Deflate level 9 + `Filter::NoFilter`. Smallest payloads, highest
    /// encode CPU.
    Compact,
}

impl Compression {
    pub(crate) fn apply<W: std::io::Write>(self, enc: &mut png::Encoder<'_, W>) {
        use png::{Compression as PngCompression, DeflateCompression, Filter};
        match self {
            Self::Fast => enc.set_compression(PngCompression::Fast),
            Self::Balanced => {
                enc.set_deflate_compression(DeflateCompression::Level(6));
                enc.set_filter(Filter::NoFilter);
            }
            Self::Compact => {
                enc.set_deflate_compression(DeflateCompression::Level(9));
                enc.set_filter(Filter::NoFilter);
            }
        }
    }
}

/// PNG, JPEG and WebP encoder. Lives next to the rasteriser so the in-process
/// pipeline does not pay an extra copy crossing crate boundaries.
///
/// JPEG quality and PNG compression preset are captured at construction so
/// they don't have to leak into the [`Encoder::encode`] trait signature.
/// WebP is lossless and carries no tuning knob.
#[derive(Debug, Clone, Copy)]
pub struct TinySkiaEncoder {
    jpeg_quality: u8,
    compression: Compression,
}

impl TinySkiaEncoder {
    /// Construct with configured jpeg quality (1-100) and PNG compression preset.
    #[must_use]
    pub fn new(jpeg_quality: u8, compression: Compression) -> Self {
        Self {
            jpeg_quality,
            compression,
        }
    }
}

impl Default for TinySkiaEncoder {
    fn default() -> Self {
        Self {
            jpeg_quality: 85,
            compression: Compression::default(),
        }
    }
}

impl Encoder for TinySkiaEncoder {
    fn encode(&self, pixmap: &Pixmap, format: ImageFormat) -> Result<Vec<u8>, EncodeError> {
        match format {
            ImageFormat::Png => encode::encode_png(pixmap, self.compression),
            ImageFormat::Png8 => encode::encode_png8(pixmap),
            ImageFormat::Jpeg => encode::encode_jpeg(pixmap, self.jpeg_quality),
            ImageFormat::Webp => encode::encode_webp(pixmap),
        }
    }
}

#[cfg(test)]
mod tests;
