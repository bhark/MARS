//! WMS GetFeatureInfo response formatters.
//!
//! Five formats: `text/plain`, `text/html`, `application/json`, JSON-FG
//! (`application/vnd.ogc.fg+json`), and GML 3.1.1
//! (`application/vnd.ogc.gml/3.1.1`). GML carries raw attributes only
//! (templates are text-oriented) and is what QGIS / desktop GIS identify
//! tools negotiate by default.
//!
//! Output shape was chosen to mirror MapServer / GeoServer closely enough
//! that QGIS' identify tool renders results without any layer-specific
//! template work.
//!
//! Per-layer templates ([`GfiTemplates`]) override the default per-feature
//! body when set. The template syntax is the same `{ident}` interpolation
//! used for label `text:`, parsed via [`mars_expr::parse_template`]. When a
//! template is set for a layer:
//! - `text/plain`: the rendered string replaces the `k = v` block for each
//!   feature in that layer.
//! - `text/html`: the rendered string replaces the per-feature attribute
//!   table. The template body is emitted verbatim (no escaping) so operators
//!   can ship HTML markup; identifier values are HTML-escaped before
//!   substitution to prevent attribute-driven injection.
//! - `application/json`: a `"rendered"` string field is added alongside
//!   `"attrs"` carrying the template output. `"attrs"` is preserved so JSON
//!   consumers that ignore the template field keep working.

use std::collections::BTreeMap;

use mars_config::Config;
use mars_expr::{AttributeAccess, Literal, Segment, Template};
use mars_runtime::{AttrValue, LayerFeatureInfo};
use mars_types::LayerId;
use serde_json::{Map, Value, json};

use crate::InfoFormat;

/// MIME -> [`InfoFormat`] mapping. Returns `None` for unsupported formats.
#[must_use]
pub(crate) fn info_format_mime(raw: &str) -> Option<InfoFormat> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("text/plain") {
        Some(InfoFormat::TextPlain)
    } else if trimmed.eq_ignore_ascii_case("text/html") {
        Some(InfoFormat::TextHtml)
    } else if trimmed.eq_ignore_ascii_case("application/json") || trimmed.eq_ignore_ascii_case("application/geo+json") {
        Some(InfoFormat::ApplicationJson)
    } else if trimmed.eq_ignore_ascii_case("application/vnd.ogc.fg+json") {
        Some(InfoFormat::JsonFg)
    } else if trimmed.eq_ignore_ascii_case("application/vnd.ogc.gml/3.1.1")
        || trimmed.eq_ignore_ascii_case("application/vnd.ogc.gml")
    {
        Some(InfoFormat::Gml)
    } else {
        None
    }
}

/// Parsed per-layer GFI templates, keyed by layer id. Built once at config
/// load and consumed by [`format_feature_info`]. Layers without a template
/// are absent from the map; layers whose template parse failed (validation
/// is a hard pass, but we keep this resilient) are skipped.
#[derive(Debug, Default, Clone)]
pub struct GfiTemplates {
    by_layer: BTreeMap<LayerId, Template>,
}

impl GfiTemplates {
    /// Pre-parse every `Layer.template` in `cfg`. Layers without a template
    /// are skipped. Parse failures are also skipped (the config validator
    /// rejects malformed templates before this is reached).
    #[must_use]
    pub fn from_config(cfg: &Config) -> Self {
        let mut by_layer = BTreeMap::new();
        for layer in &cfg.layers {
            let Some(raw) = layer.template.as_deref() else {
                continue;
            };
            if let Ok(t) = mars_expr::parse_template(raw) {
                by_layer.insert(layer.name.clone(), t);
            }
        }
        Self { by_layer }
    }

    /// True when no layer carries a template (the common case).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_layer.is_empty()
    }

    fn get(&self, layer: &LayerId) -> Option<&Template> {
        self.by_layer.get(layer)
    }
}

