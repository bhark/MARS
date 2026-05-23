//! `DescribeFeatureType` -> XSD schema emit.
//!
//! Emits one `<xs:complexType name="...Type">` per requested vector layer,
//! extending `gml:AbstractFeatureType` with one `<xs:element>` per attribute
//! and a `geometry` element typed `gml:GeometryPropertyType`.
//!
//! Phase 1 limitation: `BindingMetadata` does not yet carry per-attribute
//! SQL type info, so every attribute is emitted as `xs:string`. Lifting
//! attribute types into the manifest is a follow-up flagged separately; the
//! emitter is structured so that lift is local.

use std::io::Cursor;

use mars_config::{Config, Layer};
use mars_ows_common::xml_err;
use mars_types::{LayerId, Manifest};
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};

use crate::WfsError;

const NS_XS: &str = "http://www.w3.org/2001/XMLSchema";
const NS_GML: &str = "http://www.opengis.net/gml/3.2";
const NS_WFS: &str = "http://www.opengis.net/wfs/2.0";

/// Render the XSD schema for the requested feature types. An empty
/// `type_names` slice describes every advertised type. Unknown / raster-only
/// types reject with a typed error so the edge can format a clean exception.
pub fn describe_feature_type_xsd(
    cfg: &Config,
    _manifest: &Manifest,
    type_names: &[String],
) -> Result<String, WfsError> {
    let layers: Vec<&Layer> = if type_names.is_empty() {
        cfg.layers.iter().filter(|l| is_vector_layer(l)).collect()
    } else {
        let mut out = Vec::with_capacity(type_names.len());
        for tn in type_names {
            let id = LayerId::new(tn.as_str());
            let layer = cfg
                .layers
                .iter()
                .find(|l| l.name == id)
                .ok_or_else(|| WfsError::UnknownTypeName { type_name: tn.clone() })?;
            if !is_vector_layer(layer) {
                return Err(WfsError::RasterOnlyType { type_name: tn.clone() });
            }
            out.push(layer);
        }
        out
    };

    let mut buf = Cursor::new(Vec::new());
    let mut w = Writer::new(&mut buf);
    w.write_event(Event::Decl(BytesDecl::new(
        "1.0",
        Some(cfg.service.ows.xml_encoding()),
        None,
    )))
    .map_err(xml_err)?;

    let mut schema = BytesStart::new("xs:schema");
    schema.push_attribute(("xmlns:xs", NS_XS));
    schema.push_attribute(("xmlns:gml", NS_GML));
    schema.push_attribute(("xmlns:wfs", NS_WFS));
    schema.push_attribute(("elementFormDefault", "qualified"));
    w.write_event(Event::Start(schema)).map_err(xml_err)?;

    // bring in gml + wfs so the produced schema validates standalone.
    let mut imp_gml = BytesStart::new("xs:import");
    imp_gml.push_attribute(("namespace", NS_GML));
    imp_gml.push_attribute(("schemaLocation", "http://schemas.opengis.net/gml/3.2.1/gml.xsd"));
    w.write_event(Event::Empty(imp_gml)).map_err(xml_err)?;

    for layer in &layers {
        write_feature_element(&mut w, layer)?;
        write_feature_type(&mut w, layer)?;
    }

    w.write_event(Event::End(BytesEnd::new("xs:schema"))).map_err(xml_err)?;

    let bytes = buf.into_inner();
    String::from_utf8(bytes).map_err(|e| WfsError::InvalidParam {
        name: "describe_feature_type",
        reason: e.to_string(),
    })
}

fn write_feature_element<W: std::io::Write>(w: &mut Writer<W>, layer: &Layer) -> Result<(), WfsError> {
    let type_name = format!("{}Type", layer.name.as_str());
    let mut el = BytesStart::new("xs:element");
    el.push_attribute(("name", layer.name.as_str()));
    el.push_attribute(("type", type_name.as_str()));
    el.push_attribute(("substitutionGroup", "gml:AbstractFeature"));
    w.write_event(Event::Empty(el)).map_err(xml_err)
}

fn write_feature_type<W: std::io::Write>(w: &mut Writer<W>, layer: &Layer) -> Result<(), WfsError> {
    let type_name = format!("{}Type", layer.name.as_str());
    let mut ct = BytesStart::new("xs:complexType");
    ct.push_attribute(("name", type_name.as_str()));
    w.write_event(Event::Start(ct)).map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("xs:complexContent")))
        .map_err(xml_err)?;
    let mut ext = BytesStart::new("xs:extension");
    ext.push_attribute(("base", "gml:AbstractFeatureType"));
    w.write_event(Event::Start(ext)).map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("xs:sequence")))
        .map_err(xml_err)?;
    // geometry first; matches mapserver convention.
    let mut geom = BytesStart::new("xs:element");
    geom.push_attribute(("name", "geometry"));
    geom.push_attribute(("type", "gml:GeometryPropertyType"));
    geom.push_attribute(("minOccurs", "0"));
    geom.push_attribute(("maxOccurs", "1"));
    w.write_event(Event::Empty(geom)).map_err(xml_err)?;
    for attr in collect_attribute_names(layer) {
        let mut e = BytesStart::new("xs:element");
        e.push_attribute(("name", attr.as_str()));
        e.push_attribute(("type", "xs:string"));
        e.push_attribute(("minOccurs", "0"));
        e.push_attribute(("maxOccurs", "1"));
        w.write_event(Event::Empty(e)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("xs:sequence")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("xs:extension")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("xs:complexContent")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("xs:complexType")))
        .map_err(xml_err)?;
    Ok(())
}

fn collect_attribute_names(layer: &Layer) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for binding in &layer.sources {
        for a in &binding.attributes {
            if seen.insert(a.clone()) {
                out.push(a.clone());
            }
        }
    }
    out
}

fn is_vector_layer(layer: &Layer) -> bool {
    !layer.sources.is_empty() && layer.raster.is_none()
}

#[cfg(test)]
mod tests;
