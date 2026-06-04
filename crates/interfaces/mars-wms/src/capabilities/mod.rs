//! WMS GetCapabilities document builders.
//!
//! Per-version emit lives in [`v130`] and [`v111`]; this module dispatches
//! on the negotiated [`WmsVersion`] and owns the version-agnostic helpers
//! (bbox derivation, format resolution, XML primitives) shared by both
//! emitters.
//!
//! Both versions render a minimal, valid capabilities body; full format
//! conformance (DCPType / OnlineResource trees) is a future concern. The
//! HTTP edge caches one document per version and swaps both atomically
//! whenever the manifest changes.

mod v111;
mod v130;

use std::collections::HashMap;

use mars_config::{Config, ContactInfo};
use mars_ows_common::{PublicUrl, text_element, xml_err};
use mars_proj::cached_transformer;
use mars_types::{Bbox, CrsCode, ImageFormat, LayerId, Manifest};
use quick_xml::Writer;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use tracing::warn;

use crate::{WmsError, WmsVersion};

/// Render the GetCapabilities XML for the negotiated version. `public` is the
/// resolved public base URL for the request; emitters append `/wms` to it
/// when advertising service-level / DCPType hrefs.
pub fn capabilities_xml(
    cfg: &Config,
    manifest: &Manifest,
    version: WmsVersion,
    public: &PublicUrl,
) -> Result<String, WmsError> {
    match version {
        WmsVersion::V111 => v111::capabilities_xml(cfg, manifest, public),
        WmsVersion::V130 => v130::capabilities_xml(cfg, manifest, public),
    }
}

/// Current update-sequence value advertised on the capabilities root element.
/// Derived from the monotonic manifest version so a client can detect a stale
/// cached document. Spec treats it as opaque; we publish the integer form.
#[must_use]
pub fn update_sequence(manifest: &Manifest) -> String {
    manifest.version.to_string()
}

/// INFO_FORMAT MIME strings advertised in the GetFeatureInfo capability
/// block. Mirrors the set [`crate::feature_info::info_format_mime`] accepts
/// on the request path so capabilities and runtime stay in agreement.
pub(super) const INFO_FORMATS: &[&str] = &[
    "text/plain",
    "text/html",
    "application/json",
    "application/vnd.ogc.fg+json",
    "application/vnd.ogc.gml/3.1.1",
];

/// Per-layer bbox derived from config. Manifest-side cell unions return
/// once the v3 page entries surface per-binding bboxes the wms builder
/// can union by binding-to-layer mapping.
pub(super) fn derive_layer_bboxes(cfg: &Config, _manifest: &Manifest) -> HashMap<LayerId, Bbox> {
    let mut out: HashMap<LayerId, Bbox> = HashMap::new();
    for layer in &cfg.layers {
        if let Some(bbox) = layer.bbox {
            out.entry(layer.name.clone()).or_insert(bbox);
        }
    }
    out
}

/// Resolve a layer's native CRS for capabilities emission. Vector layers
/// take the CRS of the source that feeds their first binding; raster layers
/// take their `raster.source.source_crs`. The fallback when no binding /
/// raster source is set is the first configured `cfg.sources[0]`, which
/// matches the legacy single-source emit shape.
pub(super) fn layer_native_crs<'a>(cfg: &'a Config, layer: &'a mars_config::Layer) -> &'a str {
    if let Some(raster) = layer.raster.as_ref() {
        return raster.source.source_crs.as_str();
    }
    if let Some(first) = layer.sources.first()
        && let Some(src) = cfg.sources.iter().find(|s| s.id == first.source)
    {
        return src.native_crs.as_str();
    }
    cfg.sources.first().map(|s| s.native_crs.as_str()).unwrap_or("")
}

/// Service-wide native CRS used to label the root layer's bbox. Picks the
/// first configured source's CRS so single-source configs keep their prior
/// shape; multi-source configs surface the additional CRSes via
/// [`distinct_native_crses`] in the layer SRS/CRS lists.
pub(super) fn service_root_native_crs(cfg: &Config) -> &str {
    cfg.sources.first().map(|s| s.native_crs.as_str()).unwrap_or("")
}

/// Distinct native CRSes across all configured sources, in `cfg.sources`
/// order. Used to advertise the union of canonical CRSes the service can
/// emit bbox values in without reprojection.
pub(super) fn distinct_native_crses(cfg: &Config) -> Vec<&str> {
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    let mut out: Vec<&str> = Vec::new();
    for s in &cfg.sources {
        let c = s.native_crs.as_str();
        if seen.insert(c) {
            out.push(c);
        }
    }
    out
}

