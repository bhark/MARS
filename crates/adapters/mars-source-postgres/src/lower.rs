//! Lower a `mars-expr::Expr` to a parameterised SQL `WHERE` fragment.
//!
//! Identifiers are checked against the binding's allowlist
//! (`attributes ∪ {id_field}`) and emitted via `quote_ident`. Values are
//! always parameterised as `$N`; the caller offsets `N` past the spatial
//! params.

use mars_expr::functions;
use mars_expr::{
    ArithOp, CmpOp, DistanceTerm, Expr, GeomArg, GeomExpr, GeometryLit, GeometryRef, InterpolateMode, Literal, LogicOp,
    SpatialOp, TemporalLit, TemporalOp, TemporalRef, ValueExpr,
};
use mars_source::{SourceBinding, SourceError};

use crate::SqlParam;
use crate::quote::quote_ident;

/// Lower the AST. Returned SQL emits placeholders numbered starting at
/// `$start_index` (so callers that have already-bound parameters can pass the
/// next free slot directly; no post-hoc renumbering is needed).
#[doc(hidden)]
pub fn lower_to_sql(
    expr: &Expr,
    binding: &SourceBinding,
    start_index: usize,
) -> Result<(String, Vec<SqlParam>), SourceError> {
    let mut ctx = LowerCtx {
        binding,
        params: Vec::new(),
        start_index,
    };
    let sql = lower(expr, &mut ctx)?;
    Ok((sql, ctx.params))
}

/// Lower a value-producing expression into a parameterised SQL SELECT-list
/// expression. Used when a style attribute (e.g. `fill`) is driven by a
/// `ValueExpr` and the compiler wants to bake the resolved value into the
/// per-feature output directly in SQL rather than running the in-memory
/// evaluator per row.
#[allow(dead_code)]
pub(crate) fn lower_value_to_sql(
    expr: &ValueExpr,
    binding: &SourceBinding,
    start_index: usize,
) -> Result<(String, Vec<SqlParam>), SourceError> {
    let mut ctx = LowerCtx {
        binding,
        params: Vec::new(),
        start_index,
    };
    let sql = lower_value(expr, &mut ctx)?;
    Ok((sql, ctx.params))
}

struct LowerCtx<'a> {
    binding: &'a SourceBinding,
    params: Vec<SqlParam>,
    start_index: usize,
}

impl<'a> LowerCtx<'a> {
    fn push_param(&mut self, p: SqlParam) -> String {
        self.params.push(p);
        format!("${}", self.start_index + self.params.len() - 1)
    }

    fn check_ident(&self, name: &str) -> Result<String, SourceError> {
        let allowed = self.binding.id_field == name || self.binding.has_attribute(name);
        if !allowed {
            return Err(SourceError::UnknownIdent { name: name.to_string() });
        }
        quote_ident(name)
    }
}

