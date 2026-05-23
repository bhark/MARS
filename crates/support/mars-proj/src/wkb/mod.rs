//! WKB / EWKB geometry reprojection.
//!
//! Streams a WKB document, applies the per-thread cached PROJ transformer to
//! every (x,y) pair, and re-emits a WKB document of the same shape. Used by
//! the protocol layer (WFS / OGC API Features) to reproject native-CRS
//! geometry payloads returned by the Postgres adapter to the request CRS
//! without round-tripping through a parsed geometry tree.
//!
//! Supports:
//! - byte order: little-endian and big-endian (per-sub-geometry header byte).
//! - all OGC WKB geometry types: Point, LineString, Polygon, MultiPoint,
//!   MultiLineString, MultiPolygon, GeometryCollection.
//! - 2D (XY), 3D (XYZ, XYM), and 4D (XYZM) coordinates.
//! - ISO WKB type encoding (1..=7, 1001..=1007, 2001..=2007, 3001..=3007).
//! - EWKB type encoding (high-bit Z/M/SRID flags; PostGIS default).
//!
//! **Z passthrough:** Z values are copied through unchanged. Reprojecting Z
//! requires a vertical-datum-aware transform which the rest of the engine
//! does not model yet. M (measure) is non-spatial and always passes through.
//!
//! **SRID handling:** if the input is EWKB with an SRID prefix the output's
//! SRID is updated to the numeric authority code parsed from `to`. If the
//! input has no SRID prefix the output has none either; ISO-WKB stays ISO-WKB.

use std::rc::Rc;

use mars_types::CrsCode;

use crate::ProjError;
use crate::context::cached_transformer;
use crate::transformer::Transformer;

// ewkb high-bit flags packed into the type code.
const EWKB_FLAG_Z: u32 = 0x8000_0000;
const EWKB_FLAG_M: u32 = 0x4000_0000;
const EWKB_FLAG_SRID: u32 = 0x2000_0000;
const EWKB_FLAG_MASK: u32 = EWKB_FLAG_Z | EWKB_FLAG_M | EWKB_FLAG_SRID;

// iso wkb dim offsets.
const ISO_Z_OFFSET: u32 = 1000;
const ISO_M_OFFSET: u32 = 2000;
const ISO_ZM_OFFSET: u32 = 3000;

const WKB_POINT: u32 = 1;
const WKB_LINESTRING: u32 = 2;
const WKB_POLYGON: u32 = 3;
const WKB_MULTIPOINT: u32 = 4;
const WKB_MULTILINESTRING: u32 = 5;
const WKB_MULTIPOLYGON: u32 = 6;
const WKB_GEOMETRYCOLLECTION: u32 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteOrder {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
    order: ByteOrder,
    base_type: u32,
    has_z: bool,
    has_m: bool,
    has_srid: bool,
    is_ewkb: bool,
}

impl Header {
    fn dim(self) -> usize {
        2 + usize::from(self.has_z) + usize::from(self.has_m)
    }
}

/// Reproject every coordinate inside `wkb` from `from` to `to` and return a
/// new WKB document of the same structural shape.
///
/// See module docs for byte-order, dimensionality, and SRID-handling rules.
pub fn transform_wkb(wkb: &[u8], from: &CrsCode, to: &CrsCode) -> Result<Vec<u8>, ProjError> {
    let t = cached_transformer(from, to)?;
    let mut reader = Reader::new(wkb);
    // protocol callers may pass a fresh buffer for each feature; pre-size to
    // input length since shape is preserved (srid-prefix on/off does not vary).
    let mut writer = Writer::with_capacity(wkb.len());
    let target_srid = if has_top_level_srid(wkb)? {
        Some(srid_from_crs(to)?)
    } else {
        None
    };
    transform_geom(&mut reader, &mut writer, &t, target_srid)?;
    if !reader.is_at_end() {
        return Err(ProjError::Transform("trailing bytes after WKB geometry".into()));
    }
    Ok(writer.into_bytes())
}

