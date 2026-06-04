#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use mars_config::{
    Band, BindingKind, ClassStyle, ConfigError, Deployment, Interfaces, LabelSurvival, Layer, RenderDefinition,
    Reprojection, Scales, ServiceMeta, SourceBinding, SourceId, compose, from_json_value, load_json, validate,
};
use mars_types::{CrsCode, LayerId};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

fn load_demo_minimal() -> mars_config::Config {
    let cue_path = fixtures_dir().join("demo_minimal.cue");
    let entry = mars_config_cue::CueEntry::File(cue_path);
    let value = mars_config_cue::evaluate(entry).expect("evaluate demo_minimal.cue");
    let inner = value
        .get("config")
        .cloned()
        .expect("demo_minimal exposes top-level `config:` field");
    mars_config::from_json_value(inner).expect("deserialise demo_minimal")
}

fn cue_available() -> bool {
    std::process::Command::new("cue").arg("version").output().is_ok()
}

#[test]
fn loads_minimal_fixture() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_demo_minimal();
    assert_eq!(cfg.service.name, "demo");
    assert_eq!(cfg.scales.bands.len(), 1);
    assert_eq!(cfg.layers.len(), 1);
    assert_eq!(cfg.layers[0].classes.len(), 2);

    let cache_bytes = cfg.artifacts.cache.max_size_bytes().unwrap();
    assert_eq!(cache_bytes, 50u64 * 1024 * 1024 * 1024);

    // unset scale_dpi defaults to 96 (mapserver-parity).
    assert!((cfg.service.scale_dpi - 96.0).abs() < f64::EPSILON);
    assert!((cfg.service.scale_pixel_size_m() - 0.0254 / 96.0).abs() < 1e-12);

    validate(&mut cfg, &fixtures_dir()).expect("validate minimal");
}

#[test]
fn rejects_non_positive_scale_dpi() {
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t", "scale_dpi": 0 },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": {
            "bands": [{ "name": "hi", "max_denom_exclusive": 25000 }]
        },
        "interfaces": {},
        "layers": []
    });
    let p = dir.path().join("bad.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).expect("load");
    let err = validate(&mut cfg, dir.path()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(msg) if msg.contains("scale_dpi")));
}

#[test]
fn missing_style_ref_is_rejected() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_demo_minimal();
    if let mars_config::ClassStyle::Ref { name } = &mut cfg.layers[0].classes[0].style {
        *name = "no_such_style".into();
    } else {
        panic!("expected ref");
    }
    let err = validate(&mut cfg, &fixtures_dir()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("buildings"), "error should name layer: {msg}");
    assert!(msg.contains("no_such_style"), "error should name style: {msg}");
}

#[test]
fn non_metric_canonical_crs_is_rejected() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_demo_minimal();
    // EPSG:4326 is geographic (lat/lon, degrees) - must be refused at load time.
    cfg.sources[0].native_crs = mars_types::CrsCode::new("EPSG:4326");
    let err = validate(&mut cfg, &fixtures_dir()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("metric"), "error should mention metric: {msg}");
    assert!(msg.contains("EPSG:4326"), "error should name the rejected crs: {msg}");
}

#[test]
fn unknown_band_in_source_binding_is_rejected() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let mut cfg = load_demo_minimal();
    cfg.layers[0].sources[0].band = Some("ghost".into());
    let err = validate(&mut cfg, &fixtures_dir()).unwrap_err();
    assert!(err.to_string().contains("ghost"));
}

#[test]
fn load_json_substitutes_env_default() {
    temp_env::with_var_unset("MARS_TEST_JSON_DSN", || {
        let json = r#"
{
  "service": { "name": "t" },
  "sources": [{
    "id": "default",
    "type": "postgis",
    "dsn": "${MARS_TEST_JSON_DSN:-postgres://default/x}",
    "native_crs": "EPSG:25832"
  }],
  "artifacts": {
    "store": { "type": "fs", "path": "/tmp/s" },
    "cache": { "path": "/tmp/c", "max_size": "1MiB" }
  },
  "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 1 }] },
  "interfaces": {}
}
"#;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.json");
        fs::write(&p, json).unwrap();
        let cfg = load_json(&p).unwrap();
        assert_eq!(cfg.sources[0].postgis().unwrap().dsn, "postgres://default/x");
    });
}

