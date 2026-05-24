#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use mars_artifact::{
    ArtifactKind, ArtifactWriter, AttrValue, FeatureGeom, GeomKind, SpatialIndexBuilder, compute_content_hash,
    encode_row,
};
use mars_observability::Metrics;
use mars_render_port::DrawOp;
use mars_style::{Colour, FillPaint, FillSpec, Style, Stylesheet};
use mars_types::{
    Bbox, BindingId, BindingMetadata, CrsCode, DecimationLevel, DimensionTuple, HilbertKey, ImageFormat, LayerId,
    PageEntry, PageId, PageKey,
};

fn test_metrics() -> Metrics {
    Metrics::new().expect("metrics registry")
}

fn solid(r: u8, g: u8, b: u8) -> Style {
    Style {
        fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgba(r, g, b, 0xff)))),
        ..Default::default()
    }
}

// builds page bytes (spatial index + geometry) for a single 10x10 polygon
// and a class sidecar that maps the slot to one style ref name.
fn build_single_feature_page(style_ref: &str) -> (Bytes, Bytes, Bbox) {
    let feat = FeatureGeom {
        user_id: 1,
        bbox: [0.0, 0.0, 10.0, 10.0],
        geom: GeomKind::Polygon(vec![vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [0.0, 0.0],
        ]]),
    };
    let mut spatial = SpatialIndexBuilder::new(mars_artifact::DEFAULT_NODE_SIZE).unwrap();
    spatial.add(0, feat.bbox);
    let spatial_bytes = spatial.finish().unwrap();
    let mut writer = ArtifactWriter::new(ArtifactKind::Source);
    let page_bbox = Bbox::new(0.0, 0.0, 10.0, 10.0);
    writer
        .add_spatial_index(spatial_bytes)
        .add_geometry_payload(vec![feat])
        .set_bbox(page_bbox)
        .set_feature_count(1);
    let page_bytes = writer.finish().unwrap();

    let mut writer = ArtifactWriter::new(ArtifactKind::Layer);
    writer
        .add_class_assignment(&[(0u32, 0u16)])
        .add_style_refs(&[style_ref.to_string()])
        .set_bbox(page_bbox);
    let class_bytes = writer.finish().unwrap();
    (page_bytes, class_bytes, page_bbox)
}

fn render_plan_for(bbox: Bbox) -> mars_render_plan::RenderPlan {
    mars_render_plan::RenderPlan {
        layers: vec![LayerId::new("L")],
        bbox,
        width: 64,
        height: 64,
        crs: CrsCode::new("EPSG:25832"),
        format: ImageFormat::Png,
        scale_pixel_size_m: mars_render_plan::OGC_STANDARDIZED_PIXEL_SIZE_M,
        overrides: mars_render_plan::PerRequestOverrides::default(),
    }
}

fn binding_meta(bbox: Bbox) -> BindingMetadata {
    BindingMetadata {
        binding_id: BindingId::try_new("b").unwrap(),
        source_table: "public.x".into(),
        native_crs: CrsCode::new("EPSG:25832"),
        feature_count_total: 1,
        combined_bbox: bbox,
        levels: vec![mars_types::LevelMetadata {
            level: DecimationLevel::new(0),
            vertex_tolerance_m: 0.0,
            geometry_min_size_m: 0.0,
            label_min_priority: 0,
            page_count: 1,
            hilbert_range_table: vec![(HilbertKey::new(0), HilbertKey::new(u64::MAX), PageId::new(1))],
        }],
        page_membership_sidecar: None,
        cycles_since_reconcile: 0,
        last_reconcile_at: None,
        attribute_schemas: Vec::new(),
        feature_id_kind: mars_types::FeatureIdKind::I64,
    }
}

fn page_entry(bbox: Bbox, page_bytes: &Bytes) -> PageEntry {
    PageEntry {
        key: PageKey {
            binding_id: BindingId::try_new("b").unwrap(),
            level: DecimationLevel::new(0),
            dim_tuple: DimensionTuple::empty(),
            page_id: PageId::new(1),
        },
        content_hash: compute_content_hash(page_bytes),
        spatial_bbox: bbox,
        hilbert_range: (HilbertKey::new(0), HilbertKey::new(u64::MAX)),
        feature_count: 1,
        size_bytes: page_bytes.len() as u64,
    }
}

