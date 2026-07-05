//! LAYER block parser. Walk tokens, accumulate a [`ParsedLayer`] bag of
//! `Option` fields plus nested [`ParsedClass`] / [`ParsedLabel`]. No
//! defaulting, no emit, no `Skeleton` mutation.
//!
//! [`handle_layer`] is the orchestrator the top-level walk calls: peek the
//! layer NAME for `--include-layer` filtering, parse, resolve, emit. The
//! `DATA` -> binding lifting helpers live in the sibling `data_lift` module.

use std::collections::HashSet;

use tracing::warn;

use crate::directive::{ConnectionTypeToken, LayerDirective};
use crate::emitter::Skeleton;
use crate::parsing;
use crate::scanner::{Token, block_range, is_block_opener};
use crate::translate::{is_unsupported, normalize_n_plus_one, parse_projection_block};

use super::class::{ParsedClass, parse_class};
use super::emit::emit_layer;
use super::label::{ParsedLabel, parse_label};
use super::layer_metadata::{LayerMetadata, parse_layer_metadata_block};
use super::resolved::resolve_layer;

#[derive(Debug, Default)]
pub(crate) struct ParsedLayer {
    pub name: Option<String>,
    pub title: Option<String>,
    pub layer_type: Option<String>,
    pub data: Option<String>,
    /// Mapfile `FILTER ( <expr> )` outside DATA - applied to every source on
    /// the layer. The raw body is preserved here; resolve-time parses it as
    /// a mapfile expression and AND-combines with any inline-subquery WHERE.
    pub filter: Option<(String, usize)>,
    pub class_item: Option<String>,
    pub label_item: Option<String>,
    pub min_scale_denom: Option<u64>,
    pub max_scale_denom: Option<u64>,
    pub processing_items: Option<String>,
    pub scale_token_values: Vec<(u64, String)>,
    pub classes: Vec<ParsedClass>,
    pub label: Option<ParsedLabel>,
    /// Mapfile `GROUP "X"` (flat) - one-segment grouping path.
    pub group: Option<String>,
    /// Mapfile `METADATA { wms_layer_group "/A/B" }` - hierarchical path.
    /// When both `group` and `wms_layer_group` are present, the hierarchical
    /// form wins at resolve time (MapServer convention).
    pub wms_layer_group: Option<String>,
    /// `STATUS OFF` - layer is disabled. Combined with a request_gating
    /// denial on GetMap, this is the abstract-parent-layer pattern that gets
    /// absorbed into the path-based capabilities tree by
    /// [`super::resolved::resolve_layer`].
    pub status_off: bool,
    /// Per-layer WMS metadata harvested from a `METADATA { ... }` block.
    /// Drives the expanded service-side per-layer fields the YAML emits.
    pub wms_metadata: LayerMetadata,
    /// `CONNECTION "<uri>"`. Meaning depends on `connection_type`: for OGR
    /// it's the `/vsi*` or filesystem path; for postgis it's the DSN we
    /// don't currently re-emit. Raw text preserved for diagnostics.
    pub connection: Option<String>,
    /// `CONNECTIONTYPE` token (POSTGIS / OGR / other). Absent means
    /// postgis-implied (MapServer's default for `DATA "geom FROM table"`).
    pub connection_type: Option<ConnectionTypeToken>,
    /// LAYER-scope `PROJECTION { "init=epsg:NNNN" }` collapsed to a CRS code
    /// (e.g. `EPSG:4326`). Used as source_crs for OGR vectorfile bindings.
    pub projection: Option<String>,
    /// Layer-wide opacity in `[0.0, 1.0]` lifted from `COMPOSITE { OPACITY n }`
    /// (mapserver percent 0..100). Composes multiplicatively with any
    /// per-style STYLE.OPACITY at resolve time.
    pub composite_opacity: Option<f32>,
    /// Layer-wide blend mode lifted from `COMPOSITE { COMPOP "name" }`.
    /// Applied to every pass at resolve time. COMPFILTER stays out of scope
    /// (mapserver expression syntax); FILTER inside COMPOSITE emits a warn
    /// at parse time and is otherwise dropped.
    pub composite_blend_mode: Option<mars_style::BlendMode>,
    /// Raw mapfile `TEMPLATE "path.html"` arg. Threaded into `Layer.template`
    /// in the emitted YAML.
    pub template: Option<String>,
}

pub(crate) fn handle_layer(
    body: &[Token],
    layer_line: usize,
    skel: &mut Skeleton,
    include_layers: Option<&HashSet<String>>,
    strict: bool,
) {
    // peek name first for filtering - skip the whole parse if the layer is
    // excluded by the operator's --layers list.
    if let Some(set) = include_layers {
        let peeked = body.iter().find_map(|t| {
            if t.keyword.eq_ignore_ascii_case("NAME") {
                t.args.first().cloned()
            } else {
                None
            }
        });
        let keep = peeked.as_ref().is_some_and(|n| set.contains(&n.to_lowercase()));
        if !keep {
            return;
        }
    }

    let parsed = parse_layer(body);
    if let Some(resolved) = resolve_layer(
        parsed,
        layer_line,
        &skel.symbols,
        skel.map_projection.as_deref(),
        strict,
    ) {
        emit_layer(resolved, skel);
    }
}

