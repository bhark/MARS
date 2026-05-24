//! CQL2-JSON parser per OGC 21-065 Part 3 Annex B (phase-1 subset).
//!
//! Coverage mirrors `parse_cql2_text`: comparison, logic, IN, LIKE, IS NULL,
//! the `s_*` spatial predicates and the `t_*` temporal predicates. Anything
//! beyond that returns [`ExprError::Parse`] with a path-prefixed message so
//! callers can pinpoint the offending node.
//!
//! Wire shapes:
//! - Predicates: `{"op": "<name>", "args": [<arg>, ...]}` (`not` is unary)
//! - Property refs: `{"property": "<name>"}`
//! - Plain literals: bare JSON `number` / `string` / `bool` / `null`
//! - Temporal literals: `{"date": "..."}`, `{"timestamp": "..."}`,
//!   `{"interval": [<a>, <b>]}` with `".."` for open ends
//! - Geometry literals: GeoJSON geometry objects (re-serialised to WKT for
//!   the shared `GeometryLit::Wkt` carrier), or `{"bbox": [a,b,c,d]}` /
//!   `{"bbox": [a,b,c,d], "crs": "..."}` shorthand. Spatial `lhs` must be
//!   `{"property": "geom"}` to match the text-parser contract.
//!
//! References: OGC 21-065 Part 3 Annex B, RFC 7946.

use serde_json::Value;

use crate::{
    CmpOp, DistanceTerm, Expr, ExprError, GeomExpr, GeometryLit, GeometryRef, Literal, LogicOp, SpatialOp, TemporalLit,
    TemporalOp, TemporalRef,
};

const MAX_DEPTH: u32 = 64;

/// Parse a CQL2-JSON expression string into the shared `Expr` AST.
pub fn parse_cql2_json(input: &str) -> Result<Expr, ExprError> {
    let v: Value = serde_json::from_str(input).map_err(|e| parse_err("$", &format!("invalid JSON: {e}")))?;
    let mut depth = 0u32;
    parse_predicate(&v, "$", &mut depth)
}

fn parse_err(path: &str, msg: &str) -> ExprError {
    ExprError::Parse(format!("cql2-json at {path}: {msg}"))
}

fn enter(depth: &mut u32) -> Result<(), ExprError> {
    if *depth >= MAX_DEPTH {
        return Err(ExprError::TooDeep { max: MAX_DEPTH });
    }
    *depth += 1;
    Ok(())
}

fn leave(depth: &mut u32) {
    *depth -= 1;
}

fn parse_predicate(v: &Value, path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    enter(depth)?;
    let r = parse_predicate_inner(v, path, depth);
    leave(depth);
    r
}

fn parse_predicate_inner(v: &Value, path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    let obj = v
        .as_object()
        .ok_or_else(|| parse_err(path, "expected predicate object"))?;
    let op = obj
        .get("op")
        .ok_or_else(|| parse_err(path, "predicate missing `op`"))?
        .as_str()
        .ok_or_else(|| parse_err(path, "`op` must be a string"))?;
    let args = obj
        .get("args")
        .ok_or_else(|| parse_err(path, "predicate missing `args`"))?
        .as_array()
        .ok_or_else(|| parse_err(path, "`args` must be an array"))?;

    let lower = op.to_ascii_lowercase();
    match lower.as_str() {
        "and" | "or" => parse_logic(&lower, args, path, depth),
        "not" => parse_not(args, path, depth),
        "=" | "<>" | "!=" | "<" | "<=" | ">" | ">=" => parse_cmp(&lower, args, path, depth),
        "isnull" => parse_is_null(args, path, depth),
        "in" => parse_in(args, path, depth),
        "like" => parse_like(args, path, depth),
        s if s.starts_with("s_") => parse_spatial(s, args, path, depth),
        s if s.starts_with("t_") => parse_temporal(s, args, path, depth),
        other => Err(parse_err(path, &format!("unsupported op `{other}`"))),
    }
}

fn parse_logic(op: &str, args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() < 2 {
        return Err(parse_err(path, &format!("`{op}` needs >= 2 args")));
    }
    let mut out = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        let sub = format!("{path}.args[{i}]");
        out.push(parse_predicate(a, &sub, depth)?);
    }
    let logic_op = if op == "and" { LogicOp::And } else { LogicOp::Or };
    Ok(Expr::Logic {
        op: logic_op,
        args: out,
    })
}

fn parse_not(args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() != 1 {
        return Err(parse_err(path, "`not` needs exactly 1 arg"));
    }
    let sub = format!("{path}.args[0]");
    Ok(Expr::Not(Box::new(parse_predicate(&args[0], &sub, depth)?)))
}

