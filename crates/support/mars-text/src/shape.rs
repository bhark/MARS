//! Single-line text shaping via rustybuzz.

use std::sync::Arc;

use fontdb::ID;
use mars_style::ResolvedLabelStyle;

use crate::FontError;
use crate::cache::GlyphCache;
use crate::registry::{FaceBytes, Fonts};

/// shaped, single-line glyph run in pixel space relative to a baseline anchor.
#[derive(Debug, Clone)]
pub struct ShapedRun {
    pub(crate) glyphs: Vec<ShapedGlyph>,
    /// total horizontal advance of the run, pixels.
    pub advance_x: f32,
    /// font ascent (positive, pixels above baseline).
    pub ascent: f32,
    /// font descent (positive, pixels below baseline).
    pub descent: f32,
    pub(crate) face: Arc<FaceHandle>,
    pub(crate) pixels_per_unit: f32,
    /// resolved font size in pixels (style.font_size). retained verbatim so
    /// the glyph-cache key is stable without a second face parse.
    pub(crate) font_size_px: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ShapedGlyph {
    pub(crate) glyph_id: u16,
    /// pixel offset from run origin to glyph origin.
    pub(crate) x: f32,
    pub(crate) y: f32,
    /// horizontal advance of this glyph, pixels.
    pub(crate) advance_x: f32,
    /// source-string byte index this glyph belongs to (preserved from
    /// rustybuzz's harfbuzz-style cluster). lets multi-line justification
    /// find inter-word gaps in the post-shaping glyph stream.
    pub(crate) cluster: u32,
}

/// per-glyph layout exposed to callers walking a [`ShapedRun`] (e.g. a
/// FOLLOW renderer that places each glyph along a curve). values are in
/// the same pixel-space coordinate system as the run's metrics.
#[derive(Debug, Clone, Copy)]
pub struct GlyphLayout {
    /// glyph id within the resolved font face.
    pub glyph_id: u16,
    /// pixel offset from the run origin to this glyph's origin.
    pub x: f32,
    /// pixel offset from the run origin to this glyph's origin.
    pub y: f32,
    /// horizontal advance of this glyph, pixels.
    pub advance_x: f32,
}

pub(crate) struct FaceHandle {
    /// shared ttf bytes so the face outlives the database query without
    /// re-copying the buffer on every measure() call.
    pub(crate) data: FaceBytes,
    pub(crate) index: u32,
    /// fontdb identity of this face. used as a stable component of the
    /// glyph-cache key without hashing the byte slice.
    pub(crate) id: ID,
    /// shared glyph rasterisation cache from the originating `Fonts`.
    pub(crate) glyph_cache: Arc<GlyphCache>,
}

impl std::fmt::Debug for FaceHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FaceHandle")
            .field("len", &self.data.as_ref().as_ref().len())
            .field("index", &self.index)
            .field("id", &self.id)
            .finish()
    }
}

/// shape a single line of text. returns a [`ShapedRun`] in pixel space.
///
/// rustybuzz is invoked once with default features. any returned cluster /
/// glyph offsets are converted from font units to pixels using
/// `style.font_size / units_per_em`.
pub fn measure(text: &str, style: &ResolvedLabelStyle, fonts: &Fonts) -> Result<ShapedRun, FontError> {
    let id = fonts.select(&style.font_family)?;
    let (data, index) = fonts.face_bytes(id)?;
    let glyph_cache = fonts.glyph_cache();

    let face_for_shape = rustybuzz::Face::from_slice(data.as_ref().as_ref(), index)
        .ok_or_else(|| FontError::FaceParse(style.font_family.clone()))?;
    let upem = face_for_shape.units_per_em() as f32;
    let pixels_per_unit = style.font_size / upem;
    let ascent = f32::from(face_for_shape.ascender()) * pixels_per_unit;
    let descent = -f32::from(face_for_shape.descender()) * pixels_per_unit;

    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let glyph_buffer = rustybuzz::shape(&face_for_shape, &[], buffer);

    let infos = glyph_buffer.glyph_infos();
    let positions = glyph_buffer.glyph_positions();
    let mut cursor_x = 0.0f32;
    let mut cursor_y = 0.0f32;
    let mut glyphs = Vec::with_capacity(infos.len());
    for (info, pos) in infos.iter().zip(positions.iter()) {
        let glyph_x = cursor_x + pos.x_offset as f32 * pixels_per_unit;
        let glyph_y = cursor_y + pos.y_offset as f32 * pixels_per_unit;
        let advance_x = pos.x_advance as f32 * pixels_per_unit;
        glyphs.push(ShapedGlyph {
            glyph_id: info.glyph_id as u16,
            x: glyph_x,
            y: glyph_y,
            advance_x,
            cluster: info.cluster,
        });
        cursor_x += advance_x;
        cursor_y += pos.y_advance as f32 * pixels_per_unit;
    }

    Ok(ShapedRun {
        glyphs,
        advance_x: cursor_x,
        ascent,
        descent,
        face: Arc::new(FaceHandle {
            data,
            index,
            id,
            glyph_cache,
        }),
        pixels_per_unit,
        font_size_px: style.font_size,
    })
}

impl ShapedRun {
    /// Borrow the per-glyph layout produced by shaping. one entry per
    /// post-shaping glyph (clusters may differ in count from the source
    /// `&str` for ligatures / complex scripts).
    pub fn glyphs(&self) -> impl Iterator<Item = GlyphLayout> + '_ {
        self.glyphs.iter().map(|g| GlyphLayout {
            glyph_id: g.glyph_id,
            x: g.x,
            y: g.y,
            advance_x: g.advance_x,
        })
    }

    /// number of shaped glyphs.
    #[must_use]
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// distribute `extra_per_gap` pixels across each inter-word gap in
    /// this run. used by [`crate::measure_block`] when laying out a
    /// justified line. `space_clusters` is the byte indices of ASCII
    /// space characters in the run's source text; every glyph whose
    /// cluster lies at or after the i-th space shifts right by
    /// `extra_per_gap * (i + 1)`. the run's `advance_x` grows by the
    /// total distributed slack so block-level metrics stay coherent.
    pub(crate) fn justify(&mut self, space_clusters: &[u32], extra_per_gap: f32) {
        if extra_per_gap == 0.0 || space_clusters.is_empty() {
            return;
        }
        for g in &mut self.glyphs {
            let shift = space_clusters
                .iter()
                .position(|&c| g.cluster < c)
                .unwrap_or(space_clusters.len()) as f32
                * extra_per_gap;
            g.x += shift;
        }
        self.advance_x += extra_per_gap * space_clusters.len() as f32;
    }
}