#[test]
fn multi_pass_entry_emits_one_drawop_per_pass_in_declared_order() {
    let (page_bytes, class_bytes, bbox) = build_single_feature_page("stack");
    let mut ss = Stylesheet::default();
    let red = solid(0xff, 0, 0);
    let green = solid(0, 0xff, 0);
    let blue = solid(0, 0, 0xff);
    ss.geometry.insert(
        "stack".into(),
        Arc::from(vec![red.clone(), green.clone(), blue.clone()]),
    );

    let plan = render_plan_for(bbox);
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);
    let class_h = compute_content_hash(&class_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();

    assert_eq!(decoded.ops.len(), 3, "expected one drawop per declared pass");
    // declared order: red, green, blue. each DrawOp::Path carries the
    // per-pass style; check the fill colour to confirm ordering.
    let pass_fills: Vec<Colour> = decoded
        .ops
        .iter()
        .map(|op| match op {
            DrawOp::Path { style, .. } => match style.fill.as_ref().expect("fill set") {
                FillSpec::Literal(FillPaint::Solid(c)) => *c,
                _ => panic!("expected solid fill"),
            },
            _ => panic!("expected path op"),
        })
        .collect();
    assert_eq!(pass_fills[0], Colour::rgba(0xff, 0, 0, 0xff));
    assert_eq!(pass_fills[1], Colour::rgba(0, 0xff, 0, 0xff));
    assert_eq!(pass_fills[2], Colour::rgba(0, 0, 0xff, 0xff));
}

#[test]
fn single_pass_entry_emits_one_drawop() {
    let (page_bytes, class_bytes, bbox) = build_single_feature_page("solo");
    let mut ss = Stylesheet::default();
    ss.geometry
        .insert("solo".into(), Arc::from(vec![solid(0x10, 0x20, 0x30)]));

    let plan = render_plan_for(bbox);
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);
    let class_h = compute_content_hash(&class_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    assert_eq!(decoded.ops.len(), 1);
}

#[test]
fn min_feature_size_gate_drops_pass_below_threshold() {
    // 10x10 metre feature rendered into a 64-px canvas covering 1000x1000
    // metres -> pixel extent 0.64, below an 8 px threshold.
    let (page_bytes, class_bytes, _bbox) = build_single_feature_page("gated");
    let view = Bbox::new(0.0, 0.0, 1000.0, 1000.0);
    let mut ss = Stylesheet::default();
    let mut gated = solid(0, 0, 0);
    gated.min_feature_size_px = Some(8.0);
    let always = solid(0xff, 0xff, 0xff);
    ss.geometry.insert("gated".into(), Arc::from(vec![always, gated]));

    let plan = render_plan_for(view);
    let meta = binding_meta(view);
    let pe = page_entry(view, &page_bytes);
    let class_h = compute_content_hash(&class_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    // gated pass dropped; unconditional pass survives.
    assert_eq!(decoded.ops.len(), 1);
}

// build a page with N small polygons placed on a 100x100 grid and an
// attributes section binding each feature to a numeric `kind` column. paired
// with a class sidecar pointing every feature at the same style ref so the
// only thing FILTER touches is the slot list.
fn build_multi_attr_page(style_ref: &str, n: u32) -> (Bytes, Bytes, Bbox) {
    let mut feats = Vec::with_capacity(n as usize);
    let mut spatial = SpatialIndexBuilder::new(mars_artifact::DEFAULT_NODE_SIZE).unwrap();
    for i in 0..n {
        let x0 = f32::from(i as u16) * 10.0;
        let bbox = [x0, 0.0, x0 + 5.0, 5.0];
        spatial.add(i, bbox);
        feats.push(FeatureGeom {
            user_id: u64::from(i + 1),
            bbox,
            geom: GeomKind::Polygon(vec![vec![
                [x0.into(), 0.0],
                [(x0 + 5.0).into(), 0.0],
                [(x0 + 5.0).into(), 5.0],
                [x0.into(), 5.0],
                [x0.into(), 0.0],
            ]]),
        });
    }
    let spatial_bytes = spatial.finish().unwrap();
    let attr_rows: Vec<(u32, Vec<u8>)> = (0..n)
        .map(|i| {
            let bytes = encode_row(&[("kind".to_string(), AttrValue::Int(i64::from(i)))]).unwrap();
            (i, bytes.to_vec())
        })
        .collect();
    let mut writer = ArtifactWriter::new(ArtifactKind::Source);
    let page_bbox = Bbox::new(0.0, 0.0, f64::from(n) * 10.0, 10.0);
    writer
        .add_spatial_index(spatial_bytes)
        .add_geometry_payload(feats)
        .add_attributes(attr_rows)
        .set_bbox(page_bbox)
        .set_feature_count(n as u64);
    let page_bytes = writer.finish().unwrap();

    let mut class_writer = ArtifactWriter::new(ArtifactKind::Layer);
    let assignments: Vec<(u32, u16)> = (0..n).map(|i| (i, 0u16)).collect();
    class_writer
        .add_class_assignment(&assignments)
        .add_style_refs(&[style_ref.to_string()])
        .set_bbox(page_bbox);
    let class_bytes = class_writer.finish().unwrap();
    (page_bytes, class_bytes, page_bbox)
}

fn decode_with_filter(filter: Option<mars_expr::Expr>, n: u32) -> DecodedPage {
    let (page_bytes, class_bytes, bbox) = build_multi_attr_page("f", n);
    let mut ss = Stylesheet::default();
    ss.geometry.insert("f".into(), Arc::from(vec![solid(0x10, 0x20, 0x30)]));
    let mut plan = render_plan_for(bbox);
    plan.overrides.filter = filter;
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);
    let class_h = compute_content_hash(&class_bytes);
    decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap()
}

