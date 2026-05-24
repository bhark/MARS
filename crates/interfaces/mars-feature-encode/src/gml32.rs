//! WKB -> GML 3.2 FeatureCollection writer.
//!
//! Targets the WFS 2.0 SF2 (Simple Features) profile: every feature is
//! wrapped in `<wfs:member>`, and the GeometryPropertyType payload is a
//! direct `gml:*` geometry element with `srsName` derived from `crs_out`.

use std::io::Cursor;
use std::io::Write;

use mars_features::{AttrValue, RowBytes};
use mars_types::CrsCode;
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use super::EncodeError;
use super::wkb::{self, Coord, Geom};

const NS_WFS: &str = "http://www.opengis.net/wfs/2.0";
const NS_GML: &str = "http://www.opengis.net/gml/3.2";

/// Write a GML 3.2 `wfs:FeatureCollection`.
///
/// `type_name` is the feature element wire name (e.g. `"poi"` or
/// `"ex:poi"`) used to wrap per-feature payloads as
/// `<type_name>...</type_name>`. `namespace`, when `Some((prefix, uri))`,
/// pushes `xmlns:{prefix}="{uri}"` on the collection envelope so the
/// qualified feature element resolves. `total_matched` and the collected
/// row count populate the `numberMatched`/`numberReturned` attributes on
/// the collection envelope.
pub fn write_feature_collection_gml32<W, I>(
    writer: W,
    type_name: &str,
    namespace: Option<(&str, &str)>,
    rows: I,
    total_matched: Option<u64>,
    crs_out: &CrsCode,
) -> Result<(), EncodeError>
where
    W: Write,
    I: IntoIterator<Item = RowBytes>,
{
    // collect first so numberReturned can be stamped on the root element.
    let collected: Vec<RowBytes> = rows.into_iter().collect();
    let returned: u64 = collected.len() as u64;

    let mut out = Cursor::new(Vec::new());
    {
        let mut w = Writer::new(&mut out);
        w.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
            .map_err(xml_err)?;

        let mut root = BytesStart::new("wfs:FeatureCollection");
        root.push_attribute(("xmlns:wfs", NS_WFS));
        root.push_attribute(("xmlns:gml", NS_GML));
        let ns_attr_name;
        if let Some((prefix, uri)) = namespace {
            ns_attr_name = format!("xmlns:{prefix}");
            root.push_attribute((ns_attr_name.as_str(), uri));
        }
        let total_str;
        if let Some(t) = total_matched {
            total_str = t.to_string();
            root.push_attribute(("numberMatched", total_str.as_str()));
        } else {
            root.push_attribute(("numberMatched", "unknown"));
        }
        let returned_str = returned.to_string();
        root.push_attribute(("numberReturned", returned_str.as_str()));
        // timestamp left to the http edge to inject (it owns the wall clock);
        // omitted here so the encoder stays clock-free.
        w.write_event(Event::Start(root)).map_err(xml_err)?;

        for row in &collected {
            w.write_event(Event::Start(BytesStart::new("wfs:member")))
                .map_err(xml_err)?;
            // namespace decl on the collection envelope already; no per-feature xmlns.
            write_feature_into(&mut w, type_name, None, row, crs_out)?;
            w.write_event(Event::End(BytesEnd::new("wfs:member")))
                .map_err(xml_err)?;
        }

        w.write_event(Event::End(BytesEnd::new("wfs:FeatureCollection")))
            .map_err(xml_err)?;
    }
    let mut writer = writer;
    writer.write_all(&out.into_inner())?;
    Ok(())
}

/// Write a single feature element (no `wfs:member` wrapper). Used by the
/// `GetFeatureById` stored query which returns a bare feature.
///
/// `namespace`, when `Some((prefix, uri))`, stamps `xmlns:{prefix}="{uri}"`
/// directly on the feature element so the standalone document is well-formed.
pub fn write_feature<W: Write>(
    writer: W,
    type_name: &str,
    namespace: Option<(&str, &str)>,
    row: &RowBytes,
    crs_out: &CrsCode,
) -> Result<(), EncodeError> {
    let mut out = Cursor::new(Vec::new());
    {
        let mut w = Writer::new(&mut out);
        write_feature_into(&mut w, type_name, namespace, row, crs_out)?;
    }
    let mut writer = writer;
    writer.write_all(&out.into_inner())?;
    Ok(())
}