#[test]
fn load_json_missing_env_no_default_errors() {
    temp_env::with_var_unset("MARS_TEST_JSON_REQUIRED", || {
        let json = r#"
{
  "service": { "name": "t" },
  "sources": [{
    "id": "default",
    "type": "postgis",
    "dsn": "${MARS_TEST_JSON_REQUIRED}",
    "native_crs": "EPSG:25832"
  }],
  "artifacts": {
    "store": { "type": "fs", "path": "/tmp/s" },
    "cache": { "path": "/tmp/c", "max_size": "1MiB" }
  },
  "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 1 }] },
  "interfaces": {}
}
"#;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.json");
        fs::write(&p, json).unwrap();
        let err = load_json(&p).unwrap_err();
        assert!(matches!(err, ConfigError::EnvMissing(name) if name == "MARS_TEST_JSON_REQUIRED"));
    });
}

#[test]
fn from_json_value_in_memory() {
    let v: serde_json::Value = serde_json::from_str(
        r#"
{
  "service": { "name": "t" },
  "sources": [{
    "id": "default",
    "type": "postgis",
    "dsn": "${MARS_TEST_JSON_INMEM:-postgres://x/y}",
    "native_crs": "EPSG:25832"
  }],
  "artifacts": {
    "store": { "type": "fs", "path": "/tmp/s" },
    "cache": { "path": "/tmp/c", "max_size": "1MiB" }
  },
  "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 1 }] },
  "interfaces": {}
}
"#,
    )
    .unwrap();
    let cfg = from_json_value(v).unwrap();
    assert_eq!(cfg.sources[0].postgis().unwrap().dsn, "postgres://x/y");
}

#[test]
fn load_json_parse_error_surfaces_as_parse_json() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("broken.json");
    fs::write(&p, "{ not json").unwrap();
    let err = load_json(&p).unwrap_err();
    assert!(matches!(err, ConfigError::ParseJson { .. }));
}

#[test]
fn unit_roundtrip() {
    use mars_config::units::{parse_bytes, parse_distance_m, parse_duration};
    use std::time::Duration;
    assert_eq!(parse_bytes("12.5KiB").unwrap(), 12_800);
    assert_eq!(parse_bytes("1MiB").unwrap(), 1024 * 1024);
    assert_eq!(parse_bytes("2GiB").unwrap(), 2 * 1024 * 1024 * 1024);
    assert!((parse_distance_m("4096m").unwrap() - 4096.0).abs() < f64::EPSILON);
    assert_eq!(parse_duration("5min").unwrap(), Duration::from_secs(300));
    assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
}

#[test]
fn loads_tiered_sources_fixture() {
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t" },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": {
            "bands": [
                { "name": "hi", "max_denom_exclusive": 25000 },
                { "name": "mid", "max_denom_exclusive": 250000 }
            ]
        },
        "interfaces": {},
        "layers": [{
            "name": "buildings",
            "type": "polygon",
            "sources": [
                {
                    "source": "pg", "kind": "postgis_table", "band": "hi",
                    "max_denom_exclusive": 8000,
                    "from": "public.buildings", "geometry_column": "geom"
                },
                {
                    "source": "pg", "kind": "postgis_table", "band": "hi",
                    "max_denom_exclusive": 10000,
                    "from": "public.buildings_1m", "geometry_column": "geom"
                },
                {
                    "source": "pg", "kind": "postgis_table", "band": "hi",
                    "max_denom_exclusive": 25000,
                    "from": "public.buildings_2m", "geometry_column": "geom"
                }
            ],
            "classes": []
        }]
    });
    let p = dir.path().join("tiered.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).expect("load tiered");
    assert_eq!(cfg.layers.len(), 1);
    assert_eq!(cfg.layers[0].sources.len(), 3);
    validate(&mut cfg, dir.path()).expect("validate tiered");

    let s0 = cfg.layers[0].sources[0].scale.as_ref().unwrap();
    let s1 = cfg.layers[0].sources[1].scale.as_ref().unwrap();
    let s2 = cfg.layers[0].sources[2].scale.as_ref().unwrap();
    assert_eq!(s0.min, None);
    assert_eq!(s0.max, Some(8_000));
    assert_eq!(s1.min, Some(8_000));
    assert_eq!(s1.max, Some(10_000));
    assert_eq!(s2.min, Some(10_000));
    assert_eq!(s2.max, Some(25_000));
}

