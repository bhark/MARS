//! multi-line text block layout. honours explicit `\n` breaks and an
//! optional pixel `wrap_width` budget (greedy word-wrap on ASCII
//! whitespace). per-line horizontal positioning is driven by the style's
//! `TextAlign`; the vertical stride between baselines is
//! `(ascent + descent) * line_spacing`.
//!
//! every line is shaped via [`crate::measure`] exactly once. block-level
//! metrics agree with [`crate::TextMetrics`]: `advance_x` is the widest
//! line, `ascent` is the first line's ascent above the block origin, and
//! `descent` covers every subsequent line down to the last baseline + its
//! descent. that contract keeps the runtime collision pass and the
//! renderer in agreement on the block bbox.

use mars_style::{ResolvedLabelStyle, TextAlign};

use crate::FontError;
use crate::registry::Fonts;
use crate::shape::{ShapedRun, measure};

/// shaped layout of a single line inside a multi-line block.
#[derive(Debug, Clone)]
pub struct ShapedLine {
    /// shaped glyph run for this line.
    pub run: ShapedRun,
    /// horizontal offset within the block, in pixels. left edge of the
    /// line, post-alignment.
    pub x_offset: f32,
    /// baseline offset relative to the first line's baseline, in pixels.
    /// zero for the first line; positive (downward) for subsequent lines.
    pub y_offset: f32,
    /// post-justification advance of the run in pixels.
    pub width: f32,
}

/// shaped multi-line block. `lines` is in top-to-bottom render order. the
/// block bbox around the anchor is
/// `[anchor.x + x_offset_min, anchor.y - ascent, anchor.x + x_offset_max + block_width, anchor.y + descent]`,
/// independent of horizontal alignment.
#[derive(Debug, Clone)]
pub struct ShapedBlock {
    /// shaped lines in top-to-bottom render order.
    pub lines: Vec<ShapedLine>,
    /// widest line in the block, in pixels.
    pub block_width: f32,
    /// first line's ascent in pixels (block top above the anchor baseline).
    pub ascent: f32,
    /// span below the first baseline down to the last line's descent.
    pub descent: f32,
}

/// shape `text` into a multi-line block. honours `\n` (hard breaks),
/// `style.wrap_width` (greedy word-wrap), `style.align`, and
/// `style.line_spacing`.
///
/// returns an empty block (`lines.is_empty()`, all metrics zero) for an
/// empty string so callers can short-circuit without rasterising.
pub fn measure_block(text: &str, style: &ResolvedLabelStyle, fonts: &Fonts) -> Result<ShapedBlock, FontError> {
    let line_texts = collect_lines(text, style, fonts)?;
    if line_texts.is_empty() {
        // shape an empty run so the caller still gets face-level vertical
        // metrics; matches the prior `measure("")` contract used by the
        // runtime collision pass to size a placeholder bbox.
        let empty = measure("", style, fonts)?;
        return Ok(ShapedBlock {
            lines: Vec::new(),
            block_width: 0.0,
            ascent: empty.ascent,
            descent: empty.descent,
        });
    }

    // shape each visual line once. `ShapedRun::advance_x` is the natural
    // width before any justification fan-out.
    let mut runs: Vec<ShapedRun> = line_texts
        .iter()
        .map(|t| measure(t, style, fonts))
        .collect::<Result<_, _>>()?;
    let natural_widths: Vec<f32> = runs.iter().map(|r| r.advance_x).collect();
    let block_width = natural_widths.iter().copied().fold(0.0f32, f32::max);

    // vertical stride uses the first line's metrics; mixed-script faces
    // could in principle vary per line but the renderer registry only
    // ever resolves one face per family per style.
    let first_ascent = runs[0].ascent;
    let first_descent = runs[0].descent;
    let natural_line_height = first_ascent + first_descent;
    let line_height = natural_line_height * style.line_spacing;

    let n = runs.len();
    let mut lines = Vec::with_capacity(n);
    for (i, (run, text_line)) in runs.drain(..).zip(line_texts.iter()).enumerate() {
        let mut run = run;
        let natural_width = natural_widths[i];
        let is_last = i + 1 == n;
        let (x_offset, slack) = line_alignment(natural_width, block_width, style.align, is_last);
        if matches!(style.align, TextAlign::Justify) && slack > 0.0 {
            let clusters = ascii_space_clusters(text_line);
            if !clusters.is_empty() {
                let extra_per_gap = slack / clusters.len() as f32;
                run.justify(&clusters, extra_per_gap);
            }
        }
        let width = run.advance_x;
        let y_offset = i as f32 * line_height;
        lines.push(ShapedLine {
            run,
            x_offset,
            y_offset,
            width,
        });
    }

    let descent = (n as f32 - 1.0).max(0.0) * line_height + first_descent;
    Ok(ShapedBlock {
        lines,
        block_width,
        ascent: first_ascent,
        descent,
    })
}

