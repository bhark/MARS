//! JSON-config load cost: env-subst walk + serde deserialise + validate.
//! the operator emits JSON downstream of CUE evaluation so this is the
//! reload-path cost the runtime pays on every config swap. parameterised
//! by layer/class count to expose super-linear validate behaviour.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;
use std::path::PathBuf;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_config::{from_json_value, validate};
use serde_json::{Value, json};

const LAYER_COUNTS: &[usize] = &[1, 8, 64];
const CLASSES_PER_LAYER: usize = 4;

fn build_doc(n_layers: usize) -> Value {
    let layers: Vec<Value> = (0..n_layers)
        .map(|i| {
            let classes: Vec<Value> = (0..CLASSES_PER_LAYER)
                .map(|j| {
                    json!({
                        "name": format!("c{j}"),
                        "when": format!("ttype = 'k{j}'"),
                        "style": { "type": "ref", "name": "base" },
                    })
                })
                .collect();
            json!({
                "name": format!("layer_{i}"),
                "type": "polygon",
                "sources": [{
                    "source": "pg",
                    "kind": "postgis_table",
                    "band": "hi",
                    "from": format!("public.t{i}"),
                    "geometry_column": "geom",
                    "attributes": ["ttype"],
                }],
                "classes": classes,
            })
        })
        .collect();
    json!({
        "service": { "name": "bench" },
        "sources": [{
            "id": "pg",
            "type": "postgis",
            "dsn": "postgres://example/x",
            "native_crs": "EPSG:25832",
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" },
        },
        "scales": {
            "bands": [{ "name": "hi", "max_denom_exclusive": 1_000_000 }],
        },
        "styles": {
            "base": { "type": "polygon", "fill": "#aabbcc", "stroke": "#000000" },
        },
        "interfaces": {},
        "layers": layers,
    })
}

fn bench_load(c: &mut Criterion) {
    let mut group = c.benchmark_group("config_load_json");
    let cfg_dir = PathBuf::from("/tmp/bench");
    for n in LAYER_COUNTS {
        let doc = build_doc(*n);
        group.throughput(Throughput::Elements(*n as u64));
        group.bench_with_input(BenchmarkId::from_parameter(n), &doc, |b, doc| {
            b.iter(|| {
                let mut cfg = from_json_value(black_box(doc.clone())).unwrap();
                validate(&mut cfg, &cfg_dir).unwrap();
                black_box(cfg)
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_load);
criterion_main!(benches);
