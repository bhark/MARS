//! Minimal SLD `(layer, style)` reference scanner for the WMS wire path.
//!
//! the WMS request layer only needs the outermost two layers of an SLD
//! document: which `NamedLayer` / `UserLayer` the client referenced, and
//! which `NamedStyle` / `UserStyle` was selected under each. it must NOT
//! interpret symbolizer bodies because the runtime's class-membership
//! sidecars are baked at compile time. the heavy `mars-style-sld` adapter
//! handles offline import for the compiler; here we keep the dep surface
//! small and stay inside the interfaces layer (which may not depend on
//! adapters per hex-arch).
//!
//! recognised local element names (namespace prefixes are ignored):
//!     StyledLayerDescriptor > {NamedLayer, UserLayer}
//!         > {NamedStyle, UserStyle}
//!             > Name           (inner text becomes `style`)
//!             > FeatureTypeStyle | CoverageStyle (flags inline body)
//!     {NamedLayer, UserLayer} > Name (inner text becomes `layer`)
//!
//! everything else is ignored.

use quick_xml::events::Event;
use quick_xml::name::QName;

/// `(layer, style)` reference extracted from an SLD document. `style` is
/// `None` when the SLD did not name an inner style. `has_inline_body` is
/// true when a `UserStyle` carried any `FeatureTypeStyle` / `CoverageStyle`
/// children - signalling per-request inline rendering, which the wire
/// path rejects because page-membership sidecars are baked at compile
/// time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SldStyleRef {
    pub layer: Option<String>,
    pub style: Option<String>,
    pub has_inline_body: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SldRefError {
    #[error("malformed SLD XML: {0}")]
    Malformed(String),
}

/// scan an SLD document and emit one [`SldStyleRef`] per `NamedStyle` /
/// `UserStyle` found under a `NamedLayer` / `UserLayer`. document order is
/// preserved. element names are matched on their local part so the
/// scanner is namespace-agnostic.
pub(crate) fn scan_style_refs(xml: &str) -> Result<Vec<SldStyleRef>, SldRefError> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut out: Vec<SldStyleRef> = Vec::new();
    let mut current_layer: Option<String> = None;
    let mut in_layer_kind: Option<LayerKind> = None;
    let mut in_style_kind: Option<StyleKind> = None;
    let mut current_style: Option<SldStyleRef> = None;
    // disambiguates inner-text destination for <Name>: only the first <Name>
    // child of a NamedLayer/UserLayer/NamedStyle/UserStyle is meaningful.
    let mut name_target: NameTarget = NameTarget::None;
    let mut name_buf = String::new();

    loop {
        let evt = reader.read_event().map_err(|e| SldRefError::Malformed(e.to_string()))?;
        match evt {
            Event::Eof => break,
            Event::Start(e) => {
                let local = local_name(e.name());
                if let Some(kind) = LayerKind::from_local(&local) {
                    in_layer_kind = Some(kind);
                    current_layer = None;
                    continue;
                }
                if in_layer_kind.is_some()
                    && let Some(kind) = StyleKind::from_local(&local)
                {
                    in_style_kind = Some(kind);
                    current_style = Some(SldStyleRef {
                        layer: current_layer.clone(),
                        style: None,
                        has_inline_body: false,
                    });
                    continue;
                }
                if local == "Name" {
                    name_target = match (in_layer_kind.is_some(), in_style_kind.is_some()) {
                        (_, true) => NameTarget::Style,
                        (true, false) => NameTarget::Layer,
                        _ => NameTarget::None,
                    };
                    name_buf.clear();
                    continue;
                }
                if in_style_kind.is_some()
                    && (local == "FeatureTypeStyle" || local == "CoverageStyle")
                    && let Some(s) = current_style.as_mut()
                {
                    s.has_inline_body = true;
                }
            }
            Event::Empty(e) => {
                // <FeatureTypeStyle/> self-closing still flags inline body.
                let local = local_name(e.name());
                if in_style_kind.is_some()
                    && (local == "FeatureTypeStyle" || local == "CoverageStyle")
                    && let Some(s) = current_style.as_mut()
                {
                    s.has_inline_body = true;
                }
            }
            Event::Text(t) => {
                if matches!(name_target, NameTarget::Layer | NameTarget::Style) {
                    let decoded = t.decode().map_err(|e| SldRefError::Malformed(e.to_string()))?;
                    let unescaped = quick_xml::escape::unescape(decoded.as_ref())
                        .map_err(|e| SldRefError::Malformed(e.to_string()))?;
                    name_buf.push_str(unescaped.as_ref());
                }
            }
            Event::End(e) => {
                let local = local_name(e.name());
                if local == "Name" {
                    match name_target {
                        NameTarget::Layer => current_layer = Some(name_buf.trim().to_owned()),
                        NameTarget::Style => {
                            if let Some(s) = current_style.as_mut() {
                                s.style = Some(name_buf.trim().to_owned());
                            }
                        }
                        NameTarget::None => {}
                    }
                    name_target = NameTarget::None;
                } else if StyleKind::from_local(&local).is_some() && in_style_kind.is_some() {
                    if let Some(s) = current_style.take() {
                        out.push(s);
                    }
                    in_style_kind = None;
                } else if LayerKind::from_local(&local).is_some() && in_layer_kind.is_some() {
                    in_layer_kind = None;
                    current_layer = None;
                }
            }
            _ => {}
        }
    }

    Ok(out)
}

fn local_name(name: QName<'_>) -> String {
    String::from_utf8_lossy(name.local_name().as_ref()).into_owned()
}

#[derive(Debug, Clone, Copy)]
enum LayerKind {
    Named,
    User,
}

impl LayerKind {
    fn from_local(local: &str) -> Option<Self> {
        match local {
            "NamedLayer" => Some(Self::Named),
            "UserLayer" => Some(Self::User),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum StyleKind {
    Named,
    User,
}

impl StyleKind {
    fn from_local(local: &str) -> Option<Self> {
        match local {
            "NamedStyle" => Some(Self::Named),
            "UserStyle" => Some(Self::User),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum NameTarget {
    None,
    Layer,
    Style,
}

#[cfg(test)]
mod tests;