fn parse_cmp(op: &str, args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() != 2 {
        return Err(parse_err(path, &format!("`{op}` needs exactly 2 args")));
    }
    let lhs_path = format!("{path}.args[0]");
    let rhs_path = format!("{path}.args[1]");
    let lhs = parse_scalar(&args[0], &lhs_path, depth)?;
    let rhs = parse_scalar(&args[1], &rhs_path, depth)?;
    let cmp = match op {
        "=" => CmpOp::Eq,
        "<>" | "!=" => CmpOp::Ne,
        "<" => CmpOp::Lt,
        "<=" => CmpOp::Le,
        ">" => CmpOp::Gt,
        ">=" => CmpOp::Ge,
        _ => return Err(parse_err(path, &format!("internal: unhandled cmp `{op}`"))),
    };
    Ok(Expr::Cmp {
        op: cmp,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    })
}

fn parse_is_null(args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() != 1 {
        return Err(parse_err(path, "`isNull` needs exactly 1 arg"));
    }
    let sub = format!("{path}.args[0]");
    let inner = parse_scalar(&args[0], &sub, depth)?;
    Ok(Expr::IsNull(Box::new(inner)))
}

fn parse_in(args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() != 2 {
        return Err(parse_err(path, "`in` needs exactly 2 args"));
    }
    let lhs_path = format!("{path}.args[0]");
    let lhs = parse_scalar(&args[0], &lhs_path, depth)?;
    let list_path = format!("{path}.args[1]");
    let list_val = args[1]
        .as_array()
        .ok_or_else(|| parse_err(&list_path, "`in` rhs must be an array of literals"))?;
    let mut list = Vec::with_capacity(list_val.len());
    for (i, item) in list_val.iter().enumerate() {
        let p = format!("{list_path}[{i}]");
        list.push(parse_literal_value(item, &p)?);
    }
    Ok(Expr::In {
        lhs: Box::new(lhs),
        list,
    })
}

fn parse_like(args: &[Value], path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if args.len() != 2 {
        return Err(parse_err(path, "`like` needs exactly 2 args"));
    }
    let lhs_path = format!("{path}.args[0]");
    let lhs = parse_scalar(&args[0], &lhs_path, depth)?;
    let pat_path = format!("{path}.args[1]");
    let pattern = args[1]
        .as_str()
        .ok_or_else(|| parse_err(&pat_path, "`like` pattern must be a string"))?
        .to_owned();
    Ok(Expr::Like {
        lhs: Box::new(lhs),
        pattern,
    })
}

fn parse_spatial(op: &str, args: &[Value], path: &str, _depth: &mut u32) -> Result<Expr, ExprError> {
    let spatial_op = match op {
        "s_intersects" => SpatialOp::Intersects,
        "s_within" => SpatialOp::Within,
        "s_contains" => SpatialOp::Contains,
        "s_disjoint" => SpatialOp::Disjoint,
        "s_touches" => SpatialOp::Touches,
        "s_crosses" => SpatialOp::Crosses,
        "s_overlaps" => SpatialOp::Overlaps,
        "s_equals" => SpatialOp::Equals,
        "s_dwithin" => SpatialOp::DWithin,
        "s_beyond" => SpatialOp::Beyond,
        other => return Err(parse_err(path, &format!("unsupported spatial op `{other}`"))),
    };
    let expected = if spatial_op.needs_distance() { (3, 4) } else { (2, 2) };
    if args.len() < expected.0 || args.len() > expected.1 {
        return Err(parse_err(
            path,
            &format!("`{op}` needs {}..={} args, got {}", expected.0, expected.1, args.len()),
        ));
    }
    let lhs_path = format!("{path}.args[0]");
    let lhs_name = expect_property(&args[0], &lhs_path)?;
    if !lhs_name.eq_ignore_ascii_case("geom") {
        return Err(parse_err(
            &lhs_path,
            "only the canonical `geom` property is supported as spatial lhs",
        ));
    }
    let rhs_path = format!("{path}.args[1]");
    let rhs = parse_geometry_literal(&args[1], &rhs_path)?;
    let distance = if spatial_op.needs_distance() {
        let dist_path = format!("{path}.args[2]");
        let value = args[2]
            .as_f64()
            .ok_or_else(|| parse_err(&dist_path, "distance term must be numeric"))?;
        let units = if let Some(u) = args.get(3) {
            u.as_str()
                .ok_or_else(|| parse_err(&format!("{path}.args[3]"), "units must be a string"))?
                .to_owned()
        } else {
            String::new()
        };
        Some(DistanceTerm { value, units })
    } else {
        None
    };
    Ok(Expr::SpatialPred {
        op: spatial_op,
        lhs: GeometryRef::AttrGeom,
        rhs: GeomExpr::Lit(rhs),
        distance,
    })
}

