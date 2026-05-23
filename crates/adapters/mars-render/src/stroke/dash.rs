//! stroke-dash construction.
//!
//! odd-length arrays would silently render solid in tiny-skia; warn once so
//! style authors notice the typo. `dash_offset` is forwarded as the phase
//! into tiny-skia's `StrokeDash::new`; non-finite offsets fall back to 0.

use tiny_skia::StrokeDash;

pub(crate) fn build(dashes: &[f32], dash_offset: f32) -> Option<StrokeDash> {
    if dashes.is_empty() {
        return None;
    }
    let offset = if dash_offset.is_finite() { dash_offset } else { 0.0 };
    let built = StrokeDash::new(dashes.to_vec(), offset);
    if built.is_none() {
        tracing::warn!(dashes = ?dashes, "invalid stroke dash array: odd length, rendering solid");
    }
    built
}