/// Format a hit list into the response body for `info_format`. Layers with a
/// matching entry in `templates` get the template-rendered body; others fall
/// back to the default per-format key/value layout.
#[must_use]
pub fn format_feature_info(hits: &[LayerFeatureInfo], info_format: InfoFormat, templates: &GfiTemplates) -> String {
    match info_format {
        InfoFormat::TextPlain => format_text_plain(hits, templates),
        InfoFormat::TextHtml => format_text_html(hits, templates),
        InfoFormat::ApplicationJson => format_json(hits, templates),
        InfoFormat::JsonFg => format_json_fg(hits, templates),
        // gml is attribute-oriented; text templates don't apply.
        InfoFormat::Gml => format_gml(hits),
    }
}

fn format_text_plain(hits: &[LayerFeatureInfo], templates: &GfiTemplates) -> String {
    // group by layer so all-features-from-one-layer requests aren't visually
    // shuffled. preserves hit order within each layer.
    let mut out = String::new();
    let grouped = group_by_layer(hits);
    for (layer, layer_hits) in grouped {
        let template = templates.get(layer);
        out.push_str("Layer '");
        out.push_str(layer.as_str());
        out.push_str("':\n");
        for h in layer_hits {
            out.push_str("  Feature ");
            out.push_str(&h.user_id.to_string());
            out.push(':');
            out.push('\n');
            if let Some(t) = template {
                // template body replaces the k = v block; indent each line so
                // the template output sits cleanly under the feature header.
                let rendered = render_template(t, h);
                for line in rendered.split('\n') {
                    out.push_str("    ");
                    out.push_str(line);
                    out.push('\n');
                }
            } else {
                for (k, v) in &h.attrs {
                    out.push_str("    ");
                    out.push_str(k);
                    out.push_str(" = ");
                    out.push_str(&attr_value_to_string(v));
                    out.push('\n');
                }
            }
        }
    }
    out
}

fn format_text_html(hits: &[LayerFeatureInfo], templates: &GfiTemplates) -> String {
    let mut out = String::from(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <title>GetFeatureInfo</title></head><body>",
    );
    let grouped = group_by_layer(hits);
    for (layer, layer_hits) in grouped {
        let template = templates.get(layer);
        out.push_str("<h2>");
        out.push_str(&html_escape(layer.as_str()));
        out.push_str("</h2>");
        for h in layer_hits {
            if let Some(t) = template {
                // operator-authored html: emit verbatim. attribute values were
                // html-escaped during template substitution, so injection
                // through `{attr}` is contained.
                out.push_str(&render_template_html(t, h));
            } else {
                out.push_str("<table><caption>Feature ");
                out.push_str(&h.user_id.to_string());
                out.push_str("</caption><thead><tr><th>Attribute</th><th>Value</th></tr></thead><tbody>");
                for (k, v) in &h.attrs {
                    out.push_str("<tr><td>");
                    out.push_str(&html_escape(k));
                    out.push_str("</td><td>");
                    out.push_str(&html_escape(&attr_value_to_string(v)));
                    out.push_str("</td></tr>");
                }
                out.push_str("</tbody></table>");
            }
        }
    }
    out.push_str("</body></html>");
    out
}

