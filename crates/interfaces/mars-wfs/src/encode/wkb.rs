//! Minimal OGC WKB / EWKB parser used by the GeoJSON and GML encoders.
//!
//! Phase 1 surface: 2D (XY) and 3D (XYZ) geometries in either ISO or EWKB
//! encoding, both byte orders. M values are dropped, Z is preserved.
//! See `mars-proj::wkb` for the symmetric reprojection-aware parser used at
//! the input boundary.

use super::EncodeError;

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

/// Parsed geometry, in a shape both encoders can consume.
#[derive(Debug, Clone)]
pub(super) enum Geom {
    Point(Coord),
    LineString(Vec<Coord>),
    Polygon(Vec<Vec<Coord>>),
    MultiPoint(Vec<Coord>),
    MultiLineString(Vec<Vec<Coord>>),
    MultiPolygon(Vec<Vec<Vec<Coord>>>),
    GeometryCollection(Vec<Geom>),
}

/// One coordinate tuple. Z is `None` for 2D inputs.
#[derive(Debug, Clone, Copy)]
pub(super) struct Coord {
    pub x: f64,
    pub y: f64,
    pub z: Option<f64>,
}

/// Parse one WKB / EWKB document.
pub(super) fn parse(wkb: &[u8]) -> Result<Geom, EncodeError> {
    let mut r = Reader::new(wkb);
    let g = r.read_geometry()?;
    Ok(g)
}

#[derive(Debug, Clone, Copy)]
struct Header {
    little_endian: bool,
    base_type: u32,
    has_z: bool,
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_geometry(&mut self) -> Result<Geom, EncodeError> {
        let header = self.read_header()?;
        match header.base_type {
            WKB_POINT => Ok(Geom::Point(self.read_coord(header)?)),
            WKB_LINESTRING => {
                let n = self.read_u32(header)?;
                let mut pts = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    pts.push(self.read_coord(header)?);
                }
                Ok(Geom::LineString(pts))
            }
            WKB_POLYGON => Ok(Geom::Polygon(self.read_polygon_rings(header)?)),
            WKB_MULTIPOINT => {
                let n = self.read_u32(header)?;
                let mut pts = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let sub = self.read_header()?;
                    if sub.base_type != WKB_POINT {
                        return Err(EncodeError::InvalidWkb("multipoint child not POINT".into()));
                    }
                    pts.push(self.read_coord(sub)?);
                }
                Ok(Geom::MultiPoint(pts))
            }
            WKB_MULTILINESTRING => {
                let n = self.read_u32(header)?;
                let mut ls = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let sub = self.read_header()?;
                    if sub.base_type != WKB_LINESTRING {
                        return Err(EncodeError::InvalidWkb("multilinestring child not LINESTRING".into()));
                    }
                    let m = self.read_u32(sub)?;
                    let mut pts = Vec::with_capacity(m as usize);
                    for _ in 0..m {
                        pts.push(self.read_coord(sub)?);
                    }
                    ls.push(pts);
                }
                Ok(Geom::MultiLineString(ls))
            }
            WKB_MULTIPOLYGON => {
                let n = self.read_u32(header)?;
                let mut polys = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    let sub = self.read_header()?;
                    if sub.base_type != WKB_POLYGON {
                        return Err(EncodeError::InvalidWkb("multipolygon child not POLYGON".into()));
                    }
                    polys.push(self.read_polygon_rings(sub)?);
                }
                Ok(Geom::MultiPolygon(polys))
            }
            WKB_GEOMETRYCOLLECTION => {
                let n = self.read_u32(header)?;
                let mut children = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    children.push(self.read_geometry()?);
                }
                Ok(Geom::GeometryCollection(children))
            }
            other => Err(EncodeError::InvalidWkb(format!("unsupported wkb type {other}"))),
        }
    }

    fn read_polygon_rings(&mut self, h: Header) -> Result<Vec<Vec<Coord>>, EncodeError> {
        let n = self.read_u32(h)?;
        let mut rings = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let m = self.read_u32(h)?;
            let mut pts = Vec::with_capacity(m as usize);
            for _ in 0..m {
                pts.push(self.read_coord(h)?);
            }
            rings.push(pts);
        }
        Ok(rings)
    }

    fn read_header(&mut self) -> Result<Header, EncodeError> {
        let order = self.read_byte()?;
        let little_endian = match order {
            0 => false,
            1 => true,
            _ => return Err(EncodeError::InvalidWkb("invalid byte-order byte".into())),
        };
        let raw_type = self.read_u32_endian(little_endian)?;
        let (base_type, has_z) = decode_type(raw_type);
        let has_srid = (raw_type & EWKB_FLAG_SRID) != 0;
        if has_srid {
            // skip the trailing 4-byte SRID; we don't propagate it.
            let _ = self.read_u32_endian(little_endian)?;
        }
        Ok(Header {
            little_endian,
            base_type,
            has_z,
        })
    }

    fn read_coord(&mut self, h: Header) -> Result<Coord, EncodeError> {
        let x = self.read_f64_endian(h.little_endian)?;
        let y = self.read_f64_endian(h.little_endian)?;
        let z = if h.has_z {
            Some(self.read_f64_endian(h.little_endian)?)
        } else {
            None
        };
        Ok(Coord { x, y, z })
    }

    fn read_u32(&mut self, h: Header) -> Result<u32, EncodeError> {
        self.read_u32_endian(h.little_endian)
    }

    fn read_byte(&mut self) -> Result<u8, EncodeError> {
        let b = *self
            .buf
            .get(self.pos)
            .ok_or_else(|| EncodeError::InvalidWkb("unexpected eof".into()))?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u32_endian(&mut self, little_endian: bool) -> Result<u32, EncodeError> {
        let bytes = self
            .buf
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| EncodeError::InvalidWkb("unexpected eof on u32".into()))?;
        self.pos += 4;
        let mut arr = [0u8; 4];
        arr.copy_from_slice(bytes);
        Ok(if little_endian {
            u32::from_le_bytes(arr)
        } else {
            u32::from_be_bytes(arr)
        })
    }

    fn read_f64_endian(&mut self, little_endian: bool) -> Result<f64, EncodeError> {
        let bytes = self
            .buf
            .get(self.pos..self.pos + 8)
            .ok_or_else(|| EncodeError::InvalidWkb("unexpected eof on f64".into()))?;
        self.pos += 8;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(bytes);
        Ok(if little_endian {
            f64::from_le_bytes(arr)
        } else {
            f64::from_be_bytes(arr)
        })
    }
}

fn decode_type(raw: u32) -> (u32, bool) {
    if raw & EWKB_FLAG_MASK != 0 {
        // ewkb
        let base = raw & !EWKB_FLAG_MASK;
        let has_z = (raw & EWKB_FLAG_Z) != 0;
        return (base, has_z);
    }
    // iso wkb
    if raw >= ISO_ZM_OFFSET {
        return (raw - ISO_ZM_OFFSET, true);
    }
    if raw >= ISO_M_OFFSET {
        return (raw - ISO_M_OFFSET, false);
    }
    if raw >= ISO_Z_OFFSET {
        return (raw - ISO_Z_OFFSET, true);
    }
    (raw, false)
}