fn write_feature_into<W: Write>(
    w: &mut Writer<W>,
    type_name: &str,
    namespace: Option<(&str, &str)>,
    row: &RowBytes,
    crs_out: &CrsCode,
) -> Result<(), EncodeError> {
    let mut tag = BytesStart::new(type_name);
    let fid = format!("{type_name}.{}", row.feature_id);
    tag.push_attribute(("gml:id", fid.as_str()));
    let ns_attr_name;
    if let Some((prefix, uri)) = namespace {
        ns_attr_name = format!("xmlns:{prefix}");
        tag.push_attribute((ns_attr_name.as_str(), uri));
    }
    w.write_event(Event::Start(tag)).map_err(xml_err)?;

    for (name, value) in &row.attributes {
        text_element_attr(w, name, value)?;
    }
    if !row.geometry.is_empty() {
        w.write_event(Event::Start(BytesStart::new("geometry")))
            .map_err(xml_err)?;
        let parsed = wkb::parse(row.geometry.as_ref())?;
        write_geometry(w, &parsed, crs_out, &fid)?;
        w.write_event(Event::End(BytesEnd::new("geometry"))).map_err(xml_err)?;
    }

    w.write_event(Event::End(BytesEnd::new(type_name))).map_err(xml_err)?;
    Ok(())
}

