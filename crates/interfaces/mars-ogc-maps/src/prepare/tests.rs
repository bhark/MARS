#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mars_config::{
    ArtifactCache, ArtifactStore, Artifacts, Band, BindingKind, Compiler, Config, Interfaces, Layer, LayerOws,
    LayerWms, Observability, PostgisBackend, Render, Scales, ServiceMeta, ServiceOp, Source, SourceBackend,
    SourceBinding, SourceId,
};
use mars_types::{CrsCode, DimensionName, DimensionValue, ImageFormat, LayerId};

use super::resolve_get_map;
use crate::parse::{ParsedGetMap, ParsedSubset};
use crate::{OgcMapsConfig, OgcMapsError, OgcMapsLayerPolicy};

fn cfg_with_layers(layers: Vec<Layer>) -> Config {
    Config {
        service: ServiceMeta::default(),
        sources: vec![Source {
            id: SourceId::new("default"),
            native_crs: CrsCode::new("EPSG:25832"),
            backend: SourceBackend::Postgis(PostgisBackend {
                dsn: "memory://".into(),
                change_feed: None,
                pool: Default::default(),
                bootstrap: None,
            }),
        }],
        artifacts: Artifacts {
            store: ArtifactStore {
                kind: "fs".into(),
                endpoint: None,
                bucket: None,
                prefix: None,
                path: Some("/tmp".into()),
                allow_http: false,
                ..Default::default()
            },
            cache: ArtifactCache {
                path: "/tmp".into(),
                max_size: "1GiB".into(),
                trust_path_hash: false,
            },
        },
        scales: Scales {
            bands: vec![Band {
                name: "hi".into(),
                max_denom: 25_000,
            }],
        },
        interfaces: Interfaces::default(),
        tile_matrix_sets: BTreeMap::new(),
        reprojection: Default::default(),
        styles: Default::default(),
        layers,
        observability: Observability::default(),
        render: Render::default(),
        compiler: Compiler::default(),
        tile_export: Vec::new(),
    }
}

fn demo_layer(name: &str) -> Layer {
    Layer {
        name: LayerId::new(name),
        title: name.to_owned(),
        abstract_: String::new(),
        kind: "polygon".into(),
        scale: None,
        group: None,
        bbox: None,
        sources: vec![SourceBinding {
            source: SourceId::new("default"),
            kind: BindingKind::PostgisTable {
                from: format!("public.{name}"),
                geometry_column: "geom".into(),
                dsn: None,
            },
            scale: None,
            band: None,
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
        label_survival: mars_style::LabelSurvival::default(),
        raster: None,
        wms: LayerWms::default(),
        ows: LayerOws::default(),
        template: None,
        dimensions: Vec::new(),
    }
}

fn ogc_cfg() -> OgcMapsConfig {
    OgcMapsConfig {
        enabled: true,
        formats: vec![ImageFormat::Png, ImageFormat::Jpeg],
        default_format: Some(ImageFormat::Png),
        prefer_webp_when_accepted: false,
        max_image_dimension: 8192,
        max_pixels: 16_000_000,
        max_collections: 100,
        max_bbox_coord: 1e9,
        layer_policies: BTreeMap::new(),
        layer_styles: BTreeMap::new(),
        map_cache_max_age_seconds: 3600,
        metadata_cache_max_age_seconds: 300,
    }
}

fn parsed_min(collection: &str) -> ParsedGetMap {
    ParsedGetMap {
        collections: vec![collection.to_owned()],
        style: None,
        bbox: Some("0,0,1000,1000".into()),
        bbox_crs: None,
        crs: Some("EPSG:25832".into()),
        subset: None,
        subset_crs: None,
        filter: None,
        width: Some(256),
        height: Some(256),
        format: Some(ImageFormat::Png),
        transparent: false,
        bgcolor: None,
        dimensions: BTreeMap::new(),
    }
}

#[test]
fn happy_path_builds_render_plan() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let r = resolve_get_map(parsed_min("demo"), &ogc_cfg(), &cfg).unwrap();
    assert_eq!(r.plan.layers, vec![LayerId::new("demo")]);
    assert_eq!(r.plan.width, 256);
    assert_eq!(r.plan.height, 256);
    assert_eq!(r.plan.format, ImageFormat::Png);
    assert_eq!(r.plan.overrides.styles, vec![None]);
}

#[test]
fn unknown_collection_is_not_found() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let err = resolve_get_map(parsed_min("other"), &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::CollectionNotFound(_)));
}

