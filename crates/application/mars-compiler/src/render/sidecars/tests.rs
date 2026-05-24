#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_artifact::FeatureGeom;
use mars_source::AttrValue;
use mars_types::{BindingId, FeatureId, HilbertKey, LayerId};
use std::sync::Arc;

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

fn label_plan(style_ref: &str) -> crate::plan::LayerLabelPlan {
    crate::plan::LayerLabelPlan {
        style_ref: style_ref.into(),
        style: mars_style::LabelStyle {
            font_family: "DejaVu Sans".into(),
            font_size: 12.0.into(),
            fill: mars_style::Colour::rgb(0, 0, 0),
            halo: None,
            priority: 0,
            min_distance: 0.0,
            position: mars_style::AnchorPosition::default(),
            offset_px: (0.0, 0.0),
            angle: None,
            partials: false,
            force: false,
            wrap_width: None,
            align: mars_style::TextAlign::default(),
            line_spacing: 1.0,
        },
        text: mars_expr::parse_template("{name}").unwrap(),
        placement: mars_style::Placement::Point,
    }
}

#[test]
fn style_refs_layout_geom_then_class_labels_then_layer_label() {
    // shape: 3 classes; class 0 and class 2 have per-class labels; layer
    // has a fallback label. expected style_refs order:
    // [geom0, geom1, geom2, classlabel0, classlabel2, layerlabel].
    let mut layer = layer_with_classes("vejnavne", &[Some("kind = 'major'"), None, None]);
    layer.classes[0].label = Some(label_plan("vejnavne__major__label"));
    layer.classes[2].label = Some(label_plan("vejnavne__other__label"));
    layer.label = Some(label_plan("vejnavne__label"));

    let refs = build_layer_style_refs(&layer).unwrap();
    assert_eq!(
        refs.style_refs_full,
        vec![
            "vejnavne__c0".to_string(),
            "vejnavne__c1".to_string(),
            "vejnavne__c2".to_string(),
            "vejnavne__major__label".to_string(),
            "vejnavne__other__label".to_string(),
            "vejnavne__label".to_string(),
        ]
    );
    assert_eq!(refs.class_label_indices, vec![Some(3), None, Some(4)]);
    assert_eq!(refs.layer_label_index, Some(5));
}

#[test]
fn style_refs_layout_no_labels_omits_label_slots() {
    let layer = layer_with_classes("roads", &[Some("kind = 'main'"), None]);
    let refs = build_layer_style_refs(&layer).unwrap();
    assert_eq!(
        refs.style_refs_full,
        vec!["roads__c0".to_string(), "roads__c1".to_string()]
    );
    assert_eq!(refs.class_label_indices, vec![None, None]);
    assert_eq!(refs.layer_label_index, None);
}

#[test]
fn style_refs_layout_only_layer_label_keeps_today_layout() {
    // pre-existing shape: classes have no labels, only the layer does.
    // the layer-label idx must still equal classes.len() (today's
    // invariant) so existing label sidecars decode unchanged.
    let mut layer = layer_with_classes("a", &[Some("k = '1'"), Some("k = '2'")]);
    layer.label = Some(label_plan("a__label"));
    let refs = build_layer_style_refs(&layer).unwrap();
    assert_eq!(refs.style_refs_full.len(), 3);
    assert_eq!(refs.class_label_indices, vec![None, None]);
    assert_eq!(refs.layer_label_index, Some(2));
}

fn categorize_fill_expr() -> mars_style::FillSpec {
    // categorize(value, 100, "#ff0000", "#0000ff") -> red when value < 100,
    // blue otherwise. mirrors the plan's fixture for B2.
    let value_expr = mars_expr::parse_value("value").unwrap();
    mars_style::FillSpec::Computed(mars_expr::ValueExpr::Categorize {
        value: Box::new(value_expr),
        breaks: vec![(
            mars_expr::Literal::Int(100),
            mars_expr::Literal::String("#ff0000".into()),
        )],
        default: mars_expr::Literal::String("#0000ff".into()),
    })
}