// peek whether the outer geometry carries an ewkb srid prefix. we look up
// the srid for the target crs only when we'll actually write it back out.
fn has_top_level_srid(wkb: &[u8]) -> Result<bool, ProjError> {
    let mut r = Reader::new(wkb);
    let h = r.read_header()?;
    Ok(h.has_srid)
}

fn transform_geom(
    r: &mut Reader<'_>,
    w: &mut Writer,
    t: &Rc<Transformer>,
    target_srid: Option<u32>,
) -> Result<(), ProjError> {
    let header = r.read_header()?;
    // pop the input srid (if any); we replace with target_srid below.
    let _input_srid = if header.has_srid {
        Some(r.read_u32(header.order)?)
    } else {
        None
    };

    write_header(w, header, target_srid);

    match header.base_type {
        WKB_POINT => transform_coords(r, w, header, 1, t)?,
        WKB_LINESTRING => {
            let n = r.read_u32(header.order)?;
            w.write_u32_le(n);
            transform_coords(r, w, header, n as usize, t)?;
        }
        WKB_POLYGON => {
            let n_rings = r.read_u32(header.order)?;
            w.write_u32_le(n_rings);
            for _ in 0..n_rings {
                let n_pts = r.read_u32(header.order)?;
                w.write_u32_le(n_pts);
                transform_coords(r, w, header, n_pts as usize, t)?;
            }
        }
        WKB_MULTIPOINT | WKB_MULTILINESTRING | WKB_MULTIPOLYGON | WKB_GEOMETRYCOLLECTION => {
            let n = r.read_u32(header.order)?;
            w.write_u32_le(n);
            // sub-geometries never carry the outer srid prefix.
            for _ in 0..n {
                transform_geom(r, w, t, None)?;
            }
        }
        other => {
            return Err(ProjError::Transform(format!("unsupported wkb geometry type: {other}")));
        }
    }
    Ok(())
}

// stream-translate `n` coords from reader to writer, applying t to (x,y) and
// passing z/m through verbatim. we transform in a small reusable batch buffer
// so per-coord FFI overhead is amortised across rings of typical size.
fn transform_coords(
    r: &mut Reader<'_>,
    w: &mut Writer,
    h: Header,
    n: usize,
    t: &Rc<Transformer>,
) -> Result<(), ProjError> {
    if n == 0 {
        return Ok(());
    }
    let dim = h.dim();
    let mut xy: Vec<[f64; 2]> = Vec::with_capacity(n);
    let mut extras: Vec<[f64; 2]> = Vec::with_capacity(n); // (z, m) per coord; unused lanes stay 0
    let has_z = h.has_z;
    let has_m = h.has_m;
    for _ in 0..n {
        let x = r.read_f64(h.order)?;
        let y = r.read_f64(h.order)?;
        let z = if has_z { r.read_f64(h.order)? } else { 0.0 };
        let m = if has_m { r.read_f64(h.order)? } else { 0.0 };
        xy.push([x, y]);
        extras.push([z, m]);
    }
    t.transform_points(&mut xy)?;
    for (i, [x, y]) in xy.iter().enumerate() {
        w.write_f64_le(*x);
        w.write_f64_le(*y);
        if has_z {
            w.write_f64_le(extras[i][0]);
        }
        if has_m {
            w.write_f64_le(extras[i][1]);
        }
    }
    debug_assert_eq!(dim, 2 + usize::from(has_z) + usize::from(has_m));
    Ok(())
}

fn write_header(w: &mut Writer, h: Header, target_srid: Option<u32>) {
    // always emit little-endian output - simplest invariant and matches
    // postgis ST_AsBinary default. preserves shape (ewkb vs iso) per input.
    w.push(1u8);
    let type_code = if h.is_ewkb {
        let mut t = h.base_type;
        if h.has_z {
            t |= EWKB_FLAG_Z;
        }
        if h.has_m {
            t |= EWKB_FLAG_M;
        }
        if target_srid.is_some() {
            t |= EWKB_FLAG_SRID;
        }
        t
    } else {
        let mut t = h.base_type;
        if h.has_z && h.has_m {
            t += ISO_ZM_OFFSET;
        } else if h.has_z {
            t += ISO_Z_OFFSET;
        } else if h.has_m {
            t += ISO_M_OFFSET;
        }
        t
    };
    w.write_u32_le(type_code);
    if let Some(srid) = target_srid {
        w.write_u32_le(srid);
    }
}

