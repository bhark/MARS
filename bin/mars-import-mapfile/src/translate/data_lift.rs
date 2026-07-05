//! mapfile DATA / SCALETOKEN -> binding lifting helpers. Pure pre-resolve
//! string transforms; no token walking, no Skeleton mutation.

use crate::emitter::BindingSource;

/// translate a `LiftedBinding` into the `BindingSource` shape the emitter
/// consumes plus the optional filter expression. `Sql` bindings carry no
/// filter through this path - the operator already inlined any WHERE clause
/// into the SELECT.
pub(crate) fn lifted_to_source(lifted: LiftedBinding) -> (BindingSource, Option<String>) {
    match lifted {
        LiftedBinding::Table { table, filter } => (BindingSource::Table(table), filter),
        LiftedBinding::Sql { sql } => {
            tracing::warn!(
                "DATA could not be lifted to a single-table binding; emitting as sql: \
                 (snapshot compile is not yet wired for sql bindings - operator must \
                 either review or wait for follow-up)"
            );
            (BindingSource::Sql(unwrap_subquery(&sql).to_string()), None)
        }
    }
}

/// strip the outer `( ... )` wrapper and any trailing `[AS] alias` from a lifted
/// subquery, yielding the bare inner SELECT. the compiler re-wraps a sql binding
/// as `(<sql>)`, so the emitted text must not carry its own outer parens/alias or
/// the wrap becomes `((...) AS foo)` - a syntax error. paren matching is depth-
/// and quote-aware; anything that isn't a cleanly-wrapped `(...)` is left as-is.
pub(super) fn unwrap_subquery(raw: &str) -> &str {
    let s = raw.trim();
    if !s.starts_with('(') {
        return s;
    }
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut close = None;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' => in_str = !in_str,
            b'(' if !in_str => depth += 1,
            b')' if !in_str => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else { return s };
    // the matching ')' must be followed only by an optional `[AS] <ident>` alias;
    // anything else means this isn't a plain wrapped subquery - leave it intact.
    let tail = s[close + 1..].trim();
    let alias = tail
        .strip_prefix("AS ")
        .or_else(|| tail.strip_prefix("as "))
        .unwrap_or(tail);
    if tail.is_empty() || alias.split_whitespace().count() == 1 {
        s[1..close].trim()
    } else {
        s
    }
}

pub(crate) fn mapfile_type_to_geom(t: &str) -> Option<&str> {
    match t.to_ascii_uppercase().as_str() {
        "POINT" => Some("point"),
        "LINE" | "POLYLINE" => Some("line"),
        "POLYGON" => Some("polygon"),
        _ => None,
    }
}

/// strip a trailing ` using ...` clause from a mapfile DATA / SCALETOKEN value.
fn strip_using(s: &str) -> &str {
    let upper = s.to_ascii_uppercase();
    if let Some(pos) = upper.find(" USING ") {
        &s[..pos]
    } else {
        s
    }
}

/// substitute a scaletoken bucket value into a DATA-line table template. mapfile
/// replaces the `%name%` placeholder textually per tier (`topo.%lvl% AS x` ->
/// `topo.landpolygon10 AS x`); a bare `%name%` template yields the bucket alone.
/// templates with no placeholder pass the bucket through unchanged.
pub(super) fn apply_scaletoken_bucket(template: Option<&str>, bucket: &str) -> String {
    if let Some(t) = template
        && let Some(start) = t.find('%')
        && let Some(rel_end) = t[start + 1..].find('%')
    {
        let end = start + 1 + rel_end + 1;
        format!("{}{bucket}{}", &t[..start], &t[end..])
    } else {
        bucket.to_string()
    }
}

/// pull the id column out of a mapfile `using unique <col>` clause - mapfile's
/// authoritative unique key. `<col>` may be bare or quoted and the clause may
/// sit before or after `using srid=<n>`. `upper` is `s.to_ascii_uppercase()`,
/// byte-aligned with `s`.
fn parse_using_unique(s: &str, upper: &str) -> Option<String> {
    const KW: &str = " USING UNIQUE ";
    let start = upper.find(KW)? + KW.len();
    let end = upper[start..].find(" USING ").map_or(s.len(), |p| start + p);
    let col = s[start..end].trim().trim_matches('"');
    (!col.is_empty()).then(|| col.to_string())
}

/// Outcome of lifting a mapfile DATA / SCALETOKEN binding into MARS shape.
/// The simple table+filter case is preferred; anything beyond that lands as
/// a raw `sql:` binding for the operator to review.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LiftedBinding {
    Table { table: String, filter: Option<String> },
    Sql { sql: String },
}