#[test]
fn denied_layer_returns_operation_not_permitted() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.layer_policies
        .insert(LayerId::new("demo"), OgcMapsLayerPolicy { get_map: false });
    let err = resolve_get_map(parsed_min("demo"), &ogc, &cfg).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::OperationNotPermitted {
            op: ServiceOp::OgcMapsGetMap,
            ..
        }
    ));
}

#[test]
fn unknown_style_in_url_returns_style_not_found() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.style = Some("nope".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::StyleNotFound { .. }));
}

#[test]
fn allowed_style_passes_through() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.layer_styles.insert(LayerId::new("demo"), vec!["road_blue".into()]);
    let mut p = parsed_min("demo");
    p.style = Some("road_blue".into());
    let r = resolve_get_map(p, &ogc, &cfg).unwrap();
    assert_eq!(r.plan.overrides.styles, vec![Some("road_blue".to_owned())]);
}

#[test]
fn unsupported_format_returns_406_class() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.formats = vec![ImageFormat::Png];
    let mut p = parsed_min("demo");
    p.format = Some(ImageFormat::Webp);
    let err = resolve_get_map(p, &ogc, &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::UnsupportedMediaType(_)));
}

#[test]
fn missing_width_height_errors() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.width = None;
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::MissingParam("width")));
}

#[test]
fn too_large_dimension_errors() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.max_image_dimension = 512;
    let mut p = parsed_min("demo");
    p.width = Some(1024);
    let err = resolve_get_map(p, &ogc, &cfg).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "width|height",
            ..
        }
    ));
}

#[test]
fn pixel_budget_enforced() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.max_pixels = 100;
    let err = resolve_get_map(parsed_min("demo"), &ogc, &cfg).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "width|height",
            ..
        }
    ));
}

#[test]
fn bbox_crs_differing_from_crs_is_reprojected() {
    // bbox supplied in CRS84 lon/lat over Denmark; render to EPSG:25832 (UTM 32N).
    // we only assert the reprojected bbox is non-degenerate and falls inside the
    // UTM zone's plausible easting/northing range so the test isn't pinned to a
    // specific PROJ release's precision.
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = Some("10,55,11,56".into());
    p.bbox_crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    p.crs = Some("EPSG:25832".into());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    let b = r.plan.bbox;
    assert!(b.max_x > b.min_x && b.max_y > b.min_y);
    // utm 32n easting near 500000 false easting; northing in mid-latitudes
    // measured in millions of metres. wide tolerances keep this proj-agnostic.
    assert!((400_000.0..900_000.0).contains(&b.min_x));
    assert!((400_000.0..900_000.0).contains(&b.max_x));
    assert!((5_000_000.0..7_000_000.0).contains(&b.min_y));
    assert!((5_000_000.0..7_000_000.0).contains(&b.max_y));
}

#[test]
fn bbox_crs_unknown_crs_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox_crs = Some("EPSG:99999999".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    // unknown bbox-crs surfaces as InvalidParam from the resolve_bbox axis_order
    // probe, since axis order is queried before we even reach the transformer.
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "crs" | "bbox-crs",
            ..
        }
    ));
}

#[test]
fn unknown_request_crs_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.crs = Some("EPSG:99999999".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(
        err,
        OgcMapsError::InvalidParam {
            name: "crs" | "bbox-crs",
            ..
        }
    ));
}

// --- subset= -------------------------------------------------------------

