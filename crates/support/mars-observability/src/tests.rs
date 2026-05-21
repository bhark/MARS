#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn metrics_round_trip() {
    let m = Metrics::new().unwrap();
    m.observe_request("wms", 200, Duration::from_millis(12));
    m.set_manifest_version(42);
    m.inc_manifest_reject(reject_reason::BACKWARDS_VERSION);
    m.inc_compiler_change_events();
    m.inc_compiler_dirty_cells(7);
    m.observe_compiler_rebuild_duration(Duration::from_secs_f64(1.23));
    m.set_compiler_window_lag(Duration::from_secs_f64(0.5));
    m.inc_render_feature_unstyled("Bygning", 3);
    m.inc_compiler_features_unmatched("buildings_live", 5);
    m.inc_adapter_error(adapter::POSTGRES, "fetch_cells");
    m.inc_adapter_error(adapter::STORE_FS, "open");
    let text = m.encode_text().unwrap();
    assert!(text.contains("mars_request_total"));
    assert!(text.contains("interface=\"wms\""));
    assert!(text.contains("status=\"2xx\""));
    assert!(text.contains("mars_request_duration_seconds"));
    assert!(text.contains("mars_manifest_version 42"));
    assert!(text.contains("mars_manifest_reject_total"));
    assert!(text.contains("reason=\"backwards_version\""));
    assert!(text.contains("mars_compiler_change_events_total"));
    assert!(text.contains("mars_compiler_dirty_cells_total"));
    assert!(text.contains("mars_compiler_rebuild_duration_seconds"));
    assert!(text.contains("mars_compiler_window_lag_seconds"));
    assert!(text.contains("mars_render_feature_unstyled_total"));
    assert!(text.contains("layer=\"Bygning\""));
    assert!(text.contains("mars_compiler_features_unmatched_total"));
    assert!(text.contains("binding=\"buildings_live\""));
    assert!(text.contains("mars_adapter_error_total"));
    assert!(text.contains("adapter=\"postgres\""));
    assert!(text.contains("kind=\"fetch_cells\""));
    assert!(text.contains("adapter=\"store_fs\""));
}

#[cfg(not(feature = "bench"))]
#[test]
fn render_stage_omits_case_label_without_bench_feature() {
    let m = Metrics::new().unwrap();
    m.observe_render_stage(render_stage::PARSE, Duration::from_millis(2));
    let text = m.encode_text().unwrap();
    for line in text.lines().filter(|l| l.starts_with("mars_render_stage_seconds")) {
        assert!(!line.contains("case="), "stage line carries case label: {line}");
    }
}

#[cfg(feature = "bench")]
#[tokio::test(flavor = "current_thread")]
async fn render_stage_carries_case_label_under_bench_scope() {
    let m = Metrics::new().unwrap();
    bench_case::scope("water".to_owned(), async {
        m.observe_render_stage(render_stage::PAINT, Duration::from_millis(3));
    })
    .await;
    // outside any scope falls back to "default"
    m.observe_render_stage(render_stage::PAINT, Duration::from_millis(1));
    let text = m.encode_text().unwrap();
    let stage_lines: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("mars_render_stage_seconds"))
        .collect();
    assert!(stage_lines.iter().any(|l| l.contains("case=\"water\"")), "{text}");
    assert!(stage_lines.iter().any(|l| l.contains("case=\"default\"")), "{text}");
}

#[cfg(feature = "bench")]
#[test]
fn render_stage_thread_local_bridge_is_picked_up() {
    let m = Metrics::new().unwrap();
    bench_case::set_thread_local(Some("roads".to_owned()));
    m.observe_render_stage(render_stage::ENCODE, Duration::from_millis(1));
    bench_case::set_thread_local(None);
    let text = m.encode_text().unwrap();
    assert!(text.contains("case=\"roads\""), "{text}");
}
