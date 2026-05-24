//! Dual filter parser: CQL2-text (preferred) or a small Fes XML subset.
//!
//! Detection rule: when the value starts with `<`, treat as Fes XML; else
//! as CQL2-text. Fes XML support is intentionally narrow - the modern path
//! is CQL2, kept here for legacy WFS 2.0 clients that still emit Fes Filter
//! payloads.
//!
//! Supported Fes elements:
//! - logical: `<And>`, `<Or>`, `<Not>`
//! - comparison: `<PropertyIsEqualTo>`, `<PropertyIsNotEqualTo>`,
//!   `<PropertyIsLessThan>`, `<PropertyIsLessThanOrEqualTo>`,
//!   `<PropertyIsGreaterThan>`, `<PropertyIsGreaterThanOrEqualTo>`
//! - spatial: `<BBOX>`, `<Intersects>`
//! - reference: `<ValueReference>` / `<PropertyName>`
//! - literal: `<Literal>`
//! - geometry: bare `<Envelope>` (gml:Envelope) for `<BBOX>`; bare
//!   `<gml:Point>` / `<gml:Polygon>` accepted as WKT-equivalent literal for
//!   `<Intersects>`.
//!
//! Anything else returns a typed `NotImplemented`-flavoured WfsError so the
//! edge can format an exception that names the unsupported operator.

use mars_expr::{CmpOp, Expr, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp, SpatialOp};
use mars_ows_common::Kvp;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::WfsError;

/// Origin of a parsed filter; surfaced on the request for tracing /
/// observability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterSource {
    /// `filter=` was a CQL2-text expression.
    Cql2Text,
    /// `filter=` was a Fes XML payload.
    FesXml,
}

/// Parse the optional `filter=` parameter. Returns `Ok(None)` when absent or
/// empty.
pub(super) fn parse_optional_filter(kvp: &Kvp) -> Result<Option<(Expr, FilterSource)>, WfsError> {
    let Some(raw) = kvp.get("filter").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let trimmed = raw.trim_start();
    if trimmed.starts_with('<') {
        let expr = parse_fes_xml(trimmed).map_err(|reason| WfsError::FilterParseError { reason })?;
        return Ok(Some((expr, FilterSource::FesXml)));
    }
    // cql2-text. respect `filter-lang=cql2-text` when present; we accept
    // unrecognised filter-lang values pragmatically (treat as cql2-text).
    let expr =
        mars_expr::cql2::parse_cql2_text(raw).map_err(|e| WfsError::FilterParseError { reason: e.to_string() })?;
    Ok(Some((expr, FilterSource::Cql2Text)))
}

// ---------------------------------------------------------------------------
// Fes XML parser
// ---------------------------------------------------------------------------

fn parse_fes_xml(input: &str) -> Result<Expr, String> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    // skip any outer <Filter> wrapper; first inner element is the predicate.
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let owned = strip_ns(name.as_ref()).to_vec();
                if ascii_eq(&owned, b"Filter") {
                    continue;
                }
                return parse_element(&mut reader, &owned);
            }
            Ok(Event::Eof) => return Err("empty filter".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
}

fn parse_element<R: std::io::BufRead>(reader: &mut Reader<R>, tag: &[u8]) -> Result<Expr, String> {
    let lower = ascii_lower(tag);
    match lower.as_slice() {
        b"and" => parse_logic(reader, tag, LogicOp::And),
        b"or" => parse_logic(reader, tag, LogicOp::Or),
        b"not" => parse_not(reader, tag),
        b"propertyisequalto" => parse_cmp(reader, tag, CmpOp::Eq),
        b"propertyisnotequalto" => parse_cmp(reader, tag, CmpOp::Ne),
        b"propertyislessthan" => parse_cmp(reader, tag, CmpOp::Lt),
        b"propertyislessthanorequalto" => parse_cmp(reader, tag, CmpOp::Le),
        b"propertyisgreaterthan" => parse_cmp(reader, tag, CmpOp::Gt),
        b"propertyisgreaterthanorequalto" => parse_cmp(reader, tag, CmpOp::Ge),
        b"bbox" => parse_bbox(reader, tag),
        b"intersects" => parse_spatial(reader, tag, SpatialOp::Intersects),
        b"within" => parse_spatial(reader, tag, SpatialOp::Within),
        b"contains" => parse_spatial(reader, tag, SpatialOp::Contains),
        b"disjoint" => parse_spatial(reader, tag, SpatialOp::Disjoint),
        _ => Err(format!("unsupported fes element: {}", String::from_utf8_lossy(tag))),
    }
}