/// Effective advertised CRS list for a layer. Per-layer override wins
/// outright; otherwise the layer inherits the root-layer set (distinct
/// native CRSes plus `service.wms.advertised_crs`, dedup against natives).
/// Order is preserved so the document remains deterministic; native CRSes
/// come first.
pub(super) fn layer_advertised_crses<'a>(cfg: &'a Config, layer: &'a mars_config::Layer) -> Vec<&'a str> {
    if let Some(over) = layer.wms.advertised_crs.as_ref() {
        let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        return over.iter().map(String::as_str).filter(|c| seen.insert(c)).collect();
    }
    let natives = distinct_native_crses(cfg);
    let mut seen: std::collections::BTreeSet<&str> = natives.iter().copied().collect();
    let mut out: Vec<&str> = natives.clone();
    for c in &cfg.service.wms.advertised_crs {
        let s = c.as_str();
        if seen.insert(s) {
            out.push(s);
        }
    }
    out
}

/// Reproject `native_bbox` from `native_crs` to each advertised target CRS
/// and yield ordered `(crs, bbox)` pairs. The native CRS pair is emitted
/// first (no reprojection); subsequent CRSes are reprojected via the
/// per-thread `Transformer` cache. Failures (PROJ rejection, validity
/// envelope mismatch) are logged at `warn` and the CRS is skipped so the
/// capabilities doc stays valid. A per-call HashMap dedupes by target CRS
/// so a layer that advertises the native CRS plus aliases doesn't emit a
/// duplicate bbox.
pub(super) fn multi_crs_bboxes<'a>(
    layer_name: &str,
    native_crs: &'a str,
    native_bbox: Bbox,
    advertised: &[&'a str],
) -> Vec<(&'a str, Bbox)> {
    let mut out: Vec<(&'a str, Bbox)> = Vec::with_capacity(advertised.len().max(1));
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    if !native_crs.is_empty() {
        out.push((native_crs, native_bbox));
        seen.insert(native_crs);
    }
    if native_crs.is_empty() {
        return out;
    }
    let from = CrsCode::new(native_crs);
    for &target in advertised {
        if !seen.insert(target) {
            continue;
        }
        let to = CrsCode::new(target);
        match cached_transformer(&from, &to) {
            Ok(t) => match t.transform_bbox(native_bbox) {
                Ok(bb) => out.push((target, bb)),
                Err(e) => warn!(
                    layer = layer_name,
                    target_crs = target,
                    reason = %e,
                    "capabilities: skipping bbox reprojection"
                ),
            },
            Err(e) => warn!(
                layer = layer_name,
                target_crs = target,
                reason = %e,
                "capabilities: skipping bbox reprojection (transformer unavailable)"
            ),
        }
    }
    out
}

pub(super) fn union_bbox(a: Bbox, b: Bbox) -> Bbox {
    Bbox::new(
        a.min_x.min(b.min_x),
        a.min_y.min(b.min_y),
        a.max_x.max(b.max_x),
        a.max_y.max(b.max_y),
    )
}

/// Resolve the format set the runtime advertises. Falls back to PNG when
/// `interfaces.wms.formats` is omitted, matching `WmsConfig::from_config`.
pub(super) fn configured_formats(cfg: &Config) -> Vec<ImageFormat> {
    let configured = cfg.interfaces.wms.as_ref().map(|w| w.formats.as_slice()).unwrap_or(&[]);
    mars_ows_common::configured_formats(configured, ImageFormat::Png)
}

/// Emit a `<KeywordList>` block with one `<Keyword>` child per entry. No-op
/// when the slice is empty so callers can pass `&cfg.service.ows.keywords`
/// unconditionally.
pub(super) fn write_keyword_list<W: std::io::Write>(w: &mut Writer<W>, keywords: &[String]) -> Result<(), WmsError> {
    if keywords.is_empty() {
        return Ok(());
    }
    w.write_event(Event::Start(BytesStart::new("KeywordList")))
        .map_err(xml_err)?;
    for kw in keywords {
        text_element(w, "Keyword", kw)?;
    }
    w.write_event(Event::End(BytesEnd::new("KeywordList")))
        .map_err(xml_err)?;
    Ok(())
}

/// Emit an empty `<OnlineResource xlink:type="simple" xlink:href="..."/>`.
/// xmlns:xlink is declared per-element since the root WMS element does not
/// pre-declare it.
pub(super) fn write_online_resource<W: std::io::Write>(w: &mut Writer<W>, href: &str) -> Result<(), WmsError> {
    let mut or = BytesStart::new("OnlineResource");
    or.push_attribute(("xmlns:xlink", "http://www.w3.org/1999/xlink"));
    or.push_attribute(("xlink:type", "simple"));
    or.push_attribute(("xlink:href", href));
    w.write_event(Event::Empty(or)).map_err(xml_err)
}

/// Emit `<DCPType><HTTP><Get><OnlineResource .../></Get></HTTP></DCPType>`.
/// Both WMS 1.1.1 and 1.3.0 use the same DCPType shape - only the parent
/// operation element differs.
pub(super) fn write_dcp_type<W: std::io::Write>(w: &mut Writer<W>, href: &str) -> Result<(), WmsError> {
    w.write_event(Event::Start(BytesStart::new("DCPType")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("HTTP"))).map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("Get"))).map_err(xml_err)?;
    write_online_resource(w, href)?;
    w.write_event(Event::End(BytesEnd::new("Get"))).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("HTTP"))).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("DCPType"))).map_err(xml_err)?;
    Ok(())
}

