#![allow(clippy::unwrap_used)]

use super::*;

fn table(from: &str, filter: Option<&str>) -> SourceBinding {
    SourceBinding {
        source: crate::SourceId::new("default"),
        kind: BindingKind::PostgisTable {
            from: from.into(),
            geometry_column: "geom".into(),
            dsn: None,
        },
        scale: None,
        band: None,
        max_denom: None,
        filter: filter.map(str::to_string),
        id_column: Some("id".into()),
        attributes: vec![],
        levels: None,
        page_size_target_bytes: None,
        reconcile_every_cycles: None,
        sidecar_size_warn_bytes: None,
        simplifier: None,
        on_missing_page: None,
    }
}

fn sql(sql: &str) -> SourceBinding {
    let mut b = table("ignored", None);
    b.kind = BindingKind::PostgisSql {
        sql: sql.into(),
        geometry_column: "geom".into(),
        dsn: None,
    };
    b
}

#[test]
fn table_no_filter_keeps_readable_from_id() {
    let (locator, id) = table("erm.vega", None).resolve_source().unwrap();
    assert_eq!(locator, "erm.vega");
    assert_eq!(id.as_str(), "erm.vega");
}

#[test]
fn table_filter_yields_distinct_hash_suffixed_id_but_same_locator() {
    let (locator, id) = table("erm.vega", Some("shape_area > 320")).resolve_source().unwrap();
    // locator stays the bare table -- the adapter ANDs the filter in itself.
    assert_eq!(locator, "erm.vega");
    assert!(
        id.as_str().starts_with("erm.vega_") && id.as_str() != "erm.vega",
        "filtered id must be a hash-suffixed variant, got {:?}",
        id.as_str()
    );
}

#[test]
fn distinct_filters_on_one_table_get_distinct_ids() {
    let a = table("erm.vega", Some("shape_area > 320")).resolve_source().unwrap().1;
    let b = table("erm.vega", Some("shape_area > 640")).resolve_source().unwrap().1;
    assert_ne!(a, b, "different filters must yield different binding ids");
}

#[test]
fn identical_filters_on_one_table_get_identical_ids() {
    let a = table("erm.vega", Some("shape_area > 320")).resolve_source().unwrap().1;
    let b = table("erm.vega", Some("shape_area > 320")).resolve_source().unwrap().1;
    assert_eq!(a, b, "identical filters must dedupe to one binding id");
}

#[test]
fn filter_id_differs_from_bare_table_id() {
    let bare = table("erm.vega", None).resolve_source().unwrap().1;
    let filtered = table("erm.vega", Some("shape_area > 320")).resolve_source().unwrap().1;
    assert_ne!(bare, filtered);
}

#[test]
fn sql_binding_id_is_hash_prefixed_and_locator_parenthesised() {
    let (locator, id) = sql("SELECT gid, geom FROM t WHERE cat = 1").resolve_source().unwrap();
    assert!(locator.starts_with("(SELECT") && locator.ends_with(')'));
    assert!(id.as_str().starts_with("sql_"));
}

#[test]
fn snapshot_only_covers_sql_and_filtered_tables_only() {
    assert!(!table("t", None).is_snapshot_only(), "bare table is change-feed backed");
    assert!(
        table("t", Some("cat = 1")).is_snapshot_only(),
        "filtered table is snapshot-only"
    );
    assert!(sql("SELECT 1").is_snapshot_only(), "sql binding is snapshot-only");
}