fn lower(e: &Expr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    match e {
        Expr::Literal(l) => Ok(lower_literal(l, ctx)),
        Expr::Ident(name) => ctx.check_ident(name),
        Expr::Cmp { op, lhs, rhs } => {
            let l = lower(lhs, ctx)?;
            let r = lower(rhs, ctx)?;
            Ok(format!("{l} {} {r}", cmp_sql(*op)))
        }
        Expr::Logic { op, args } => {
            let sep = match op {
                LogicOp::And => " AND ",
                LogicOp::Or => " OR ",
            };
            let mut parts = Vec::with_capacity(args.len());
            for a in args {
                parts.push(lower_logic_arg(*op, a, ctx)?);
            }
            Ok(parts.join(sep))
        }
        Expr::Not(inner) => {
            let s = lower(inner, ctx)?;
            // wrap to make precedence explicit
            Ok(format!("NOT ({s})"))
        }
        Expr::In { lhs, list } => {
            let l = lower(lhs, ctx)?;
            if list.is_empty() {
                // empty IN list is always false; emit a constant rather than
                // invalid sql `IN ()`.
                return Ok(format!("({l} IN (NULL) AND FALSE)"));
            }
            let mut placeholders = Vec::with_capacity(list.len());
            for lit in list {
                placeholders.push(lower_literal(lit, ctx));
            }
            Ok(format!("{l} IN ({})", placeholders.join(", ")))
        }
        Expr::Like { lhs, pattern } => {
            let l = lower(lhs, ctx)?;
            let p = ctx.push_param(SqlParam::Text(pattern.clone()));
            Ok(format!("{l} LIKE {p}"))
        }
        Expr::Regex {
            lhs,
            pattern,
            case_insensitive,
        } => {
            // postgres' `~` is posix-flavoured; rust's `regex` crate is rust-flavoured.
            // overlap is sufficient for the patterns we emit from the mapfile importer
            // (`/pat/` -> Regex). callers writing exotic patterns in `when:` should
            // expect the same caveat as anywhere the dialect borrows postgres syntax.
            let l = lower(lhs, ctx)?;
            let p = ctx.push_param(SqlParam::Text(pattern.clone()));
            let op = if *case_insensitive { "~*" } else { "~" };
            Ok(format!("{l} {op} {p}"))
        }
        Expr::Arith { op, lhs, rhs } => {
            // postgres raises on divzero where our eval returns NULL; wrap div
            // and mod in NULLIF so both backends agree on null-propagation.
            let l = lower(lhs, ctx)?;
            let r = lower(rhs, ctx)?;
            Ok(arith_sql(*op, &l, &r))
        }
        Expr::Call { name, args } => {
            let desc = functions::lookup(name).ok_or_else(|| SourceError::UnknownIdent {
                name: format!("function `{name}`"),
            })?;
            let mut frags = Vec::with_capacity(args.len());
            for a in args {
                frags.push(lower(a, ctx)?);
            }
            Ok((desc.sql)(&frags))
        }
        Expr::IsNull(inner) => {
            let s = lower(inner, ctx)?;
            Ok(format!("{s} IS NULL"))
        }
        Expr::IsNotNull(inner) => {
            let s = lower(inner, ctx)?;
            Ok(format!("{s} IS NOT NULL"))
        }
        Expr::SpatialPred { op, lhs, rhs, distance } => lower_spatial(*op, lhs, rhs, distance.as_ref(), ctx),
        Expr::TemporalPred { op, lhs, rhs } => lower_temporal(*op, lhs, rhs, ctx),
    }
}

/// PostGIS function name for a spatial op. `BBoxOverlaps`, `DWithin`, and
/// `Beyond` are handled by the caller because they use different SQL shapes
/// (envelope operator `&&` and distance-bearing `ST_DWithin`).
fn spatial_pg_fn(op: SpatialOp) -> &'static str {
    match op {
        SpatialOp::Intersects | SpatialOp::BBoxOverlaps => "ST_Intersects",
        SpatialOp::Within => "ST_Within",
        SpatialOp::Contains => "ST_Contains",
        SpatialOp::Disjoint => "ST_Disjoint",
        SpatialOp::Touches => "ST_Touches",
        SpatialOp::Crosses => "ST_Crosses",
        SpatialOp::Overlaps => "ST_Overlaps",
        SpatialOp::Equals => "ST_Equals",
        // distance-bearing ops have their own emit path; treat any direct call
        // here as a parse-time bug so failures surface clearly.
        SpatialOp::DWithin | SpatialOp::Beyond => "ST_DWithin",
    }
}

