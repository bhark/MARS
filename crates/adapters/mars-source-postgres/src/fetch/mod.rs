//! Per-call SQL builder.
//!
//! Page-keyed entry points (`stream_rows` for bootstrap, `stream_rows_by_id`
//! for incremental rebuild) on top of the same SQL builder + row decoder.

use deadpool_postgres::Pool;
use futures_core::stream::BoxStream;
use futures_util::StreamExt;
use mars_source::{RowBytes, SourceBinding, SourceError};
use tokio_postgres::types::ToSql;

mod decode;
mod sql_build;

#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use decode::{decode_dim_tuple, decode_row_pub, introspect_attribute_schemas, pg_udt_name_to_hint};
pub(crate) use sql_build::{append_binding_filter, append_dim_select, build_full_table_query};

use decode::{decode_row, read_int};
use sql_build::{build_feature_ids_only_query, build_feature_ids_query};

const PG_ID_BATCH: usize = 16_384;

/// Stream every row of `binding`'s table in pg-table order. The producer runs
/// on a spawned task so the returned stream owns nothing borrowed from the
/// pool checkout; back-pressure flows through a bounded mpsc channel.
pub(crate) async fn stream_rows(
    pool: Pool,
    binding: SourceBinding,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    // build the SQL up front so we surface bad identifiers as InvalidBinding /
    // backend errors before the producer task is spawned.
    let (sql, params) = build_full_table_query(&binding)?;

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
    ids: Vec<i64>,
) -> Result<BoxStream<'static, Result<RowBytes, SourceError>>, SourceError> {
    let (sql, filter_params) = build_feature_ids_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<RowBytes, SourceError>>(64);

    if ids.is_empty() {
        drop(tx);
        let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|item| (item, rx)) });
        return Ok(Box::pin(stream));
    }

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

        for chunk in ids.chunks(PG_ID_BATCH) {
            let chunk_ids = chunk.to_vec();
            // $1 = id array, $2.. = binding filter params (if any).
            let mut bound: Vec<&(dyn ToSql + Sync)> = Vec::with_capacity(1 + filter_params.len());
            bound.push(&chunk_ids);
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

/// stream every feature id from `binding`'s table; used by the periodic
/// reconciliation hook to compare the source id set against the
/// page-membership sidecar's id set.
pub(crate) async fn stream_feature_ids(
    pool: Pool,
    binding: SourceBinding,
) -> Result<BoxStream<'static, Result<i64, SourceError>>, SourceError> {
    let (sql, params) = build_feature_ids_only_query(&binding)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<i64, SourceError>>(64);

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
                Ok(row) => match read_int(&row, 0) {
                    Ok(Some(id)) if id >= 0 => Ok(id),
                    Ok(Some(id)) => Err(SourceError::backend_msg(
                        "stream_feature_ids",
                        format!("negative feature id rejected: {id}"),
                    )),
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
