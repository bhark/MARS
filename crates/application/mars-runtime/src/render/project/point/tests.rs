#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_artifact::GeomKind;
use mars_render_port::DrawOp;
use mars_style::{Colour, FillPaint, FillSpec, MarkerShape, MarkerSymbol, ResolvedStyle, Style};
use mars_types::Bbox;

use crate::render::project::feature_to_drawops;

fn test_style() -> Arc<ResolvedStyle> {
    Arc::new(
        Style {
            fill: Some(FillSpec::Literal(FillPaint::Solid(Colour {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            }))),
            ..Default::default()
        }
        .resolve(0),
    )
}

#[test]
fn feature_to_drawop_point_uses_marker_when_set() {
    let geom = GeomKind::Point((5.0, 5.0));
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let style = Arc::new(
        Style {
            fill: Some(FillSpec::Literal(FillPaint::Solid(Colour::rgba(0, 0, 0, 255)))),
            marker: Some(MarkerSymbol {
                shape: MarkerShape::Circle,
                size: 12.0.into(),
                angle: None,
            }),
            ..Default::default()
        }
        .resolve(0),
    );
    let mut ops = feature_to_drawops(&geom, v, 100, 100, style);
    assert_eq!(ops.len(), 1);
    let DrawOp::Path { path, .. } = ops.remove(0) else {
        panic!("expected path");
    };
    // a marker emits a closed circle with N=24 vertices, not a single
    // anchor point.
    assert_eq!(path.subpaths.len(), 1);
    assert!(path.subpaths[0].closed);
    assert!(path.subpaths[0].points.len() >= 12);
}

#[test]
fn feature_to_drawop_point_without_marker_emits_single_anchor() {
    let geom = GeomKind::Point((5.0, 5.0));
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let mut ops = feature_to_drawops(&geom, v, 100, 100, test_style());
    assert_eq!(ops.len(), 1);
    let DrawOp::Path { path, .. } = ops.remove(0) else {
        panic!("expected path");
    };
    assert_eq!(path.subpaths.len(), 1);
    assert!(!path.subpaths[0].closed);
    assert_eq!(path.subpaths[0].points.len(), 1);
}
