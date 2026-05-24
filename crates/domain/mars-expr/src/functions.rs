//! function registry shared by parser/eval/SQL-lowering.
//!
//! the dialect intentionally stays small: each entry pins an arity and a SQL
//! template; eval impls live in `eval.rs` (some need lazy/null semantics that
//! a flat `fn(&[Literal]) -> Literal` can't express, so dispatch happens there
//! by name rather than indirectly). every name in the registry is callable
//! from both the in-memory evaluator and the postgres lowering.

#[derive(Debug, Clone, Copy)]
pub enum Arity {
    Exact(usize),
    Range(usize, usize),
    VariadicAtLeast(usize),
}

impl Arity {
    pub fn accepts(self, n: usize) -> bool {
        match self {
            Arity::Exact(k) => n == k,
            Arity::Range(lo, hi) => n >= lo && n <= hi,
            Arity::VariadicAtLeast(lo) => n >= lo,
        }
    }

    pub fn describe(self) -> String {
        match self {
            Arity::Exact(k) => format!("{k}"),
            Arity::Range(lo, hi) => format!("{lo}..={hi}"),
            Arity::VariadicAtLeast(lo) => format!(">= {lo}"),
        }
    }
}

pub struct FunctionDesc {
    pub name: &'static str,
    pub arity: Arity,
    pub sql: fn(&[String]) -> String,
}

fn sql_length(a: &[String]) -> String {
    format!("char_length({})", a[0])
}
fn sql_upper(a: &[String]) -> String {
    format!("upper({})", a[0])
}
fn sql_lower(a: &[String]) -> String {
    format!("lower({})", a[0])
}
fn sql_abs(a: &[String]) -> String {
    format!("abs({})", a[0])
}
fn sql_round(a: &[String]) -> String {
    if a.len() == 1 {
        format!("round({})", a[0])
    } else {
        // postgres has only round(numeric, integer). cast both: the value
        // because round(double, int) does not exist, and the decimals because
        // numeric literals are bound as bigint upstream.
        format!("round(({})::numeric, ({})::integer)", a[0], a[1])
    }
}
fn sql_substring(a: &[String]) -> String {
    // postgres substring takes integer, not bigint; cast positions explicitly.
    if a.len() == 2 {
        format!("substring({} from ({})::integer)", a[0], a[1])
    } else {
        format!("substring({} from ({})::integer for ({})::integer)", a[0], a[1], a[2])
    }
}
fn sql_trim(a: &[String]) -> String {
    format!("btrim({})", a[0])
}
fn sql_concat(a: &[String]) -> String {
    format!("concat({})", a.join(", "))
}
fn sql_coalesce(a: &[String]) -> String {
    format!("coalesce({})", a.join(", "))
}
fn sql_min(a: &[String]) -> String {
    // postgres `least`/`greatest` are variadic and null-skipping; matches our
    // eval contract where null operands propagate to null at the call site.
    format!("least({})", a.join(", "))
}
fn sql_max(a: &[String]) -> String {
    format!("greatest({})", a.join(", "))
}
fn sql_ceil(a: &[String]) -> String {
    format!("ceil({})", a[0])
}
fn sql_floor(a: &[String]) -> String {
    format!("floor({})", a[0])
}
fn sql_log(a: &[String]) -> String {
    // postgres `ln(x)` is natural log over float8; `log(b, x)` is base-b log
    // and is defined only over `numeric`. mirror our eval: 1-arg natural log,
    // 2-arg `log(base, value)`. cast accordingly so integer args lower without
    // overload ambiguity.
    if a.len() == 1 {
        format!("ln(({})::double precision)", a[0])
    } else {
        format!("log(({})::numeric, ({})::numeric)", a[0], a[1])
    }
}
fn sql_sqrt(a: &[String]) -> String {
    format!("sqrt(({})::double precision)", a[0])
}
fn sql_pow(a: &[String]) -> String {
    format!("power(({})::double precision, ({})::double precision)", a[0], a[1])
}
fn sql_str_replace(a: &[String]) -> String {
    format!("replace({}, {}, {})", a[0], a[1], a[2])
}
fn sql_interpolate_color(a: &[String]) -> String {
    // hex `#rrggbb` colour lerp at the sql edge: parse channels via
    // `substring` + `('x' || hex)::bit(8)::int`, lerp each, then format the
    // result with `lpad(to_hex(...), 2, '0')`. clamp t to [0,1] up front so
    // out-of-range inputs still produce valid hex output.
    let t = &a[0];
    let c1 = &a[1];
    let c2 = &a[2];
    format!(
        "(SELECT '#' || \
         lpad(to_hex(round(r1 + (r2 - r1) * tt)::int), 2, '0') || \
         lpad(to_hex(round(g1 + (g2 - g1) * tt)::int), 2, '0') || \
         lpad(to_hex(round(b1 + (b2 - b1) * tt)::int), 2, '0') \
         FROM (SELECT \
         GREATEST(0.0, LEAST(1.0, ({t})::double precision)) AS tt, \
         ('x' || substring({c1} from 2 for 2))::bit(8)::int AS r1, \
         ('x' || substring({c1} from 4 for 2))::bit(8)::int AS g1, \
         ('x' || substring({c1} from 6 for 2))::bit(8)::int AS b1, \
         ('x' || substring({c2} from 2 for 2))::bit(8)::int AS r2, \
         ('x' || substring({c2} from 4 for 2))::bit(8)::int AS g2, \
         ('x' || substring({c2} from 6 for 2))::bit(8)::int AS b2) AS _ic)"
    )
}

