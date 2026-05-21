//! tiny-skia implementation of the [`mars_render_port::Surface`] trait.
//!
//! `TinySkiaSurface` owns a mutable `tiny_skia::Pixmap` plus the renderer's
//! font and image registries; each method delegates to the existing internal
//! helpers (`fill`, `stroke`, `label`, `pattern`, `raster`) so the
//! tiny-skia-specific code stays in one place while every backend-agnostic
//! caller can talk to the port-level surface.

use std::sync::Arc;
use std::time::Instant;

use mars_observability::{Metrics, paint_subsystem};
use mars_render_port::{DecodedImage, Path as PortPath, PixelRect, Pixmap, RenderError, Surface};
use mars_style::{ResolvedLabelStyle, ResolvedStyle};
use mars_text::Fonts;
use tiny_skia::Pixmap as SkPixmap;

use crate::canvas::fill_background;
use crate::ops;
use crate::pool;

/// Concrete `Surface` impl backed by a tiny-skia `Pixmap`. Constructed once
/// per render call; consumed via `finish` which yields the port-level
/// `Pixmap`.
pub(crate) struct TinySkiaSurface {
    pm: SkPixmap,
    fonts: Arc<Fonts>,
    images: Arc<dyn mars_render_port::ImageRegistry>,
    /// Optional per-draw-call timer; `None` for tests + the bench harness's
    /// renderer path (matches the prior zero-overhead default). Production
    /// passes `Some` and the Surface emits one observation per call to
    /// `mars_render_paint_subsystem_seconds`.
    metrics: Option<Metrics>,
    /// When true, `finish` copies the rendered bytes out of the pixmap and
    /// returns the empty `SkPixmap` shell to a per-thread pool keyed on
    /// `(width, height)`. When false, the buffer moves out via `pm.take()`
    /// (zero-copy) and the pixmap is dropped.
    pool_pixmaps: bool,
}

impl TinySkiaSurface {
    /// Allocate a fresh tiny-skia pixmap of the requested size. Returns an
    /// error if the allocation fails (impossible in practice for sensible
    /// sizes but tiny-skia exposes it so we propagate). When `pool_pixmaps`
    /// is set, first tries to recycle a same-size shell from the per-thread
    /// pool and zero its buffer before returning.
    pub(crate) fn new(
        width: u32,
        height: u32,
        fonts: Arc<Fonts>,
        images: Arc<dyn mars_render_port::ImageRegistry>,
        metrics: Option<Metrics>,
        pool_pixmaps: bool,
    ) -> Result<Self, RenderError> {
        let pm = if pool_pixmaps {
            match pool::acquire(width, height) {
                Some(mut pm) => {
                    // recycled buffer is dirty from the prior render. zero
                    // it so a panic between here and `finish` cannot leak
                    // pixels into the next render that pops the same shell.
                    pm.data_mut().fill(0);
                    pm
                }
                None => SkPixmap::new(width, height)
                    .ok_or_else(|| RenderError::Backend(format!("pixmap alloc {width}x{height}")))?,
            }
        } else {
            SkPixmap::new(width, height)
                .ok_or_else(|| RenderError::Backend(format!("pixmap alloc {width}x{height}")))?
        };
        Ok(Self {
            pm,
            fonts,
            images,
            metrics,
            pool_pixmaps,
        })
    }

    /// observe `subsystem` if metrics are wired; cheap no-op otherwise.
    #[inline]
    fn observe(&self, subsystem: &'static str, started: Instant) {
        if let Some(m) = &self.metrics {
            m.observe_paint_subsystem(subsystem, started.elapsed());
        }
    }
}

impl Surface for TinySkiaSurface {
    fn fill_background(&mut self, colour: mars_style::Colour) {
        fill_background(&mut self.pm, colour);
    }

    fn draw_path(&mut self, path: &PortPath, style: &ResolvedStyle) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = ops::path::draw(&mut self.pm, path, style, &self.fonts);
        self.observe(paint_subsystem::FILL_STROKE, started);
        result
    }

    fn draw_label(
        &mut self,
        anchor: (f32, f32),
        text: &str,
        style: &ResolvedLabelStyle,
        angle_rad: f32,
    ) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = ops::label::draw(&mut self.pm, anchor, text, style, angle_rad, &self.fonts);
        self.observe(paint_subsystem::LABEL, started);
        result
    }

    fn draw_follow_label(
        &mut self,
        polyline_px: &[(f32, f32)],
        start_arc_px: f32,
        text: &str,
        style: &ResolvedLabelStyle,
    ) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = ops::label::draw_follow(&mut self.pm, polyline_px, start_arc_px, text, style, &self.fonts);
        self.observe(paint_subsystem::FOLLOW_LABEL, started);
        result
    }

    fn draw_symbol(&mut self, anchor: (f32, f32), rotation_rad: f32, style: &ResolvedStyle) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = crate::symbol::dispatch(&mut self.pm, anchor, rotation_rad, style, &self.fonts);
        self.observe(paint_subsystem::SYMBOL, started);
        result
    }

    fn draw_pattern(&mut self, path: &PortPath, style: &ResolvedStyle) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = ops::pattern::draw(&mut self.pm, path, style, self.images.as_ref());
        self.observe(paint_subsystem::PATTERN, started);
        result
    }

    fn draw_raster(
        &mut self,
        tile: &DecodedImage,
        dst: PixelRect,
        opacity: f32,
        blend_mode: Option<mars_style::BlendMode>,
    ) -> Result<(), RenderError> {
        let started = Instant::now();
        let result = crate::raster::draw(&mut self.pm, tile, dst, opacity, blend_mode);
        self.observe(paint_subsystem::RASTER, started);
        result
    }

    fn finish(self: Box<Self>) -> Pixmap {
        let width = self.pm.width();
        let height = self.pm.height();
        if self.pool_pixmaps {
            // copy bytes out so the empty shell can be recycled. the
            // port-level `Pixmap` still owns a `Vec<u8>`; lifting that
            // contract to recycle the buffer too is a port redesign.
            let premultiplied_rgba = self.pm.data().to_vec();
            pool::release(self.pm);
            Pixmap {
                width,
                height,
                premultiplied_rgba,
            }
        } else {
            Pixmap {
                width,
                height,
                premultiplied_rgba: self.pm.take(),
            }
        }
    }
}
