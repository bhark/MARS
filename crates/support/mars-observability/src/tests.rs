#![allow(clippy::unwrap_used, clippy::panic)]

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
    m.inc_local_cache_request(cache_outcome::HIT);
    m.inc_local_cache_request(cache_outcome::MISS);
    m.inc_local_cache_request(cache_outcome::ERROR);
    m.inc_decode_cache(decode_cache_kind::PAGE, decode_cache_outcome::HIT);
    m.inc_decode_cache(decode_cache_kind::CLASS, decode_cache_outcome::MISS);
    m.inc_decode_cache(decode_cache_kind::COMPUTED, decode_cache_outcome::EVICTION);
    m.observe_store_origin_request(adapter::STORE_S3, store_op::GET, Duration::from_millis(11));
    m.observe_render_admission_wait(Duration::from_micros(250));
    m.add_render_in_flight_pixels(256_000);
    m.sub_render_in_flight_pixels(256_000);
    m.observe_render_encode("webp", Duration::from_millis(4));
    m.observe_render_layers_per_request(3);
    m.observe_render_pages_per_request(17);
    m.observe_render_response_bytes("webp", 32_768);
    let text = m.encode_text().unwrap();
    assert!(text.contains("mars_request_total"));
    assert!(text.contains("mars_local_cache_requests_total"));
    assert!(text.contains("outcome=\"hit\""));
    assert!(text.contains("outcome=\"miss\""));
    assert!(text.contains("outcome=\"error\""));
    assert!(text.contains("mars_decode_cache_requests_total"));
    assert!(text.contains("kind=\"page\""));
    assert!(text.contains("kind=\"class\""));
    assert!(text.contains("kind=\"computed\""));
    assert!(text.contains("outcome=\"eviction\""));
    assert!(text.contains("mars_store_origin_request_seconds"));
    assert!(text.contains("op=\"get\""));
    assert!(text.contains("mars_render_admission_wait_seconds"));
    assert!(text.contains("mars_render_in_flight_pixels 0"));
    assert!(text.contains("mars_render_encode_seconds"));
    assert!(text.contains("format=\"webp\""));
    assert!(text.contains("mars_render_layers_per_request"));
    assert!(text.contains("mars_render_pages_per_request"));
    assert!(text.contains("mars_render_response_bytes"));
    // process collector surface (linux): start_time always exposed.
    #[cfg(target_os = "linux")]
    assert!(text.contains("process_start_time_seconds"), "{text}");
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

#[test]
fn manifest_loaded_at_gauge_registers_and_sets() {
    let m = Metrics::new().unwrap();
    let before = m.encode_text().unwrap();
    // registered up-front at zero so the gauge is always exported.
    assert!(
        before.contains("mars_manifest_loaded_at_seconds 0"),
        "expected zero baseline, got:\n{before}"
    );
    m.set_manifest_loaded_at_now();
    let after = m.encode_text().unwrap();
    let line = after
        .lines()
        .find(|l| l.starts_with("mars_manifest_loaded_at_seconds "))
        .unwrap_or_else(|| panic!("gauge missing:\n{after}"));
    let secs: i64 = line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad gauge line: {line}"));
    // sanity: post-2020 unix-seconds clear the 1.6e9 watermark.
    assert!(secs > 1_600_000_000, "gauge value looks unset: {secs}");
}

#[test]
fn layer_render_histogram_absent_by_default() {
    let m = Metrics::new().unwrap();
    m.observe_layer_render("roads", Duration::from_millis(1));
    let text = m.encode_text().unwrap();
    assert!(
        !text.contains("mars_layer_render_seconds"),
        "opt-in histogram leaked into /metrics without the flag:\n{text}"
    );
}

#[test]
fn layer_render_histogram_present_when_enabled() {
    let m = Metrics::new_with_options(MetricsOptions {
        per_layer_render_histogram: true,
    })
    .unwrap();
    m.observe_layer_render("roads", Duration::from_millis(7));
    let text = m.encode_text().unwrap();
    assert!(
        text.contains("mars_layer_render_seconds"),
        "expected histogram when flag is on:\n{text}"
    );
    assert!(text.contains("layer=\"roads\""), "missing layer label:\n{text}");
}