#[test]
fn filter_none_emits_all_features() {
    let decoded = decode_with_filter(None, 4);
    assert_eq!(decoded.ops.len(), 4);
    assert_eq!(decoded.rendered_slots, vec![true; 4]);
}

#[test]
fn filter_drops_non_matching_features() {
    // kind = 1 keeps slot 1, drops 0/2/3.
    let expr = mars_expr::parse("kind = 1").unwrap();
    let decoded = decode_with_filter(Some(expr), 4);
    assert_eq!(decoded.ops.len(), 1);
    assert_eq!(decoded.rendered_slots, vec![false, true, false, false]);
}

#[test]
fn filter_logical_combination_evaluates() {
    // kind >= 1 AND kind < 3 keeps slots 1 and 2.
    let expr = mars_expr::parse("kind >= 1 AND kind < 3").unwrap();
    let decoded = decode_with_filter(Some(expr), 4);
    assert_eq!(decoded.ops.len(), 2);
    assert_eq!(decoded.rendered_slots, vec![false, true, true, false]);
}

#[test]
fn filter_unknown_ident_drops_all_features() {
    // unknown ident under three-valued logic is null; the predicate is
    // never `Bool(true)`, so every slot is dropped.
    let expr = mars_expr::parse("missing_col = 1").unwrap();
    let decoded = decode_with_filter(Some(expr), 4);
    assert!(decoded.ops.is_empty());
    assert_eq!(decoded.rendered_slots, vec![false; 4]);
}

// builds a `ComputedAttrs` sidecar artifact carrying one rgba per slot.
fn build_computed_sidecar(items: &[(u32, [u8; 4])], page_bbox: Bbox) -> Bytes {
    let mut w = ArtifactWriter::new(ArtifactKind::Layer);
    w.add_computed_fill(items).set_bbox(page_bbox);
    w.finish().unwrap()
}

fn computed_style(value: u8) -> Style {
    // the runtime never evaluates the expression; the sidecar is the source
    // of truth. a `Literal` arm keeps the fixture readable.
    let expr = mars_expr::ValueExpr::Literal(mars_expr::Literal::Int(i64::from(value)));
    Style {
        fill: Some(FillSpec::Computed(expr)),
        ..Default::default()
    }
}

