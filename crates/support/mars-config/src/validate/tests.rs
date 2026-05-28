#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use crate::ConfigError;
use crate::model::Band;
use crate::validate::fixtures::*;
use crate::validate::validate;
use mars_types::CrsCode;

#[test]
fn rejects_empty_service_name() {
    let mut cfg = minimal_config();
    cfg.service.name = String::new();
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("service.name")
    ));
}

#[test]
fn rejects_service_name_with_spaces() {
    let mut cfg = minimal_config();
    cfg.service.name = "foo bar".into();
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("spaces")
    ));
}

#[test]
fn rejects_empty_native_crs() {
    let mut cfg = minimal_config();
    cfg.sources[0].native_crs = CrsCode::new("");
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("native_crs")
    ));
}

#[test]
fn rejects_duplicate_band_names() {
    let mut cfg = minimal_config();
    cfg.scales.bands.push(Band {
        name: "hi".into(),
        max_denom: 5000,
    });
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("duplicate band")
    ));
}

#[test]
fn rejects_when_clause_referencing_undeclared_attribute() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    l.classes = vec![class_inline("primary", Some("kind = 'major'"))];
    cfg.layers = vec![l];
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("attribute") && s.contains("kind")
    ));
}

#[test]
fn rejects_binding_filter_with_undeclared_ident() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.filter = Some("midtebredde IN ('12-', '2.5-12')".into());
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("filter"), "expected filter error: {msg}");
    assert!(msg.contains("midtebredde"), "expected ident name: {msg}");
}

#[test]
fn accepts_binding_filter_when_ident_declared() {
    let mut cfg = minimal_config();
    let mut b = binding("streams");
    b.filter = Some("midtebredde IN ('12-', '2.5-12')".into());
    b.attributes = vec!["midtebredde".into()];
    let mut l = layer("streams");
    l.sources = vec![b];
    cfg.layers = vec![l];
    validate(&mut cfg, Path::new(".")).expect("filter referencing declared attribute should validate");
}

#[test]
fn rejects_label_text_referencing_undeclared_attribute() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    l.label = Some(inline_label("{missing}", None));
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(
        err.to_string().contains("missing"),
        "expected missing attribute error: {err}"
    );
}

#[test]
fn rejects_template_referencing_undeclared_attribute() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    l.template = Some("hello {missing}".into());
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(
        err.to_string().contains("missing"),
        "expected missing attribute error: {err}"
    );
}

#[test]
fn rejects_malformed_template() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    l.template = Some("hello {name".into());
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("template parse error"),
        "expected template parse error: {msg}"
    );
}

#[test]
fn accepts_template_referencing_declared_attribute() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    l.template = Some("<b>{name}</b>".into());
    cfg.layers = vec![l];
    validate(&mut cfg, Path::new(".")).expect("template referencing declared attribute should validate");
}

#[test]
fn rejects_class_label_text_referencing_undeclared_attribute() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    let mut c = class_inline("major", None);
    c.label = Some(inline_label("{missing}", None));
    l.classes = vec![c];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(
        err.to_string().contains("missing"),
        "expected class label attribute error: {err}"
    );
}

#[test]
fn rejects_class_label_placement_geom_mismatch() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.kind = "polygon".into();
    l.sources = vec![b];
    let mut c = class_inline("major", None);
    c.label = Some(inline_label(
        "{name}",
        Some(mars_style::Placement::Line {
            repeat_m: 250.0,
            max_angle_delta_deg: 25.0,
            angle_mode: mars_style::LineAngleMode::Auto,
        }),
    ));
    l.classes = vec![c];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("placement does not match") && msg.contains("class") && msg.contains("major"),
        "expected class label placement mismatch: {msg}"
    );
}

#[test]
fn accepts_class_label_when_declared_and_matching_geom() {
    let mut cfg = minimal_config();
    let mut b = binding("roads");
    b.attributes = vec!["name".into()];
    let mut l = layer("roads");
    l.sources = vec![b];
    let mut c = class_inline("major", None);
    c.label = Some(inline_label("{name}", None));
    l.classes = vec![c];
    cfg.layers = vec![l];
    validate(&mut cfg, Path::new(".")).expect("class label with declared attr and matching geom should validate");
}