fn row_with(user_id: u64, value: i64) -> KeyedRow {
    KeyedRow {
        feature: FeatureGeom {
            user_id,
            bbox: [0.0, 0.0, 1.0, 1.0],
            geom: mars_artifact::GeomKind::Point((0.0, 0.0)),
        },
        feature_id: FeatureId::I64(user_id as i64),
        attrs: Arc::new(vec![("value".into(), AttrValue::Int(value))]),
        geom_bytes_estimate: 16,
        key: HilbertKey::new(user_id),
        row_fingerprint: user_id,
    }
}

#[test]
fn resolve_computed_fill_categorize_picks_default_above_threshold() {
    let mut layer = layer_with_classes("c", &[None]);
    layer.classes[0].fill_passes = vec![Some(categorize_fill_expr())];
    let row = row_with(1, 200);
    let attrs = crate::class_eval::RowAttrs::new(row.attrs.as_ref());
    let rgba = super::resolve_computed_fill(&layer, &layer.classes[0], &attrs, row.feature.user_id)
        .unwrap()
        .unwrap();
    // categorize: value=200 >= 100 → fall-through default "#0000ff" (blue).
    // wait: the categorize semantics: "return the first output o_i whose
    // threshold satisfies `value < t_i`". value=200 fails (200 < 100), so
    // we fall through to default = blue.
    assert_eq!(rgba, [0x00, 0x00, 0xff, 0xff]);
}

#[test]
fn resolve_computed_fill_categorize_picks_break_below_threshold() {
    let mut layer = layer_with_classes("c", &[None]);
    layer.classes[0].fill_passes = vec![Some(categorize_fill_expr())];
    let row = row_with(2, 50);
    let attrs = crate::class_eval::RowAttrs::new(row.attrs.as_ref());
    let rgba = super::resolve_computed_fill(&layer, &layer.classes[0], &attrs, row.feature.user_id)
        .unwrap()
        .unwrap();
    // value=50 < 100 → red
    assert_eq!(rgba, [0xff, 0x00, 0x00, 0xff]);
}

#[test]
fn resolve_computed_fill_returns_none_for_literal_only_class() {
    let mut layer = layer_with_classes("c", &[None]);
    layer.classes[0].fill_passes = vec![Some(mars_style::FillSpec::Literal(mars_style::FillPaint::Solid(
        mars_style::Colour::rgb(1, 2, 3),
    )))];
    let row = row_with(1, 0);
    let attrs = crate::class_eval::RowAttrs::new(row.attrs.as_ref());
    let out = super::resolve_computed_fill(&layer, &layer.classes[0], &attrs, row.feature.user_id).unwrap();
    assert!(out.is_none());
}

#[test]
fn resolve_computed_fill_rejects_two_computed_passes() {
    let mut layer = layer_with_classes("c", &[None]);
    layer.classes[0].fill_passes = vec![Some(categorize_fill_expr()), Some(categorize_fill_expr())];
    let row = row_with(1, 0);
    let attrs = crate::class_eval::RowAttrs::new(row.attrs.as_ref());
    let err = super::resolve_computed_fill(&layer, &layer.classes[0], &attrs, row.feature.user_id).unwrap_err();
    assert!(matches!(err, CompilerError::ComputedFillMultiPass { .. }));
}

#[test]
fn computed_fill_sidecar_byte_layout_matches_codec() {
    // accumulate two computed fills, encode via add_computed_fill, decode,
    // assert the (slot, rgba) pairs round-trip exactly.
    let layer = {
        let mut l = layer_with_classes("c", &[None]);
        l.classes[0].fill_passes = vec![Some(categorize_fill_expr())];
        l
    };
    let class = &layer.classes[0];

    let mut accum: Vec<(u32, [u8; 4])> = Vec::new();
    for (slot, val) in [(0u32, 50i64), (1, 200)] {
        let row = row_with(u64::from(slot), val);
        let attrs = crate::class_eval::RowAttrs::new(row.attrs.as_ref());
        let rgba = super::resolve_computed_fill(&layer, class, &attrs, row.feature.user_id)
            .unwrap()
            .unwrap();
        accum.push((slot, rgba));
    }
    assert_eq!(
        accum,
        vec![(0, [0xff, 0x00, 0x00, 0xff]), (1, [0x00, 0x00, 0xff, 0xff])]
    );
    let bytes = mars_artifact::encode_computed_fill(&accum).unwrap();
    let back = mars_artifact::decode_computed_fill(&bytes).unwrap();
    assert_eq!(back, accum);
}
