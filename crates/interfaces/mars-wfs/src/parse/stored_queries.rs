//! `ListStoredQueries` / `DescribeStoredQueries` parsing. Phase 1 supports
//! the WFS 2.0-mandated `urn:ogc:def:query:OGC-WFS::GetFeatureById` stored
//! query; the parser accepts any id and defers existence checks to the
//! prepare layer.

use mars_ows_common::Kvp;

use crate::WfsError;

/// Parsed `DescribeStoredQueries` parameters. Empty list -> describe every
/// advertised stored query.
#[derive(Debug, Clone, Default)]
pub struct DescribeStoredQueriesParams {
    /// `storedQueryId=` list.
    pub stored_query_ids: Vec<String>,
}

pub(super) fn parse_describe(kvp: &Kvp) -> Result<DescribeStoredQueriesParams, WfsError> {
    let raw = kvp.get("storedqueryid").or_else(|| kvp.get("storedquery_id"));
    let stored_query_ids = raw
        .map(|s| {
            s.split(',')
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Ok(DescribeStoredQueriesParams { stored_query_ids })
}