fn lower_spatial(
    op: SpatialOp,
    lhs: &GeometryRef,
    rhs: &GeomExpr,
    distance: Option<&DistanceTerm>,
    ctx: &mut LowerCtx<'_>,
) -> Result<String, SourceError> {
    let GeometryRef::AttrGeom = lhs;
    let geom_q = quote_ident(&ctx.binding.geometry_field)?;
    let native_srid = parse_epsg_srid(ctx.binding.crs.as_str())?;

    // distance-bearing ops branch first; their rhs is always a geom-expr
    // (literal or call), and the SQL shape is `ST_DWithin(lhs, rhs, dist)`
    // (or its NOT for Beyond) rather than a plain function call.
    if op.needs_distance() {
        let dist = distance.ok_or_else(|| {
            SourceError::backend_msg(
                "lower_spatial",
                format!("{op:?} requires a distance term but none was supplied"),
            )
        })?;
        let resolved = resolve_distance(dist, native_srid)?;
        let rhs_sql = lower_geom_expr(rhs, ctx, native_srid)?;
        let dist_sql = format!("{}::double precision", ctx.push_param(SqlParam::Float(resolved.value)));
        // geography wrap is the only correct way to get meters out of
        // ST_DWithin on a geographic crs (4326). otherwise the function
        // measures in the crs's native unit (degrees), which is not what
        // the caller asked for. on a projected crs whose linear unit is
        // already meters, passthrough is correct.
        let (lhs_op, rhs_op) = if resolved.geography_cast {
            (format!("{geom_q}::geography"), format!("({rhs_sql})::geography"))
        } else {
            (geom_q.to_string(), rhs_sql)
        };
        let call = format!("ST_DWithin({lhs_op}, {rhs_op}, {dist_sql})");
        return Ok(match op {
            SpatialOp::DWithin => call,
            SpatialOp::Beyond => format!("NOT {call}"),
            _ => unreachable!("needs_distance guarded"),
        });
    }

    // bbox literal stays a fast path: it can reproject the lhs to the bbox crs
    // when they differ, which the general geom-expr lowering can't express.
    if let GeomExpr::Lit(GeometryLit::Bbox { coords, crs }) = rhs {
        let bbox_srid = if crs.is_empty() {
            native_srid
        } else {
            parse_epsg_srid(crs)?
        };
        let x1 = ctx.push_param(SqlParam::Float(coords[0]));
        let y1 = ctx.push_param(SqlParam::Float(coords[1]));
        let x2 = ctx.push_param(SqlParam::Float(coords[2]));
        let y2 = ctx.push_param(SqlParam::Float(coords[3]));
        let env = format!("ST_MakeEnvelope({x1}, {y1}, {x2}, {y2}, {bbox_srid})");
        let lhs_sql = if bbox_srid == native_srid {
            geom_q
        } else {
            // reproject the column to the bbox CRS so the envelope and
            // geometry share an SRS at predicate time.
            format!("ST_Transform({geom_q}, {bbox_srid})")
        };
        return Ok(emit_spatial_call(op, &lhs_sql, &env));
    }

    let rhs_sql = lower_geom_expr(rhs, ctx, native_srid)?;
    Ok(emit_spatial_call(op, &geom_q, &rhs_sql))
}

fn lower_geom_expr(g: &GeomExpr, ctx: &mut LowerCtx<'_>, native_srid: i32) -> Result<String, SourceError> {
    match g {
        GeomExpr::AttrGeom => Ok(quote_ident(&ctx.binding.geometry_field)?),
        GeomExpr::Lit(GeometryLit::Wkt(wkt)) => {
            // phase 1: WKT is treated as already in the binding's native CRS
            // unless the source carries an EWKT `SRID=...;` prefix, in which
            // case ST_GeomFromEWKT picks up the explicit SRID.
            let p = ctx.push_param(SqlParam::Text(wkt.clone()));
            if wkt.trim_start().to_ascii_uppercase().starts_with("SRID=") {
                Ok(format!("ST_GeomFromEWKT({p})"))
            } else {
                Ok(format!("ST_GeomFromText({p}, {native_srid})"))
            }
        }
        GeomExpr::Lit(GeometryLit::Bbox { coords, crs }) => {
            // standalone bbox literal nested inside a non-bbox position - emit
            // an envelope without lhs reprojection (caller can't reach the
            // lhs from here).
            let bbox_srid = if crs.is_empty() {
                native_srid
            } else {
                parse_epsg_srid(crs)?
            };
            let x1 = ctx.push_param(SqlParam::Float(coords[0]));
            let y1 = ctx.push_param(SqlParam::Float(coords[1]));
            let x2 = ctx.push_param(SqlParam::Float(coords[2]));
            let y2 = ctx.push_param(SqlParam::Float(coords[3]));
            Ok(format!("ST_MakeEnvelope({x1}, {y1}, {x2}, {y2}, {bbox_srid})"))
        }
        GeomExpr::Call { name, args } => {
            let desc = functions::lookup_geom(name).ok_or_else(|| SourceError::UnknownIdent {
                name: format!("geometry function `{name}`"),
            })?;
            if desc.args.len() != args.len() {
                return Err(SourceError::backend_msg(
                    "lower_geom_expr",
                    format!(
                        "wrong arity for geometry function `{name}`: expected {}, got {}",
                        desc.args.len(),
                        args.len()
                    ),
                ));
            }
            let mut frags = Vec::with_capacity(args.len());
            for (i, a) in args.iter().enumerate() {
                let want = desc.args[i];
                let s = match (want, a) {
                    (functions::GeomArgKind::Geom, GeomArg::Geom(g)) => lower_geom_expr(g, ctx, native_srid)?,
                    (functions::GeomArgKind::String, GeomArg::Scalar(e)) => lower(e, ctx)?,
                    _ => {
                        return Err(SourceError::backend_msg(
                            "lower_geom_expr",
                            format!("type mismatch on arg {i} of geometry function `{name}`"),
                        ));
                    }
                };
                frags.push(s);
            }
            Ok((desc.sql)(&frags))
        }
    }
}