#[test]
fn class_with_label_roundtrips_through_yaml() {
    use crate::model::Class;
    let mut c = class_inline("major", None);
    c.label = Some(inline_label("{name}", None));
    let yaml = serde_yaml_ng::to_string(&c).unwrap();
    let back: Class = serde_yaml_ng::from_str(&yaml).unwrap();
    let lbl = back.label.expect("class label survives roundtrip");
    assert_eq!(lbl.text, "{name}");
}

#[test]
fn rejects_class_with_both_when_and_is_else() {
    let mut cfg = minimal_config();
    let mut l = layer("roads");
    let mut c = class_inline("else", Some("kind = 'major'"));
    c.is_else = true;
    l.classes = vec![c];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    match err {
        ConfigError::Invalid(s) => {
            assert!(
                s.contains("when") && s.contains("is_else"),
                "expected both-when-and-is_else error: {s}"
            );
        }
        _ => panic!("unexpected error: {err:?}"),
    }
}

#[test]
fn accepts_class_marked_is_else_without_when() {
    let mut cfg = minimal_config();
    let mut l = layer("roads");
    let main = class_inline("major", Some("kind = 'major'"));
    let mut tail = class_inline("rest", None);
    tail.is_else = true;
    l.classes = vec![main, tail];
    cfg.layers = vec![l];
    validate(&mut cfg, Path::new(".")).expect("is_else without when should validate");
}

#[test]
fn rejects_duplicate_class_names_within_layer() {
    let mut cfg = minimal_config();
    let mut l = layer("roads");
    l.classes = vec![class_inline("default", None), class_inline("default", None)];
    cfg.layers = vec![l];
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("more than once") && s.contains("default")
    ));
}

#[test]
fn rejects_layer_with_more_than_u16_max_classes() {
    let mut cfg = minimal_config();
    let classes: Vec<_> = (0..(u16::MAX as usize + 1))
        .map(|i| class_inline(&format!("c{i}"), None))
        .collect();
    let mut l = layer("big");
    l.classes = classes;
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    match err {
        ConfigError::Invalid(s) => {
            assert!(s.contains("classes"), "got: {s}");
            assert!(s.contains("65535"), "got: {s}");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn rejects_placement_geom_mismatch() {
    let mut cfg = minimal_config();
    let mut l = layer("roads");
    l.kind = "polygon".into();
    l.label = Some(inline_label(
        "{name}",
        Some(mars_style::Placement::Line {
            repeat_m: 250.0,
            max_angle_delta_deg: 25.0,
            angle_mode: mars_style::LineAngleMode::Auto,
        }),
    ));
    cfg.layers = vec![l];
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("placement does not match")
    ));
}

#[test]
fn accepts_placement_matching_geom() {
    let mut cfg = minimal_config();
    let mut l = layer("roads");
    l.label = Some(inline_label(
        "{name}",
        Some(mars_style::Placement::Line {
            repeat_m: 250.0,
            max_angle_delta_deg: 25.0,
            angle_mode: mars_style::LineAngleMode::Auto,
        }),
    ));
    cfg.layers = vec![l];
    assert!(validate(&mut cfg, Path::new(".")).is_ok());
}

#[test]
fn rejects_duplicate_layer_names() {
    let mut cfg = minimal_config();
    let l = layer("roads");
    cfg.layers = vec![l.clone(), l];
    assert!(matches!(
        validate(&mut cfg, Path::new(".")),
        Err(ConfigError::Invalid(ref s)) if s.contains("duplicate layer")
    ));
}

#[test]
fn rejects_zero_compile_page_working_set() {
    let mut cfg = minimal_config();
    cfg.compiler.compile_page_working_set_bytes = "0".into();
    let err = validate(&mut cfg, Path::new("."));
    assert!(matches!(&err, Err(ConfigError::Invalid(s)) if s.contains("compile_page_working_set_bytes")));
}

#[test]
fn rejects_zero_compile_plan_budget() {
    let mut cfg = minimal_config();
    cfg.compiler.compile_plan_budget_bytes = "0".into();
    let err = validate(&mut cfg, Path::new("."));
    assert!(matches!(&err, Err(ConfigError::Invalid(s)) if s.contains("compile_plan_budget_bytes")));
}

#[test]
fn rejects_unparsable_compile_plan_budget() {
    let mut cfg = minimal_config();
    cfg.compiler.compile_plan_budget_bytes = "lots".into();
    let err = validate(&mut cfg, Path::new("."));
    assert!(err.is_err());
}

#[test]
fn rejects_unparsable_rebalance_window() {
    let mut cfg = minimal_config();
    cfg.compiler.rebalance.window = "every other Sunday".into();
    let err = validate(&mut cfg, Path::new("."));
    assert!(err.is_err());
}

#[test]
fn rejects_explicit_zero_compile_binding_parallelism() {
    let mut cfg = minimal_config();
    cfg.compiler.compile_binding_parallelism = Some(0);
    let err = validate(&mut cfg, Path::new("."));
    assert!(matches!(&err, Err(ConfigError::Invalid(s)) if s.contains("compile_binding_parallelism")));
}

#[test]
fn accepts_unset_compile_binding_parallelism() {
    let mut cfg = minimal_config();
    cfg.compiler.compile_binding_parallelism = None;
    assert!(validate(&mut cfg, Path::new(".")).is_ok());
}

#[test]
fn accepts_compile_binding_parallelism_above_pool_max_size() {
    // previously a hard error; now clamped at compile time, not rejected.
    let mut cfg = minimal_config();
    if let crate::model::SourceBackend::Postgis(pg) = &mut cfg.sources[0].backend {
        pg.pool.max_size = Some(4);
    }
    cfg.compiler.compile_binding_parallelism = Some(64);
    assert!(validate(&mut cfg, Path::new(".")).is_ok());
}

// raster layer coherence ------------------------------------------------

fn raster_layer(name: &str) -> crate::model::Layer {
    use crate::model::{RasterBackend, RasterLayerSpec, RasterSourceBinding};
    let mut l = layer(name);
    l.kind = "raster".into();
    l.raster = Some(RasterLayerSpec {
        source: RasterSourceBinding {
            collection: mars_types::SourceCollectionId::new("osm"),
            backend: RasterBackend::Xyz,
            locator: "https://tile.example/{z}/{x}/{y}.png".into(),
            source_crs: CrsCode::new("EPSG:3857"),
            tile_size: 256,
            max_level: 19,
        },
        opacity: 1.0,
        symbol: None,
    });
    l
}

#[test]
fn accepts_minimal_raster_layer() {
    let mut cfg = minimal_config();
    cfg.layers = vec![raster_layer("osm")];
    validate(&mut cfg, Path::new(".")).expect("raster layer should validate");
}

#[test]
fn rejects_raster_kind_without_raster_block() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    l.raster = None;
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("no raster: block")));
}

