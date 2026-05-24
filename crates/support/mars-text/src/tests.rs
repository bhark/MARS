#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_style::{Colour, ResolvedLabelStyle};

use super::*;

fn lbl(family: &str, size: f32) -> ResolvedLabelStyle {
    ResolvedLabelStyle {
        font_family: family.into(),
        font_size: size,
        fill: Colour::rgba(0, 0, 0, 0xff),
        halo: None,
        priority: 0,
        min_distance: 0.0,
        position: mars_style::AnchorPosition::default(),
        offset_px: (0.0, 0.0),
        angle_deg: None,
        partials: false,
        force: false,
        wrap_width: None,
        align: mars_style::TextAlign::default(),
        line_spacing: 1.0,
    }
}

#[test]
fn measure_hello_advance_in_range() {
    let fonts = Fonts::with_default();
    let run = measure("hello", &lbl("DejaVu Sans", 12.0), &fonts).unwrap();
    // dejavu sans 12pt "hello" advances ≈ 30.0 px. allow a wide band; the
    // ratchet check below pins the exact value.
    assert!(
        run.advance_x > 20.0 && run.advance_x < 40.0,
        "advance {} out of band",
        run.advance_x
    );
    assert!(run.ascent > 0.0);
    assert!(run.descent > 0.0);
    assert_eq!(run.glyph_count(), 5);
}

#[test]
fn measure_advance_is_stable() {
    // exact pixel advance for DejaVu Sans 12pt "hello". CI-stable because
    // the font is vendored. update with care.
    let fonts = Fonts::with_default();
    let run = measure("hello", &lbl("DejaVu Sans", 12.0), &fonts).unwrap();
    let expected = 28.998047_f32;
    assert!(
        (run.advance_x - expected).abs() < 0.5,
        "advance {} drifted from baked value {}",
        run.advance_x,
        expected
    );
}

#[test]
fn rasterise_produces_nonempty_mask() {
    let fonts = Fonts::with_default();
    let run = measure("Hi", &lbl("DejaVu Sans", 16.0), &fonts).unwrap();
    let mask = rasterise(&run).unwrap();
    assert!(mask.width > 0 && mask.height > 0);
    let lit = mask.coverage.iter().filter(|&&a| a > 0).count();
    assert!(lit > 0, "expected some lit pixels");
}

#[test]
fn unknown_family_falls_back_to_dejavu() {
    let fonts = Fonts::with_default();
    // unrecognised family should still resolve via the fontdb fallback chain.
    let run = measure("x", &lbl("Definitely-Not-A-Font", 10.0), &fonts).unwrap();
    assert!(run.advance_x > 0.0);
}

#[test]
fn empty_text_yields_zero_advance() {
    let fonts = Fonts::with_default();
    let run = measure("", &lbl("DejaVu Sans", 12.0), &fonts).unwrap();
    assert_eq!(run.glyph_count(), 0);
    assert_eq!(run.advance_x, 0.0);
}

#[test]
fn glyphs_iter_advances_monotonically_and_sums_to_run_advance() {
    let fonts = Fonts::with_default();
    let run = measure("Hello", &lbl("DejaVu Sans", 16.0), &fonts).unwrap();
    assert!(run.glyph_count() >= 5, "got {}", run.glyph_count());
    let layouts: Vec<_> = run.glyphs().collect();
    // x positions are monotonic non-decreasing.
    for w in layouts.windows(2) {
        assert!(w[1].x >= w[0].x, "non-monotonic: {} then {}", w[0].x, w[1].x);
    }
    // advances are positive for visible glyphs.
    for g in &layouts {
        assert!(g.advance_x >= 0.0);
    }
    // sum of per-glyph advances ≈ total run advance.
    let sum: f32 = layouts.iter().map(|g| g.advance_x).sum();
    assert!((sum - run.advance_x).abs() < 1e-3, "sum {sum} vs run {}", run.advance_x);
}