/// Emit `<ContactInformation>` with whichever sub-elements have content.
/// Returns early without writing anything when nothing is to be emitted, so
/// callers can call unconditionally. `fallback_email` is consulted when
/// `contact.email` is empty - this preserves the legacy top-level
/// `service.contact_email` shorthand.
pub(super) fn write_contact_information<W: std::io::Write>(
    w: &mut Writer<W>,
    contact: &ContactInfo,
    fallback_email: &str,
) -> Result<(), WmsError> {
    let email = if !contact.email.is_empty() {
        contact.email.as_str()
    } else {
        fallback_email
    };
    if contact.is_empty() && email.is_empty() {
        return Ok(());
    }
    w.write_event(Event::Start(BytesStart::new("ContactInformation")))
        .map_err(xml_err)?;
    if !contact.person.is_empty() || !contact.organization.is_empty() {
        w.write_event(Event::Start(BytesStart::new("ContactPersonPrimary")))
            .map_err(xml_err)?;
        if !contact.person.is_empty() {
            text_element(w, "ContactPerson", &contact.person)?;
        }
        if !contact.organization.is_empty() {
            text_element(w, "ContactOrganization", &contact.organization)?;
        }
        w.write_event(Event::End(BytesEnd::new("ContactPersonPrimary")))
            .map_err(xml_err)?;
    }
    if !contact.position.is_empty() {
        text_element(w, "ContactPosition", &contact.position)?;
    }
    if !contact.address.is_empty() {
        let a = &contact.address;
        w.write_event(Event::Start(BytesStart::new("ContactAddress")))
            .map_err(xml_err)?;
        // AddressType defaults to "postal" when omitted - MapServer's behavior
        // and the most common WMS deployment convention.
        let addr_type = if a.type_.is_empty() { "postal" } else { a.type_.as_str() };
        text_element(w, "AddressType", addr_type)?;
        if !a.street.is_empty() {
            text_element(w, "Address", &a.street)?;
        }
        if !a.city.is_empty() {
            text_element(w, "City", &a.city)?;
        }
        if !a.state_or_province.is_empty() {
            text_element(w, "StateOrProvince", &a.state_or_province)?;
        }
        if !a.postcode.is_empty() {
            text_element(w, "PostCode", &a.postcode)?;
        }
        if !a.country.is_empty() {
            text_element(w, "Country", &a.country)?;
        }
        w.write_event(Event::End(BytesEnd::new("ContactAddress")))
            .map_err(xml_err)?;
    }
    if !contact.phone.is_empty() {
        text_element(w, "ContactVoiceTelephone", &contact.phone)?;
    }
    if !contact.fax.is_empty() {
        text_element(w, "ContactFacsimileTelephone", &contact.fax)?;
    }
    if !email.is_empty() {
        text_element(w, "ContactElectronicMailAddress", email)?;
    }
    w.write_event(Event::End(BytesEnd::new("ContactInformation")))
        .map_err(xml_err)?;
    Ok(())
}

