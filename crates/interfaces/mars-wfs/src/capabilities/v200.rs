//! WFS 2.0.0 GetCapabilities document. Implements the minimum the spec
//! requires: ServiceIdentification, ServiceProvider, OperationsMetadata,
//! FeatureTypeList, Filter_Capabilities.

use std::io::Cursor;

use mars_config::Config;
use mars_ows_common::{text_element, xml_err};
use mars_proj::cached_transformer;
use mars_types::{Bbox, CrsCode, LayerId, Manifest};
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};
use tracing::warn;

use crate::WfsError;
use crate::namespace;

const NS_WFS: &str = "http://www.opengis.net/wfs/2.0";
const NS_FES: &str = "http://www.opengis.net/fes/2.0";
const NS_OWS: &str = "http://www.opengis.net/ows/1.1";
const NS_XLINK: &str = "http://www.w3.org/1999/xlink";
const NS_GML: &str = "http://www.opengis.net/gml/3.2";

const SPATIAL_OPS: &[&str] = &[
    "BBOX",
    "Equals",
    "Disjoint",
    "Intersects",
    "Touches",
    "Crosses",
    "Within",
    "Contains",
    "Overlaps",
];
const TEMPORAL_OPS: &[&str] = &["After", "Before", "Begins", "During", "TEquals"];
const COMPARISON_OPS: &[&str] = &[
    "PropertyIsEqualTo",
    "PropertyIsNotEqualTo",
    "PropertyIsLessThan",
    "PropertyIsGreaterThan",
    "PropertyIsLessThanOrEqualTo",
    "PropertyIsGreaterThanOrEqualTo",
    "PropertyIsLike",
    "PropertyIsNull",
    "PropertyIsBetween",
];

pub(super) fn capabilities_xml(cfg: &Config, manifest: &Manifest, public_url: &str) -> Result<String, WfsError> {
    let mut buf = Cursor::new(Vec::new());
    let mut w = Writer::new(&mut buf);

    w.write_event(Event::Decl(BytesDecl::new(
        "1.0",
        Some(cfg.service.ows.xml_encoding()),
        None,
    )))
    .map_err(xml_err)?;

    let mut root = BytesStart::new("wfs:WFS_Capabilities");
    root.push_attribute(("version", "2.0.0"));
    root.push_attribute(("xmlns:wfs", NS_WFS));
    root.push_attribute(("xmlns:ows", NS_OWS));
    root.push_attribute(("xmlns:fes", NS_FES));
    root.push_attribute(("xmlns:xlink", NS_XLINK));
    root.push_attribute(("xmlns:gml", NS_GML));
    let ns_attr_name;
    if let Some(ns) = namespace::default_namespace(cfg) {
        ns_attr_name = format!("xmlns:{}", ns.prefix);
        root.push_attribute((ns_attr_name.as_str(), ns.uri.as_str()));
    }
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    write_service_identification(&mut w, cfg)?;
    write_service_provider(&mut w, cfg)?;
    write_operations_metadata(&mut w, cfg, public_url)?;
    write_feature_type_list(&mut w, cfg, manifest)?;
    write_filter_capabilities(&mut w)?;

    w.write_event(Event::End(BytesEnd::new("wfs:WFS_Capabilities")))
        .map_err(xml_err)?;

    String::from_utf8(buf.into_inner()).map_err(|e| WfsError::InvalidParam {
        name: "capabilities",
        reason: e.to_string(),
    })
}