#[test]
fn computed_fill_substituted_from_sidecar() {
    let (page_bytes, class_bytes, bbox) = build_single_feature_page("c");
    let mut ss = Stylesheet::default();
    ss.geometry.insert("c".into(), Arc::from(vec![computed_style(0)]));
    let plan = render_plan_for(bbox);
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);
    let computed_bytes = build_computed_sidecar(&[(0u32, [0x12, 0x34, 0x56, 0x78])], bbox);

    let class_h = compute_content_hash(&class_bytes);
    let comp_h = compute_content_hash(&computed_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        Some((&comp_h, computed_bytes)),
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    assert_eq!(decoded.ops.len(), 1);
    let DrawOp::Path { style, .. } = &decoded.ops[0] else {
        panic!("expected path op");
    };
    match style.fill.as_ref().expect("fill set") {
        FillSpec::Literal(FillPaint::Solid(c)) => {
            assert_eq!(*c, Colour::rgba(0x12, 0x34, 0x56, 0x78));
        }
        _ => panic!("computed fill must be substituted to a literal solid"),
    }
}

#[test]
fn literal_fill_unchanged_without_computed_sidecar() {
    // regression guard: B3 must not perturb the literal-fill path. byte-
    // identical to the pre-B3 single-pass test.
    let (page_bytes, class_bytes, bbox) = build_single_feature_page("lit");
    let mut ss = Stylesheet::default();
    ss.geometry
        .insert("lit".into(), Arc::from(vec![solid(0xab, 0xcd, 0xef)]));
    let plan = render_plan_for(bbox);
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);

    let class_h = compute_content_hash(&class_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    let DrawOp::Path { style, .. } = &decoded.ops[0] else {
        panic!("expected path op");
    };
    match style.fill.as_ref().expect("fill set") {
        FillSpec::Literal(FillPaint::Solid(c)) => {
            assert_eq!(*c, Colour::rgba(0xab, 0xcd, 0xef, 0xff));
        }
        _ => panic!("literal fill must remain literal"),
    }
}

#[test]
fn computed_fill_miss_falls_through_to_computed_arm() {
    // sidecar present but missing this slot. fallback contract: keep the
    // `Computed` arm on the resolved style so the renderer's defensive stub
    // (transparent solid) fires, rather than fail closed at decode time.
    let (page_bytes, class_bytes, bbox) = build_single_feature_page("c");
    let mut ss = Stylesheet::default();
    ss.geometry.insert("c".into(), Arc::from(vec![computed_style(0)]));
    let plan = render_plan_for(bbox);
    let meta = binding_meta(bbox);
    let pe = page_entry(bbox, &page_bytes);
    // empty sidecar: no entry for slot 0.
    let computed_bytes = build_computed_sidecar(&[], bbox);

    let class_h = compute_content_hash(&class_bytes);
    let comp_h = compute_content_hash(&computed_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        Some((&comp_h, computed_bytes)),
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    assert_eq!(decoded.ops.len(), 1);
    let DrawOp::Path { style, .. } = &decoded.ops[0] else {
        panic!("expected path op");
    };
    assert!(
        matches!(style.fill.as_ref(), Some(FillSpec::Computed(_))),
        "missing slot must leave the computed arm in place for the renderer stub to handle"
    );
}

#[test]
fn min_feature_size_gate_keeps_pass_above_threshold() {
    // 10x10 metre feature rendered into a 64-px canvas covering 20x20
    // metres -> pixel extent 32, above a 4 px threshold.
    let (page_bytes, class_bytes, _bbox) = build_single_feature_page("gated");
    let view = Bbox::new(0.0, 0.0, 20.0, 20.0);
    let mut ss = Stylesheet::default();
    let mut gated = solid(0, 0, 0);
    gated.min_feature_size_px = Some(4.0);
    ss.geometry.insert("gated".into(), Arc::from(vec![gated]));

    let plan = render_plan_for(view);
    let meta = binding_meta(view);
    let pe = page_entry(view, &page_bytes);
    let class_h = compute_content_hash(&class_bytes);
    let decoded = decode_page_to_ops(
        page_bytes,
        Some((&class_h, class_bytes)),
        None,
        &pe,
        &plan,
        &meta,
        &LayerId::new("L"),
        &ss,
        true,
        &[true],
        0,
        &test_metrics(),
    )
    .unwrap();
    assert_eq!(decoded.ops.len(), 1);
}
