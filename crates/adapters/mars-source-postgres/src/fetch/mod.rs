//! Per-call SQL builder.
//!
//! Page-keyed entry points (`stream_rows` for bootstrap, `stream_rows_by_id`
//! for incremental rebuild) on top of the same SQL builder + row decoder.

use deadpool_postgres::Pool;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_source::{FeatureId, FeatureIdKind, RowBytes, SourceBinding, SourceError};
use mars_types::Bbox;
use tokio_postgres::types::ToSql;

mod decode;
mod sql_build;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use decode::{
    decode_dim_tuple, decode_row_pub, introspect_attribute_schemas, introspect_feature_id_kind, pg_udt_name_to_hint,
    read_feature_id,
};
pub(crate) use sql_build::{append_binding_filter, append_dim_select, build_full_table_query};

use decode::decode_row;
use sql_build::{build_feature_ids_only_query, build_feature_ids_query};

const PG_ID_BATCH: usize = 16_384;

/// Stream every row of `binding`'s table in pg-table order. The producer runs
/// on a spawned task so the returned stream owns nothing borrowed from the
/// pool checkout; back-pressure flows through a bounded mpsc channel.
pub(crate) async fn stream_rows(
    pool: Pool,
    binding: SourceBinding,
    bbox: Option<Bbox>,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    // build the SQL up front so we surface bad identifiers as InvalidBinding /
    // backend errors before the producer task is spawned.
    let (sql, params) = build_full_table_query(&binding, bbox.as_ref())?;

    // bounded channel so a slow consumer back-pressures the producer rather
    // than letting an unbounded queue grow during a 50M-row bootstrap.
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<RowBytes, SourceError>>(64);

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };

        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };
        let row_stream = match client.query_raw(&sql, params.iter()).await {
            Ok(s) => s,
            Err(e) => {
                send_err(SourceError::backend("query_raw full_table", e), &tx).await;
                return;
            }
        };
        tokio::pin!(row_stream);
        while let Some(item) = row_stream.next().await {
            let decoded = match item {
                Ok(row) => decode_row(&row, &binding),
                Err(e) => Err(SourceError::backend("row stream", e)),
            };
            if tx.send(decoded).await.is_err() {
                break;
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}

pub(crate) async fn stream_rows_by_id(
    pool: Pool,
    binding: SourceBinding,
    ids: Vec<FeatureId>,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    let (sql, filter_params) = build_feature_ids_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<RowBytes, SourceError>>(64);

    if ids.is_empty() {
        drop(tx);
        let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
        return Ok(Box::pin(stream));
    }

    // collapse the heterogeneous id vec into a homogeneous typed array
    // matching the binding's discriminator up front so the spawned task
    // never has to mix bindings.
    let id_array = match build_id_array(binding.feature_id_kind, &ids) {
        Ok(a) => a,
        Err(e) => return Err(e),
    };

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };

        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };

        let chunks = id_array.chunks(PG_ID_BATCH);
        for chunk in chunks {
            // $1 = id array, $2.. = binding filter params (if any). bound
            // borrows chunk for the duration of the query_raw call.
            let mut bound: Vec<&(dyn ToSql + Sync)> = Vec::with_capacity(1 + filter_params.len());
            chunk.push_to(&mut bound);
            for p in &filter_params {
                bound.push(p);
            }
            let row_stream = match client.query_raw(&sql, bound).await {
                Ok(s) => s,
                Err(e) => {
                    send_err(SourceError::backend("query_raw feature_ids", e), &tx).await;
                    return;
                }
            };
            tokio::pin!(row_stream);
            while let Some(item) = row_stream.next().await {
                let decoded = match item {
                    Ok(row) => decode_row(&row, &binding),
                    Err(e) => Err(SourceError::backend("row stream", e)),
                };
                if tx.send(decoded).await.is_err() {
                    return;
                }
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}

/// Homogeneous typed id array bound as `$1` to the feature-ids SELECT.
/// Each variant binds the matching SQL array element type so pg can
/// pick up the relevant index without an implicit cast.
enum IdArray {
    I64(Vec<i64>),
    Uuid(Vec<uuid::Uuid>),
    String(Vec<String>),
}

impl IdArray {
    fn chunks(&self, n: usize) -> Vec<IdArrayChunk<'_>> {
        match self {
            Self::I64(v) => v.chunks(n).map(IdArrayChunk::I64).collect(),
            Self::Uuid(v) => v.chunks(n).map(IdArrayChunk::Uuid).collect(),
            Self::String(v) => v.chunks(n).map(IdArrayChunk::String).collect(),
        }
    }
}

