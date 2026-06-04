//! Artifact object-store + manifest-publisher wiring.
//!
//! One backend per `artifacts.store.kind`: `fs`, `s3`, `gcs`, `azure`.

use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use mars_config::{Config, TileExport, TileExportSink};
use mars_store::{ManifestStore, ObjectStore, TileAxis, TileSink, TileSinkMetadata};
use mars_store_azure::{AzureConfig, AzurePublisher, AzureStore};
use mars_store_fs::{FsPublisher, FsStore};
use mars_store_gcs::{GcsConfig, GcsPublisher, GcsStore};
use mars_store_mbtiles::{MbtilesSink, MbtilesSinkOptions};
use mars_store_pmtiles::{PmtilesSink, PmtilesSinkOptions};
use mars_store_s3::{S3Config, S3Publisher, S3Store};

/// Build the artifact object store and the manifest publisher from the
/// `artifacts.store` block. Supports `fs`, `s3`, `gcs`, and `azure`.
///
/// Both halves come back together because they normally share a backend
/// configuration; constructing them independently would re-validate the
/// same fields and risk drift.
pub fn build_store_and_publisher(
    cfg: &Config,
    metrics: &mars_observability::Metrics,
) -> Result<(Arc<dyn ObjectStore>, Arc<dyn ManifestStore>)> {
    match cfg.artifacts.store.kind.as_str() {
        "fs" => {
            let p = cfg
                .artifacts
                .store
                .path
                .as_deref()
                .ok_or_else(|| anyhow!("artifacts.store.path required for type=fs"))?;
            let store: Arc<dyn ObjectStore> = Arc::new(FsStore::new(p).context("open fs store")?);
            let publisher: Arc<dyn ManifestStore> = Arc::new(FsPublisher::new(p).context("open fs manifest store")?);
            // FsStore is local; no origin request histogram for it.
            let _ = metrics;
            Ok((store, publisher))
        }
        "s3" => {
            let bucket = cfg
                .artifacts
                .store
                .bucket
                .clone()
                .ok_or_else(|| anyhow!("artifacts.store.bucket required for type=s3"))?;
            let region = std::env::var("AWS_REGION")
                .or_else(|_| std::env::var("AWS_DEFAULT_REGION"))
                .map_err(|_| anyhow!("AWS_REGION env required for type=s3"))?;
            let endpoint_is_plaintext = cfg
                .artifacts
                .store
                .endpoint
                .as_deref()
                .is_some_and(|e| e.starts_with("http://"));
            if endpoint_is_plaintext && !cfg.artifacts.store.allow_http {
                return Err(anyhow!(
                    "artifacts.store.endpoint uses http://; set artifacts.store.allow_http=true to permit plaintext"
                ));
            }
            // explicit env-cred passthrough: object_store's default chain still
            // probes imds (169.254.169.254) and ignores AWS_EC2_METADATA_DISABLED,
            // which stalls hot starts for ~14s/request in environments without
            // ec2 metadata. binding both env vars onto the builder short-circuits
            // the chain entirely; absence preserves the chain for IRSA / instance
            // profile / shared-creds workflows.
            let (access_key_id, secret_access_key) = match (
                std::env::var("AWS_ACCESS_KEY_ID").ok(),
                std::env::var("AWS_SECRET_ACCESS_KEY").ok(),
            ) {
                (Some(a), Some(s)) if !a.is_empty() && !s.is_empty() => (Some(a), Some(s)),
                _ => (None, None),
            };
            let s3 = S3Config {
                endpoint: cfg.artifacts.store.endpoint.clone(),
                region,
                bucket,
                prefix: cfg.artifacts.store.prefix.clone().unwrap_or_default(),
                access_key_id,
                secret_access_key,
                allow_http: endpoint_is_plaintext,
                allow_non_atomic_publish: cfg.artifacts.store.allow_non_atomic_publish,
                conditional_put: cfg.artifacts.store.conditional_put.clone(),
            };
            let store_inner = S3Store::from_config(&s3).context("open s3 store")?;
            let publisher: Arc<dyn ManifestStore> = Arc::new(
                S3Publisher::from_store(&store_inner).with_allow_non_atomic_publish(s3.allow_non_atomic_publish),
            );
            let store: Arc<dyn ObjectStore> = Arc::new(store_inner.with_metrics(metrics.clone()));
            Ok((store, publisher))
        }
        "gcs" => {
            let bucket = cfg
                .artifacts
                .store
                .bucket
                .clone()
                .ok_or_else(|| anyhow!("artifacts.store.bucket required for type=gcs"))?;
            let endpoint_is_plaintext = cfg
                .artifacts
                .store
                .endpoint
                .as_deref()
                .is_some_and(|e| e.starts_with("http://"));
            if endpoint_is_plaintext && !cfg.artifacts.store.allow_http {
                return Err(anyhow!(
                    "artifacts.store.endpoint uses http://; set artifacts.store.allow_http=true to permit plaintext"
                ));
            }
            // gcs credentials follow the standard chain (GOOGLE_APPLICATION_CREDENTIALS,
            // ADC, metadata) when no explicit path is supplied.
            let gcs = GcsConfig {
                bucket,
                prefix: cfg.artifacts.store.prefix.clone().unwrap_or_default(),
                endpoint: cfg.artifacts.store.endpoint.clone(),
                service_account_path: cfg.artifacts.store.service_account_path.clone(),
                service_account_key: None,
                allow_http: endpoint_is_plaintext,
            };
            let store_inner = GcsStore::from_config(&gcs).context("open gcs store")?;
            let publisher: Arc<dyn ManifestStore> = Arc::new(GcsPublisher::from_store(&store_inner));
            let store: Arc<dyn ObjectStore> = Arc::new(store_inner.with_metrics(metrics.clone()));
            Ok((store, publisher))
        }
        "azure" => {
            let container = cfg
                .artifacts
                .store
                .container
                .clone()
                .ok_or_else(|| anyhow!("artifacts.store.container required for type=azure"))?;
            let use_emulator = cfg.artifacts.store.use_emulator;
            if !use_emulator && cfg.artifacts.store.account.as_deref().is_none_or(str::is_empty) {
                return Err(anyhow!(
                    "artifacts.store.account required for type=azure unless use_emulator=true"
                ));
            }
            let endpoint_is_plaintext = cfg
                .artifacts
                .store
                .endpoint
                .as_deref()
                .is_some_and(|e| e.starts_with("http://"));
            if endpoint_is_plaintext && !cfg.artifacts.store.allow_http {
                return Err(anyhow!(
                    "artifacts.store.endpoint uses http://; set artifacts.store.allow_http=true to permit plaintext"
                ));
            }
            // azure credentials follow the standard chain (env, managed identity,
            // workload identity, az-cli cache) when no explicit access key is set.
            let access_key = std::env::var("AZURE_STORAGE_ACCESS_KEY").ok().filter(|s| !s.is_empty());
            let azure = AzureConfig {
                account: cfg.artifacts.store.account.clone(),
                container,
                prefix: cfg.artifacts.store.prefix.clone().unwrap_or_default(),
                access_key,
                use_emulator,
                endpoint: cfg.artifacts.store.endpoint.clone(),
            };
            let store_inner = AzureStore::from_config(&azure).context("open azure store")?;
            let publisher: Arc<dyn ManifestStore> = Arc::new(AzurePublisher::from_store(&store_inner));
            let store: Arc<dyn ObjectStore> = Arc::new(store_inner.with_metrics(metrics.clone()));
            Ok((store, publisher))
        }
        other => Err(anyhow!(
            "artifacts.store.type='{other}' unsupported; use 'fs', 's3', 'gcs', or 'azure'"
        )),
    }
}

