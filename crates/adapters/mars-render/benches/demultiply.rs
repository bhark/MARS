//! microbench for the premultiplied -> straight rgba conversion shared by the
//! png and webp encoders. encode is ~14% of render at typical tile sizes and
//! the demultiply path is the hottest non-tiny_skia symbol after pixmap
//! alloc; isolating it here gives us a cheap signal for any future tuning
//! (SIMD or scalar) without lighting up the full draw+encode pipeline.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_render::__bench_demultiply_into as demultiply_into;

const SIZE: u32 = 1024;

/// build a 1024x1024 premultiplied RGBA tile with a configurable alpha mix.
/// `opaque_pct` is the fraction of pixels with alpha=255 (the fast path);
/// the remaining pixels are random alpha in `1..255` (the LUT path).
/// matches the empirical bench-case shape where most pixels are opaque map
/// fill and a smaller slice carries label / line antialiasing.
fn make_tile(opaque_pct: u8) -> Vec<u8> {
    let n = (SIZE as usize) * (SIZE as usize);
    let mut buf = Vec::with_capacity(n * 4);
    // poor-man's prng so the bench is deterministic without an rng dep
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    for i in 0..n {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let pick = ((seed >> 32) & 0xFF) as u8;
        let a = if pick < opaque_pct { 255 } else { 1 + (pick % 254) };
        let factor = a as u32;
        let r = ((((i as u32) * 31) & 0xFF) * factor / 255) as u8;
        let g = ((((i as u32) * 47) & 0xFF) * factor / 255) as u8;
        let b = ((((i as u32) * 73) & 0xFF) * factor / 255) as u8;
        buf.extend_from_slice(&[r, g, b, a]);
    }
    buf
}

fn bench_demultiply(c: &mut Criterion) {
    let mut group = c.benchmark_group("demultiply_into");
    group.throughput(Throughput::Bytes((SIZE as u64) * (SIZE as u64) * 4));
    for &opaque_pct in &[255u8, 200, 128, 0] {
        let label = match opaque_pct {
            255 => "all-opaque",
            200 => "mostly-opaque",
            128 => "mixed",
            0 => "all-translucent",
            _ => "other",
        };
        let tile = make_tile(opaque_pct);
        let mut out = Vec::with_capacity(tile.len());
        group.bench_with_input(BenchmarkId::from_parameter(label), &tile, |b, tile| {
            b.iter(|| {
                out.clear();
                demultiply_into(black_box(tile.as_slice()), &mut out);
                black_box(out.len());
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_demultiply);
criterion_main!(benches);