fn parse_temporal(op: &str, args: &[Value], path: &str, _depth: &mut u32) -> Result<Expr, ExprError> {
    let temporal_op = match op {
        "t_equals" => TemporalOp::TEquals,
        "t_before" => TemporalOp::TBefore,
        "t_after" => TemporalOp::TAfter,
        "t_during" => TemporalOp::TDuring,
        "t_overlaps" => TemporalOp::TOverlaps,
        other => return Err(parse_err(path, &format!("unsupported temporal op `{other}`"))),
    };
    if args.len() != 2 {
        return Err(parse_err(path, &format!("`{op}` needs exactly 2 args")));
    }
    let lhs_path = format!("{path}.args[0]");
    let prop = expect_property(&args[0], &lhs_path)?;
    let rhs_path = format!("{path}.args[1]");
    let rhs = parse_temporal_literal(&args[1], &rhs_path)?;
    Ok(Expr::TemporalPred {
        op: temporal_op,
        lhs: TemporalRef::AttrTime(prop),
        rhs,
    })
}

fn parse_scalar(v: &Value, path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    enter(depth)?;
    let r = parse_scalar_inner(v, path, depth);
    leave(depth);
    r
}

fn parse_scalar_inner(v: &Value, path: &str, depth: &mut u32) -> Result<Expr, ExprError> {
    if let Some(obj) = v.as_object() {
        if obj.contains_key("property") {
            return Ok(Expr::Ident(expect_property(v, path)?));
        }
        if obj.contains_key("op") {
            // nested predicate used as scalar (boolean-valued) - allow it so
            // callers can pass things like `{"op":"and",...}` inside `not`.
            return parse_predicate(v, path, depth);
        }
        // temporal-literal-shaped wrapper used as a scalar - we have no
        // temporal variant inside scalar Expr, so reject explicitly.
        if obj.contains_key("date") || obj.contains_key("timestamp") || obj.contains_key("interval") {
            return Err(parse_err(
                path,
                "temporal literals are only valid as the rhs of t_* predicates",
            ));
        }
        return Err(parse_err(path, "unsupported scalar object shape"));
    }
    Ok(Expr::Literal(parse_literal_value(v, path)?))
}

fn parse_literal_value(v: &Value, path: &str) -> Result<Literal, ExprError> {
    match v {
        Value::Null => Ok(Literal::Null),
        Value::Bool(b) => Ok(Literal::Bool(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Literal::Int(i))
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    Err(parse_err(path, "non-finite numeric literal"))
                } else {
                    Ok(Literal::Float(f))
                }
            } else {
                Err(parse_err(path, "numeric literal out of range"))
            }
        }
        Value::String(s) => Ok(Literal::String(s.clone())),
        Value::Array(_) | Value::Object(_) => Err(parse_err(path, "expected scalar literal")),
    }
}

fn expect_property(v: &Value, path: &str) -> Result<String, ExprError> {
    let name = v
        .as_object()
        .and_then(|o| o.get("property"))
        .and_then(Value::as_str)
        .ok_or_else(|| parse_err(path, "expected {\"property\": \"<name>\"}"))?;
    Ok(name.to_owned())
}

fn parse_geometry_literal(v: &Value, path: &str) -> Result<GeometryLit, ExprError> {
    let obj = v
        .as_object()
        .ok_or_else(|| parse_err(path, "expected geometry object"))?;
    if let Some(bbox) = obj.get("bbox") {
        let arr = bbox
            .as_array()
            .ok_or_else(|| parse_err(path, "`bbox` must be an array"))?;
        if arr.len() != 4 {
            return Err(parse_err(path, "`bbox` must have exactly 4 numbers"));
        }
        let mut coords = [0.0_f64; 4];
        for (i, n) in arr.iter().enumerate() {
            coords[i] = n
                .as_f64()
                .ok_or_else(|| parse_err(path, "`bbox` entries must be numbers"))?;
        }
        let crs = obj
            .get("crs")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_default();
        return Ok(GeometryLit::Bbox { coords, crs });
    }
    if obj.contains_key("type") {
        let wkt = geojson_to_wkt(v, path)?;
        return Ok(GeometryLit::Wkt(wkt));
    }
    Err(parse_err(path, "expected GeoJSON geometry or {\"bbox\": ...}"))
}

