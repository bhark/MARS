//! in-workspace golden harness for MARS-only renderer behaviour.
//!
//! the parity suite (`tests/parity/`) anchors mars output against an
//! external reference renderer's goldens; by design it cannot gate
//! mars-only divergences (hatch fill, halo composition, dash colour
//! cycling, parallel offsets, along-line marker stamping, scale-
//! attenuated sizing). these fixtures are frozen self-goldens that
//! pin the rendered byte pattern for each of those features so a
//! regression like the Kyst line-thickness bug fails at PR time.
//!
//! all fixtures render via the public `TinySkiaRenderer` + `TinySkiaEncoder`
//! pair and diff against checked-in PNG goldens under `tests/goldens/`.
//! `MARS_DIFF_RADIUS` is honoured (see `mars_test_support::diff_pngs`).
//!
//! regenerating: `MARS_BLESS_GOLDENS=1 cargo test -p mars-render --test goldens`.
//! on a re-bless the actual bytes are written to the golden path and the
//! test passes by construction; review the diff in git before committing.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;

use mars_render::{TinySkiaEncoder, TinySkiaRenderer};
use mars_render_port::{Canvas, DrawOp, Encoder, ImageFormat, Path as PortPath, Renderer, Subpath};
use mars_style::{
    Colour, FillPaint, FillSpec, Halo, LabelStyle, LineCap, MarkerShape, MarkerSymbol, ScaledSize, Style,
};
use mars_test_support::{DiffReport, diff_pngs};

// per-channel delta beyond which a pixel is counted as differing. small
// values are necessary because tiny-skia's AA edges are subject to minor
// non-determinism in fp rounding across builds; the neighborhood pass
// (radius default 1) forgives sub-pixel jitter on thin features.
const TOLERANCE: u8 = 4;

// fraction of pixels allowed to differ beyond `TOLERANCE` after the
// neighborhood pass. 0.5% is a tight budget on the small fixtures here
// (32x32 .. 128x48) - any meaningful regression exceeds it immediately.
const MAX_DIFF_RATIO: f32 = 0.005;

fn render(canvas: Canvas, ops: &[DrawOp]) -> Vec<u8> {
    let renderer = TinySkiaRenderer::new(Arc::new(mars_text::Fonts::with_default()));
    let pm = renderer.render(canvas, ops).unwrap();
    TinySkiaEncoder::default().encode(&pm, ImageFormat::Png).unwrap()
}

fn goldens_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens")
}

fn output_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/render-goldens-output")
}

fn bless_enabled() -> bool {
    std::env::var_os("MARS_BLESS_GOLDENS").is_some()
}

/// renders the fixture, compares against `tests/goldens/<name>.png`, and
/// on mismatch drops `actual.png` + `golden.png` under
/// `target/render-goldens-output/<name>/` so the divergence is inspectable.
/// when `MARS_BLESS_GOLDENS=1` is set, writes the actual bytes to the
/// golden path and returns without comparison.
fn check_golden(name: &str, actual: &[u8]) {
    let golden_path = goldens_dir().join(format!("{name}.png"));
    if bless_enabled() {
        std::fs::create_dir_all(goldens_dir()).unwrap();
        std::fs::write(&golden_path, actual).unwrap();
        eprintln!("blessed golden: {}", golden_path.display());
        return;
    }
    let golden = match std::fs::read(&golden_path) {
        Ok(b) => b,
        Err(e) => panic!(
            "golden missing for `{name}` at {}: {e}; \
             re-run with MARS_BLESS_GOLDENS=1 to create it",
            golden_path.display()
        ),
    };
    let report = diff_pngs(actual, &golden, TOLERANCE).expect("diff");
    if report.diff_ratio() > MAX_DIFF_RATIO {
        save_artifacts(name, actual, &golden);
        panic!(
            "golden mismatch for `{name}`: {report}; \
             actual/golden bytes in {}",
            output_dir().join(name).display()
        );
    }
}

fn save_artifacts(name: &str, actual: &[u8], golden: &[u8]) {
    let dir = output_dir().join(name);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join("actual.png"), actual);
    let _ = std::fs::write(dir.join("golden.png"), golden);
}

