//! Style resolution cost. `Style::resolve(denom)` runs once per feature per
//! pass on the render path, so resolution overhead multiplies through every
//! tile and getmap. also covers colour parsing because mapfile/SLD imports
//! call `Colour::from_str` per declared paint.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;
use std::str::FromStr;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_style::{Colour, FillPaint, FillSpec, LineCap, LineJoin, ScaledSize, Style};

const DENOMS: &[u64] = &[2_000, 25_000, 250_000];

fn full_style() -> Style {
    Style {
        fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgba(200, 60, 40, 255)))),
        stroke: Some(Colour::rgba(40, 80, 200, 255)),
        stroke_width: Some(ScaledSize::from(2.5_f32)),
        stroke_dasharray: Some(vec![4.0, 2.0, 1.0, 2.0]),
        stroke_dashoffset_px: Some(0.5),
        stroke_dash_colors: Some(vec![Colour::rgb(10, 10, 10), Colour::rgb(20, 20, 20)]),
        stroke_linecap: Some(LineCap::Round),
        stroke_linejoin: Some(LineJoin::Round),
        opacity: Some(0.8),
        ..Default::default()
    }
}

fn simple_style() -> Style {
    Style {
        fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgb(128, 128, 128)))),
        ..Default::default()
    }
}

fn bench_resolve(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_resolve");
    group.throughput(Throughput::Elements(1));
    let simple = simple_style();
    let full = full_style();
    for d in DENOMS {
        group.bench_with_input(BenchmarkId::new("simple", d), d, |b, d| {
            b.iter(|| black_box(simple.resolve(black_box(*d))));
        });
        group.bench_with_input(BenchmarkId::new("full", d), d, |b, d| {
            b.iter(|| black_box(full.resolve(black_box(*d))));
        });
    }
    group.finish();
}

fn bench_colour_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("colour_from_str");
    group.throughput(Throughput::Elements(1));
    for (name, src) in [
        ("hex_rgb", "#aabbcc"),
        ("hex_rgba", "#aabbcc80"),
        ("css_named", "steelblue"),
        ("rgb_func", "rgb(170, 187, 204)"),
        ("rgba_func", "rgba(170, 187, 204, 0.5)"),
    ] {
        group.bench_with_input(BenchmarkId::from_parameter(name), &src, |b, src| {
            b.iter(|| Colour::from_str(black_box(src)).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, bench_resolve, bench_colour_parse);
criterion_main!(benches);
