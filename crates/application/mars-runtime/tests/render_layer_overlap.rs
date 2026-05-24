//! ζ.1: per-layer rendering overlaps via FuturesUnordered, and the assembled
//! `layer_ops` boundary stays in plan order regardless of fetch completion
//! order. paint then fans the layers out across rayon workers, so the
//! global recording order of `Renderer::render` calls is NOT a meaningful
//! invariant; per-layer composite stack order is, and lives in the
//! `mars-render::composite` unit tests.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use mars_render_port::DrawOp;
use mars_store::ObjectStore;

use common::{SleepingStore, build_multi_layer_fixture};

fn fills_from_log(log: &[DrawOp]) -> Vec<u8> {
    log.iter()
        .filter_map(|op| match op {
            DrawOp::Path { style, .. } => match &style.fill {
                Some(mars_style::FillSpec::Literal(mars_style::FillPaint::Solid(c))) => Some(c.r),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_emits_every_layer_exactly_once_under_skewed_completion() {
    // 3-layer plan; layer 0 is delayed the most, layer 2 returns immediately.
    // fetch+decode runs concurrently via FuturesUnordered, then per-layer
    // paint runs concurrently on the rayon pool. neither ordering is the
    // invariant under test: the invariant is that every layer is emitted
    // exactly once with the right fill identity. composite z-order is
    // covered by `mars-render::composite` unit tests.
    let fix = build_multi_layer_fixture(3, |inner, page_keys| {
        let mut delays: HashMap<_, _> = HashMap::new();
        for (i, key) in page_keys.iter().enumerate() {
            // layer 0: 120ms, layer 1: 60ms, layer 2: 0ms
            let ms = 60 * (page_keys.len() - 1 - i) as u64;
            delays.insert(key.clone(), Duration::from_millis(ms));
        }
        Arc::new(SleepingStore::new(inner, delays)) as Arc<dyn ObjectStore>
    })
    .await;

    let plan = fix.render_plan();
    let _ = fix.runtime.render(&plan).await.expect("render");

    let log = fix.render_log.lock().unwrap();
    let fills: Vec<u8> = fills_from_log(&log);
    // each layer encodes its plan index via `fill.r = 10 * (i + 1)`. parallel
    // paint may emit them in any order, so assert as a multiset.
    let observed: HashSet<u8> = fills.iter().copied().collect();
    let expected: HashSet<u8> = [10u8, 20, 30].into_iter().collect();
    assert_eq!(observed, expected, "expected every layer painted exactly once");
    assert_eq!(fills.len(), 3, "expected one path per layer, no duplicates or drops");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn render_emits_every_layer_exactly_once_without_skew() {
    // baseline: no per-layer delay, just confirm every layer fires exactly
    // once. order is again not the invariant under parallel paint.
    let fix = build_multi_layer_fixture(4, |inner, _| inner).await;

    let plan = fix.render_plan();
    let _ = fix.runtime.render(&plan).await.expect("render");

    let log = fix.render_log.lock().unwrap();
    let fills: Vec<u8> = fills_from_log(&log);
    let observed: HashSet<u8> = fills.iter().copied().collect();
    let expected: HashSet<u8> = [10u8, 20, 30, 40].into_iter().collect();
    assert_eq!(observed, expected);
    assert_eq!(fills.len(), 4);
}
