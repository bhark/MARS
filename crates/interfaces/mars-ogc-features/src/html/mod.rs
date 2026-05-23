//! HTML representations for Features endpoints (Part 1 §7.10).
//!
//! Phase 1 is functional, not pretty: a minimal hand-rolled templating
//! layer over `format!`. The templates are intentionally inline so the
//! crate stays dep-light; richer presentation belongs in a follow-up
//! `mars-ogc-html` substrate once Tiles / Maps / Styles also need HTML.

use mars_config::{Config, OgcFeaturesConfig};
use mars_features::RowBytes;
use serde_json::Value;

/// Render the landing-page HTML.
#[must_use]
pub fn render_landing_html(cfg: &Config, base_url: &str) -> String {
    let title = html_escape(&cfg.service.title);
    let abstract_ = html_escape(&cfg.service.abstract_);
    let nav = nav_html(base_url);
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body>{nav}<h1>{title}</h1><p>{abstract_}</p>\
         <ul>\
         <li><a href=\"{base_url}/conformance\">Conformance declaration</a></li>\
         <li><a href=\"{base_url}/collections\">Feature collections</a></li>\
         <li><a href=\"{base_url}/api\">OpenAPI 3.0 service description</a></li>\
         </ul></body></html>"
    )
}

/// Render the conformance-declaration HTML.
#[must_use]
pub fn render_conformance_html(ogc_cfg: &OgcFeaturesConfig, base_url: &str, conforms_to: &[String]) -> String {
    let _ = ogc_cfg;
    let nav = nav_html(base_url);
    let items = conforms_to
        .iter()
        .map(|c| format!("<li><code>{}</code></li>", html_escape(c)))
        .collect::<Vec<_>>()
        .join("");
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Conformance</title></head>\
         <body>{nav}<h1>Conformance declaration</h1><ul>{items}</ul></body></html>"
    )
}

/// Render the collections-list HTML.
#[must_use]
pub fn render_collections_html(cfg: &Config, base_url: &str, collections_json: &Value) -> String {
    let title = html_escape(&cfg.service.title);
    let nav = nav_html(base_url);
    let mut rows = String::new();
    if let Some(arr) = collections_json.get("collections").and_then(Value::as_array) {
        for c in arr {
            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
            let ctitle = c.get("title").and_then(Value::as_str).unwrap_or(id);
            let desc = c.get("description").and_then(Value::as_str).unwrap_or("");
            rows.push_str(&format!(
                "<tr><td><a href=\"{base_url}/collections/{id}\">{}</a></td><td>{}</td><td><a href=\"{base_url}/collections/{id}/items\">items</a></td></tr>",
                html_escape(ctitle),
                html_escape(desc)
            ));
        }
    }
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title} - Collections</title></head>\
         <body>{nav}<h1>Feature collections</h1>\
         <table border=\"1\"><thead><tr><th>Title</th><th>Description</th><th>Items</th></tr></thead><tbody>{rows}</tbody></table></body></html>"
    )
}

/// Render items HTML (feature-table view). Geometry is summarised as the
/// WKB geometry kind only; full geometry data stays in the GeoJSON path.
#[must_use]
pub fn render_items_html(base_url: &str, collection_id: &str, rows: &[RowBytes]) -> String {
    let nav = nav_html(base_url);
    // collect the union of attribute names so columns are stable across
    // heterogeneous attribute projections.
    let mut headers: Vec<String> = Vec::new();
    for r in rows {
        for (name, _) in &r.attributes {
            if !headers.contains(name) {
                headers.push(name.clone());
            }
        }
    }
    let mut th = String::from("<th>id</th><th>geometry</th>");
    for h in &headers {
        th.push_str(&format!("<th>{}</th>", html_escape(h)));
    }
    let mut tbody = String::new();
    for r in rows {
        let geom_kind = wkb_geom_kind(r.geometry.as_ref());
        let mut row = format!("<tr><td>{}</td><td>{}</td>", r.feature_id, html_escape(geom_kind));
        for h in &headers {
            let v = r
                .attributes
                .iter()
                .find(|(n, _)| n == h)
                .map(|(_, val)| attr_to_display(val))
                .unwrap_or_default();
            row.push_str(&format!("<td>{}</td>", html_escape(&v)));
        }
        row.push_str("</tr>");
        tbody.push_str(&row);
    }
    let cid = html_escape(collection_id);
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{cid} - items</title></head>\
         <body>{nav}<h1>Features in {cid}</h1>\
         <table border=\"1\"><thead><tr>{th}</tr></thead><tbody>{tbody}</tbody></table></body></html>"
    )
}

fn nav_html(base_url: &str) -> String {
    format!(
        "<nav><a href=\"{base_url}/\">Landing</a> | \
         <a href=\"{base_url}/conformance\">Conformance</a> | \
         <a href=\"{base_url}/collections\">Collections</a></nav>"
    )
}

fn attr_to_display(v: &mars_features::AttrValue) -> String {
    match v {
        mars_features::AttrValue::Null => String::new(),
        mars_features::AttrValue::Bool(b) => b.to_string(),
        mars_features::AttrValue::Int(i) => i.to_string(),
        mars_features::AttrValue::Float(f) => format!("{f}"),
        mars_features::AttrValue::String(s) => s.clone(),
    }
}

fn wkb_geom_kind(wkb: &[u8]) -> &'static str {
    // wkb: byte 0 = endianness, bytes 1..5 = u32 geometry type.
    if wkb.len() < 5 {
        return "";
    }
    let little = wkb[0] == 1;
    let raw = if little {
        u32::from_le_bytes([wkb[1], wkb[2], wkb[3], wkb[4]])
    } else {
        u32::from_be_bytes([wkb[1], wkb[2], wkb[3], wkb[4]])
    };
    match raw & 0xff {
        1 => "Point",
        2 => "LineString",
        3 => "Polygon",
        4 => "MultiPoint",
        5 => "MultiLineString",
        6 => "MultiPolygon",
        7 => "GeometryCollection",
        _ => "Geometry",
    }
}

/// Minimal HTML-escape (`<>&"`). Not a full sanitiser; templates emit only
/// attribute values + service metadata, never user-supplied scripts.
fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests;
