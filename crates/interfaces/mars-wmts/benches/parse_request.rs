//! WMTS request parsing cost. exercises both KVP `parse_request` and REST
//! `parse_rest_get_tile` over a representative TMS configuration. tile lookup
//! pays this once per request before the page-key derivation.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_config::{TileMatrixLevel, TileMatrixSet};
use mars_types::{CrsCode, ImageFormat};
use mars_wmts::{WmtsConfig, parse_request, parse_rest_get_tile};

fn cfg() -> WmtsConfig {
    let mut sets = BTreeMap::new();
    let levels = (0..18u32)
        .map(|z| TileMatrixLevel {
            id: z,
            scale_denominator: 559_082_264.028_72 / f64::from(1u32 << z),
            matrix_width: 1u32 << z,
            matrix_height: 1u32 << z,
        })
        .collect();
    sets.insert(
        "dk_25832".to_owned(),
        TileMatrixSet {
            crs: CrsCode::new("EPSG:25832"),
            top_left: [120_000.0, 6_500_000.0],
            tile_size: [256, 256],
            levels,
        },
    );
    WmtsConfig {
        tile_matrix_sets: sets,
        formats: vec![ImageFormat::Png, ImageFormat::Webp, ImageFormat::Jpeg],
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

const GET_CAPABILITIES: &str = "service=WMTS&version=1.0.0&request=GetCapabilities";
const GET_TILE_KVP: &str = "service=WMTS&version=1.0.0&request=GetTile&layer=layer_a&\
                             style=default&format=image/png&tilematrixset=dk_25832&\
                             tilematrix=10&tilecol=512&tilerow=512";
const GET_FEATURE_INFO: &str = "service=WMTS&version=1.0.0&request=GetFeatureInfo&\
                                 layer=layer_a&style=default&format=image/png&\
                                 tilematrixset=dk_25832&tilematrix=10&tilecol=512&\
                                 tilerow=512&i=128&j=128&infoformat=application/json";

fn bench_parse_request(c: &mut Criterion) {
    let cfg = cfg();
    let mut group = c.benchmark_group("wmts_parse_request");
    group.throughput(Throughput::Elements(1));
    for (name, q) in [
        ("get_capabilities", GET_CAPABILITIES),
        ("get_tile_kvp", GET_TILE_KVP),
        ("get_feature_info", GET_FEATURE_INFO),
    ] {
        group.bench_with_input(BenchmarkId::from_parameter(name), &q, |b, q| {
            b.iter(|| {
                let r = parse_request(black_box(q), black_box(&cfg));
                black_box(r)
            });
        });
    }
    group.finish();
}

fn bench_parse_rest_get_tile(c: &mut Criterion) {
    let cfg = cfg();
    c.bench_function("wmts_parse_rest_get_tile", |b| {
        b.iter(|| {
            let r = parse_rest_get_tile(
                black_box("layer_a"),
                black_box("default"),
                black_box("dk_25832"),
                black_box("10"),
                black_box("512"),
                black_box("512"),
                black_box("png"),
                black_box(&cfg),
            );
            black_box(r)
        });
    });
}

criterion_group!(benches, bench_parse_request, bench_parse_rest_get_tile);
criterion_main!(benches);
