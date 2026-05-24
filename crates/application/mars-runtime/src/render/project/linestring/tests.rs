#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use mars_artifact::GeomKind;
use mars_render_port::DrawOp;
use mars_style::{Colour, FillPaint, FillSpec, ResolvedStyle, Style};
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
fn feature_to_drawop_linestring_open() {
    let geom = GeomKind::LineString(vec![[0.0, 0.0], [10.0, 10.0]]);
    let v = Bbox::new(0.0, 0.0, 10.0, 10.0);
    let mut ops = feature_to_drawops(&geom, v, 100, 100, test_style());
    assert_eq!(ops.len(), 1);
    if let DrawOp::Path { path, .. } = ops.remove(0) {
        assert_eq!(path.subpaths.len(), 1);
        assert!(!path.subpaths[0].closed);
    } else {
        panic!("expected DrawOp::Path");
    }
}