#[test]
fn class_style_passes_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t" },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 25000 }] },
        "interfaces": {},
        "layers": [{
            "name": "roads",
            "type": "line",
            "sources": [{
                "source": "pg", "kind": "postgis_table", "band": "hi",
                "from": "t.roads", "geometry_column": "g"
            }],
            "classes": [{
                "name": "highway",
                "style": {
                    "type": "passes",
                    "passes": [
                        { "stroke": "#000000", "stroke_width": 6.0 },
                        { "stroke": "#ffff00", "stroke_width": 2.0 }
                    ]
                }
            }]
        }]
    });
    let p = dir.path().join("c.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).expect("load");
    validate(&mut cfg, dir.path()).expect("validate");
    let class = &cfg.layers[0].classes[0];
    match &class.style {
        mars_config::ClassStyle::Passes { passes } => {
            assert_eq!(passes.len(), 2);
            assert!((passes[0].stroke_width.as_ref().unwrap().base_px - 6.0).abs() < f32::EPSILON);
            assert!((passes[1].stroke_width.as_ref().unwrap().base_px - 2.0).abs() < f32::EPSILON);
        }
        _ => panic!("expected passes variant"),
    }
}

#[test]
fn empty_class_passes_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t" },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 25000 }] },
        "interfaces": {},
        "layers": [{
            "name": "roads",
            "type": "line",
            "sources": [{
                "source": "pg", "kind": "postgis_table", "band": "hi",
                "from": "t.roads", "geometry_column": "g"
            }],
            "classes": [{
                "name": "empty",
                "style": { "type": "passes", "passes": [] }
            }]
        }]
    });
    let p = dir.path().join("c.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).expect("load");
    let err = validate(&mut cfg, dir.path()).expect_err("empty passes must be rejected");
    let msg = err.to_string();
    assert!(msg.contains("empty"), "expected mention of empty: {msg}");
}

// ---- definition / deployment split -----------------------------------------

/// hand-partition a loaded Config into the two halves. The reprojection
/// allowlist is parked on the deployment side (the cluster-default carrier);
/// the definition side carries an empty allowlist (the "narrow nothing" form
/// that falls back to deployment at compose time).
fn split(cfg: mars_config::Config) -> (RenderDefinition, Deployment) {
    let def = RenderDefinition {
        service: cfg.service,
        scales: cfg.scales,
        interfaces: cfg.interfaces,
        tile_matrix_sets: cfg.tile_matrix_sets,
        reprojection: Reprojection::default(),
        styles: cfg.styles,
        layers: cfg.layers,
    };
    let dep = Deployment {
        sources: cfg.sources,
        artifacts: cfg.artifacts,
        observability: cfg.observability,
        render: cfg.render,
        compiler: cfg.compiler,
        reprojection: cfg.reprojection,
        tile_export: cfg.tile_export,
    };
    (def, dep)
}

#[test]
fn compose_round_trips_demo_minimal() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let original_layer_count = cfg.layers.len();
    let original_allowlist = cfg.reprojection.allowlist.clone();
    let original_service_name = cfg.service.name.clone();

    let (def, dep) = split(cfg);
    let composed = compose(def, dep);

    assert_eq!(composed.service.name, original_service_name);
    assert_eq!(composed.layers.len(), original_layer_count);
    assert_eq!(composed.reprojection.allowlist, original_allowlist);
    assert_eq!(composed.sources.len(), 1);
    assert!(!composed.tile_matrix_sets.is_empty(), "TMS must round-trip");
}

#[test]
fn compose_reprojection_intersection_narrows_when_service_set() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let (mut def, mut dep) = split(cfg);
    dep.reprojection.allowlist = vec![
        CrsCode::new("EPSG:25832"),
        CrsCode::new("EPSG:3857"),
        CrsCode::new("EPSG:4326"),
    ];
    def.reprojection.allowlist = vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:3857")];
    let composed = compose(def, dep);
    assert_eq!(
        composed.reprojection.allowlist,
        vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:3857")]
    );
}

#[test]
fn compose_reprojection_falls_back_to_deployment_when_service_empty() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let (mut def, mut dep) = split(cfg);
    dep.reprojection.allowlist = vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:3857")];
    def.reprojection.allowlist = Vec::new();
    let composed = compose(def, dep);
    assert_eq!(
        composed.reprojection.allowlist,
        vec![CrsCode::new("EPSG:25832"), CrsCode::new("EPSG:3857")]
    );
}

#[test]
fn compose_reprojection_intersection_can_be_empty() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let (mut def, mut dep) = split(cfg);
    dep.reprojection.allowlist = vec![CrsCode::new("EPSG:25832")];
    def.reprojection.allowlist = vec![CrsCode::new("EPSG:3857")];
    let composed = compose(def, dep);
    // empty intersection is allowed at compose; cross-cutting validate only
    // errors if a layer / TMS actually needs reprojection.
    assert!(composed.reprojection.allowlist.is_empty());
}