fn format_json(hits: &[LayerFeatureInfo], templates: &GfiTemplates) -> String {
    // shape: { "features": [{"layer", "id", "attrs": {k: v, ...}}, ...] }
    // attrs are emitted as a flat object so consumers don't have to peel a
    // tagged-enum envelope around every primitive. when a per-layer template
    // is set, an extra `"rendered"` string field carries the template output;
    // `"attrs"` is preserved so consumers can ignore the rendered string.
    let features: Vec<Value> = hits.iter().map(|h| json_feature(h, templates)).collect();
    let envelope = json!({ "features": features });
    // serde_json on Vec<u8> is infallible for plain values; if it did fail
    // somehow, fall back to an empty envelope so the response is still
    // well-formed JSON.
    serde_json::to_string(&envelope).unwrap_or_else(|_| r#"{"features":[]}"#.to_owned())
}

const JSON_FG_CONFORMS_TO: &str = "http://www.opengis.net/spec/json-fg-1/1.0/conf/core";

/// OGC JSON-FG FeatureCollection. JSON-FG is a GeoJSON profile, so each member
/// reuses [`json_feature`] and is upgraded in place: `attrs` is renamed to the
/// GeoJSON `properties`, null `place`/`geometry` are added (hit-test results
/// carry no geometry), and the per-feature `featureType` plus collection-level
/// `conformsTo` declare the JSON-FG profile.
fn format_json_fg(hits: &[LayerFeatureInfo], templates: &GfiTemplates) -> String {
    let features: Vec<Value> = hits
        .iter()
        .map(|h| {
            let mut feature = json_feature(h, templates);
            if let Some(obj) = feature.as_object_mut() {
                let properties = obj.remove("attrs").unwrap_or(Value::Null);
                obj.insert("type".to_owned(), Value::String("Feature".to_owned()));
                obj.insert("featureType".to_owned(), Value::String(h.layer.as_str().to_owned()));
                obj.insert("place".to_owned(), Value::Null);
                obj.insert("geometry".to_owned(), Value::Null);
                obj.insert("properties".to_owned(), properties);
            }
            feature
        })
        .collect();
    let envelope = json!({
        "type": "FeatureCollection",
        "conformsTo": [JSON_FG_CONFORMS_TO],
        "features": features,
    });
    serde_json::to_string(&envelope).unwrap_or_else(|_| {
        format!(r#"{{"type":"FeatureCollection","conformsTo":["{JSON_FG_CONFORMS_TO}"],"features":[]}}"#)
    })
}

/// One GeoJSON-style feature object: `{ "layer", "id", "attrs" }` plus an
/// optional `"rendered"` template string. Shared by the plain JSON and JSON-FG
/// formatters so attribute marshalling lives in one place.
fn json_feature(h: &LayerFeatureInfo, templates: &GfiTemplates) -> Value {
    let mut attrs = Map::new();
    for (k, v) in &h.attrs {
        attrs.insert(k.clone(), attr_value_to_json(v));
    }
    let mut feature = json!({
        "layer": h.layer.as_str(),
        "id": h.user_id,
        "attrs": Value::Object(attrs),
    });
    if let Some(t) = templates.get(&h.layer)
        && let Some(obj) = feature.as_object_mut()
    {
        obj.insert("rendered".to_owned(), Value::String(render_template(t, h)));
    }
    feature
}

/// GML 3.1.1 `FeatureCollection`, one `featureMember` per hit. Attributes
/// become child elements under a per-layer feature type; geometry is not
/// carried on [`LayerFeatureInfo`] so members are attribute-only. Templates
/// are deliberately ignored - they are text-oriented and GML consumers want
/// raw attributes for desktop-GIS identify.
fn format_gml(hits: &[LayerFeatureInfo]) -> String {
    let mut out = String::from(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    out.push_str(
        "<wfs:FeatureCollection \
         xmlns:wfs=\"http://www.opengis.net/wfs\" \
         xmlns:gml=\"http://www.opengis.net/gml\" \
         xmlns:ms=\"http://mapserver.gis.umn.edu/mapserver\">",
    );
    for h in hits {
        let type_name = ncname(h.layer.as_str());
        out.push_str("<gml:featureMember>");
        out.push_str("<ms:");
        out.push_str(&type_name);
        out.push_str(" gml:id=\"");
        out.push_str(&xml_escape(&h.user_id.to_string()));
        out.push_str("\">");
        for (k, v) in &h.attrs {
            let elem = ncname(k);
            out.push_str("<ms:");
            out.push_str(&elem);
            out.push('>');
            out.push_str(&xml_escape(&attr_value_to_string(v)));
            out.push_str("</ms:");
            out.push_str(&elem);
            out.push('>');
        }
        out.push_str("</ms:");
        out.push_str(&type_name);
        out.push('>');
        out.push_str("</gml:featureMember>");
    }
    out.push_str("</wfs:FeatureCollection>");
    out
}

/// Coerce an arbitrary attribute/layer name into a valid XML NCName: a
/// leading letter or `_`, then letters/digits/`_`/`-`/`.`. Illegal chars
/// collapse to `_`; an empty or digit-leading result is prefixed with `_`.
fn ncname(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let needs_prefix = out.chars().next().is_none_or(|c| !c.is_ascii_alphabetic() && c != '_');
    if needs_prefix {
        out.insert(0, '_');
    }
    out
}

fn group_by_layer(hits: &[LayerFeatureInfo]) -> BTreeMap<&mars_types::LayerId, Vec<&LayerFeatureInfo>> {
    let mut out: BTreeMap<&mars_types::LayerId, Vec<&LayerFeatureInfo>> = BTreeMap::new();
    for h in hits {
        out.entry(&h.layer).or_default().push(h);
    }
    out
}

/// Render `template` against the feature's attribute row. Identifier values
/// are emitted raw (no escaping); used by `text/plain` and the JSON
/// `"rendered"` field.
fn render_template(template: &Template, hit: &LayerFeatureInfo) -> String {
    let row = HitAttrs::new(hit);
    mars_expr::eval_template(template, &row).unwrap_or_default()
}

/// HTML-escaping variant: literal segments are emitted verbatim (operator-
/// authored markup), identifier substitutions are HTML-escaped to contain
/// attribute-driven injection.
fn render_template_html(template: &Template, hit: &LayerFeatureInfo) -> String {
    let row = HitAttrs::new(hit);
    let mut out = String::new();
    for seg in &template.segments {
        match seg {
            Segment::Literal(s) => out.push_str(s),
            Segment::Ident(name) => {
                let value = match row.get(name) {
                    None | Some(Literal::Null) => String::new(),
                    Some(Literal::Bool(b)) => b.to_string(),
                    Some(Literal::Int(n)) => n.to_string(),
                    Some(Literal::Float(v)) => v.to_string(),
                    Some(Literal::String(s)) => s,
                };
                out.push_str(&html_escape(&value));
            }
        }
    }
    out
}

/// Bridge between [`AttrValue`] (runtime attribute storage) and
/// [`mars_expr::Literal`] (template evaluator input). 1:1 mapping by
/// construction.
struct HitAttrs<'a> {
    hit: &'a LayerFeatureInfo,
}

impl<'a> HitAttrs<'a> {
    fn new(hit: &'a LayerFeatureInfo) -> Self {
        Self { hit }
    }
}

impl AttributeAccess for HitAttrs<'_> {
    fn get(&self, name: &str) -> Option<Literal> {
        self.hit
            .attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| attr_value_to_literal(v))
    }
}