fn write_service_identification<W: std::io::Write>(w: &mut Writer<W>, cfg: &Config) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("ows:ServiceIdentification")))
        .map_err(xml_err)?;
    text_element(w, "ows:Title", &cfg.service.title)?;
    text_element(w, "ows:Abstract", &cfg.service.abstract_)?;
    write_ows_keywords(w, &cfg.service.ows.keywords)?;
    text_element(w, "ows:ServiceType", "WFS")?;
    text_element(w, "ows:ServiceTypeVersion", "2.0.0")?;
    if let Some(fees) = cfg.service.ows.fees.as_deref() {
        text_element(w, "ows:Fees", fees)?;
    }
    if let Some(ac) = cfg.service.ows.access_constraints.as_deref() {
        text_element(w, "ows:AccessConstraints", ac)?;
    }
    w.write_event(Event::End(BytesEnd::new("ows:ServiceIdentification")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_service_provider<W: std::io::Write>(w: &mut Writer<W>, cfg: &Config) -> Result<(), WfsError> {
    let contact = &cfg.service.contact;
    let email = if !contact.email.is_empty() {
        contact.email.as_str()
    } else {
        cfg.service.contact_email.as_str()
    };
    let provider_name = if contact.organization.is_empty() {
        cfg.service.title.as_str()
    } else {
        contact.organization.as_str()
    };
    w.write_event(Event::Start(BytesStart::new("ows:ServiceProvider")))
        .map_err(xml_err)?;
    text_element(w, "ows:ProviderName", provider_name)?;
    w.write_event(Event::Start(BytesStart::new("ows:ServiceContact")))
        .map_err(xml_err)?;
    if !contact.person.is_empty() {
        text_element(w, "ows:IndividualName", &contact.person)?;
    }
    if !contact.position.is_empty() {
        text_element(w, "ows:PositionName", &contact.position)?;
    }
    if !email.is_empty() || !contact.phone.is_empty() {
        w.write_event(Event::Start(BytesStart::new("ows:ContactInfo")))
            .map_err(xml_err)?;
        if !contact.phone.is_empty() {
            w.write_event(Event::Start(BytesStart::new("ows:Phone")))
                .map_err(xml_err)?;
            text_element(w, "ows:Voice", &contact.phone)?;
            w.write_event(Event::End(BytesEnd::new("ows:Phone"))).map_err(xml_err)?;
        }
        if !email.is_empty() {
            w.write_event(Event::Start(BytesStart::new("ows:Address")))
                .map_err(xml_err)?;
            text_element(w, "ows:ElectronicMailAddress", email)?;
            w.write_event(Event::End(BytesEnd::new("ows:Address")))
                .map_err(xml_err)?;
        }
        w.write_event(Event::End(BytesEnd::new("ows:ContactInfo")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("ows:ServiceContact")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("ows:ServiceProvider")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_operations_metadata<W: std::io::Write>(
    w: &mut Writer<W>,
    cfg: &Config,
    public_url: &str,
) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("ows:OperationsMetadata")))
        .map_err(xml_err)?;
    let href = format!("{}{}", public_url.trim_end_matches('/'), "/wfs");
    let advertised_formats = advertised_output_formats(cfg);
    write_operation(w, "GetCapabilities", &href, &[("AcceptVersions", &["2.0.0"])])?;
    write_operation(
        w,
        "DescribeFeatureType",
        &href,
        &[("outputFormat", &["application/gml+xml; version=3.2"])],
    )?;
    let getfeature_formats: Vec<&str> = advertised_formats.iter().map(String::as_str).collect();
    write_operation(
        w,
        "GetFeature",
        &href,
        &[
            ("resultType", &["results", "hits"]),
            ("outputFormat", &getfeature_formats),
        ],
    )?;
    write_operation(w, "GetPropertyValue", &href, &[("outputFormat", &getfeature_formats)])?;
    write_operation(w, "ListStoredQueries", &href, &[])?;
    write_operation(w, "DescribeStoredQueries", &href, &[])?;

    write_constraint(w, "ImplementsBasicWFS", true)?;
    write_constraint(w, "ImplementsTransactionalWFS", false)?;
    write_constraint(w, "ImplementsLockingWFS", false)?;
    write_constraint(w, "KVPEncoding", true)?;
    write_constraint(w, "XMLEncoding", false)?;
    write_constraint(w, "SOAPEncoding", false)?;
    write_constraint(w, "ImplementsInheritance", false)?;
    write_constraint(w, "ImplementsRemoteResolve", false)?;
    write_constraint(w, "ImplementsResultPaging", true)?;
    write_constraint(w, "ImplementsStandardJoins", false)?;
    write_constraint(w, "ImplementsSpatialJoins", false)?;
    write_constraint(w, "ImplementsTemporalJoins", false)?;
    write_constraint(w, "ImplementsFeatureVersioning", false)?;
    write_constraint(w, "ManageStoredQueries", false)?;

    w.write_event(Event::End(BytesEnd::new("ows:OperationsMetadata")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_operation<W: std::io::Write>(
    w: &mut Writer<W>,
    name: &str,
    href: &str,
    parameters: &[(&str, &[&str])],
) -> Result<(), WfsError> {
    let mut op = BytesStart::new("ows:Operation");
    op.push_attribute(("name", name));
    w.write_event(Event::Start(op)).map_err(xml_err)?;
    // DCP
    w.write_event(Event::Start(BytesStart::new("ows:DCP")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("ows:HTTP")))
        .map_err(xml_err)?;
    let mut get = BytesStart::new("ows:Get");
    get.push_attribute(("xlink:href", href));
    w.write_event(Event::Empty(get)).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("ows:HTTP"))).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("ows:DCP"))).map_err(xml_err)?;

    for (param_name, allowed) in parameters {
        let mut p = BytesStart::new("ows:Parameter");
        p.push_attribute(("name", *param_name));
        w.write_event(Event::Start(p)).map_err(xml_err)?;
        w.write_event(Event::Start(BytesStart::new("ows:AllowedValues")))
            .map_err(xml_err)?;
        for v in *allowed {
            text_element(w, "ows:Value", v)?;
        }
        w.write_event(Event::End(BytesEnd::new("ows:AllowedValues")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("ows:Parameter")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("ows:Operation")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_constraint<W: std::io::Write>(w: &mut Writer<W>, name: &str, value: bool) -> Result<(), WfsError> {
    let mut c = BytesStart::new("ows:Constraint");
    c.push_attribute(("name", name));
    w.write_event(Event::Start(c)).map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("ows:NoValues")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("ows:NoValues")))
        .map_err(xml_err)?;
    text_element(w, "ows:DefaultValue", if value { "TRUE" } else { "FALSE" })?;
    w.write_event(Event::End(BytesEnd::new("ows:Constraint")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_feature_type_list<W: std::io::Write>(
    w: &mut Writer<W>,
    cfg: &Config,
    manifest: &Manifest,
) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("wfs:FeatureTypeList")))
        .map_err(xml_err)?;
    for layer in &cfg.layers {
        if !is_vector_layer(layer) {
            continue;
        }
        if !layer.permits_op(mars_config::ServiceOp::WfsGetFeature)
            && !layer.permits_op(mars_config::ServiceOp::WfsGetCapabilities)
        {
            continue;
        }
        write_feature_type(w, cfg, layer, manifest)?;
    }
    w.write_event(Event::End(BytesEnd::new("wfs:FeatureTypeList")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_feature_type<W: std::io::Write>(
    w: &mut Writer<W>,
    cfg: &Config,
    layer: &mars_config::Layer,
    manifest: &Manifest,
) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("wfs:FeatureType")))
        .map_err(xml_err)?;
    text_element(w, "wfs:Name", &namespace::qualified_name(cfg, &layer.name))?;
    text_element(w, "wfs:Title", &layer.title)?;
    if !layer.abstract_.is_empty() {
        text_element(w, "wfs:Abstract", &layer.abstract_)?;
    }
    write_ows_keywords(w, &layer.ows.keywords)?;

    let native = native_crs_for_layer(cfg, layer);
    text_element(w, "wfs:DefaultCRS", native.as_str())?;
    for extra in &cfg.interfaces.wfs.declared_crs {
        if extra != native.as_str() {
            text_element(w, "wfs:OtherCRS", extra)?;
        }
    }

    // wgs84 bounding box; derived from manifest BindingMetadata when present,
    // else from the config-declared layer bbox if any.
    if let Some(bbox) = wgs84_bbox_for_layer(cfg, layer, manifest) {
        write_wgs84_bbox(w, bbox)?;
    }

    w.write_event(Event::End(BytesEnd::new("wfs:FeatureType")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_wgs84_bbox<W: std::io::Write>(w: &mut Writer<W>, bbox: Bbox) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("ows:WGS84BoundingBox")))
        .map_err(xml_err)?;
    text_element(w, "ows:LowerCorner", &format!("{} {}", bbox.min_x, bbox.min_y))?;
    text_element(w, "ows:UpperCorner", &format!("{} {}", bbox.max_x, bbox.max_y))?;
    w.write_event(Event::End(BytesEnd::new("ows:WGS84BoundingBox")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_filter_capabilities<W: std::io::Write>(w: &mut Writer<W>) -> Result<(), WfsError> {
    w.write_event(Event::Start(BytesStart::new("fes:Filter_Capabilities")))
        .map_err(xml_err)?;
    // conformance block
    w.write_event(Event::Start(BytesStart::new("fes:Conformance")))
        .map_err(xml_err)?;
    for name in [
        "ImplementsQuery",
        "ImplementsAdHocQuery",
        "ImplementsFunctions",
        "ImplementsResourceId",
        "ImplementsMinStandardFilter",
        "ImplementsStandardFilter",
        "ImplementsMinSpatialFilter",
        "ImplementsSpatialFilter",
        "ImplementsMinTemporalFilter",
        "ImplementsTemporalFilter",
        "ImplementsVersionNav",
        "ImplementsSorting",
        "ImplementsExtendedOperators",
        "ImplementsMinimumXPath",
        "ImplementsSchemaElementFunc",
    ] {
        let on = matches!(
            name,
            "ImplementsQuery"
                | "ImplementsAdHocQuery"
                | "ImplementsResourceId"
                | "ImplementsMinStandardFilter"
                | "ImplementsStandardFilter"
                | "ImplementsMinSpatialFilter"
                | "ImplementsSpatialFilter"
                | "ImplementsMinTemporalFilter"
                | "ImplementsTemporalFilter"
                | "ImplementsSorting"
        );
        let mut c = BytesStart::new("fes:Constraint");
        c.push_attribute(("name", name));
        w.write_event(Event::Start(c)).map_err(xml_err)?;
        w.write_event(Event::Start(BytesStart::new("ows:NoValues")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("ows:NoValues")))
            .map_err(xml_err)?;
        text_element(w, "ows:DefaultValue", if on { "TRUE" } else { "FALSE" })?;
        w.write_event(Event::End(BytesEnd::new("fes:Constraint")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:Conformance")))
        .map_err(xml_err)?;

    // spatial operators
    w.write_event(Event::Start(BytesStart::new("fes:Spatial_Capabilities")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("fes:GeometryOperands")))
        .map_err(xml_err)?;
    for g in [
        "gml:Envelope",
        "gml:Point",
        "gml:LineString",
        "gml:Polygon",
        "gml:MultiPoint",
        "gml:MultiLineString",
        "gml:MultiPolygon",
    ] {
        let mut e = BytesStart::new("fes:GeometryOperand");
        e.push_attribute(("name", g));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:GeometryOperands")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("fes:SpatialOperators")))
        .map_err(xml_err)?;
    for op in SPATIAL_OPS {
        let mut e = BytesStart::new("fes:SpatialOperator");
        e.push_attribute(("name", *op));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:SpatialOperators")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("fes:Spatial_Capabilities")))
        .map_err(xml_err)?;

    // temporal operators
    w.write_event(Event::Start(BytesStart::new("fes:Temporal_Capabilities")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("fes:TemporalOperands")))
        .map_err(xml_err)?;
    for t in ["gml:TimeInstant", "gml:TimePeriod"] {
        let mut e = BytesStart::new("fes:TemporalOperand");
        e.push_attribute(("name", t));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:TemporalOperands")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("fes:TemporalOperators")))
        .map_err(xml_err)?;
    for op in TEMPORAL_OPS {
        let mut e = BytesStart::new("fes:TemporalOperator");
        e.push_attribute(("name", *op));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:TemporalOperators")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("fes:Temporal_Capabilities")))
        .map_err(xml_err)?;

    // scalar (comparison + logical) operators
    w.write_event(Event::Start(BytesStart::new("fes:Scalar_Capabilities")))
        .map_err(xml_err)?;
    w.write_event(Event::Empty(BytesStart::new("fes:LogicalOperators")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("fes:ComparisonOperators")))
        .map_err(xml_err)?;
    for op in COMPARISON_OPS {
        let mut e = BytesStart::new("fes:ComparisonOperator");
        e.push_attribute(("name", *op));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fes:ComparisonOperators")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("fes:Scalar_Capabilities")))
        .map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("fes:Filter_Capabilities")))
        .map_err(xml_err)?;
    Ok(())
}

fn write_ows_keywords<W: std::io::Write>(w: &mut Writer<W>, keywords: &[String]) -> Result<(), WfsError> {
    if keywords.is_empty() {
        return Ok(());
    }
    w.write_event(Event::Start(BytesStart::new("ows:Keywords")))
        .map_err(xml_err)?;
    for kw in keywords {
        text_element(w, "ows:Keyword", kw)?;
    }
    w.write_event(Event::End(BytesEnd::new("ows:Keywords")))
        .map_err(xml_err)?;
    Ok(())
}

fn advertised_output_formats(cfg: &Config) -> Vec<String> {
    let formats = &cfg.interfaces.wfs.formats;
    if formats.is_empty() {
        return vec![
            "application/geo+json".to_owned(),
            "application/gml+xml; version=3.2".to_owned(),
        ];
    }
    formats.clone()
}

fn is_vector_layer(layer: &mars_config::Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}

fn native_crs_for_layer(cfg: &Config, layer: &mars_config::Layer) -> CrsCode {
    layer
        .sources
        .first()
        .and_then(|sb| cfg.sources.iter().find(|s| s.id == sb.source))
        .map(|s| s.native_crs.clone())
        .or_else(|| cfg.sources.first().map(|s| s.native_crs.clone()))
        .unwrap_or_else(|| CrsCode::new("EPSG:4326"))
}

/// Resolve a layer's bbox in WGS84.
///
/// Picks the union of `BindingMetadata::combined_bbox` for every binding the
/// layer references in the current manifest, falling back to the
/// config-declared `layer.bbox` (assumed to be in the layer's native CRS).
fn wgs84_bbox_for_layer(cfg: &Config, layer: &mars_config::Layer, manifest: &Manifest) -> Option<Bbox> {
    let native = native_crs_for_layer(cfg, layer);
    let bb = manifest_bbox_for_layer(layer, manifest).or(layer.bbox)?;
    reproject_to_wgs84(layer.name.as_str(), &native, bb)
}

fn manifest_bbox_for_layer(layer: &mars_config::Layer, manifest: &Manifest) -> Option<Bbox> {
    let mut acc: Option<Bbox> = None;
    for binding in &manifest.bindings {
        if !binding_belongs_to_layer(&binding.binding_id, &layer.name) {
            continue;
        }
        acc = Some(match acc {
            Some(prev) => union_bbox(prev, binding.combined_bbox),
            None => binding.combined_bbox,
        });
    }
    acc
}

/// Heuristic association of a binding id to its owning layer. The compiler
/// names bindings `<layer>.<idx>`; we accept any binding id that starts with
/// `<layer>.` or matches the layer name exactly so this remains forward-
/// compatible if the naming scheme changes.
fn binding_belongs_to_layer(binding_id: &mars_types::BindingId, layer: &LayerId) -> bool {
    let bid = binding_id.as_str();
    let lid = layer.as_str();
    bid == lid || bid.starts_with(&format!("{lid}."))
}

fn union_bbox(a: Bbox, b: Bbox) -> Bbox {
    Bbox::new(
        a.min_x.min(b.min_x),
        a.min_y.min(b.min_y),
        a.max_x.max(b.max_x),
        a.max_y.max(b.max_y),
    )
}

fn reproject_to_wgs84(layer: &str, native: &CrsCode, bb: Bbox) -> Option<Bbox> {
    let target = CrsCode::new("EPSG:4326");
    if native.as_str() == target.as_str() {
        return Some(bb);
    }
    match cached_transformer(native, &target) {
        Ok(t) => match t.transform_bbox(bb) {
            Ok(out) => Some(out),
            Err(e) => {
                warn!(layer, reason = %e, "wfs capabilities: bbox reproject failed; omitting");
                None
            }
        },
        Err(e) => {
            warn!(layer, reason = %e, "wfs capabilities: transformer unavailable; omitting bbox");
            None
        }
    }
}
