//! image markers paint via the renderer's symbol dispatch
//! (`mars-render::symbol::image`). the runtime emits a `DrawOp::Symbol` per
//! anchor; this module exists so the marker hub keeps one file per variant.

use mars_render_port::{Path, Subpath};

pub(super) fn path((cx, cy): (f32, f32)) -> Path {
    Path {
        subpaths: vec![Subpath {
            points: vec![(cx, cy)],
            closed: false,
        }],
    }
}
