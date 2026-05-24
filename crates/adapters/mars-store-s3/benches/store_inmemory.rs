//! Object-store fetch/list cost over an in-memory backend. measures the
//! adapter overhead (key validation, prefix join, hash verification, list
//! stream drain) without S3 network latency, so regressions in the local
//! plumbing are visible.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;
use std::sync::Arc;

use bytes::Bytes;
use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use mars_store::ObjectStore;
use mars_store_s3::S3Store;
use mars_types::{ArtifactKey, ContentHash};
use object_store::memory::InMemory;
use tokio::runtime::Runtime;

const PREFIX: &str = "mars/data";
const BODY_SIZES: &[usize] = &[256, 4 * 1024, 64 * 1024];
const LIST_SIZES: &[usize] = &[16, 256];

fn store(prefix: &str) -> S3Store {
    S3Store::from_backend(Arc::new(InMemory::new()), prefix.to_owned())
}

fn key(idx: usize) -> ArtifactKey {
    ArtifactKey::new(format!("lyr/{:04x}/{:04x}.mars", idx >> 8, idx & 0xff))
}

fn bench_get(c: &mut Criterion) {
    let rt = Runtime::new().unwrap();
    let mut group = c.benchmark_group("s3_get");
    for size in BODY_SIZES {
        let s = store(PREFIX);
        let k = key(0);
        let body = Bytes::from(vec![0xabu8; *size]);
        let hash = rt.block_on(s.put(&k, body.clone())).unwrap();
        group.throughput(Throughput::Bytes(*size as u64));
        group.bench_with_input(BenchmarkId::from_parameter(size), size, |b, _| {
            b.iter(|| {
                let bytes = rt.block_on(s.get(black_box(&k), black_box(hash))).unwrap();
                black_box(bytes)
            });
        });
    }
    group.finish();
}

fn bench_put(c: &mut Criterion) {
    let rt = Runtime::new().unwrap();
    let mut group = c.benchmark_group("s3_put");
    for size in BODY_SIZES {
        let s = store(PREFIX);
        let body = Bytes::from(vec![0xcdu8; *size]);
        group.throughput(Throughput::Bytes(*size as u64));
        group.bench_with_input(BenchmarkId::from_parameter(size), size, |b, _| {
            let mut i = 0usize;
            b.iter(|| {
                i = i.wrapping_add(1);
                let k = key(i);
                let h: ContentHash = rt.block_on(s.put(black_box(&k), body.clone())).unwrap();
                black_box(h)
            });
        });
    }
    group.finish();
}

fn bench_list(c: &mut Criterion) {
    let rt = Runtime::new().unwrap();
    let mut group = c.benchmark_group("s3_list");
    for n in LIST_SIZES {
        let s = store(PREFIX);
        let body = Bytes::from_static(b"x");
        for i in 0..*n {
            let k = key(i);
            rt.block_on(s.put(&k, body.clone())).unwrap();
        }
        group.throughput(Throughput::Elements(*n as u64));
        group.bench_with_input(BenchmarkId::from_parameter(n), n, |b, _| {
            b.iter(|| {
                let keys = rt.block_on(s.list(black_box(""))).unwrap();
                black_box(keys)
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_get, bench_put, bench_list);
criterion_main!(benches);
