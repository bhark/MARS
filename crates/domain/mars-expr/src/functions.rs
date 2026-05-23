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
];

/// case-insensitive lookup. parser stores names lowercased on the AST so
/// later passes never re-normalise.
pub fn lookup(name: &str) -> Option<&'static FunctionDesc> {
    REGISTRY.iter().find(|f| f.name.eq_ignore_ascii_case(name))
}