fn solid(r: u8, g: u8, b: u8) -> Colour {
    Colour { r, g, b, a: 255 }
}

fn white() -> Colour {
    solid(255, 255, 255)
}

fn rect_path(x0: f32, y0: f32, x1: f32, y1: f32) -> PortPath {
    PortPath {
        subpaths: vec![Subpath {
            points: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)],
            closed: true,
        }],
    }
}

fn line_path(points: Vec<(f32, f32)>) -> PortPath {
    PortPath {
        subpaths: vec![Subpath { points, closed: false }],
    }
}

// === fixtures ============================================================

/// procedural hatch fill: diagonal blue lines over a rectangular fill.
/// pins `FillPaint::Hatch` geometry (spacing, angle, line width) so a
/// regression in the hatch rasteriser surfaces immediately.
#[test]
fn golden_hatch_fill() {
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: Some(white()),
    };
    let style = Style {
        fill: Some(FillSpec::Literal(FillPaint::Hatch {
            spacing: 6.0,
            angle_deg: 45.0,
            line_width: 1.5,
            colour: solid(40, 90, 200),
        })),
        ..Default::default()
    };
    let ops = vec![DrawOp::Path {
        path: rect_path(8.0, 8.0, 56.0, 56.0),
        style: Arc::new(style.resolve(0)),
    }];
    check_golden("hatch_fill", &render(canvas, &ops));
}

/// label with a contrasting halo over a coloured background. pins halo
/// stamping order (halo first, fill second) and halo width semantics.
#[test]
fn golden_label_halo() {
    let canvas = Canvas {
        width: 96,
        height: 32,
        background: Some(solid(30, 30, 30)),
    };
    let label = LabelStyle {
        font_family: "DejaVu Sans".into(),
        font_size: ScaledSize::from_px(16.0),
        fill: solid(255, 220, 0),
        halo: Some(Halo {
            colour: solid(0, 0, 0),
            width: 1.5,
        }),
        priority: 0,
        min_distance: 0.0,
        position: mars_style::AnchorPosition::default(),
        offset_px: (0.0, 0.0),
        angle: None,
        partials: false,
        force: false,
        wrap_width: None,
        align: mars_style::TextAlign::default(),
        line_spacing: 1.0,
    };
    let ops = vec![DrawOp::Label {
        anchor: (8.0, 22.0),
        text: "MARS".into(),
        style: Arc::new(label.resolve(0)),
        angle_rad: 0.0,
    }];
    check_golden("label_halo", &render(canvas, &ops));
}

/// two-colour dashed stroke (railway pattern): a [10, 6] cycle with
/// red+blue rotated through the phases. pins
/// `stroke_dash_colors` phase-shift semantics.
#[test]
fn golden_stroke_dashed_two_colour() {
    let canvas = Canvas {
        width: 128,
        height: 32,
        background: Some(white()),
    };
    let style = Style {
        stroke: Some(solid(200, 30, 30)),
        stroke_width: Some(ScaledSize::from_px(4.0)),
        stroke_dasharray: Some(vec![10.0, 6.0]),
        stroke_dash_colors: Some(vec![solid(200, 30, 30), solid(30, 60, 200)]),
        stroke_linecap: Some(LineCap::Butt),
        ..Default::default()
    };
    let ops = vec![DrawOp::Path {
        path: line_path(vec![(4.0, 16.0), (124.0, 16.0)]),
        style: Arc::new(style.resolve(0)),
    }];
    check_golden("stroke_dashed_two_colour", &render(canvas, &ops));
}