// extract numeric authority code from forms like "EPSG:25832" or
// "urn:ogc:def:crs:EPSG::25832". CRS:84 maps to 4326 (per ogc).
fn srid_from_crs(crs: &CrsCode) -> Result<u32, ProjError> {
    let s = crs.as_str();
    if s.eq_ignore_ascii_case("CRS:84") {
        return Ok(4326);
    }
    let tail = s.rsplit(':').next().unwrap_or("");
    tail.parse::<u32>()
        .map_err(|_| ProjError::UnknownCrs(format!("cannot derive numeric SRID from {s}")))
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn is_at_end(&self) -> bool {
        self.pos == self.buf.len()
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8], ProjError> {
        let end = self.pos.checked_add(n).ok_or_else(|| malformed("length overflow"))?;
        if end > self.buf.len() {
            return Err(malformed("unexpected end of wkb"));
        }
        let out = &self.buf[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8, ProjError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self, order: ByteOrder) -> Result<u32, ProjError> {
        let b = self.read_bytes(4)?;
        let arr = [b[0], b[1], b[2], b[3]];
        Ok(match order {
            ByteOrder::Little => u32::from_le_bytes(arr),
            ByteOrder::Big => u32::from_be_bytes(arr),
        })
    }

    fn read_f64(&mut self, order: ByteOrder) -> Result<f64, ProjError> {
        let b = self.read_bytes(8)?;
        let arr = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
        Ok(match order {
            ByteOrder::Little => f64::from_le_bytes(arr),
            ByteOrder::Big => f64::from_be_bytes(arr),
        })
    }

    fn read_header(&mut self) -> Result<Header, ProjError> {
        let order_byte = self.read_u8()?;
        let order = match order_byte {
            0 => ByteOrder::Big,
            1 => ByteOrder::Little,
            other => return Err(malformed(&format!("invalid wkb byte order: {other}"))),
        };
        let raw_type = self.read_u32(order)?;
        // ewkb iff any high-bit flag set, OR the base falls in 1..=7 with no
        // iso offset and any flag would have been required for >2d. we treat
        // "any high flag present" as the definitive ewkb signal; iso flavour
        // is the fallback.
        let has_high_flag = (raw_type & EWKB_FLAG_MASK) != 0;
        let (base_type, has_z, has_m, has_srid, is_ewkb) = if has_high_flag {
            let base = raw_type & !EWKB_FLAG_MASK;
            (
                base,
                (raw_type & EWKB_FLAG_Z) != 0,
                (raw_type & EWKB_FLAG_M) != 0,
                (raw_type & EWKB_FLAG_SRID) != 0,
                true,
            )
        } else if raw_type >= ISO_ZM_OFFSET {
            (raw_type - ISO_ZM_OFFSET, true, true, false, false)
        } else if raw_type >= ISO_M_OFFSET {
            (raw_type - ISO_M_OFFSET, false, true, false, false)
        } else if raw_type >= ISO_Z_OFFSET {
            (raw_type - ISO_Z_OFFSET, true, false, false, false)
        } else {
            (raw_type, false, false, false, false)
        };
        if !(WKB_POINT..=WKB_GEOMETRYCOLLECTION).contains(&base_type) {
            return Err(malformed(&format!("unknown wkb base type: {base_type}")));
        }
        Ok(Header {
            order,
            base_type,
            has_z,
            has_m,
            has_srid,
            is_ewkb,
        })
    }
}

fn malformed(msg: &str) -> ProjError {
    ProjError::Transform(format!("malformed wkb: {msg}"))
}

struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    fn push(&mut self, b: u8) {
        self.buf.push(b);
    }

    fn write_u32_le(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_f64_le(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests;