// split `text` on '\n' and apply optional word-wrap to each segment. lines
// stay in render order; empty lines (eg. `"a\n\nb"`) are preserved so
// vertical stride is honoured.
fn collect_lines(text: &str, style: &ResolvedLabelStyle, fonts: &Fonts) -> Result<Vec<String>, FontError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let hard: Vec<&str> = text.split('\n').collect();
    let Some(wrap_width) = style.wrap_width else {
        return Ok(hard.into_iter().map(str::to_owned).collect());
    };
    if !wrap_width.is_finite() || wrap_width <= 0.0 {
        return Ok(hard.into_iter().map(str::to_owned).collect());
    }
    let mut out = Vec::with_capacity(hard.len());
    for segment in hard {
        wrap_segment(segment, wrap_width, style, fonts, &mut out)?;
    }
    Ok(out)
}

// greedy word-wrap: walk whitespace-delimited tokens, append while the
// candidate line still fits, otherwise flush and start a new line. a
// single word wider than `wrap_width` is kept on its own line; we never
// hyphenate mid-word.
fn wrap_segment(
    segment: &str,
    wrap_width: f32,
    style: &ResolvedLabelStyle,
    fonts: &Fonts,
    out: &mut Vec<String>,
) -> Result<(), FontError> {
    if segment.is_empty() {
        out.push(String::new());
        return Ok(());
    }
    let words: Vec<&str> = segment.split_ascii_whitespace().collect();
    if words.is_empty() {
        out.push(String::new());
        return Ok(());
    }
    let mut current = String::new();
    for word in words {
        if current.is_empty() {
            current.push_str(word);
            continue;
        }
        let mut candidate = String::with_capacity(current.len() + 1 + word.len());
        candidate.push_str(&current);
        candidate.push(' ');
        candidate.push_str(word);
        let run = measure(&candidate, style, fonts)?;
        if run.advance_x <= wrap_width {
            current = candidate;
        } else {
            out.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    Ok(())
}

// resolve horizontal placement for one line. returns `(x_offset, slack)`:
// - `x_offset` is the left edge of the line within the block.
// - `slack` is the pre-distribution justify budget (non-zero only when
//   align is `Justify` and this is not the last line).
fn line_alignment(width: f32, block_width: f32, align: TextAlign, is_last: bool) -> (f32, f32) {
    let slack = (block_width - width).max(0.0);
    match align {
        TextAlign::Left => (0.0, 0.0),
        TextAlign::Right => (slack, 0.0),
        TextAlign::Center => (slack * 0.5, 0.0),
        // matches css `text-align: justify`: last line of a block is
        // left-aligned. inner lines fan out their inter-word gaps.
        TextAlign::Justify if is_last => (0.0, 0.0),
        TextAlign::Justify => (0.0, slack),
    }
}

// byte indices of every ASCII space character in `text`. shaped runs
// carry these as cluster ids, so the renderer can locate inter-word gaps
// in the post-shape glyph stream. `\t` etc. are not collapsed because
// `wrap_segment` already passes pre-normalised single-space text.
fn ascii_space_clusters(text: &str) -> Vec<u32> {
    text.bytes()
        .enumerate()
        .filter_map(|(i, b)| (b == b' ').then_some(i as u32))
        .collect()
}