fn emit_spatial_call(op: SpatialOp, lhs_sql: &str, rhs_sql: &str) -> String {
    if matches!(op, SpatialOp::BBoxOverlaps) {
        return format!("{lhs_sql} && {rhs_sql}");
    }
    format!("{}({lhs_sql}, {rhs_sql})", spatial_pg_fn(op))
}

/// Outcome of resolving a `DistanceTerm` against the binding's native CRS.
/// `value` is the numeric distance to bind; `geography_cast` signals that the
/// caller must wrap both operands of `ST_DWithin` in `::geography` so the
/// function interprets the distance as meters rather than the CRS's native
/// unit. Geography casting is the canonical postgis idiom for "metres on
/// 4326" and is cheaper than `ST_Transform` to a projected SRID at predicate
/// time (no per-row planar reprojection).
struct DistanceResolution {
    value: f64,
    geography_cast: bool,
}

/// Reconcile a distance unit against the binding's native CRS:
/// - meters on a geographic CRS (4326) -> emit with `::geography` casts so
///   ST_DWithin treats the distance as meters
/// - meters on a projected CRS -> passthrough (assumes linear unit is metres,
///   which holds for the projected SRIDs MARS supports today; non-metric
///   projections are out of scope until a real unit catalog lands)
/// - degrees on a geographic CRS -> passthrough (ST_DWithin on geometry/4326
///   measures in degrees natively, matching the caller's unit)
/// - degrees on a projected CRS -> error (apples-to-oranges)
fn resolve_distance(d: &DistanceTerm, native_srid: i32) -> Result<DistanceResolution, SourceError> {
    let u = d.units.to_ascii_lowercase();
    let is_geographic = is_geographic_srid(native_srid);
    match u.as_str() {
        // blank unit follows postgis default: treat as the crs's linear unit.
        // on geographic crs that is degrees - which is almost never what the
        // caller wants, but it preserves the established phase-1 behaviour
        // and matches what raw ST_DWithin would do.
        "" => Ok(DistanceResolution {
            value: d.value,
            geography_cast: false,
        }),
        "m" | "meter" | "meters" | "metre" | "metres" => Ok(DistanceResolution {
            value: d.value,
            geography_cast: is_geographic,
        }),
        "deg" | "degree" | "degrees" => {
            if is_geographic {
                Ok(DistanceResolution {
                    value: d.value,
                    geography_cast: false,
                })
            } else {
                Err(SourceError::backend_msg(
                    "resolve_distance",
                    format!("degrees distance unit cannot be applied to projected CRS (SRID {native_srid})"),
                ))
            }
        }
        other => Err(SourceError::backend_msg(
            "resolve_distance",
            format!("unsupported distance unit `{other}` (expected meters or degrees)"),
        )),
    }
}

/// Treat `4326` as the canonical geographic SRID. covers the vast majority of
/// real-world geographic bindings; future SRIDs (4269 NAD83, 4258 ETRS89) can
/// join this list when callers need them. anything else is treated as
/// projected with a linear unit of metres.
fn is_geographic_srid(srid: i32) -> bool {
    srid == 4326
}

/// parse an `EPSG:NNNN` (or bare numeric) authority code to an SRID. anything
/// else is rejected so the lowering never silently swallows an unsupported
/// CRS.
pub(crate) fn parse_epsg_srid(code: &str) -> Result<i32, SourceError> {
    let trimmed = code.trim();
    let digits = trimmed
        .strip_prefix("EPSG:")
        .or_else(|| trimmed.strip_prefix("epsg:"))
        .unwrap_or(trimmed);
    digits.parse::<i32>().map_err(|_| {
        SourceError::backend_msg(
            "parse_epsg_srid",
            format!("unsupported CRS authority code (expected EPSG:N): {code}"),
        )
    })
}

fn lower_temporal(
    op: TemporalOp,
    lhs: &TemporalRef,
    rhs: &TemporalLit,
    ctx: &mut LowerCtx<'_>,
) -> Result<String, SourceError> {
    let TemporalRef::AttrTime(col) = lhs;
    let col_q = ctx.check_ident(col)?;

    match rhs {
        TemporalLit::Instant(s) => {
            // for a point-typed column we treat T_DURING/T_OVERLAPS at an
            // instant as equality - the only matching row is one that occurs
            // exactly at that timestamp.
            let cmp = match op {
                TemporalOp::TEquals | TemporalOp::TDuring | TemporalOp::TOverlaps => "=",
                TemporalOp::TBefore => "<",
                TemporalOp::TAfter => ">",
            };
            let p = ctx.push_param(SqlParam::Text(s.clone()));
            Ok(format!("{col_q} {cmp} {p}::timestamptz"))
        }
        TemporalLit::Interval { start, end } => {
            lower_temporal_interval(op, &col_q, start.as_deref(), end.as_deref(), ctx)
        }
    }
}