/// parallel offset stroke: two passes over the same polyline, one
/// centred, one offset by +6 px. pins the right-of-travel sign and
/// the parallel-offset geometry that drives road bevels and railway
/// centrelines.
#[test]
fn golden_stroke_parallel_offset() {
    let canvas = Canvas {
        width: 128,
        height: 32,
        background: Some(white()),
    };
    let centre = Style {
        stroke: Some(solid(200, 30, 30)),
        stroke_width: Some(ScaledSize::from_px(3.0)),
        stroke_linecap: Some(LineCap::Butt),
        ..Default::default()
    };
    let parallel = Style {
        stroke: Some(solid(30, 100, 200)),
        stroke_width: Some(ScaledSize::from_px(2.0)),
        stroke_offset_px: Some(6.0),
        stroke_linecap: Some(LineCap::Butt),
        ..Default::default()
    };
    let line = line_path(vec![(4.0, 12.0), (124.0, 12.0)]);
    let ops = vec![
        DrawOp::Path {
            path: line.clone(),
            style: Arc::new(centre.resolve(0)),
        },
        DrawOp::Path {
            path: line,
            style: Arc::new(parallel.resolve(0)),
        },
    ];
    check_golden("stroke_parallel_offset", &render(canvas, &ops));
}

/// along-line marker stamping: a horizontal polyline with a circle
/// marker stamped every 20 px, first stamp at arc-length 10. pins
/// `stroke_gap` interval + initial offset behaviour.
#[test]
fn golden_stroke_gap_marker() {
    let canvas = Canvas {
        width: 128,
        height: 48,
        background: Some(white()),
    };
    let style = Style {
        stroke: Some(solid(180, 180, 180)),
        stroke_width: Some(ScaledSize::from_px(1.5)),
        marker: Some(MarkerSymbol {
            shape: MarkerShape::Circle,
            size: ScaledSize::from_px(6.0),
            angle: None,
        }),
        stroke_gap: Some(mars_style::StrokeGap {
            interval_px: 20.0,
            initial_px: 10.0,
            angle_mode: mars_style::MarkerAngleMode::default(),
        }),
        ..Default::default()
    };
    // give the circles a contrasting fill so a regression in marker
    // size/position is visually obvious.
    let style = Style {
        fill: Some(FillSpec::Literal(FillPaint::Solid(solid(220, 50, 50)))),
        ..style
    };
    let ops = vec![DrawOp::Path {
        path: line_path(vec![(4.0, 24.0), (124.0, 24.0)]),
        style: Arc::new(style.resolve(0)),
    }];
    check_golden("stroke_gap_marker", &render(canvas, &ops));
}

/// scale-attenuated stroke width: authored as
/// `ScaledSize { base_px: 6.0, ref_denom: Some(1000), min: 2, max: 8 }`
/// and resolved at `denom=2000`, yielding 3.0 px. pins the
/// `Style::resolve` arithmetic the renderer relies on across compiler
/// and runtime.
#[test]
fn golden_scale_attenuated_stroke() {
    let canvas = Canvas {
        width: 64,
        height: 64,
        background: Some(white()),
    };
    let stroke_width = ScaledSize {
        base_px: 6.0,
        min_px: Some(2.0),
        max_px: Some(8.0),
        ref_denom: Some(1000),
        attribute: None,
    };
    // sanity: the resolve result is what the renderer will see; pin it.
    assert!((stroke_width.resolve(2000) - 3.0).abs() < 1e-4);
    let style = Style {
        stroke: Some(solid(20, 130, 60)),
        stroke_width: Some(stroke_width),
        stroke_linecap: Some(LineCap::Butt),
        ..Default::default()
    };
    let ops = vec![DrawOp::Path {
        path: line_path(vec![(8.0, 12.0), (56.0, 12.0), (56.0, 52.0), (8.0, 52.0)]),
        style: Arc::new(style.resolve(2000)),
    }];
    check_golden("scale_attenuated_stroke", &render(canvas, &ops));
}

// sanity guard: keep the diff helper reachable from this file even if
// future fixtures take exotic shapes; also doubles as a smoke test that
// `mars-test-support` is correctly wired as a dev-dep.
#[test]
fn diff_helper_reachable() {
    let canvas = Canvas {
        width: 8,
        height: 8,
        background: Some(white()),
    };
    let bytes = render(canvas, &[]);
    let report: DiffReport = diff_pngs(&bytes, &bytes, 0).unwrap();
    assert_eq!(report.differing_pixels, 0);
}
