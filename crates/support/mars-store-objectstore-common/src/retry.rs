//! Transient-error classification and capped exponential retry for the
//! `object_store` crate.

use std::future::Future;
use std::time::Duration;

use mars_store::StoreError;

const RETRY_DELAYS: &[Duration] = &[
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::from_millis(800),
];

/// True for errors worth retrying. Conservatively limited to `Generic`
/// (network / 5xx-class) and `JoinError`. Semantic errors (`NotFound`,
/// `Precondition`, `AlreadyExists`, `NotSupported`, `PermissionDenied`,
/// `Unauthenticated`, `UnknownConfigurationKey`, `InvalidPath`,
/// `NotImplemented`, `NotModified`) are terminal and must not be retried.
#[must_use]
pub fn is_transient(e: &object_store::Error) -> bool {
    matches!(
        e,
        object_store::Error::Generic { .. } | object_store::Error::JoinError { .. }
    )
}

/// Map an `object_store::Error` to a [`StoreError`], routing transient
/// failures to the dedicated `Transient` variant so callers can retry.
#[must_use]
pub fn map_backend_error(prefix: &str, e: object_store::Error) -> StoreError {
    if is_transient(&e) {
        StoreError::Transient(format!("{prefix}: {e}"))
    } else {
        StoreError::Backend(format!("{prefix}: {e}"))
    }
}

/// Run `f` with capped exponential backoff. Only [`is_transient`] failures
/// retry; the final attempt's error is propagated as-is. `adapter` labels the
/// tracing warning so logs stay greppable per backend.
pub async fn retry_transient<T, F, Fut>(adapter: &'static str, mut f: F) -> object_store::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = object_store::Result<T>>,
{
    let mut delays = RETRY_DELAYS.iter();
    loop {
        match f().await {
            Ok(v) => return Ok(v),
            Err(e) if is_transient(&e) => match delays.next() {
                Some(d) => {
                    tracing::warn!(
                        adapter,
                        error = %e,
                        delay_ms = d.as_millis() as u64,
                        "object-store transient; retrying"
                    );
                    tokio::time::sleep(*d).await;
                }
                None => return Err(e),
            },
            Err(e) => return Err(e),
        }
    }
}
