//! WKB -> GeoJSON FeatureCollection writer.
//!
//! Streams to an arbitrary `Write` sink; document is built on the fly through
//! `serde_json::to_writer` so memory usage stays bounded by one feature's
//! materialised JSON tree at a time.
//!
//! CRS handling follows RFC 7946 + OGC API Features Part 2: the `crs` member
//! is **omitted** for CRS84 / EPSG:4326 (and explicit `OGC:CRS84` aliases),
//! and present otherwise as `{ "type": "name", "properties": { "name": ... } }`
//! so non-default CRS responses remain self-describing.

use std::io::Write;

use mars_features::{AttrValue, RowBytes};
use mars_ogc_common::dto::links::Link;
use mars_types::CrsCode;
use serde_json::{Map, Number, Value};

use super::EncodeError;
use super::wkb::{self, Coord, Geom};

/// Write a GeoJSON `FeatureCollection`.
///
/// `total_matched` populates `numberMatched` when `Some`; `numberReturned`
/// always reflects the iterator output. `links` is written verbatim as an
/// array of link objects (mirrors the Features-1 envelope).
pub fn write_feature_collection_geojson<W, I>(
    mut writer: W,
    rows: I,
    total_matched: Option<u64>,
    crs_out: &CrsCode,
    links: &[Link],
) -> Result<(), EncodeError>
where
    W: Write,
    I: IntoIterator<Item = RowBytes>,
{
    write!(writer, "{{\"type\":\"FeatureCollection\",\"features\":[")?;
    let mut returned: u64 = 0;
    let mut first = true;
    for row in rows {
        if !first {
            write!(writer, ",")?;
        }
        first = false;
        write_feature(&mut writer, &row)?;
        returned += 1;
    }
    write!(writer, "]")?;

    if let Some(total) = total_matched {
        write!(writer, ",\"numberMatched\":{total}")?;
    }
    write!(writer, ",\"numberReturned\":{returned}")?;
    if !links.is_empty() {
        write!(writer, ",\"links\":")?;
        serde_json::to_writer(&mut writer, links)?;
    }
    if !is_default_crs(crs_out) {
        let crs = serde_json::json!({
            "type": "name",
            "properties": { "name": crs_out.as_str() },
        });
        write!(writer, ",\"crs\":")?;
        serde_json::to_writer(&mut writer, &crs)?;
    }
    write!(writer, "}}")?;
    Ok(())
}

/// Write a single GeoJSON `Feature` object to the sink. Public to support
/// `OGC API Features` `GET /items/{id}` which emits a bare Feature rather
/// than a FeatureCollection.
pub fn write_feature<W: Write>(writer: &mut W, row: &RowBytes) -> Result<(), EncodeError> {
    let geom = if row.geometry.is_empty() {
        Value::Null
    } else {
        let parsed = wkb::parse(row.geometry.as_ref())?;
        geom_to_geojson(&parsed)
    };
    let mut props = Map::new();
    for (name, val) in &row.attributes {
        props.insert(name.clone(), attr_to_json(val));
    }
    let feature = serde_json::json!({
        "type": "Feature",
        "id": row.feature_id,
        "geometry": geom,
        "properties": Value::Object(props),
    });
    serde_json::to_writer(writer, &feature)?;
    Ok(())
}

fn is_default_crs(crs: &CrsCode) -> bool {
    let s = crs.as_str();
    s.eq_ignore_ascii_case("OGC:CRS84")
        || s.eq_ignore_ascii_case("EPSG:4326")
        || s.eq_ignore_ascii_case("http://www.opengis.net/def/crs/OGC/1.3/CRS84")
}

fn attr_to_json(v: &AttrValue) -> Value {
    match v {
        AttrValue::Null => Value::Null,
        AttrValue::Bool(b) => Value::Bool(*b),
        AttrValue::Int(i) => Value::Number((*i).into()),
        AttrValue::Float(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
        AttrValue::String(s) => Value::String(s.clone()),
    }
}

fn geom_to_geojson(g: &Geom) -> Value {
    match g {
        Geom::Point(c) => serde_json::json!({
            "type": "Point",
            "coordinates": coord_to_arr(c),
        }),
        Geom::LineString(pts) => serde_json::json!({
            "type": "LineString",
            "coordinates": pts.iter().map(coord_to_arr).collect::<Vec<_>>(),
        }),
        Geom::Polygon(rings) => serde_json::json!({
            "type": "Polygon",
            "coordinates": rings.iter().map(|r| r.iter().map(coord_to_arr).collect::<Vec<_>>()).collect::<Vec<_>>(),
        }),
        Geom::MultiPoint(pts) => serde_json::json!({
            "type": "MultiPoint",
            "coordinates": pts.iter().map(coord_to_arr).collect::<Vec<_>>(),
        }),
        Geom::MultiLineString(ls) => serde_json::json!({
            "type": "MultiLineString",
            "coordinates": ls.iter().map(|line| line.iter().map(coord_to_arr).collect::<Vec<_>>()).collect::<Vec<_>>(),
        }),
        Geom::MultiPolygon(polys) => serde_json::json!({
            "type": "MultiPolygon",
            "coordinates": polys.iter().map(|rings| {
                rings.iter().map(|r| r.iter().map(coord_to_arr).collect::<Vec<_>>()).collect::<Vec<_>>()
            }).collect::<Vec<_>>(),
        }),
        Geom::GeometryCollection(children) => serde_json::json!({
            "type": "GeometryCollection",
            "geometries": children.iter().map(geom_to_geojson).collect::<Vec<_>>(),
        }),
    }
}

fn coord_to_arr(c: &Coord) -> Value {
    if let Some(z) = c.z {
        serde_json::json!([c.x, c.y, z])
    } else {
        serde_json::json!([c.x, c.y])
    }
}
