//! Font discovery and face byte loading.

use std::path::Path;
use std::sync::Arc;

use fontdb::{Database, Family, ID, Query, Source, Stretch, Style as FontStyle, Weight};

use crate::FontError;
use crate::cache::GlyphCache;

/// vendored fallback font; ensures CI golden stability across hosts where
/// system fontconfig may or may not surface DejaVu Sans.
const BUNDLED_DEJAVU: &[u8] = include_bytes!("../test_fonts/DejaVuSans.ttf");

/// shared font bytes; matches fontdb's `Source::Binary` Arc shape so we can
/// hold the same allocation without copying.
pub(crate) type FaceBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// in-memory font registry. cheap to clone behind `Arc`.
///
/// owns a bounded LRU glyph cache shared across all rasterisations driven
/// through this registry; cache lifetime is tied to the `Fonts` instance.
#[derive(Debug)]
pub struct Fonts {
    db: Database,
    glyph_cache: Arc<GlyphCache>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self {
            db: Database::new(),
            glyph_cache: Arc::new(GlyphCache::default()),
        }
    }
}

impl Fonts {
    /// load fonts from `paths` (recursively walked by fontdb). when
    /// `bundle_default` is set, the vendored DejaVu Sans is registered last so
    /// it acts as a fallback without overriding deliberate user installs.
    pub fn load<P: AsRef<Path>>(paths: &[P], bundle_default: bool) -> Result<Self, FontError> {
        let mut db = Database::new();
        for p in paths {
            let path = p.as_ref();
            // fontdb::load_fonts_dir silently swallows i/o errors; surface the
            // most common operator mistake (path missing or unreadable) before
            // labels go quietly blank.
            match std::fs::metadata(path) {
                Ok(_) => db.load_fonts_dir(path),
                Err(e) => tracing::warn!(
                    path = %path.display(),
                    error = %e,
                    "font path skipped",
                ),
            }
        }
        if bundle_default {
            db.load_font_data(BUNDLED_DEJAVU.to_vec());
        }
        Ok(Self {
            db,
            glyph_cache: Arc::new(GlyphCache::default()),
        })
    }

    /// construct with only the vendored DejaVu Sans loaded. handy for tests.
    #[must_use]
    pub fn with_default() -> Self {
        let mut db = Database::new();
        db.load_font_data(BUNDLED_DEJAVU.to_vec());
        Self {
            db,
            glyph_cache: Arc::new(GlyphCache::default()),
        }
    }

    /// shared per-registry glyph rasterisation cache.
    pub(crate) fn glyph_cache(&self) -> Arc<GlyphCache> {
        self.glyph_cache.clone()
    }

    /// resolve `family` to a face id. checks the family verbatim and falls
    /// back to the first DejaVu-Sans face when nothing matches.
    pub(crate) fn select(&self, family: &str) -> Result<ID, FontError> {
        let q = Query {
            families: &[Family::Name(family), Family::Name("DejaVu Sans"), Family::SansSerif],
            weight: Weight::NORMAL,
            stretch: Stretch::Normal,
            style: FontStyle::Normal,
        };
        self.db
            .query(&q)
            .ok_or_else(|| FontError::FamilyNotFound(family.to_owned()))
    }

    /// resolve `id` to an Arc-backed byte source. for `Source::Binary` this
    /// is the Arc fontdb already holds - no copy. for file-backed sources
    /// (loaded via `load_fonts_dir`) read once and wrapped.
    pub(crate) fn face_bytes(&self, id: ID) -> Result<(FaceBytes, u32), FontError> {
        let (src, index) = self
            .db
            .face_source(id)
            .ok_or_else(|| FontError::FaceLoad(format!("face id {id:?}")))?;
        let arc: FaceBytes = match src {
            Source::Binary(a) => a,
            Source::File(path) => {
                let data = std::fs::read(&path)?;
                Arc::new(data)
            }
        };
        Ok((arc, index))
    }
}