const REGISTRY: &[FunctionDesc] = &[
    FunctionDesc {
        name: "length",
        arity: Arity::Exact(1),
        sql: sql_length,
    },
    FunctionDesc {
        name: "upper",
        arity: Arity::Exact(1),
        sql: sql_upper,
    },
    FunctionDesc {
        name: "lower",
        arity: Arity::Exact(1),
        sql: sql_lower,
    },
    FunctionDesc {
        name: "abs",
        arity: Arity::Exact(1),
        sql: sql_abs,
    },
    FunctionDesc {
        name: "round",
        arity: Arity::Range(1, 2),
        sql: sql_round,
    },
    FunctionDesc {
        name: "substring",
        arity: Arity::Range(2, 3),
        sql: sql_substring,
    },
    FunctionDesc {
        name: "trim",
        arity: Arity::Exact(1),
        sql: sql_trim,
    },
    FunctionDesc {
        name: "concat",
        arity: Arity::VariadicAtLeast(2),
        sql: sql_concat,
    },
    FunctionDesc {
        name: "coalesce",
        arity: Arity::VariadicAtLeast(2),
        sql: sql_coalesce,
    },
    // math
    FunctionDesc {
        name: "min",
        arity: Arity::VariadicAtLeast(2),
        sql: sql_min,
    },
    FunctionDesc {
        name: "max",
        arity: Arity::VariadicAtLeast(2),
        sql: sql_max,
    },
    FunctionDesc {
        name: "ceil",
        arity: Arity::Exact(1),
        sql: sql_ceil,
    },
    FunctionDesc {
        name: "floor",
        arity: Arity::Exact(1),
        sql: sql_floor,
    },
    FunctionDesc {
        name: "log",
        arity: Arity::Range(1, 2),
        sql: sql_log,
    },
    FunctionDesc {
        name: "sqrt",
        arity: Arity::Exact(1),
        sql: sql_sqrt,
    },
    FunctionDesc {
        name: "pow",
        arity: Arity::Exact(2),
        sql: sql_pow,
    },
    // string
    FunctionDesc {
        name: "strreplace",
        arity: Arity::Exact(3),
        sql: sql_str_replace,
    },
    // color
    FunctionDesc {
        name: "interpolatecolor",
        arity: Arity::Exact(3),
        sql: sql_interpolate_color,
    },
];

/// case-insensitive lookup. parser stores names lowercased on the AST so
/// later passes never re-normalise.
pub fn lookup(name: &str) -> Option<&'static FunctionDesc> {
    REGISTRY.iter().find(|f| f.name.eq_ignore_ascii_case(name))
}

// arg shape for a geometry-returning function. each variant carries the
// expected arg type and whether the position is required. validation runs at
// parse time so eval / sql lowering see well-typed asts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeomArgKind {
    Geom,
    String,
}

pub struct GeomFunctionDesc {
    pub name: &'static str,
    pub args: &'static [GeomArgKind],
    // postgis function template. callers pass the already-lowered argument
    // sql fragments in order; the template stitches the postgis call together.
    pub sql: fn(&[String]) -> String,
}

fn sql_geom_from_wkt(a: &[String]) -> String {
    // wkt with no explicit srid uses the binding's native crs; ewkt
    // (`SRID=N;...`) carries its own. mars-source-postgres' spatial lowering
    // already handles that distinction at the lhs side, so here we emit a
    // plain ST_GeomFromText; callers needing EWKT semantics use ST_GeomFromEWKT
    // directly via the appropriate adapter helper.
    format!("ST_GeomFromText({})", a[0])
}

fn sql_centroid(a: &[String]) -> String {
    format!("ST_Centroid({})", a[0])
}

const GEOM_REGISTRY: &[GeomFunctionDesc] = &[
    GeomFunctionDesc {
        name: "geomfromwkt",
        args: &[GeomArgKind::String],
        sql: sql_geom_from_wkt,
    },
    GeomFunctionDesc {
        name: "centroid",
        args: &[GeomArgKind::Geom],
        sql: sql_centroid,
    },
];

pub fn lookup_geom(name: &str) -> Option<&'static GeomFunctionDesc> {
    GEOM_REGISTRY.iter().find(|f| f.name.eq_ignore_ascii_case(name))
}