fn lower_temporal_interval(
    op: TemporalOp,
    col_q: &str,
    start: Option<&str>,
    end: Option<&str>,
    ctx: &mut LowerCtx<'_>,
) -> Result<String, SourceError> {
    match op {
        // [start, end) per OGC datetime semantics. open-ended bounds drop the
        // corresponding side; both-open evaluates to a constant true.
        TemporalOp::TDuring | TemporalOp::TOverlaps => {
            let lo = start.map(|s| {
                let p = ctx.push_param(SqlParam::Text(s.to_string()));
                format!("{col_q} >= {p}::timestamptz")
            });
            let hi = end.map(|s| {
                let p = ctx.push_param(SqlParam::Text(s.to_string()));
                format!("{col_q} < {p}::timestamptz")
            });
            match (lo, hi) {
                (Some(l), Some(h)) => Ok(format!("({l} AND {h})")),
                (Some(l), None) => Ok(l),
                (None, Some(h)) => Ok(h),
                (None, None) => Ok("TRUE".to_string()),
            }
        }
        // OGC TBefore-against-interval anchors on the lower bound: row instant
        // is strictly before the interval starts. open lower bound makes the
        // predicate vacuously false.
        TemporalOp::TBefore => match start {
            Some(s) => {
                let p = ctx.push_param(SqlParam::Text(s.to_string()));
                Ok(format!("{col_q} < {p}::timestamptz"))
            }
            None => Ok("FALSE".to_string()),
        },
        // TAfter anchors on the upper bound: row instant strictly after the
        // interval ends. open upper bound = vacuously false.
        TemporalOp::TAfter => match end {
            Some(e) => {
                let p = ctx.push_param(SqlParam::Text(e.to_string()));
                Ok(format!("{col_q} > {p}::timestamptz"))
            }
            None => Ok("FALSE".to_string()),
        },
        TemporalOp::TEquals => Err(SourceError::backend_msg(
            "lower_temporal",
            "T_EQUALS against an interval is invalid for a point-typed temporal column",
        )),
    }
}

fn arith_sql(op: ArithOp, l: &str, r: &str) -> String {
    match op {
        ArithOp::Add => format!("({l} + {r})"),
        ArithOp::Sub => format!("({l} - {r})"),
        ArithOp::Mul => format!("({l} * {r})"),
        // NULLIF(rhs, 0) -> NULL on divzero so postgres returns NULL instead
        // of raising, matching the eval contract.
        ArithOp::Div => format!("({l} / NULLIF({r}, 0))"),
        ArithOp::Mod => format!("({l} % NULLIF({r}, 0))"),
    }
}

fn lower_logic_arg(parent: LogicOp, e: &Expr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    // parens around mixed-precedence children mirror the Display impl
    let needs_paren = matches!((parent, e), (LogicOp::And, Expr::Logic { op: LogicOp::Or, .. }));
    let s = lower(e, ctx)?;
    if needs_paren { Ok(format!("({s})")) } else { Ok(s) }
}

fn lower_literal(l: &Literal, ctx: &mut LowerCtx<'_>) -> String {
    match l {
        // NULL is a keyword, not a parameter - postgres can't bind a typed
        // NULL via `$N` in arbitrary positions without explicit casts.
        Literal::Null => "NULL".to_string(),
        // params carry an explicit type cast so postgres can resolve operators
        // even when both operands are bare params (literal-vs-literal arith)
        // or the call is polymorphic (concat/coalesce). without the cast
        // postgres infers from the other operand and bindings mismatch (e.g.
        // char_length returns int4 but we bind i64).
        Literal::Bool(b) => format!("{}::boolean", ctx.push_param(SqlParam::Bool(*b))),
        Literal::Int(i) => format!("{}::bigint", ctx.push_param(SqlParam::Int(*i))),
        Literal::Float(f) => format!("{}::double precision", ctx.push_param(SqlParam::Float(*f))),
        Literal::String(s) => format!("{}::text", ctx.push_param(SqlParam::Text(s.clone()))),
    }
}