fn subset(a: (&str, f64, f64), b: (&str, f64, f64)) -> ParsedSubset {
    ParsedSubset {
        axes: [(a.0.to_owned(), a.1, a.2), (b.0.to_owned(), b.1, b.2)],
    }
}

#[test]
fn subset_geographic_axes_resolve_to_bbox() {
    // CRS84 lon/lat in canonical east/north slots regardless of wire order
    // of Lat/Lon tokens.
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("Lat", 55.0, 56.0), ("Lon", 10.0, 11.0)));
    p.crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    let b = r.plan.bbox;
    assert_eq!((b.min_x, b.min_y, b.max_x, b.max_y), (10.0, 55.0, 11.0, 56.0));
}

#[test]
fn subset_projected_axes_resolve_to_bbox() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("E", 500_000.0, 600_000.0), ("N", 6_100_000.0, 6_200_000.0)));
    p.crs = Some("EPSG:25832".into());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    let b = r.plan.bbox;
    assert_eq!(
        (b.min_x, b.min_y, b.max_x, b.max_y),
        (500_000.0, 6_100_000.0, 600_000.0, 6_200_000.0)
    );
}

#[test]
fn subset_with_subset_crs_reprojects() {
    // subset axes in CRS84 lon/lat over Denmark; render to EPSG:25832. exercises
    // the same reproject_bbox helper as the bbox-crs path.
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("Lat", 55.0, 56.0), ("Lon", 10.0, 11.0)));
    p.subset_crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    p.crs = Some("EPSG:25832".into());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    let b = r.plan.bbox;
    assert!(b.max_x > b.min_x && b.max_y > b.min_y);
    assert!((400_000.0..900_000.0).contains(&b.min_x));
    assert!((5_000_000.0..7_000_000.0).contains(&b.min_y));
}

#[test]
fn subset_and_bbox_mutually_exclusive_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.subset = Some(subset(("Lat", 55.0, 56.0), ("Lon", 10.0, 11.0)));
    // p.bbox stays Some from parsed_min
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_unknown_axis_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("Bogus", 0.0, 1.0), ("Lon", 10.0, 11.0)));
    p.crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_duplicate_direction_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("Lat", 55.0, 56.0), ("Latitude", 57.0, 58.0)));
    p.crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn subset_low_ge_high_returns_400() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.bbox = None;
    p.subset = Some(subset(("Lat", 56.0, 56.0), ("Lon", 10.0, 11.0)));
    p.crs = Some("http://www.opengis.net/def/crs/OGC/1.3/CRS84".into());
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "subset", .. }));
}

#[test]
fn filter_threads_into_per_request_overrides() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.filter = Some(mars_expr::cql2::parse_cql2_text("category = 'road'").unwrap());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    assert!(r.plan.overrides.filter.is_some());
}

#[test]
fn bbox_crs_reprojected_out_of_bound_returns_400() {
    // crossing the north pole in EPSG:4326 reprojects to web mercator northings
    // beyond the projection's normal domain. with a sane max_bbox_coord cap the
    // post-transform magnitude check fires and surfaces as InvalidParam("bbox-crs").
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut ogc = ogc_cfg();
    ogc.max_bbox_coord = 5e7; // ~earth circumference; rejects the huge polar northing
    let mut p = parsed_min("demo");
    p.bbox = Some("89,0,90,1".into());
    p.bbox_crs = Some("EPSG:4326".into());
    p.crs = Some("EPSG:3857".into());
    let err = resolve_get_map(p, &ogc, &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::InvalidParam { name: "bbox-crs", .. }));
}

#[test]
fn transparent_true_yields_no_background() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.transparent = true;
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    assert!(r.plan.overrides.background.is_none());
}

#[test]
fn opaque_with_no_bgcolor_defaults_to_white() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let r = resolve_get_map(parsed_min("demo"), &ogc_cfg(), &cfg).unwrap();
    assert_eq!(
        r.plan.overrides.background,
        Some(mars_style::Colour::rgb(0xff, 0xff, 0xff))
    );
}