fn write_geometry<W: Write>(w: &mut Writer<W>, g: &Geom, crs_out: &CrsCode, fid: &str) -> Result<(), EncodeError> {
    let srs = srs_attr(crs_out);
    match g {
        Geom::Point(c) => {
            write_with_srs(w, "gml:Point", &srs, Some(&format!("{fid}.pt")), |w| write_pos(w, c))?;
        }
        Geom::LineString(pts) => {
            write_with_srs(w, "gml:LineString", &srs, Some(&format!("{fid}.ls")), |w| {
                write_pos_list(w, pts)
            })?;
        }
        Geom::Polygon(rings) => {
            write_polygon(w, rings, &srs, &format!("{fid}.pg"))?;
        }
        Geom::MultiPoint(pts) => {
            write_with_srs(w, "gml:MultiPoint", &srs, Some(&format!("{fid}.mpt")), |w| {
                for (idx, p) in pts.iter().enumerate() {
                    w.write_event(Event::Start(BytesStart::new("gml:pointMember")))
                        .map_err(xml_err)?;
                    write_with_srs(w, "gml:Point", "", Some(&format!("{fid}.mpt.{idx}")), |w| {
                        write_pos(w, p)
                    })?;
                    w.write_event(Event::End(BytesEnd::new("gml:pointMember")))
                        .map_err(xml_err)?;
                }
                Ok(())
            })?;
        }
        Geom::MultiLineString(ls) => {
            write_with_srs(w, "gml:MultiCurve", &srs, Some(&format!("{fid}.mls")), |w| {
                for (idx, line) in ls.iter().enumerate() {
                    w.write_event(Event::Start(BytesStart::new("gml:curveMember")))
                        .map_err(xml_err)?;
                    write_with_srs(w, "gml:LineString", "", Some(&format!("{fid}.mls.{idx}")), |w| {
                        write_pos_list(w, line)
                    })?;
                    w.write_event(Event::End(BytesEnd::new("gml:curveMember")))
                        .map_err(xml_err)?;
                }
                Ok(())
            })?;
        }
        Geom::MultiPolygon(polys) => {
            write_with_srs(w, "gml:MultiSurface", &srs, Some(&format!("{fid}.mpg")), |w| {
                for (idx, rings) in polys.iter().enumerate() {
                    w.write_event(Event::Start(BytesStart::new("gml:surfaceMember")))
                        .map_err(xml_err)?;
                    write_polygon(w, rings, "", &format!("{fid}.mpg.{idx}"))?;
                    w.write_event(Event::End(BytesEnd::new("gml:surfaceMember")))
                        .map_err(xml_err)?;
                }
                Ok(())
            })?;
        }
        Geom::GeometryCollection(children) => {
            write_with_srs(w, "gml:MultiGeometry", &srs, Some(&format!("{fid}.gc")), |w| {
                for (idx, child) in children.iter().enumerate() {
                    w.write_event(Event::Start(BytesStart::new("gml:geometryMember")))
                        .map_err(xml_err)?;
                    write_geometry(w, child, crs_out, &format!("{fid}.gc.{idx}"))?;
                    w.write_event(Event::End(BytesEnd::new("gml:geometryMember")))
                        .map_err(xml_err)?;
                }
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn write_polygon<W: Write>(w: &mut Writer<W>, rings: &[Vec<Coord>], srs: &str, fid: &str) -> Result<(), EncodeError> {
    write_with_srs(w, "gml:Polygon", srs, Some(fid), |w| {
        for (idx, ring) in rings.iter().enumerate() {
            let role = if idx == 0 { "gml:exterior" } else { "gml:interior" };
            w.write_event(Event::Start(BytesStart::new(role))).map_err(xml_err)?;
            w.write_event(Event::Start(BytesStart::new("gml:LinearRing")))
                .map_err(xml_err)?;
            write_pos_list(w, ring)?;
            w.write_event(Event::End(BytesEnd::new("gml:LinearRing")))
                .map_err(xml_err)?;
            w.write_event(Event::End(BytesEnd::new(role))).map_err(xml_err)?;
        }
        Ok(())
    })
}

fn write_with_srs<W, F>(
    w: &mut Writer<W>,
    tag: &str,
    srs: &str,
    gml_id: Option<&str>,
    body: F,
) -> Result<(), EncodeError>
where
    W: Write,
    F: FnOnce(&mut Writer<W>) -> Result<(), EncodeError>,
{
    let mut el = BytesStart::new(tag);
    if !srs.is_empty() {
        el.push_attribute(("srsName", srs));
    }
    if let Some(id) = gml_id {
        el.push_attribute(("gml:id", id));
    }
    w.write_event(Event::Start(el)).map_err(xml_err)?;
    body(w)?;
    w.write_event(Event::End(BytesEnd::new(tag))).map_err(xml_err)?;
    Ok(())
}

fn write_pos<W: Write>(w: &mut Writer<W>, c: &Coord) -> Result<(), EncodeError> {
    w.write_event(Event::Start(BytesStart::new("gml:pos")))
        .map_err(xml_err)?;
    w.write_event(Event::Text(BytesText::new(&coord_pair(c))))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("gml:pos"))).map_err(xml_err)?;
    Ok(())
}

fn write_pos_list<W: Write>(w: &mut Writer<W>, pts: &[Coord]) -> Result<(), EncodeError> {
    let body = pts.iter().map(coord_pair).collect::<Vec<_>>().join(" ");
    w.write_event(Event::Start(BytesStart::new("gml:posList")))
        .map_err(xml_err)?;
    w.write_event(Event::Text(BytesText::new(&body))).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("gml:posList")))
        .map_err(xml_err)?;
    Ok(())
}

fn coord_pair(c: &Coord) -> String {
    match c.z {
        Some(z) => format!("{} {} {}", c.x, c.y, z),
        None => format!("{} {}", c.x, c.y),
    }
}

fn text_element_attr<W: Write>(w: &mut Writer<W>, name: &str, value: &AttrValue) -> Result<(), EncodeError> {
    w.write_event(Event::Start(BytesStart::new(name))).map_err(xml_err)?;
    let text = match value {
        AttrValue::Null => String::new(),
        AttrValue::Bool(b) => (if *b { "true" } else { "false" }).to_owned(),
        AttrValue::Int(i) => i.to_string(),
        AttrValue::Float(f) => f.to_string(),
        AttrValue::String(s) => s.clone(),
    };
    if !text.is_empty() {
        w.write_event(Event::Text(BytesText::new(&text))).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new(name))).map_err(xml_err)?;
    Ok(())
}

fn srs_attr(crs: &CrsCode) -> String {
    let s = crs.as_str();
    if let Some(rest) = s.strip_prefix("EPSG:") {
        format!("http://www.opengis.net/def/crs/EPSG/0/{rest}")
    } else if s.eq_ignore_ascii_case("OGC:CRS84") {
        "http://www.opengis.net/def/crs/OGC/1.3/CRS84".to_owned()
    } else {
        s.to_owned()
    }
}

fn xml_err(e: std::io::Error) -> EncodeError {
    EncodeError::Xml(e.to_string())
}