fn cmp_sql(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "=",
        CmpOp::Ne => "<>",
        CmpOp::Lt => "<",
        CmpOp::Le => "<=",
        CmpOp::Gt => ">",
        CmpOp::Ge => ">=",
    }
}

fn lower_value(e: &ValueExpr, ctx: &mut LowerCtx<'_>) -> Result<String, SourceError> {
    match e {
        ValueExpr::Literal(l) => Ok(lower_literal(l, ctx)),
        ValueExpr::Ident(name) => ctx.check_ident(name),
        ValueExpr::Categorize { value, breaks, default } => {
            let v = lower_value(value, ctx)?;
            let mut sql = String::from("CASE");
            for (t, o) in breaks {
                let t_sql = lower_literal(t, ctx);
                let o_sql = lower_literal(o, ctx);
                sql.push_str(&format!(" WHEN {v} < {t_sql} THEN {o_sql}"));
            }
            let d = lower_literal(default, ctx);
            sql.push_str(&format!(" ELSE {d} END"));
            Ok(sql)
        }
        ValueExpr::Recode { value, cases, default } => {
            let v = lower_value(value, ctx)?;
            let mut sql = String::from("CASE");
            for (k, o) in cases {
                let k_sql = lower_literal(k, ctx);
                let o_sql = lower_literal(o, ctx);
                sql.push_str(&format!(" WHEN {v} = {k_sql} THEN {o_sql}"));
            }
            let d = lower_literal(default, ctx);
            sql.push_str(&format!(" ELSE {d} END"));
            Ok(sql)
        }
        ValueExpr::Interpolate { value, mode, stops } => lower_interpolate(value, *mode, stops, ctx),
    }
}

fn lower_interpolate(
    value: &ValueExpr,
    mode: InterpolateMode,
    stops: &[(Literal, Literal)],
    ctx: &mut LowerCtx<'_>,
) -> Result<String, SourceError> {
    if stops.is_empty() {
        return Ok("NULL".into());
    }
    let v = lower_value(value, ctx)?;
    // single stop: constant output (no interpolation possible).
    if stops.len() == 1 {
        return Ok(lower_literal(&stops[0].1, ctx));
    }
    let mut sql = String::from("CASE");
    // clamp-below: anything `<= s0` returns first output.
    let (s0, o0) = &stops[0];
    let s0_sql = lower_literal(s0, ctx);
    let o0_sql = lower_literal(o0, ctx);
    sql.push_str(&format!(" WHEN {v} <= {s0_sql} THEN {o0_sql}"));
    // per-segment interpolation between adjacent stops.
    for win in stops.windows(2) {
        let (s_lo, o_lo) = &win[0];
        let (s_hi, o_hi) = &win[1];
        let s_lo_sql = lower_literal(s_lo, ctx);
        let s_hi_sql = lower_literal(s_hi, ctx);
        let o_lo_sql = lower_literal(o_lo, ctx);
        let o_hi_sql = lower_literal(o_hi, ctx);
        let segment = match mode {
            InterpolateMode::Linear => format!(
                "{o_lo_sql}::double precision + ({o_hi_sql}::double precision - {o_lo_sql}::double precision) * \
                 (({v}::double precision - {s_lo_sql}::double precision) / \
                 ({s_hi_sql}::double precision - {s_lo_sql}::double precision))"
            ),
            InterpolateMode::Cubic => {
                // hermite smoothstep: t*t*(3-2t)
                format!(
                    "{o_lo_sql}::double precision + ({o_hi_sql}::double precision - \
                     {o_lo_sql}::double precision) * \
                     ((({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision)) * \
                     (({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision)) * \
                     (3.0 - 2.0 * (({v}::double precision - {s_lo_sql}::double precision) / \
                     ({s_hi_sql}::double precision - {s_lo_sql}::double precision))))"
                )
            }
        };
        sql.push_str(&format!(" WHEN {v} < {s_hi_sql} THEN ({segment})"));
    }
    // clamp-above: anything `>= s_last` returns last output. ELSE is the
    // closing default for v at-or-past the last stop.
    let (_, o_last) = stops.last().ok_or_else(|| SourceError::NotImplemented {
        what: "interpolate without stops",
    })?;
    let o_last_sql = lower_literal(o_last, ctx);
    sql.push_str(&format!(" ELSE {o_last_sql} END"));
    Ok(sql)
}

#[cfg(test)]
mod tests;