/// Lift a mapfile inline DATA value into either a clean table binding or a
/// raw-SQL one. Recognised shapes:
///
/// - `table` or `schema.table` -> `LiftedBinding::Table` with no filter.
/// - `(SELECT ... FROM <table> WHERE <expr>) [AS alias]` -> `Table` with
///   the WHERE clause as the filter.
/// - anything else (joins, derived columns, multi-segment SELECTs) ->
///   `Sql`, preserving the raw text so the operator can hand-edit.
pub(crate) fn lift_inline_subquery(raw: &str) -> LiftedBinding {
    let trimmed = raw.trim();
    let inner = match trimmed.strip_prefix('(') {
        Some(rest) => match rest.rsplit_once(')') {
            Some((body, _tail)) => body.trim(),
            None => return LiftedBinding::Sql { sql: raw.to_string() },
        },
        None => {
            // bare table ref; drop any trailing sql alias (`t AS foo` / `t foo`) -
            // a single-table from: binds one relation, so the alias is inert.
            let table = trimmed.split_whitespace().next().unwrap_or(trimmed);
            return LiftedBinding::Table {
                table: table.to_string(),
                filter: None,
            };
        }
    };
    let upper = inner.to_ascii_uppercase();
    if !upper.trim_start().starts_with("SELECT") {
        return LiftedBinding::Sql { sql: raw.to_string() };
    }
    let from_kw = match upper.find(" FROM ") {
        Some(p) => p,
        None => return LiftedBinding::Sql { sql: raw.to_string() },
    };
    let from_pos = from_kw + " FROM ".len();
    // only a bare `SELECT *` lifts to a table binding; a projected column list
    // (derived/computed columns like `upper(x) AS y`) would be silently dropped
    // by a table+filter binding, so keep any non-`*` projection as sql:.
    let select_end = inner.len() - inner.trim_start().len() + "SELECT".len();
    if inner[select_end..from_kw].trim() != "*" {
        return LiftedBinding::Sql { sql: raw.to_string() };
    }
    let where_pos = upper[from_pos..].find(" WHERE ").map(|p| from_pos + p);

    let table_section = match where_pos {
        Some(wp) => &inner[from_pos..wp],
        None => &inner[from_pos..],
    };
    let table = table_section.trim().to_string();
    // accept simple `schema.table` / `table` / `"table"`; anything more
    // elaborate becomes a sql: binding so the operator sees a clean error
    // rather than a fabricated from: that the postgres adapter would reject.
    if table.contains(',') || table.contains(' ') || table.contains('(') {
        return LiftedBinding::Sql { sql: raw.to_string() };
    }
    let cleaned_table = table.trim_matches('"').to_string();
    let where_clause = match where_pos {
        Some(wp) => inner[wp + " WHERE ".len()..].trim(),
        None => "",
    };
    if where_clause.is_empty() {
        return LiftedBinding::Table {
            table: cleaned_table,
            filter: None,
        };
    }
    // round-trip through the mars-expr parser to normalise quoting/spacing.
    // failure means the WHERE uses SQL the DSL can't represent (e.g. BETWEEN);
    // we cannot fabricate a filter, so keep the whole subquery as a sql:
    // binding for postgres to execute verbatim.
    match mars_expr::parse(where_clause) {
        Ok(expr) => LiftedBinding::Table {
            table: cleaned_table,
            filter: Some(expr.to_string()),
        },
        Err(_) => LiftedBinding::Sql { sql: raw.to_string() },
    }
}

/// geometry column, table expression and authoritative id column split out of a
/// mapfile DATA / SCALETOKEN value. `id_column` comes from a `using unique
/// <col>` clause; the geometry prefix and any `using ...` tail are removed from
/// `table`.
#[derive(Debug, Default)]
pub(crate) struct ParsedData {
    pub geom_column: Option<String>,
    pub table: Option<String>,
    pub id_column: Option<String>,
}

pub(crate) fn parse_data(data: Option<&str>) -> ParsedData {
    let Some(d) = data else { return ParsedData::default() };
    let upper = d.to_ascii_uppercase();
    let id_column = parse_using_unique(d, &upper);
    let cleaned = strip_using(d).trim().trim_matches('"');
    let cleaned_upper = cleaned.to_ascii_uppercase();
    if let Some(pos) = cleaned_upper.find(" FROM ") {
        ParsedData {
            geom_column: Some(cleaned[..pos].trim().to_string()),
            table: Some(cleaned[pos + 6..].trim().to_string()),
            id_column,
        }
    } else {
        ParsedData {
            geom_column: None,
            table: Some(cleaned.to_string()),
            id_column,
        }
    }
}

pub(crate) fn guess_id_column(items: &str) -> Option<String> {
    let parts: Vec<&str> = items.split(',').map(|s| s.trim()).collect();
    parts
        .iter()
        .find(|s| s.eq_ignore_ascii_case("ogc_fid"))
        .copied()
        .or_else(|| parts.iter().find(|s| s.eq_ignore_ascii_case("id")).copied())
        .or_else(|| parts.iter().find(|s| s.to_ascii_lowercase().ends_with("_fid")).copied())
        .map(|s| s.to_string())
}
