#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use mars_config::{BindingKind, Class, ClassStyle, Layer, LayerOws, LayerWms, ScaleWindow, SourceBinding, SourceId};
use mars_style::LabelSurvival;
use mars_types::{DimensionName, DimensionValue, LayerDimensionMetadata, LayerId};

use super::extents::{
    TRS_ISO8601_GREGORIAN_UTC, derive_custom_extents, derive_temporal_extent, dynamic_extent, numeric_interval_extent,
};
use super::links::opt_nonempty;
use super::pagination::{DEFAULT_LIMIT, MAX_LIMIT, clamp_limit, collections_self_href};
use super::styles::styles_for_layer;

// --- pagination ------------------------------------------------------

#[test]
fn clamp_limit_uses_default_when_absent() {
    assert_eq!(clamp_limit(None), DEFAULT_LIMIT);
}

#[test]
fn clamp_limit_passes_through_in_range() {
    assert_eq!(clamp_limit(Some(25)), 25);
}

#[test]
fn clamp_limit_floors_zero_to_one() {
    assert_eq!(clamp_limit(Some(0)), 1);
}

#[test]
fn clamp_limit_caps_at_max() {
    assert_eq!(clamp_limit(Some(u32::MAX)), MAX_LIMIT);
}

#[test]
fn collections_self_href_canonicalises_default_page() {
    assert_eq!(
        collections_self_href("https://h/ogc/maps", DEFAULT_LIMIT, 0),
        "https://h/ogc/maps/collections"
    );
}

#[test]
fn collections_self_href_emits_query_when_offset_nonzero() {
    assert_eq!(
        collections_self_href("https://h/ogc/maps", DEFAULT_LIMIT, 10),
        "https://h/ogc/maps/collections?limit=10&offset=10"
    );
}

#[test]
fn collections_self_href_emits_query_when_limit_non_default() {
    assert_eq!(
        collections_self_href("https://h/ogc/tiles", 50, 0),
        "https://h/ogc/tiles/collections?limit=50&offset=0"
    );
}

// --- links / text helpers --------------------------------------------

#[test]
fn opt_nonempty_returns_none_for_empty_string() {
    assert_eq!(opt_nonempty(""), None);
}

#[test]
fn opt_nonempty_returns_owned_for_nonempty_string() {
    assert_eq!(opt_nonempty("hello"), Some("hello".to_owned()));
}

// --- styles ----------------------------------------------------------