#[test]
fn rejects_raster_block_on_vector_kind() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    l.kind = "polygon".into();
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("raster: block but type")));
}

#[test]
fn rejects_raster_layer_with_vector_sources() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    l.sources = vec![binding("ignored")];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("vector sources")));
}

#[test]
fn rejects_raster_layer_with_classes() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    l.classes = vec![class_inline("c", None)];
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("classes")));
}

#[test]
fn rejects_raster_layer_with_label() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    l.label = Some(inline_label("{name}", None));
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("label")));
}

#[test]
fn rejects_raster_opacity_out_of_range() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.opacity = 1.5;
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("opacity")));
}

#[test]
fn rejects_raster_empty_locator() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.locator = "  ".into();
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("locator")));
}

#[test]
fn rejects_raster_zero_tile_size() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.tile_size = 0;
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("tile_size")));
}

#[test]
fn rejects_raster_unsupported_tile_size() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.tile_size = 384;
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("tile_size") && s.contains("384")));
}

#[test]
fn accepts_raster_tile_size_512() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.tile_size = 512;
    }
    cfg.layers = vec![l];
    validate(&mut cfg, Path::new(".")).expect("tile_size 512 should validate");
}

#[test]
fn rejects_raster_unsupported_source_crs() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.source_crs = CrsCode::new("EPSG:4326");
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("source_crs") && s.contains("EPSG:4326")));
}

#[test]
fn rejects_raster_max_level_above_cap() {
    let mut cfg = minimal_config();
    let mut l = raster_layer("osm");
    if let Some(spec) = l.raster.as_mut() {
        spec.source.max_level = 99;
    }
    cfg.layers = vec![l];
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(ref s) if s.contains("max_level") && s.contains("99")));
}

