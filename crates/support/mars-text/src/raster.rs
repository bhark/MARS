//! Glyph outline rasterisation onto coverage masks.

use std::sync::Arc;

use rustybuzz::ttf_parser;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::FontError;
use crate::cache::GlyphKey;
use crate::shape::ShapedRun;

/// rasterised glyph mask covering an entire shaped run.
///
/// `coverage` is a row-major u8 alpha buffer. `(origin_x, origin_y)` is the
/// pixel offset from the run's baseline anchor to the mask's `(0, 0)` cell;
/// most runs have negative `origin_y` (mask top is above baseline) and a
/// small positive `origin_x` from glyph side bearings.
#[derive(Debug, Clone)]
pub struct GlyphMask {
    /// mask width in pixels.
    pub width: u32,
    /// mask height in pixels.
    pub height: u32,
    /// x offset from baseline anchor to mask top-left.
    pub origin_x: i32,
    /// y offset from baseline anchor to mask top-left.
    pub origin_y: i32,
    /// row-major u8 coverage.
    pub coverage: Vec<u8>,
}

impl GlyphMask {
    /// zero-sized mask. used when nothing was rasterised (no glyphs, no bbox,
    /// or no outline data).
    fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            origin_x: 0,
            origin_y: 0,
            coverage: Vec::new(),
        }
    }
}

/// pad a pixel-space bbox by one pixel for AA tails and derive the integer
/// mask dimensions. returns `(width, height, mask_x0, mask_y0)`.
fn mask_dims(min_x: f32, min_y: f32, max_x: f32, max_y: f32) -> (u32, u32, i32, i32) {
    let pad = 1.0f32;
    let mask_x0 = (min_x - pad).floor() as i32;
    let mask_y0 = (min_y - pad).floor() as i32;
    let mask_x1 = (max_x + pad).ceil() as i32;
    let mask_y1 = (max_y + pad).ceil() as i32;
    let width = (mask_x1 - mask_x0).max(1) as u32;
    let height = (mask_y1 - mask_y0).max(1) as u32;
    (width, height, mask_x0, mask_y0)
}

/// opaque-white anti-aliased paint used for every glyph stamp; callers
/// composite the user-facing fill / halo colours on top of the mask.
fn white_aa_paint() -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    paint
}

/// stamp one glyph outline onto `pm` at `(origin_x, origin_y)` in mask-local
/// pixel space. returns `false` when the glyph has no outline or the path
/// could not be built; the pixmap is left untouched in that case.
fn stamp_glyph(
    pm: &mut Pixmap,
    paint: &Paint<'_>,
    face: &ttf_parser::Face<'_>,
    glyph_id: u16,
    pixels_per_unit: f32,
    origin_x: f32,
    origin_y: f32,
) -> bool {
    let mut builder = PathBuilderAdapter {
        inner: PathBuilder::new(),
        scale: pixels_per_unit,
        x: origin_x,
        y: origin_y,
    };
    if face
        .outline_glyph(ttf_parser::GlyphId(glyph_id), &mut builder)
        .is_none()
    {
        return false;
    }
    let Some(path) = builder.inner.finish() else {
        return false;
    };
    pm.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    true
}

/// extract the alpha channel from an RGBA pixmap as a row-major u8 buffer.
fn alpha_only(pm: &Pixmap) -> Vec<u8> {
    pm.data().chunks_exact(4).map(|p| p[3]).collect()
}

/// rasterise a shaped run into a single coverage mask. caller composites the
/// fill / halo colours and pastes into the target pixmap.
///
/// uses tiny-skia internally as a software outline rasteriser. the resulting
/// mask is tightly cropped around the union of glyph bounding boxes.
pub fn rasterise(run: &ShapedRun) -> Result<GlyphMask, FontError> {
    let face = ttf_parser::Face::parse(run.face.data.as_ref().as_ref(), run.face.index)
        .map_err(|e| FontError::FaceParse(format!("{e:?}")))?;

    // union of glyph bounding boxes in pixel space.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut have_box = false;
    for g in &run.glyphs {
        let Some(bbox) = face.glyph_bounding_box(ttf_parser::GlyphId(g.glyph_id)) else {
            continue;
        };
        let x0 = g.x + f32::from(bbox.x_min) * run.pixels_per_unit;
        let x1 = g.x + f32::from(bbox.x_max) * run.pixels_per_unit;
        // glyph y in font units grows up; pixel y grows down. invert here.
        let y0 = g.y - f32::from(bbox.y_max) * run.pixels_per_unit;
        let y1 = g.y - f32::from(bbox.y_min) * run.pixels_per_unit;
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
        have_box = true;
    }
    if !have_box {
        return Ok(GlyphMask::empty());
    }

    let (width, height, mask_x0, mask_y0) = mask_dims(min_x, min_y, max_x, max_y);
    let mut pm = Pixmap::new(width, height).ok_or_else(|| FontError::FaceParse(format!("pixmap {width}x{height}")))?;
    let paint = white_aa_paint();

    for g in &run.glyphs {
        stamp_glyph(
            &mut pm,
            &paint,
            &face,
            g.glyph_id,
            run.pixels_per_unit,
            g.x - mask_x0 as f32,
            g.y - mask_y0 as f32,
        );
    }

    Ok(GlyphMask {
        width,
        height,
        origin_x: mask_x0,
        origin_y: mask_y0,
        coverage: alpha_only(&pm),
    })
}