fn parse_logic<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8], op: LogicOp) -> Result<Expr, String> {
    let mut args = Vec::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                args.push(parse_element(reader, &local)?);
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated logic group".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    if args.is_empty() {
        return Err("empty logic group".into());
    }
    Ok(Expr::Logic { op, args })
}

fn parse_not<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8]) -> Result<Expr, String> {
    let mut inner: Option<Expr> = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                inner = Some(parse_element(reader, &local)?);
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated Not".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    inner.map(|e| Expr::Not(Box::new(e))).ok_or_else(|| "empty Not".into())
}

fn parse_cmp<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8], op: CmpOp) -> Result<Expr, String> {
    let (lhs, rhs) = parse_two_children(reader, end_tag)?;
    let lhs_expr = element_to_expr(lhs)?;
    let rhs_expr = element_to_expr(rhs)?;
    Ok(Expr::Cmp {
        op,
        lhs: Box::new(lhs_expr),
        rhs: Box::new(rhs_expr),
    })
}

fn parse_bbox<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8]) -> Result<Expr, String> {
    // accept either `<BBOX><PropertyName>geom</PropertyName><Envelope ...>` or
    // a bare `<BBOX>` with just an Envelope (canonical geometry implied).
    let mut envelope: Option<(String, [f64; 4])> = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                let lower = ascii_lower(&local);
                match lower.as_slice() {
                    b"valuereference" | b"propertyname" => {
                        consume_text(reader, &local)?;
                    }
                    b"envelope" => {
                        let srs = read_attr(&e, b"srsName").unwrap_or_default();
                        envelope = Some(parse_envelope_body(reader, &local, &srs)?);
                    }
                    _ => skip_to_end(reader, &local)?,
                }
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated BBOX".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    let (crs, coords) = envelope.ok_or_else(|| "BBOX missing Envelope".to_owned())?;
    Ok(Expr::SpatialPred {
        op: SpatialOp::BBoxOverlaps,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Bbox { coords, crs }),
        distance: None,
    })
}

fn parse_spatial<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8], op: SpatialOp) -> Result<Expr, String> {
    // typed spatial predicate: `<Op><ValueReference>geom</ValueReference><gml:...>`
    let mut geom_wkt: Option<String> = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                let lower = ascii_lower(&local);
                match lower.as_slice() {
                    b"valuereference" | b"propertyname" => {
                        consume_text(reader, &local)?;
                    }
                    b"point"
                    | b"polygon"
                    | b"linestring"
                    | b"multipoint"
                    | b"multilinestring"
                    | b"multipolygon"
                    | b"geometrycollection" => {
                        // for phase 1 we accept the raw gml text content as
                        // wkt-ish coordinates; richer gml parsing is deferred
                        // because cql2 is the canonical filter path.
                        let txt = read_text(reader, &local)?;
                        geom_wkt = Some(format!("{}({txt})", &String::from_utf8_lossy(&local).to_uppercase()));
                    }
                    _ => skip_to_end(reader, &local)?,
                }
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated spatial predicate".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    let wkt = geom_wkt.ok_or_else(|| "spatial predicate missing geometry".to_owned())?;
    Ok(Expr::SpatialPred {
        op,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(GeometryLit::Wkt(wkt)),
        distance: None,
    })
}