/// Construct the concrete [`TileSink`] for a `tile_export` job, selected by
/// `export.sink`. The composition root is the only place that may name the
/// concrete `MbtilesSink` / `PmtilesSink` adapters; callers drive the result
/// purely through the port (`put_tile` then `finish`).
///
/// `metadata` carries the pyramid-level facts the sink embeds (name, format,
/// zoom range, bounds). The renderer emits XYZ-oriented tiles, so the sink is
/// told `TileAxis::Xyz` and flips internally when its on-disk layout differs.
pub fn build_tile_sink(export: &TileExport, metadata: TileSinkMetadata) -> Result<Box<dyn TileSink>> {
    let path = &export.output;
    match export.sink {
        TileExportSink::Mbtiles => {
            let sink = MbtilesSink::create(
                path,
                MbtilesSinkOptions {
                    metadata,
                    axis: TileAxis::Xyz,
                },
            )
            .with_context(|| format!("open mbtiles sink {path}"))?;
            Ok(Box::new(sink))
        }
        TileExportSink::Pmtiles => {
            let sink = PmtilesSink::create(
                path,
                PmtilesSinkOptions {
                    metadata,
                    axis: TileAxis::Xyz,
                },
            )
            .with_context(|| format!("open pmtiles sink {path}"))?;
            Ok(Box::new(sink))
        }
    }
}
