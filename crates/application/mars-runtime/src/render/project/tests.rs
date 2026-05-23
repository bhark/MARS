#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

#[test]
fn world_to_pixel_origin_top_left() {
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let (px, py) = world_to_pixel((0.0, 10.0), v, 100, 100);
    assert!(px.abs() < 0.001);
    assert!(py.abs() < 0.001);
}

#[test]
fn world_to_pixel_far_corner_bottom_right() {
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let (px, py) = world_to_pixel((10.0, 0.0), v, 100, 100);
    assert!((px - 100.0).abs() < 0.001);
    assert!((py - 100.0).abs() < 0.001);
}

#[test]
fn world_to_pixel_clamps_degenerate_viewport() {
    let v = Bbox::new(0.0, 0.0, 0.0, 0.0);
    assert_eq!(world_to_pixel((1.0, 1.0), v, 10, 10), (0.0, 0.0));
}

use mars_style::{Colour, FillPaint, FillSpec, GeomTransform, MarkerShape, MarkerSymbol, Style};

fn marker_style(t: GeomTransform) -> Arc<ResolvedStyle> {
    Arc::new(
        Style {
            fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgba(0, 0, 0, 0xff)))),
            marker: Some(MarkerSymbol {
                shape: MarkerShape::Square,
                size: 4.0.into(),
                angle: None,
            }),
            geom_transform: Some(t),
            ..Default::default()
        }
        .resolve(0),
    )
}

fn single_path(ops: Vec<DrawOp>) -> mars_render_port::Path {
    assert_eq!(ops.len(), 1, "expected exactly one DrawOp");
    let DrawOp::Path { path, .. } = ops.into_iter().next().unwrap() else {
        panic!("expected DrawOp::Path");
    };
    path
}

#[test]
fn geom_transform_vertices_on_linestring_stamps_marker_per_vertex() {
    let g = GeomKind::LineString(vec![(0.0, 0.0), (5.0, 5.0), (10.0, 10.0)]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let path = single_path(feature_to_drawops(
        &g,
        v,
        100,
        100,
        marker_style(GeomTransform::Vertices),
    ));
    // one closed square subpath per vertex.
    assert_eq!(path.subpaths.len(), 3);
    for sp in &path.subpaths {
        assert!(sp.closed);
    }
}

#[test]
fn geom_transform_start_on_linestring_yields_one_marker() {
    let g = GeomKind::LineString(vec![(0.0, 0.0), (5.0, 5.0), (10.0, 10.0)]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let path = single_path(feature_to_drawops(&g, v, 100, 100, marker_style(GeomTransform::Start)));
    assert_eq!(path.subpaths.len(), 1);
}

#[test]
fn geom_transform_end_on_linestring_yields_one_marker() {
    let g = GeomKind::LineString(vec![(0.0, 0.0), (5.0, 5.0), (10.0, 10.0)]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let path = single_path(feature_to_drawops(&g, v, 100, 100, marker_style(GeomTransform::End)));
    assert_eq!(path.subpaths.len(), 1);
}

#[test]
fn geom_transform_vertices_on_polygon_flattens_rings() {
    let g = GeomKind::Polygon(vec![vec![
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 10.0),
        (0.0, 10.0),
        (0.0, 0.0),
    ]]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let path = single_path(feature_to_drawops(
        &g,
        v,
        100,
        100,
        marker_style(GeomTransform::Vertices),
    ));
    // 5 ring coords -> 5 marker subpaths.
    assert_eq!(path.subpaths.len(), 5);
}

#[test]
fn geom_transform_returns_empty_on_empty_geometry() {
    let g = GeomKind::LineString(vec![]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    assert!(feature_to_drawops(&g, v, 100, 100, marker_style(GeomTransform::Start)).is_empty());
}

#[test]
fn image_marker_on_point_emits_symbol_op_with_anchor() {
    let style = Arc::new(
        Style {
            marker: Some(MarkerSymbol {
                shape: MarkerShape::Image { name: "sprite".into() },
                size: 16.0.into(),
                angle: None,
            }),
            ..Default::default()
        }
        .resolve(0),
    );
    let g = GeomKind::Point((5.0, 5.0));
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let ops = feature_to_drawops(&g, v, 100, 100, style);
    assert_eq!(ops.len(), 1);
    match &ops[0] {
        DrawOp::Symbol { anchor, .. } => {
            assert!((anchor.0 - 50.0).abs() < 0.1);
            assert!((anchor.1 - 50.0).abs() < 0.1);
        }
        other => panic!("expected DrawOp::Symbol, got {other:?}"),
    }
}

#[test]
fn image_marker_on_multipoint_emits_one_symbol_per_anchor() {
    let style = Arc::new(
        Style {
            marker: Some(MarkerSymbol {
                shape: MarkerShape::Image { name: "sprite".into() },
                size: 16.0.into(),
                angle: None,
            }),
            ..Default::default()
        }
        .resolve(0),
    );
    let g = GeomKind::MultiPoint(vec![(1.0, 1.0), (5.0, 5.0), (9.0, 9.0)]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let ops = feature_to_drawops(&g, v, 100, 100, style);
    assert_eq!(ops.len(), 3);
    for op in &ops {
        assert!(matches!(op, DrawOp::Symbol { .. }));
    }
}