fn parse_envelope_body<R: std::io::BufRead>(
    reader: &mut Reader<R>,
    end_tag: &[u8],
    srs: &str,
) -> Result<(String, [f64; 4]), String> {
    // accept `<lowerCorner>x y</lowerCorner><upperCorner>x y</upperCorner>` or
    // any whitespace-separated number stream inside two child elements.
    let mut lower: Option<[f64; 2]> = None;
    let mut upper: Option<[f64; 2]> = None;
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                let lower_name = ascii_lower(&local);
                let txt = read_text(reader, &local)?;
                let pair = parse_xy(&txt)?;
                match lower_name.as_slice() {
                    b"lowercorner" => lower = Some(pair),
                    b"uppercorner" => upper = Some(pair),
                    _ => {}
                }
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated Envelope".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    let lo = lower.ok_or_else(|| "Envelope missing lowerCorner".to_string())?;
    let up = upper.ok_or_else(|| "Envelope missing upperCorner".to_string())?;
    Ok((srs.to_owned(), [lo[0], lo[1], up[0], up[1]]))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Result of reading a single child element verbatim - enough to identify
/// it as either a property reference or a literal.
enum Element {
    PropertyRef(String),
    Literal(String),
}

fn parse_two_children<R: std::io::BufRead>(
    reader: &mut Reader<R>,
    end_tag: &[u8],
) -> Result<(Element, Element), String> {
    let mut elems: Vec<Element> = Vec::with_capacity(2);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = strip_ns(e.name().as_ref()).to_vec();
                let lower = ascii_lower(&local);
                let elem = match lower.as_slice() {
                    b"valuereference" | b"propertyname" => Element::PropertyRef(read_text(reader, &local)?),
                    b"literal" => Element::Literal(read_text(reader, &local)?),
                    _ => return Err(format!("unsupported child: {}", String::from_utf8_lossy(&local))),
                };
                elems.push(elem);
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated comparison".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    if elems.len() != 2 {
        return Err("comparison must have two operands".into());
    }
    let mut it = elems.into_iter();
    let lhs = it.next().unwrap_or(Element::Literal(String::new()));
    let rhs = it.next().unwrap_or(Element::Literal(String::new()));
    Ok((lhs, rhs))
}

fn element_to_expr(e: Element) -> Result<Expr, String> {
    match e {
        Element::PropertyRef(name) => Ok(Expr::Ident(name)),
        Element::Literal(raw) => Ok(Expr::Literal(parse_literal(&raw))),
    }
}

fn parse_literal(raw: &str) -> Literal {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("true") {
        return Literal::Bool(true);
    }
    if s.eq_ignore_ascii_case("false") {
        return Literal::Bool(false);
    }
    if let Ok(n) = s.parse::<i64>() {
        return Literal::Int(n);
    }
    if let Ok(f) = s.parse::<f64>() {
        return Literal::Float(f);
    }
    Literal::String(s.to_owned())
}

fn read_text<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8]) -> Result<String, String> {
    let mut out = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(t)) => {
                let decoded = t.decode().map_err(|e| e.to_string())?;
                out.push_str(decoded.as_ref());
            }
            Ok(Event::CData(c)) => {
                out.push_str(&String::from_utf8_lossy(&c));
            }
            Ok(Event::End(e)) if matches_local(e.name().as_ref(), end_tag) => break,
            Ok(Event::Eof) => return Err("unterminated text element".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    Ok(out.trim().to_owned())
}

fn consume_text<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8]) -> Result<(), String> {
    let _ = read_text(reader, end_tag)?;
    Ok(())
}

fn skip_to_end<R: std::io::BufRead>(reader: &mut Reader<R>, end_tag: &[u8]) -> Result<(), String> {
    // we already consumed the start tag matching `end_tag`; depth tracks
    // nested element opens so we don't bail out of an outer scope on a
    // peer-level close.
    let mut depth = 1_i32;
    let mut buf = Vec::new();
    while depth > 0 {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(_)) => depth += 1,
            Ok(Event::End(_)) => depth -= 1,
            Ok(Event::Eof) => return Err("unterminated element".into()),
            Ok(_) => continue,
            Err(e) => return Err(format!("xml error: {e}")),
        }
    }
    // end_tag carried for symmetry with other helpers; consume to silence
    // unused-warning analysis without changing semantics.
    let _ = end_tag;
    Ok(())
}

fn parse_xy(s: &str) -> Result<[f64; 2], String> {
    let mut it = s.split_whitespace();
    let x = it
        .next()
        .ok_or_else(|| "expected two numbers".to_string())?
        .parse::<f64>()
        .map_err(|e| e.to_string())?;
    let y = it
        .next()
        .ok_or_else(|| "expected two numbers".to_string())?
        .parse::<f64>()
        .map_err(|e| e.to_string())?;
    Ok([x, y])
}

fn strip_ns(name: &[u8]) -> &[u8] {
    name.iter().position(|&b| b == b':').map_or(name, |i| &name[i + 1..])
}

fn matches_local(name: &[u8], expected: &[u8]) -> bool {
    let local = strip_ns(name);
    ascii_eq(local, expected)
}

fn ascii_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn ascii_lower(s: &[u8]) -> Vec<u8> {
    s.iter().map(|b| b.to_ascii_lowercase()).collect()
}

fn read_attr(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    for attr in e.attributes().flatten() {
        let key_local = strip_ns(attr.key.as_ref());
        if ascii_eq(key_local, name) {
            return Some(String::from_utf8_lossy(attr.value.as_ref()).into_owned());
        }
    }
    None
}
