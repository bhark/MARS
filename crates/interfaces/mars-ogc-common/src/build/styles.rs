//! Style-reference extraction from a `mars-config` `Layer`. Surfaces the
//! stable, de-duplicated list of named styles a layer references via
//! `ClassStyle::Ref`. Iteration order matches `layer.classes` so callers
//! can rely on deterministic ordering in emitted links.

use mars_config::{ClassStyle, Layer};

/// stable, de-duplicated list of style names referenced by the layer via
/// `ClassStyle::Ref`. inline styles are ignored - they have no public name.
#[must_use]
pub fn styles_for_layer(layer: &Layer) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for class in &layer.classes {
        if let ClassStyle::Ref { name } = &class.style
            && !out.contains(&name.as_str())
        {
            out.push(name.as_str());
        }
    }
    out
}