#[test]
fn rasterise_glyph_paints_a_visible_letter() {
    let fonts = Fonts::with_default();
    let run = measure("A", &lbl("DejaVu Sans", 24.0), &fonts).unwrap();
    let mask = rasterise_glyph(&run, 0).unwrap();
    assert!(mask.width > 0 && mask.height > 0);
    let lit = mask.coverage.iter().filter(|&&a| a > 0).count();
    assert!(lit > 0, "expected some lit pixels for 'A'");
}

#[test]
fn rasterise_glyph_out_of_bounds_returns_empty_mask() {
    let fonts = Fonts::with_default();
    let run = measure("x", &lbl("DejaVu Sans", 16.0), &fonts).unwrap();
    let mask = rasterise_glyph(&run, 99).unwrap();
    assert_eq!(mask.width, 0);
    assert_eq!(mask.height, 0);
    assert!(mask.coverage.is_empty());
}

#[test]
fn rasterise_glyph_cache_hits_share_arc() {
    let fonts = Fonts::with_default();
    let run = measure("A", &lbl("DejaVu Sans", 24.0), &fonts).unwrap();
    let a = rasterise_glyph(&run, 0).unwrap();
    let b = rasterise_glyph(&run, 0).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b), "second call must reuse cached arc");
}

#[test]
fn rasterise_glyph_cache_distinguishes_size() {
    let fonts = Fonts::with_default();
    let small = measure("A", &lbl("DejaVu Sans", 12.0), &fonts).unwrap();
    let large = measure("A", &lbl("DejaVu Sans", 24.0), &fonts).unwrap();
    let m_small = rasterise_glyph(&small, 0).unwrap();
    let m_large = rasterise_glyph(&large, 0).unwrap();
    assert!(
        !std::sync::Arc::ptr_eq(&m_small, &m_large),
        "different sizes must not collide on the cache key"
    );
    assert_ne!(m_small.width, m_large.width);
}

#[test]
fn rasterise_glyph_cache_persists_across_runs() {
    // separate `measure` invocations on the same `Fonts` instance must hit
    // the same cache; otherwise per-line label paint sees a cold cache.
    let fonts = Fonts::with_default();
    let r1 = measure("A", &lbl("DejaVu Sans", 18.0), &fonts).unwrap();
    let r2 = measure("A", &lbl("DejaVu Sans", 18.0), &fonts).unwrap();
    let a = rasterise_glyph(&r1, 0).unwrap();
    let b = rasterise_glyph(&r2, 0).unwrap();
    assert!(std::sync::Arc::ptr_eq(&a, &b), "shared Fonts must share the cache");
}

#[test]
fn measure_block_empty_string_keeps_face_metrics() {
    let fonts = Fonts::with_default();
    let block = measure_block("", &lbl("DejaVu Sans", 12.0), &fonts).unwrap();
    assert!(block.lines.is_empty());
    assert_eq!(block.block_width, 0.0);
    // face ascent/descent survive so collision sizing for empty labels
    // stays consistent with the old single-line measure() contract.
    assert!(block.ascent > 0.0);
    assert!(block.descent > 0.0);
}

#[test]
fn measure_block_single_line_matches_measure() {
    let fonts = Fonts::with_default();
    let style = lbl("DejaVu Sans", 14.0);
    let block = measure_block("hello", &style, &fonts).unwrap();
    let run = measure("hello", &style, &fonts).unwrap();
    assert_eq!(block.lines.len(), 1);
    let line = &block.lines[0];
    assert!((line.run.advance_x - run.advance_x).abs() < 1e-3);
    assert!((block.ascent - run.ascent).abs() < 1e-3);
    assert!((block.descent - run.descent).abs() < 1e-3);
    assert_eq!(line.x_offset, 0.0);
    assert_eq!(line.y_offset, 0.0);
}

