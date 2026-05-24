#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_artifact::FeatureGeom;
use mars_source::AttrValue;
use mars_types::{BindingId, FeatureId, LayerId};
use std::sync::Arc;

fn keyed_row(user_id: u64, kind: &str, key: u64) -> KeyedRow {
    KeyedRow {
        feature: FeatureGeom {
            user_id,
            bbox: [0.0, 0.0, 1.0, 1.0],
            geom: mars_artifact::GeomKind::Point((0.0, 0.0)),
        },
        feature_id: FeatureId::I64(user_id as i64),
        attrs: Arc::new(vec![("kind".into(), AttrValue::String(kind.into()))]),
        geom_bytes_estimate: 16,
        key: HilbertKey::new(key),
        row_fingerprint: user_id,
    }
}

fn layer_with_classes(name: &str, when_exprs: &[Option<&str>]) -> crate::plan::LayerPlan {
    let classes = when_exprs
        .iter()
        .enumerate()
        .map(|(i, w)| crate::plan::ClassPlan {
            name: format!("c{i}"),
            when: w.map(|s| mars_expr::parse(s).unwrap()),
            is_else: false,
            style_ref: format!("{name}__c{i}"),
            label: None,
            fill_passes: Vec::new(),
        })
        .collect();
    crate::plan::LayerPlan {
        layer_id: LayerId::new(name),
        binding_id: BindingId::try_new(name).unwrap(),
        kind: "geom".into(),
        classes,
        label: None,
        label_survival: mars_style::LabelSurvival::Independent,
        dimensions: Vec::new(),
    }
}

#[test]
fn filter_unmatched_rows_drops_rows_that_match_no_layer() {
    let layer = layer_with_classes("roads", &[Some("kind = 'major'")]);
    let layers: Vec<&crate::plan::LayerPlan> = vec![&layer];
    let rows = vec![
        keyed_row(1, "major", 10),
        keyed_row(2, "minor", 20),
        keyed_row(3, "major", 30),
    ];
    let (kept, dropped) = filter_unmatched_rows(rows, &layers);
    assert_eq!(dropped, 1);
    let ids: Vec<u64> = kept.iter().map(|r| r.feature.user_id).collect();
    assert_eq!(ids, vec![1, 3]);
}

#[test]
fn filter_unmatched_rows_keeps_all_when_a_layer_has_no_classes() {
    // a label-only layer (no classes) means we cannot authoritatively
    // drop anything: keep all rows so its labels still emit.
    let label_only = crate::plan::LayerPlan {
        layer_id: LayerId::new("labels"),
        binding_id: BindingId::try_new("labels").unwrap(),
        kind: "geom".into(),
        classes: Vec::new(),
        label: None,
        label_survival: mars_style::LabelSurvival::Independent,
        dimensions: Vec::new(),
    };
    let layers: Vec<&crate::plan::LayerPlan> = vec![&label_only];
    let rows = vec![keyed_row(1, "anything", 10), keyed_row(2, "else", 20)];
    let (kept, dropped) = filter_unmatched_rows(rows, &layers);
    assert_eq!(dropped, 0);
    assert_eq!(kept.len(), 2);
}

#[test]
fn filter_unmatched_rows_keeps_row_that_matches_any_layer() {
    // shared-binding case: layer A matches "major", layer B matches
    // "minor". a row labelled "minor" must survive because B keeps it.
    let a = layer_with_classes("a", &[Some("kind = 'major'")]);
    let b = layer_with_classes("b", &[Some("kind = 'minor'")]);
    let layers: Vec<&crate::plan::LayerPlan> = vec![&a, &b];
    let rows = vec![
        keyed_row(1, "major", 10),
        keyed_row(2, "minor", 20),
        keyed_row(3, "path", 30),
    ];
    let (kept, dropped) = filter_unmatched_rows(rows, &layers);
    assert_eq!(dropped, 1);
    let ids: Vec<u64> = kept.iter().map(|r| r.feature.user_id).collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn filter_unmatched_rows_keeps_all_under_catch_all_class() {
    // a `None` when-clause is the catch-all; assign_class returns Some
    // for it, so no row should be dropped.
    let layer = layer_with_classes("any", &[None]);
    let layers: Vec<&crate::plan::LayerPlan> = vec![&layer];
    let rows = vec![keyed_row(1, "x", 10), keyed_row(2, "y", 20)];
    let (kept, dropped) = filter_unmatched_rows(rows, &layers);
    assert_eq!(dropped, 0);
    assert_eq!(kept.len(), 2);
}