enum IdArrayChunk<'a> {
    I64(&'a [i64]),
    Uuid(&'a [uuid::Uuid]),
    String(&'a [String]),
}

impl<'a> IdArrayChunk<'a> {
    fn push_to(&'a self, out: &mut Vec<&'a (dyn ToSql + Sync)>) {
        match self {
            Self::I64(s) => out.push(s),
            Self::Uuid(s) => out.push(s),
            Self::String(s) => out.push(s),
        }
    }
}

fn build_id_array(kind: FeatureIdKind, ids: &[FeatureId]) -> Result<IdArray, SourceError> {
    match kind {
        FeatureIdKind::I64 => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                match id {
                    FeatureId::I64(v) => out.push(*v),
                    other => {
                        return Err(SourceError::backend_msg(
                            "stream_rows_by_id",
                            format!("expected i64 feature id for binding, got {other:?}"),
                        ));
                    }
                }
            }
            Ok(IdArray::I64(out))
        }
        FeatureIdKind::Uuid => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                match id {
                    FeatureId::Uuid(u) => out.push(*u),
                    other => {
                        return Err(SourceError::backend_msg(
                            "stream_rows_by_id",
                            format!("expected uuid feature id for binding, got {other:?}"),
                        ));
                    }
                }
            }
            Ok(IdArray::Uuid(out))
        }
        FeatureIdKind::String => {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                match id {
                    FeatureId::String(s) => out.push(s.clone()),
                    other => {
                        return Err(SourceError::backend_msg(
                            "stream_rows_by_id",
                            format!("expected string feature id for binding, got {other:?}"),
                        ));
                    }
                }
            }
            Ok(IdArray::String(out))
        }
    }
}

/// stream every feature id from `binding`'s table; used by the periodic
/// reconciliation hook to compare the source id set against the
/// page-membership sidecar's id set.
pub(crate) async fn stream_feature_ids(
    pool: Pool,
    binding: SourceBinding,
) -> Result<BoxStream<'static, Result<FeatureId, SourceError>>, SourceError> {
    let (sql, params) = build_feature_ids_only_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<FeatureId, SourceError>>(64);

    tokio::spawn(async move {
        let send_err = |e: SourceError, tx: &tokio::sync::mpsc::Sender<_>| {
            let tx = tx.clone();
            async move {
                let _ = tx.send(Err(e)).await;
            }
        };
        let client = match pool.get().await {
            Ok(c) => c,
            Err(e) => {
                send_err(SourceError::backend("pool checkout", e), &tx).await;
                return;
            }
        };
        let row_stream = match client.query_raw(&sql, params.iter()).await {
            Ok(s) => s,
            Err(e) => {
                send_err(SourceError::backend("query_raw stream_feature_ids", e), &tx).await;
                return;
            }
        };
        tokio::pin!(row_stream);
        while let Some(item) = row_stream.next().await {
            let decoded = match item {
                Ok(row) => match read_feature_id(&row, 0) {
                    Ok(Some(id)) => Ok(id),
                    Ok(None) => Err(SourceError::backend_msg(
                        "stream_feature_ids",
                        "feature id column is NULL",
                    )),
                    Err(e) => Err(e),
                },
                Err(e) => Err(SourceError::backend("row stream", e)),
            };
            if tx.send(decoded).await.is_err() {
                break;
            }
        }
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
    Ok(Box::pin(stream))
}