fn parse_temporal_literal(v: &Value, path: &str) -> Result<TemporalLit, ExprError> {
    let obj = v
        .as_object()
        .ok_or_else(|| parse_err(path, "expected temporal-literal object"))?;
    if let Some(s) = obj.get("date").and_then(Value::as_str) {
        return Ok(TemporalLit::Instant(s.to_owned()));
    }
    if let Some(s) = obj.get("timestamp").and_then(Value::as_str) {
        return Ok(TemporalLit::Instant(s.to_owned()));
    }
    if let Some(arr) = obj.get("interval").and_then(Value::as_array) {
        if arr.len() != 2 {
            return Err(parse_err(path, "`interval` must have exactly 2 entries"));
        }
        let a = arr[0]
            .as_str()
            .ok_or_else(|| parse_err(path, "`interval` entries must be strings"))?;
        let b = arr[1]
            .as_str()
            .ok_or_else(|| parse_err(path, "`interval` entries must be strings"))?;
        let start = (a != "..").then(|| a.to_owned());
        let end = (b != "..").then(|| b.to_owned());
        return Ok(TemporalLit::Interval { start, end });
    }
    Err(parse_err(path, "expected {date|timestamp|interval} literal"))
}

// minimal GeoJSON-to-WKT converter for the common geometry types. handles
// 2D + 3D coords; rejects M-only and GeometryCollection (out of phase-1).
fn geojson_to_wkt(v: &Value, path: &str) -> Result<String, ExprError> {
    let obj = v
        .as_object()
        .ok_or_else(|| parse_err(path, "GeoJSON geometry must be an object"))?;
    let ty = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| parse_err(path, "GeoJSON `type` missing or not a string"))?;
    let coords = obj
        .get("coordinates")
        .ok_or_else(|| parse_err(path, "GeoJSON `coordinates` missing"))?;
    let mut out = String::new();
    match ty {
        "Point" => {
            out.push_str("POINT(");
            write_position(&mut out, coords, path)?;
            out.push(')');
        }
        "LineString" => {
            out.push_str("LINESTRING(");
            write_position_array(&mut out, coords, path)?;
            out.push(')');
        }
        "Polygon" => {
            out.push_str("POLYGON(");
            write_ring_array(&mut out, coords, path)?;
            out.push(')');
        }
        "MultiPoint" => {
            // wkt MULTIPOINT accepts both `(p, p)` and `((p),(p))`; use
            // the parenthesised form for round-trip clarity.
            out.push_str("MULTIPOINT(");
            let arr = coords
                .as_array()
                .ok_or_else(|| parse_err(path, "MultiPoint coordinates must be an array"))?;
            for (i, p) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('(');
                write_position(&mut out, p, path)?;
                out.push(')');
            }
            out.push(')');
        }
        "MultiLineString" => {
            out.push_str("MULTILINESTRING(");
            let arr = coords
                .as_array()
                .ok_or_else(|| parse_err(path, "MultiLineString coordinates must be an array"))?;
            for (i, ls) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('(');
                write_position_array(&mut out, ls, path)?;
                out.push(')');
            }
            out.push(')');
        }
        "MultiPolygon" => {
            out.push_str("MULTIPOLYGON(");
            let arr = coords
                .as_array()
                .ok_or_else(|| parse_err(path, "MultiPolygon coordinates must be an array"))?;
            for (i, poly) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('(');
                write_ring_array(&mut out, poly, path)?;
                out.push(')');
            }
            out.push(')');
        }
        "GeometryCollection" => {
            return Err(parse_err(path, "GeometryCollection not supported in phase-1 cql2-json"));
        }
        other => return Err(parse_err(path, &format!("unsupported GeoJSON type `{other}`"))),
    }
    Ok(out)
}

fn write_position(out: &mut String, v: &Value, path: &str) -> Result<(), ExprError> {
    use std::fmt::Write as _;
    let arr = v
        .as_array()
        .ok_or_else(|| parse_err(path, "position must be an array of numbers"))?;
    if arr.len() < 2 || arr.len() > 3 {
        return Err(parse_err(path, "position must have 2 or 3 numbers"));
    }
    for (i, n) in arr.iter().enumerate() {
        let f = n
            .as_f64()
            .ok_or_else(|| parse_err(path, "position component must be a number"))?;
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{f}");
    }
    Ok(())
}

fn write_position_array(out: &mut String, v: &Value, path: &str) -> Result<(), ExprError> {
    let arr = v
        .as_array()
        .ok_or_else(|| parse_err(path, "expected array of positions"))?;
    for (i, p) in arr.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_position(out, p, path)?;
    }
    Ok(())
}

fn write_ring_array(out: &mut String, v: &Value, path: &str) -> Result<(), ExprError> {
    let arr = v
        .as_array()
        .ok_or_else(|| parse_err(path, "polygon coordinates must be an array of rings"))?;
    for (i, ring) in arr.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('(');
        write_position_array(out, ring, path)?;
        out.push(')');
    }
    Ok(())
}