#[test]
fn per_protocol_error_counters_register_and_increment() {
    let m = Metrics::new().unwrap();
    m.inc_wms_error("missing_param");
    m.inc_wmts_error("invalid_param");
    m.inc_wfs_error("unsupported_format");
    m.inc_ogc_features_error("filter_parse_error");
    m.inc_ogc_maps_error("style_not_found");
    m.inc_ogc_tiles_error("tile_matrix_set_not_found");
    m.inc_ogc_styles_error("style_not_found");
    let text = m.encode_text().unwrap();
    for needle in [
        "mars_wms_error_total",
        "mars_wmts_error_total",
        "mars_wfs_error_total",
        "mars_ogc_features_error_total",
        "mars_ogc_maps_error_total",
        "mars_ogc_tiles_error_total",
        "mars_ogc_styles_error_total",
    ] {
        assert!(text.contains(needle), "missing {needle}:\n{text}");
    }
    // sample label values land in the exposition.
    assert!(text.contains("code=\"missing_param\""), "{text}");
    assert!(text.contains("code=\"filter_parse_error\""), "{text}");
    assert!(text.contains("code=\"tile_matrix_set_not_found\""), "{text}");
}

#[test]
fn features_metric_names_are_stable() {
    // dashboards depend on these exact strings; treat them as public api.
    assert_eq!(metrics::FEATURES_REQUESTS_TOTAL, "mars_features_requests_total");
    assert_eq!(metrics::FEATURES_QUERY_SECONDS, "mars_features_query_seconds");
    assert_eq!(metrics::FEATURES_DB_POOL_IN_USE, "mars_features_db_pool_in_use");
    assert_eq!(metrics::FEATURES_ROWS_RETURNED, "mars_features_rows_returned");
}

#[test]
fn features_op_label_values_are_stable() {
    // wfs 2.0
    assert_eq!(features_op::WFS_GET_CAPABILITIES, "wfs_get_capabilities");
    assert_eq!(features_op::WFS_DESCRIBE_FEATURE_TYPE, "wfs_describe_feature_type");
    assert_eq!(features_op::WFS_GET_FEATURE, "wfs_get_feature");
    assert_eq!(features_op::WFS_GET_PROPERTY_VALUE, "wfs_get_property_value");
    assert_eq!(features_op::WFS_LIST_STORED_QUERIES, "wfs_list_stored_queries");
    assert_eq!(features_op::WFS_DESCRIBE_STORED_QUERIES, "wfs_describe_stored_queries");
    // ogc api - features
    assert_eq!(features_op::OGC_FEATURES_LANDING, "ogc_features_landing");
    assert_eq!(features_op::OGC_FEATURES_CONFORMANCE, "ogc_features_conformance");
    assert_eq!(features_op::OGC_FEATURES_COLLECTIONS, "ogc_features_collections");
    assert_eq!(features_op::OGC_FEATURES_COLLECTION, "ogc_features_collection");
    assert_eq!(features_op::OGC_FEATURES_QUERYABLES, "ogc_features_queryables");
    assert_eq!(features_op::OGC_FEATURES_SCHEMA, "ogc_features_schema");
    assert_eq!(features_op::OGC_FEATURES_ITEMS, "ogc_features_items");
    assert_eq!(features_op::OGC_FEATURES_ITEM, "ogc_features_item");
}

#[test]
fn otlp_settings_clamp_and_pass_through() {
    // sampler conversion is a private helper, but the public surface is
    // OtlpSettings: this guards the construction shape so callers see no
    // breakage when bins build settings from cfg.observability.tracing.
    let s = OtlpSettings {
        endpoint: "http://collector:4318".into(),
        sample_ratio: Some(0.25),
        service_name: "svc".into(),
        service_version: None,
    };
    assert_eq!(s.endpoint, "http://collector:4318");
    assert_eq!(s.sample_ratio, Some(0.25));
    assert_eq!(s.service_name, "svc");
    assert!(s.service_version.is_none());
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