#[test]
fn dimensions_thread_into_render_plan() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.dimensions
        .insert(DimensionName::Time, DimensionValue::Instant(1_700_000_000_000));
    p.dimensions
        .insert(DimensionName::Elevation, DimensionValue::number(120.0).unwrap());
    p.dimensions
        .insert(DimensionName::Custom("band".into()), DimensionValue::Text("ir".into()));
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    assert_eq!(r.plan.overrides.dimensions.len(), 3);
    assert_eq!(
        r.plan.overrides.dimensions.get(&DimensionName::Time),
        Some(&DimensionValue::Instant(1_700_000_000_000))
    );
}

#[test]
fn too_many_collections_returns_too_many_collections() {
    let cfg = cfg_with_layers(vec![demo_layer("a"), demo_layer("b"), demo_layer("c")]);
    let mut ogc = ogc_cfg();
    ogc.max_collections = 2;
    let mut p = parsed_min("a");
    p.collections = vec!["a".into(), "b".into(), "c".into()];
    let err = resolve_get_map(p, &ogc, &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::TooManyCollections { got: 3, max: 2 }));
}

#[test]
fn multi_collection_resolves_layers_in_wire_order() {
    let cfg = cfg_with_layers(vec![demo_layer("a"), demo_layer("b"), demo_layer("c")]);
    let mut p = parsed_min("a");
    p.collections = vec!["c".into(), "a".into(), "b".into()];
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    assert_eq!(
        r.plan.layers,
        vec![LayerId::new("c"), LayerId::new("a"), LayerId::new("b")],
    );
    assert_eq!(r.plan.overrides.styles.len(), 3);
    assert!(r.plan.overrides.styles.iter().all(Option::is_none));
}

#[test]
fn missing_collection_in_multi_set_is_not_found() {
    let cfg = cfg_with_layers(vec![demo_layer("a"), demo_layer("b")]);
    let mut p = parsed_min("a");
    p.collections = vec!["a".into(), "ghost".into(), "b".into()];
    let err = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap_err();
    assert!(matches!(err, OgcMapsError::CollectionNotFound(ref n) if n == "ghost"));
}

#[test]
fn dataset_style_applied_to_every_collection() {
    let cfg = cfg_with_layers(vec![demo_layer("a"), demo_layer("b")]);
    let mut ogc = ogc_cfg();
    ogc.layer_styles.insert(LayerId::new("a"), vec!["shared".into()]);
    ogc.layer_styles.insert(LayerId::new("b"), vec!["shared".into()]);
    let mut p = parsed_min("a");
    p.collections = vec!["a".into(), "b".into()];
    p.style = Some("shared".into());
    let r = resolve_get_map(p, &ogc, &cfg).unwrap();
    assert_eq!(
        r.plan.overrides.styles,
        vec![Some("shared".to_owned()), Some("shared".to_owned())],
    );
}

#[test]
fn dataset_style_missing_on_one_collection_is_style_not_found() {
    let cfg = cfg_with_layers(vec![demo_layer("a"), demo_layer("b")]);
    let mut ogc = ogc_cfg();
    ogc.layer_styles.insert(LayerId::new("a"), vec!["shared".into()]);
    // b lacks the style
    let mut p = parsed_min("a");
    p.collections = vec!["a".into(), "b".into()];
    p.style = Some("shared".into());
    let err = resolve_get_map(p, &ogc, &cfg).unwrap_err();
    assert!(
        matches!(err, OgcMapsError::StyleNotFound { ref collection, ref style } if collection == "b" && style == "shared"),
    );
}

#[test]
fn default_crs_is_crs84() {
    let cfg = cfg_with_layers(vec![demo_layer("demo")]);
    let mut p = parsed_min("demo");
    p.crs = None;
    p.bbox = Some("-180,-90,180,90".into());
    let r = resolve_get_map(p, &ogc_cfg(), &cfg).unwrap();
    assert_eq!(r.plan.crs.as_str(), super::get_map::CRS84_URI);
}