#[test]
fn raster_layer_roundtrips_through_yaml() {
    use crate::model::Layer;
    let mut l = raster_layer("osm");
    l.title = "OSM".into();
    let yaml = serde_yaml_ng::to_string(&l).unwrap();
    let back: Layer = serde_yaml_ng::from_str(&yaml).unwrap();
    assert_eq!(back.kind, "raster");
    let r = back.raster.as_ref().unwrap();
    assert_eq!(r.source.locator, "https://tile.example/{z}/{x}/{y}.png");
    assert_eq!(r.source.collection.as_str(), "osm");
    assert_eq!(r.source.source_crs.as_str(), "EPSG:3857");
    assert_eq!(r.source.tile_size, 256);
    assert_eq!(r.source.max_level, 19);
    assert!((r.opacity - 1.0).abs() < f32::EPSILON);
}

#[test]
fn raster_layer_yaml_applies_defaults() {
    use crate::model::Layer;
    let yaml = r#"
name: osm
type: raster
raster:
  source:
    collection: osm
    locator: "https://tile/{z}/{x}/{y}.png"
    source_crs: "EPSG:3857"
    max_level: 19
"#;
    let l: Layer = serde_yaml_ng::from_str(yaml).unwrap();
    let r = l.raster.expect("raster present");
    assert_eq!(r.source.tile_size, 256, "tile_size default");
    assert!((r.opacity - 1.0).abs() < f32::EPSILON, "opacity default");
}

fn cfg_with_bootstrap(role: &str, schemas: &[&str]) -> crate::model::Config {
    use crate::model::{Bootstrap, ChangeFeed, SourceBackend};
    let mut cfg = minimal_config();
    let pg = match &mut cfg.sources[0].backend {
        SourceBackend::Postgis(pg) => pg,
        _ => unreachable!("minimal_config seeds a postgis backend"),
    };
    pg.change_feed = Some(ChangeFeed {
        kind: "pgoutput".into(),
        publication: Some("mars_pub".into()),
        slot: Some("mars_slot".into()),
        max_slot_wal_keep: None,
        poll_interval: None,
    });
    pg.bootstrap = Some(Bootstrap {
        role: role.into(),
        schemas: schemas.iter().map(|s| (*s).into()).collect(),
    });
    cfg
}

fn postgis_backend_mut(cfg: &mut crate::model::Config) -> &mut crate::model::PostgisBackend {
    match &mut cfg.sources[0].backend {
        crate::model::SourceBackend::Postgis(pg) => pg,
        _ => unreachable!("minimal_config seeds a postgis backend"),
    }
}

#[test]
fn accepts_valid_bootstrap() {
    let mut cfg = cfg_with_bootstrap("mars_replicator", &["public", "geo"]);
    validate(&mut cfg, Path::new(".")).expect("valid bootstrap accepted");
}

#[test]
fn rejects_bootstrap_without_change_feed() {
    let mut cfg = cfg_with_bootstrap("mars_replicator", &["public"]);
    postgis_backend_mut(&mut cfg).change_feed = None;
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(err.to_string().contains("change_feed"));
}

#[test]
fn rejects_bootstrap_with_polling_change_feed() {
    use crate::model::ChangeFeed;
    let mut cfg = cfg_with_bootstrap("mars_replicator", &["public"]);
    postgis_backend_mut(&mut cfg).change_feed = Some(ChangeFeed {
        kind: "polling".into(),
        publication: None,
        slot: None,
        max_slot_wal_keep: None,
        poll_interval: Some("5s".into()),
    });
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(err.to_string().contains("pgoutput"));
}

#[test]
fn rejects_bootstrap_empty_schemas() {
    let mut cfg = cfg_with_bootstrap("mars_replicator", &[]);
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(err.to_string().contains("schemas"));
}

#[test]
fn rejects_bootstrap_bad_identifier() {
    let mut cfg = cfg_with_bootstrap("Mars-Replicator", &["public"]);
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(err.to_string().contains("role"));
}

#[test]
fn rejects_bootstrap_bad_schema_ident() {
    let mut cfg = cfg_with_bootstrap("mars_replicator", &["bad-schema"]);
    let err = validate(&mut cfg, Path::new(".")).unwrap_err();
    assert!(err.to_string().contains("schemas"));
}
