//! WMS request parsing cost. exercises `parse_request` over representative
//! KVP shapes: GetCapabilities, GetMap (1.1.1 and 1.3.0), GetFeatureInfo.
//! every protocol hit pays this once before any render work begins.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_types::{CrsCode, ImageFormat};
use mars_wms::{WmsConfig, parse_request};

fn cfg() -> WmsConfig {
    WmsConfig {
        allowlist_crs: vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:4326")],
        formats: vec![ImageFormat::Png, ImageFormat::Webp, ImageFormat::Jpeg],
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_layers: 100,
        max_bbox_coord: 1e9,
        scale_pixel_size_m: 0.0254 / 96.0,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        layer_kinds: BTreeMap::new(),
        default_format: None,
        prefer_webp_when_accepted: false,
    }
}

const GET_CAPABILITIES_130: &str = "service=WMS&version=1.3.0&request=GetCapabilities";
const GET_CAPABILITIES_111: &str = "service=WMS&version=1.1.1&request=GetCapabilities";
const GET_MAP_130: &str = "service=WMS&version=1.3.0&request=GetMap&layers=layer_a&styles=&\
                            crs=EPSG:25832&bbox=400000,6000000,900000,6500000&\
                            width=1024&height=1024&format=image/png&transparent=true";
const GET_MAP_111: &str = "service=WMS&version=1.1.1&request=GetMap&layers=layer_a,layer_b&\
                            styles=,&srs=EPSG:25832&bbox=400000,6000000,900000,6500000&\
                            width=1024&height=1024&format=image/png";
const GET_FEATURE_INFO: &str = "service=WMS&version=1.3.0&request=GetFeatureInfo&\
                                 layers=layer_a&query_layers=layer_a&styles=&crs=EPSG:25832&\
                                 bbox=400000,6000000,900000,6500000&width=256&height=256&\
                                 format=image/png&info_format=application/json&i=128&j=128";

fn bench_parse_request(c: &mut Criterion) {
    let cfg = cfg();
    let mut group = c.benchmark_group("wms_parse_request");
    group.throughput(Throughput::Elements(1));
    for (name, q) in [
        ("get_capabilities_130", GET_CAPABILITIES_130),
        ("get_capabilities_111", GET_CAPABILITIES_111),
        ("get_map_130", GET_MAP_130),
        ("get_map_111", GET_MAP_111),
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

criterion_group!(benches, bench_parse_request);
criterion_main!(benches);