/// Per-layer `<Style>` advertisement. One entry per configured class so
/// clients can address legends class-by-class via `RULE=`; layers without
/// classes collapse to a single "default" style matching the runtime's
/// fall-through swatch.
///
/// `rule` is `None` only for the synthesised default; class-derived entries
/// always pass a value (empty class names get a stable `class-{idx}`
/// fallback so the LegendURL stays addressable). `title` falls back to the
/// style name when the class title is empty.
pub(super) struct StyleAd {
    pub name: String,
    pub title: String,
    pub rule: Option<String>,
}

/// Derive the advertised class-name list for a layer. Empty class names get
/// a stable `class-{idx}` fallback so capabilities, `STYLES=` validation,
/// and LegendURL all reference the same identifier. Single source of truth
/// shared by [`crate::WmsConfig::from_config`] and [`style_advertisements`].
pub(crate) fn derive_class_names(layer: &mars_config::Layer) -> Vec<String> {
    layer
        .classes
        .iter()
        .enumerate()
        .map(|(idx, c)| {
            if c.name.is_empty() {
                format!("class-{idx}")
            } else {
                c.name.clone()
            }
        })
        .collect()
}

pub(super) fn style_advertisements(layer: &mars_config::Layer) -> Vec<StyleAd> {
    if layer.classes.is_empty() {
        return vec![StyleAd {
            name: "default".into(),
            title: "Default style".into(),
            rule: None,
        }];
    }
    derive_class_names(layer)
        .into_iter()
        .zip(layer.classes.iter())
        .map(|(name, c)| {
            let title = if c.title.is_empty() {
                name.clone()
            } else {
                c.title.clone()
            };
            StyleAd {
                rule: Some(name.clone()),
                name,
                title,
            }
        })
        .collect()
}

/// Resolve the per-operation advertised format list. When the service-level
/// override is set, return its strings verbatim. Otherwise fall back to the
/// renderable formats resolved by [`configured_formats`], mapped to their
/// MIME strings.
pub(super) fn resolved_request_formats(override_list: &[String], fallback: &[ImageFormat]) -> Vec<String> {
    if !override_list.is_empty() {
        override_list.to_vec()
    } else {
        fallback.iter().map(|f| f.mime().to_string()).collect()
    }
}

/// Node in the WMS GetCapabilities layer tree. Interior nodes are
/// synthesised from `Layer.group` path segments and carry only a `title`
/// from the segment string; leaf nodes wrap an actual configured layer
/// and emit the full per-layer block (Name, Title, BoundingBox, Style).
///
/// Built with a stable child ordering: synthesised group children first
/// (alphabetical by segment), real layer children second (config order).
/// This keeps GetCapabilities output deterministic across config reloads.
pub(super) struct LayerNode<'a> {
    pub title: String,
    pub leaf: Option<&'a mars_config::Layer>,
    pub group_children: std::collections::BTreeMap<String, LayerNode<'a>>,
    pub layer_children: Vec<LayerNode<'a>>,
}

impl<'a> LayerNode<'a> {
    fn new_group(title: String) -> Self {
        Self {
            title,
            leaf: None,
            group_children: Default::default(),
            layer_children: Vec::new(),
        }
    }

    fn new_leaf(layer: &'a mars_config::Layer) -> Self {
        Self {
            title: String::new(),
            leaf: Some(layer),
            group_children: Default::default(),
            layer_children: Vec::new(),
        }
    }
}

/// Split a `Layer.group` value into normalised path segments.
/// Empty / whitespace segments are dropped; leading and trailing slashes
/// are tolerated. Used to bucket layers into the capabilities tree.
fn split_group_path(path: &str) -> Vec<&str> {
    path.split('/').map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// Build a [`LayerNode`] tree where each `Layer.group` path inserts the
/// layer as a leaf at the resolved depth. Layers without a group hang off
/// the root.
pub(super) fn build_layer_tree<'a>(layers: &'a [mars_config::Layer]) -> LayerNode<'a> {
    let mut root = LayerNode::new_group(String::new());
    for layer in layers {
        let segments: Vec<&str> = layer.group.as_deref().map(split_group_path).unwrap_or_default();
        let mut cursor = &mut root;
        for seg in &segments {
            cursor = cursor
                .group_children
                .entry((*seg).to_string())
                .or_insert_with(|| LayerNode::new_group((*seg).to_string()));
        }
        cursor.layer_children.push(LayerNode::new_leaf(layer));
    }
    root
}
