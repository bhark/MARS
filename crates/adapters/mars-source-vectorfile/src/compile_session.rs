//! Snapshot compile session for vector-file sources.
//!
//! The backing payload is fetched once at session open and held immutable for
//! the session's lifetime, so pass-1 (geometry summaries) and pass-2 (row
//! hydration) decode the same bytes in the same order - the in-memory
//! equivalent of the postgres adapter's `REPEATABLE READ` snapshot. Row
//! identity is the decode ordinal, packed big-endian so pass-2 emits in
//! ascending `row_key` order to satisfy the compiler's monotonic route cursor.
//! `commit` / `rollback` are no-ops: there is no transaction to close.

use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use futures_core::stream::BoxStream;
use mars_source::{CompileSession, RowBytes, RowSummary, SourceBinding, SourceError};
use mars_types::CrsCode;

use crate::BindingPlan;
use crate::decoder::{self, Registry};

pub(crate) struct VectorFileCompileSession {
    decoders: Arc<Registry>,
    bytes: Bytes,
    binding: SourceBinding,
    plan: BindingPlan,
    native_crs: CrsCode,
}

impl VectorFileCompileSession {
    pub(crate) fn new(
        decoders: Arc<Registry>,
        bytes: Bytes,
        binding: SourceBinding,
        plan: BindingPlan,
        native_crs: CrsCode,
    ) -> Self {
        Self {
            decoders,
            bytes,
            binding,
            plan,
            native_crs,
        }
    }
}

#[async_trait]
impl CompileSession for VectorFileCompileSession {
    async fn stream_geometry_summary<'a>(
        &'a mut self,
    ) -> Result<BoxStream<'a, Result<RowSummary, SourceError>>, SourceError> {
        decoder::stream_compile_summaries(
            self.decoders.clone(),
            self.bytes.clone(),
            self.plan.clone(),
            self.native_crs.clone(),
        )
        .await
    }

    async fn stream_rows<'a>(&'a mut self) -> Result<BoxStream<'a, Result<RowBytes, SourceError>>, SourceError> {
        decoder::stream_compile_rows(
            self.decoders.clone(),
            self.bytes.clone(),
            self.binding.clone(),
            self.plan.clone(),
            self.native_crs.clone(),
        )
        .await
    }

    async fn commit(self: Box<Self>) -> Result<(), SourceError> {
        Ok(())
    }

    async fn rollback(self: Box<Self>) -> Result<(), SourceError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