pub(crate) fn parse_layer(body: &[Token]) -> ParsedLayer {
    let mut p = ParsedLayer::default();

    let mut i = 0;
    while i < body.len() {
        let t = &body[i];
        match LayerDirective::from_token(t, is_unsupported) {
            LayerDirective::Name(t) if p.name.is_none() => p.name = t.args.first().cloned(),
            LayerDirective::Title(t) if p.title.is_none() => p.title = t.args.first().cloned(),
            LayerDirective::Type(t) if p.layer_type.is_none() => p.layer_type = t.args.first().cloned(),
            LayerDirective::Data(t) if p.data.is_none() => p.data = Some(t.args.join(" ")),
            LayerDirective::Filter(t) if p.filter.is_none() => {
                p.filter = Some((t.args.join(" "), t.line));
            }
            LayerDirective::ClassItem(t) if p.class_item.is_none() => p.class_item = parsing::first_unquoted(t),
            LayerDirective::LabelItem(t) if p.label_item.is_none() => p.label_item = parsing::first_unquoted(t),
            LayerDirective::MinScaleDenom(t) => {
                if let Some(n) = parse_scale_denom_arg(t) {
                    p.min_scale_denom = Some(n);
                }
            }
            LayerDirective::MaxScaleDenom(t) => {
                if let Some(n) = parse_scale_denom_arg(t) {
                    p.max_scale_denom = Some(n);
                }
            }
            LayerDirective::Processing(t) => {
                if let Some(arg) = t.args.first() {
                    let up = arg.to_ascii_uppercase();
                    if let Some(rest) = up.strip_prefix("ITEMS=") {
                        p.processing_items = Some(rest.to_string());
                    }
                }
            }
            LayerDirective::ScaleToken => {
                if let Some(r) = block_range(body, i) {
                    let st_body = &body[r.start + 1..r.end - 1];
                    let mut j = 0;
                    while j < st_body.len() {
                        let st_t = &st_body[j];
                        if st_t.keyword.eq_ignore_ascii_case("VALUES")
                            && let Some(vr) = block_range(st_body, j)
                        {
                            p.scale_token_values = parse_scale_token(&st_body[vr.start + 1..vr.end - 1]);
                            j = vr.end;
                            continue;
                        }
                        j += 1;
                    }
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Class(t) => {
                if let Some(r) = block_range(body, i) {
                    p.classes.push(parse_class(&body[r.start + 1..r.end - 1], t.line));
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Label(_t) => {
                if let Some(r) = block_range(body, i) {
                    p.label = Some(parse_label(&body[r.start + 1..r.end - 1]));
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Group(t) if p.group.is_none() => {
                p.group = parsing::first_unquoted(t);
            }
            LayerDirective::Status(t) => {
                if let Some(arg) = t.args.first()
                    && arg.eq_ignore_ascii_case("OFF")
                {
                    p.status_off = true;
                }
            }
            LayerDirective::Metadata(_t) => {
                if let Some(r) = block_range(body, i) {
                    let inner = &body[r.start + 1..r.end - 1];
                    parse_layer_metadata(inner, &mut p);
                    p.wms_metadata = parse_layer_metadata_block(inner);
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Connection(t) if p.connection.is_none() => {
                p.connection = t.args.first().cloned();
            }
            LayerDirective::ConnectionType(t) if p.connection_type.is_none() => {
                if let Some(arg) = t.args.first() {
                    p.connection_type = Some(ConnectionTypeToken::parse(arg));
                }
            }
            LayerDirective::Projection(_t) => {
                if let Some(r) = block_range(body, i) {
                    let inner = &body[r.start + 1..r.end - 1];
                    if let Some(crs) = parse_projection_block(inner) {
                        p.projection = Some(crs);
                    }
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Composite(_t) => {
                if let Some(r) = block_range(body, i) {
                    let inner = &body[r.start + 1..r.end - 1];
                    let parsed = parse_composite(inner);
                    // last COMPOSITE wins; multiple blocks are unusual but
                    // mapserver allows them for stacking.
                    if let Some(o) = parsed.opacity {
                        p.composite_opacity = Some(o);
                    }
                    if let Some(bm) = parsed.blend_mode {
                        p.composite_blend_mode = Some(bm);
                    }
                    i = r.end;
                    continue;
                }
            }
            LayerDirective::Template(t) if p.template.is_none() => {
                p.template = parsing::first_unquoted(t);
            }
            LayerDirective::Template(_) => {}
            LayerDirective::Unsupported(t) => {
                warn!(line = t.line, keyword = %t.keyword, "unsupported mapfile construct");
                if is_block_opener(&t.keyword)
                    && let Some(r) = block_range(body, i)
                {
                    i = r.end;
                    continue;
                }
            }
            // re-occurrence of a wins-once scalar (NAME / TITLE / TYPE / DATA
            // / FILTER / CLASSITEM / LABELITEM / GROUP / CONNECTION /
            // CONNECTIONTYPE) after the first is ignored; same for anything
            // outside the known directive set.
            LayerDirective::Name(_)
            | LayerDirective::Title(_)
            | LayerDirective::Type(_)
            | LayerDirective::Data(_)
            | LayerDirective::Filter(_)
            | LayerDirective::ClassItem(_)
            | LayerDirective::LabelItem(_)
            | LayerDirective::Group(_)
            | LayerDirective::Connection(_)
            | LayerDirective::ConnectionType(_)
            | LayerDirective::Unknown => {}
        }
        i += 1;
    }

    p
}

/// Layer-scoped METADATA pre-pass: harvests the keys that affect parse-time
/// hierarchy decisions (`wms_layer_group`). The richer WMS metadata bag is
/// parsed separately by [`parse_layer_metadata_block`] and lives on
/// `p.wms_metadata`.
fn parse_layer_metadata(body: &[Token], p: &mut ParsedLayer) {
    for t in body {
        let key = t.keyword.to_ascii_lowercase();
        let value = t.args.first().map(String::as_str).unwrap_or("");
        if key == "wms_layer_group" && p.wms_layer_group.is_none() {
            p.wms_layer_group = Some(value.to_string());
        }
    }
}

pub(crate) fn parse_scale_token(body: &[Token]) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for t in body {
        if t.keyword.eq_ignore_ascii_case("END") {
            break;
        }
        let raw = match t.keyword.parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 => v as u64,
            _ => continue,
        };
        let min = normalize_n_plus_one(raw);
        // keep the raw `using ...` tail; parse_data lifts the geom/table/id from it.
        if let Some(table) = t.args.first() {
            let cleaned = table.trim().trim_matches('"').to_string();
            if !cleaned.is_empty() {
                out.push((min, cleaned));
            }
        }
    }
    out
}

/// parsed contents of a `COMPOSITE { ... }` block.
#[derive(Debug, Default)]
struct ParsedComposite {
    opacity: Option<f32>,
    blend_mode: Option<mars_style::BlendMode>,
}

/// Parse a COMPOSITE block body. Recognises:
///   - `OPACITY <n>`: mapserver 0..100 percent into a `[0.0, 1.0]` multiplier.
///   - `COMPOP "<name>"`: maps to a [`mars_style::BlendMode`]. Unrecognised
///     names warn and fall through to source-over.
///   - `FILTER`: mapserver raster filter; not supported, emits a warn so the
///     operator notices the directive was dropped.
///   - `COMPFILTER`: mapserver expression syntax; explicitly out of scope and
///     silently ignored.
///
/// Later tokens win for the scalar fields.
fn parse_composite(body: &[Token]) -> ParsedComposite {
    let mut out = ParsedComposite::default();
    for t in body {
        let key = t.keyword.to_ascii_uppercase();
        match key.as_str() {
            "OPACITY" => {
                if let Some(v) = parsing::first_parsed::<f32>(t) {
                    out.opacity = Some((v / 100.0).clamp(0.0, 1.0));
                }
            }
            "COMPOP" => {
                let raw = parsing::first_unquoted(t).unwrap_or_default();
                match map_compop(&raw) {
                    Some(bm) => out.blend_mode = Some(bm),
                    None => {
                        warn!(
                            line = t.line,
                            value = %raw,
                            "unsupported COMPOP value; defaulting to source-over",
                        );
                    }
                }
            }
            "FILTER" => {
                warn!(line = t.line, "COMPOSITE FILTER is not supported; ignoring",);
            }
            "COMPFILTER" => {} // mapserver expression syntax; out of scope
            _ => {}            // unknown directive - silently ignored
        }
    }
    out
}

/// Map a mapserver COMPOP scalar to [`mars_style::BlendMode`]. Recognises the
/// SVG/Porter-Duff names the renderer supports natively; anything outside the
/// set returns `None` so the caller can warn.
fn map_compop(raw: &str) -> Option<mars_style::BlendMode> {
    match raw.to_ascii_lowercase().as_str() {
        "src-over" | "src_over" | "source-over" | "source_over" | "normal" => Some(mars_style::BlendMode::SourceOver),
        "multiply" => Some(mars_style::BlendMode::Multiply),
        "screen" => Some(mars_style::BlendMode::Screen),
        "overlay" => Some(mars_style::BlendMode::Overlay),
        "darken" => Some(mars_style::BlendMode::Darken),
        "lighten" => Some(mars_style::BlendMode::Lighten),
        _ => None,
    }
}

/// parse a MIN/MAXSCALEDENOM argument, applying the N+1 canonicalisation.
/// returns `None` on missing / non-finite / negative input, warning at the
/// token's line with the rejected raw value.
fn parse_scale_denom_arg(t: &Token) -> Option<u64> {
    let arg = t.args.first()?;
    match arg.parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => Some(normalize_n_plus_one(v as u64)),
        _ => {
            warn!(line = t.line, keyword = %t.keyword, value = %arg, "could not parse scale denom");
            None
        }
    }
}

#[cfg(test)]
mod tests;