#[test]
fn render_definition_validate_rejects_unknown_style_ref() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let (mut def, _dep) = split(cfg);
    if let ClassStyle::Ref { name } = &mut def.layers[0].classes[0].style {
        *name = "no_such_style".into();
    } else {
        panic!("expected ref");
    }
    let err = def.validate().unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("no_such_style"), "error should name style: {msg}");
}

#[test]
fn deployment_validate_rejects_non_metric_native_crs() {
    if !cue_available() {
        eprintln!("skipping: `cue` binary not on PATH");
        return;
    }
    let cfg = load_demo_minimal();
    let (_def, mut dep) = split(cfg);
    dep.sources[0].native_crs = CrsCode::new("EPSG:4326");
    let err = dep.validate().unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("metric"), "error should mention metric: {msg}");
    assert!(msg.contains("EPSG:4326"), "error should name the rejected crs: {msg}");
}

#[test]
fn render_definition_validate_ignores_deployment_source_catalog() {
    // The binding→source resolution is cross-cutting, not definition-side.
    // A RenderDefinition with a binding naming a logical source id that does
    // not exist in any Deployment must still validate on its own.
    let mut def = RenderDefinition {
        service: ServiceMeta {
            name: "t".into(),
            ..Default::default()
        },
        scales: Scales {
            bands: vec![Band {
                name: "hi".into(),
                max_denom: 25_000,
            }],
        },
        interfaces: Interfaces::default(),
        tile_matrix_sets: BTreeMap::new(),
        reprojection: Reprojection::default(),
        styles: BTreeMap::new(),
        layers: vec![Layer {
            name: LayerId::new("l"),
            title: String::new(),
            abstract_: String::new(),
            kind: "polygon".into(),
            scale: None,
            group: None,
            bbox: None,
            sources: vec![SourceBinding {
                source: SourceId::new("does_not_exist_in_any_deployment"),
                kind: BindingKind::PostgisTable {
                    from: "x".into(),
                    geometry_column: "g".into(),
                    dsn: None,
                },
                scale: None,
                band: Some("hi".into()),
                max_denom: None,
                filter: None,
                id_column: None,
                attributes: vec![],
                levels: None,
                page_size_target_bytes: None,
                reconcile_every_cycles: None,
                sidecar_size_warn_bytes: None,
                simplifier: None,
                on_missing_page: None,
            }],
            classes: vec![],
            label: None,
            label_survival: LabelSurvival::Independent,
            raster: None,
            wms: Default::default(),
            ows: Default::default(),
            template: None,
            dimensions: Vec::new(),
        }],
    };
    def.validate().expect("definition validates without source catalog");
}

#[test]
fn compose_empty_allowlist_rejected_when_tms_needs_reprojection() {
    // source.native_crs = EPSG:25832, TMS crs = EPSG:3857, allowlist = [].
    // The cross-cutting check on the composed Config must reject this.
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t" },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 25000 }] },
        "interfaces": {},
        "tile_matrix_sets": {
            "webm": {
                "crs": "EPSG:3857",
                "top_left": [-20037508.34, 20037508.34],
                "tile_size": [256, 256],
                "levels": [{ "id": 0, "scale_denominator": 559082264.0 }]
            }
        },
        "layers": []
    });
    let p = dir.path().join("c.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).unwrap();
    let err = validate(&mut cfg, dir.path()).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("EPSG:3857"), "error should name missing CRS: {msg}");
    assert!(msg.contains("allowlist"), "error should mention allowlist: {msg}");
}

#[test]
fn compose_empty_allowlist_accepted_when_tms_matches_source_crs() {
    // Same shape, TMS crs == source.native_crs. No reprojection needed,
    // empty allowlist is fine.
    let dir = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "service": { "name": "t" },
        "sources": [{
            "id": "pg", "type": "postgis",
            "dsn": "postgres://example/x", "native_crs": "EPSG:25832"
        }],
        "artifacts": {
            "store": { "type": "fs", "path": "/tmp/s" },
            "cache": { "path": "/tmp/c", "max_size": "1MiB" }
        },
        "scales": { "bands": [{ "name": "hi", "max_denom_exclusive": 25000 }] },
        "interfaces": {},
        "tile_matrix_sets": {
            "dk": {
                "crs": "EPSG:25832",
                "top_left": [120000, 6500000],
                "tile_size": [256, 256],
                "levels": [{ "id": 0, "scale_denominator": 25000000.0 }]
            }
        },
        "layers": []
    });
    let p = dir.path().join("c.json");
    fs::write(&p, json.to_string()).unwrap();
    let mut cfg = load_json(&p).unwrap();
    validate(&mut cfg, dir.path()).expect("native TMS validates with empty allowlist");
}