fn layer_with_classes(classes: Vec<Class>) -> Layer {
    Layer {
        name: LayerId::new("l"),
        title: String::new(),
        abstract_: String::new(),
        kind: "polygon".into(),
        scale: None::<ScaleWindow>,
        group: None,
        bbox: None,
        sources: vec![SourceBinding {
            source: SourceId::new("default"),
            kind: BindingKind::PostgisTable {
                from: "public.t".into(),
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
        classes,
        label: None,
        label_survival: LabelSurvival::default(),
        raster: None,
        wms: LayerWms::default(),
        ows: LayerOws::default(),
        template: None,
        dimensions: Vec::new(),
    }
}

fn class_ref(style: &str) -> Class {
    Class {
        name: format!("c_{style}"),
        title: String::new(),
        when: None,
        scale: None,
        style: ClassStyle::Ref { name: style.to_owned() },
        label: None,
        is_else: false,
    }
}

#[test]
fn styles_for_layer_is_empty_when_no_classes() {
    let l = layer_with_classes(vec![]);
    assert!(styles_for_layer(&l).is_empty());
}

#[test]
fn styles_for_layer_dedupes_in_declared_order() {
    let l = layer_with_classes(vec![
        class_ref("road_red"),
        class_ref("road_blue"),
        class_ref("road_red"),
    ]);
    assert_eq!(styles_for_layer(&l), vec!["road_red", "road_blue"]);
}

#[test]
fn styles_for_layer_skips_inline_styles() {
    use mars_style::Style;
    let mut l = layer_with_classes(vec![class_ref("named")]);
    l.classes.push(Class {
        name: "inline".into(),
        title: String::new(),
        when: None,
        scale: None,
        style: ClassStyle::Inline(Box::<Style>::default()),
        label: None,
        is_else: false,
    });
    assert_eq!(styles_for_layer(&l), vec!["named"]);
}

// --- extents ---------------------------------------------------------

fn meta_with(axes: Vec<(DimensionName, Vec<DimensionValue>)>) -> LayerDimensionMetadata {
    let mut buckets = BTreeMap::new();
    for (name, vals) in axes {
        let set: BTreeSet<DimensionValue> = vals.into_iter().collect();
        buckets.insert(name, set);
    }
    LayerDimensionMetadata {
        dimensions: Vec::new(),
        available_buckets: buckets,
    }
}

#[test]
fn derive_temporal_extent_returns_none_without_time_axis() {
    let m = meta_with(vec![(
        DimensionName::Elevation,
        vec![DimensionValue::number(1.0).unwrap()],
    )]);
    assert!(derive_temporal_extent(&m).is_none());
}

#[test]
fn derive_temporal_extent_returns_none_with_empty_time_buckets() {
    let m = meta_with(vec![(DimensionName::Time, vec![])]);
    assert!(derive_temporal_extent(&m).is_none());
}

#[test]
fn derive_temporal_extent_emits_min_max_interval_with_default_trs() {
    let m = meta_with(vec![(
        DimensionName::Time,
        vec![
            DimensionValue::Instant(1_735_689_600_000),
            DimensionValue::Instant(1_780_617_600_000),
        ],
    )]);
    let te = derive_temporal_extent(&m).unwrap();
    let interval = &te.interval[0];
    assert_eq!(interval[0].as_deref(), Some("2025-01-01T00:00:00Z"));
    assert_eq!(interval[1].as_deref(), Some("2026-06-05T00:00:00Z"));
    assert_eq!(te.trs.as_deref(), Some(TRS_ISO8601_GREGORIAN_UTC));
}

#[test]
fn numeric_interval_extent_yields_empty_for_non_numeric() {
    let mut s: BTreeSet<DimensionValue> = BTreeSet::new();
    s.insert(DimensionValue::Text("a".into()));
    let ext = numeric_interval_extent(&s);
    assert!(ext.interval.is_none());
    assert!(ext.values.is_none());
}

#[test]
fn numeric_interval_extent_emits_min_max() {
    let mut s: BTreeSet<DimensionValue> = BTreeSet::new();
    s.insert(DimensionValue::number(10.0).unwrap());
    s.insert(DimensionValue::number(120.5).unwrap());
    let ext = numeric_interval_extent(&s);
    let iv = ext.interval.unwrap();
    assert_eq!(iv[0].as_deref(), Some("10"));
    assert_eq!(iv[1].as_deref(), Some("120.5"));
}

#[test]
fn dynamic_extent_uses_interval_when_all_numeric() {
    let mut s: BTreeSet<DimensionValue> = BTreeSet::new();
    s.insert(DimensionValue::number(1.0).unwrap());
    s.insert(DimensionValue::number(7.0).unwrap());
    let ext = dynamic_extent(&s);
    assert!(ext.interval.is_some());
    assert!(ext.values.is_none());
}

#[test]
fn dynamic_extent_uses_values_for_text() {
    let mut s: BTreeSet<DimensionValue> = BTreeSet::new();
    s.insert(DimensionValue::Text("ir".into()));
    s.insert(DimensionValue::Text("rgb".into()));
    let ext = dynamic_extent(&s);
    let vals = ext.values.unwrap();
    let strs: Vec<&str> = vals.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(strs, vec!["ir", "rgb"]);
    assert!(ext.interval.is_none());
}

#[test]
fn derive_custom_extents_emits_elevation_interval() {
    let m = meta_with(vec![(
        DimensionName::Elevation,
        vec![
            DimensionValue::number(0.0).unwrap(),
            DimensionValue::number(500.0).unwrap(),
        ],
    )]);
    let out = derive_custom_extents(&m);
    assert!(out.contains_key("elevation"));
    let iv = out["elevation"].interval.clone().unwrap();
    assert_eq!(iv[0].as_deref(), Some("0"));
    assert_eq!(iv[1].as_deref(), Some("500"));
}

#[test]
fn derive_custom_extents_skips_time_axis() {
    let m = meta_with(vec![(DimensionName::Time, vec![DimensionValue::Instant(0)])]);
    assert!(derive_custom_extents(&m).is_empty());
}

#[test]
fn derive_custom_extents_skips_empty_axes() {
    let m = meta_with(vec![(DimensionName::Custom("band".into()), vec![])]);
    assert!(derive_custom_extents(&m).is_empty());
}

#[test]
fn derive_custom_extents_emits_custom_text_values() {
    let m = meta_with(vec![(
        DimensionName::Custom("band".into()),
        vec![DimensionValue::Text("ir".into()), DimensionValue::Text("rgb".into())],
    )]);
    let out = derive_custom_extents(&m);
    let vals = out["band"].values.clone().unwrap();
    let strs: Vec<&str> = vals.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(strs, vec!["ir", "rgb"]);
}