fn attr_value_to_literal(v: &AttrValue) -> Literal {
    match v {
        AttrValue::Null => Literal::Null,
        AttrValue::Bool(b) => Literal::Bool(*b),
        AttrValue::Int(i) => Literal::Int(*i),
        AttrValue::Float(f) => Literal::Float(*f),
        AttrValue::String(s) => Literal::String(s.clone()),
    }
}

fn attr_value_to_string(v: &AttrValue) -> String {
    match v {
        AttrValue::Null => "null".to_owned(),
        AttrValue::Bool(b) => b.to_string(),
        AttrValue::Int(i) => i.to_string(),
        AttrValue::Float(f) => f.to_string(),
        AttrValue::String(s) => s.clone(),
    }
}

fn attr_value_to_json(v: &AttrValue) -> Value {
    match v {
        AttrValue::Null => Value::Null,
        AttrValue::Bool(b) => Value::Bool(*b),
        AttrValue::Int(i) => Value::from(*i),
        AttrValue::Float(f) => serde_json::Number::from_f64(*f).map_or(Value::Null, Value::Number),
        AttrValue::String(s) => Value::String(s.clone()),
    }
}

/// XML text/attribute escaping. The five predefined entities cover both
/// element content and double-quoted attribute values, so this shares the
/// html-escape table.
fn xml_escape(s: &str) -> String {
    html_escape(s)
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests;