/// rasterise a single glyph from a shaped run. the returned mask is tightly
/// cropped to the glyph's bounding box, with `origin_x` / `origin_y` giving
/// the pixel offset from the glyph's own origin (not the run origin) to the
/// mask's top-left.
///
/// FOLLOW labels use this to stamp glyphs individually along a curve, each
/// rotated to its own local tangent.
///
/// the resulting mask is shared via the per-`Fonts` glyph cache keyed by
/// `(face_id, font_size_bits, glyph_id)`; repeated calls for the same
/// `(face, size, glyph)` return the same `Arc` without re-parsing the
/// face or rasterising the outline.
pub fn rasterise_glyph(run: &ShapedRun, glyph_idx: usize) -> Result<Arc<GlyphMask>, FontError> {
    let Some(g) = run.glyphs.get(glyph_idx).copied() else {
        return Ok(Arc::new(GlyphMask::empty()));
    };
    let key = GlyphKey::new(run.face.id, run.font_size_px, g.glyph_id);
    if let Some(hit) = run.face.glyph_cache.get(&key) {
        return Ok(hit);
    }
    let face = ttf_parser::Face::parse(run.face.data.as_ref().as_ref(), run.face.index)
        .map_err(|e| FontError::FaceParse(format!("{e:?}")))?;
    let mask = rasterise_glyph_uncached(&face, g.glyph_id, run.pixels_per_unit)?;
    Ok(run.face.glyph_cache.insert(key, Arc::new(mask)))
}

/// uncached single-glyph rasterisation. caller decides whether to memoise.
fn rasterise_glyph_uncached(
    face: &ttf_parser::Face<'_>,
    glyph_id: u16,
    pixels_per_unit: f32,
) -> Result<GlyphMask, FontError> {
    let Some(bbox) = face.glyph_bounding_box(ttf_parser::GlyphId(glyph_id)) else {
        return Ok(GlyphMask::empty());
    };

    // glyph-local pixel-space bbox.
    let x0 = f32::from(bbox.x_min) * pixels_per_unit;
    let x1 = f32::from(bbox.x_max) * pixels_per_unit;
    let y0 = -f32::from(bbox.y_max) * pixels_per_unit;
    let y1 = -f32::from(bbox.y_min) * pixels_per_unit;
    let (width, height, mask_x0, mask_y0) = mask_dims(x0, y0, x1, y1);

    let mut pm = Pixmap::new(width, height).ok_or_else(|| FontError::FaceParse(format!("pixmap {width}x{height}")))?;
    let paint = white_aa_paint();

    if !stamp_glyph(
        &mut pm,
        &paint,
        face,
        glyph_id,
        pixels_per_unit,
        -mask_x0 as f32,
        -mask_y0 as f32,
    ) {
        return Ok(GlyphMask::empty());
    }

    Ok(GlyphMask {
        width,
        height,
        origin_x: mask_x0,
        origin_y: mask_y0,
        coverage: alpha_only(&pm),
    })
}

struct PathBuilderAdapter {
    inner: PathBuilder,
    scale: f32,
    x: f32,
    y: f32,
}

impl ttf_parser::OutlineBuilder for PathBuilderAdapter {
    fn move_to(&mut self, x: f32, y: f32) {
        self.inner.move_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.inner.line_to(self.x + x * self.scale, self.y - y * self.scale);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.inner.quad_to(
            self.x + x1 * self.scale,
            self.y - y1 * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        );
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.inner.cubic_to(
            self.x + x1 * self.scale,
            self.y - y1 * self.scale,
            self.x + x2 * self.scale,
            self.y - y2 * self.scale,
            self.x + x * self.scale,
            self.y - y * self.scale,
        );
    }
    fn close(&mut self) {
        self.inner.close();
    }
}