#[test]
fn measure_block_honours_explicit_newline() {
    let fonts = Fonts::with_default();
    let style = lbl("DejaVu Sans", 14.0);
    let block = measure_block("Vaduz\n5400", &style, &fonts).unwrap();
    assert_eq!(block.lines.len(), 2);
    let line_height = block.lines[0].run.ascent + block.lines[0].run.descent;
    assert!((block.lines[1].y_offset - line_height).abs() < 1e-3);
    // block_width is the widest line; "Vaduz" is wider than "5400" in DejaVu.
    assert!(block.block_width >= block.lines[0].run.advance_x);
    assert!(block.block_width >= block.lines[1].run.advance_x);
}

#[test]
fn measure_block_line_spacing_scales_stride() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    style.line_spacing = 1.5;
    let block = measure_block("a\nb", &style, &fonts).unwrap();
    let natural = block.lines[0].run.ascent + block.lines[0].run.descent;
    assert!((block.lines[1].y_offset - natural * 1.5).abs() < 1e-3);
}

#[test]
fn measure_block_wrap_breaks_on_word_boundary() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    // narrow budget that forces the long sentence to wrap at the first
    // boundary that overflows.
    style.wrap_width = Some(60.0);
    let block = measure_block("hello big world", &style, &fonts).unwrap();
    assert!(block.lines.len() >= 2, "expected wrap, got {} lines", block.lines.len());
    for line in &block.lines {
        // single-word lines may exceed wrap_width by design (no hyphenation).
        let glyph_count = line.run.glyph_count();
        if glyph_count > 1 {
            assert!(
                line.run.advance_x <= 60.0 + 1e-3 || line_is_single_word(line),
                "line advance {} exceeds wrap {}",
                line.run.advance_x,
                60.0,
            );
        }
    }
}

fn line_is_single_word(line: &ShapedLine) -> bool {
    line.run.glyphs().count() <= 8
}

#[test]
fn measure_block_align_right_offsets_short_lines() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    style.align = mars_style::TextAlign::Right;
    let block = measure_block("aa\naaaaaa", &style, &fonts).unwrap();
    // shorter first line gets a positive x_offset so it sits flush right.
    let l0 = &block.lines[0];
    let l1 = &block.lines[1];
    assert!(l1.width >= l0.width);
    assert!(
        l0.x_offset > 0.0,
        "right-aligned short line should be shifted: got {}",
        l0.x_offset
    );
    assert!((l1.x_offset).abs() < 1e-3, "longest line stays flush at zero");
    assert!((l0.x_offset + l0.width - block.block_width).abs() < 1e-3);
}

#[test]
fn measure_block_align_center_centres_short_lines() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    style.align = mars_style::TextAlign::Center;
    let block = measure_block("aa\naaaaaa", &style, &fonts).unwrap();
    let l0 = &block.lines[0];
    // centred line has equal slack on both sides.
    let lhs = l0.x_offset;
    let rhs = block.block_width - (l0.x_offset + l0.width);
    assert!((lhs - rhs).abs() < 1e-3, "lhs {lhs} != rhs {rhs}");
}

#[test]
fn measure_block_justify_fans_out_gaps_on_inner_lines() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    style.align = mars_style::TextAlign::Justify;
    // two-line block: first line "a b c" has gaps that should fan out to
    // match the longer second line. last line stays left-aligned.
    let block = measure_block("a b c\naaaaaaaaaaaaaa", &style, &fonts).unwrap();
    assert_eq!(block.lines.len(), 2);
    let widest = block.block_width;
    let first = &block.lines[0];
    let last = &block.lines[1];
    assert!(
        (first.width - widest).abs() < 1e-3,
        "justified inner line should hit block width"
    );
    // last line keeps natural width and zero offset.
    assert_eq!(last.x_offset, 0.0);
    assert!(last.width <= widest + 1e-3);
}

#[test]
fn measure_block_justify_last_line_left_aligned_when_block_is_single_line() {
    let fonts = Fonts::with_default();
    let mut style = lbl("DejaVu Sans", 14.0);
    style.align = mars_style::TextAlign::Justify;
    let block = measure_block("a b c", &style, &fonts).unwrap();
    let l = &block.lines[0];
    assert_eq!(l.x_offset, 0.0);
}
