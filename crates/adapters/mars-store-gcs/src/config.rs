//! Connection configuration for the GCS adapter.

use mars_store::StoreError;
use object_store::gcp::GoogleCloudStorageBuilder;

/// GCS connection settings. Credentials follow the standard GCP chain when
/// not supplied: `GOOGLE_APPLICATION_CREDENTIALS` env -> ADC metadata
/// server. Explicit service-account paths take precedence.
#[derive(Debug, Clone, Default)]
pub struct GcsConfig {
    /// Bucket name.
    pub bucket: String,
    /// Key prefix prepended to every object key. May be empty.
    pub prefix: String,
    /// Optional override of the GCS endpoint base URL (testing / fake-gcs-server).
    pub endpoint: Option<String>,
    /// Path to a service-account JSON key file. Mutually exclusive with
    /// `service_account_key`. If both are set, the explicit key wins.
    pub service_account_path: Option<String>,
    /// Inline service-account JSON key. Mutually exclusive with
    /// `service_account_path`.
    pub service_account_key: Option<String>,
    /// Allow plaintext (`http://`) endpoint — required for local fake-gcs in
    /// tests. Off by default.
    pub allow_http: bool,
}

impl GcsConfig {
    /// Validate required fields without touching the network.
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.bucket.is_empty() {
            return Err(StoreError::Backend("gcs: bucket is required".into()));
        }
        Ok(())
    }

    /// Build a [`GoogleCloudStorageBuilder`] from this config. The builder is
    /// returned unbuilt so callers may layer retry / proxy settings.
    pub fn builder(&self) -> GoogleCloudStorageBuilder {
        let mut b = GoogleCloudStorageBuilder::new().with_bucket_name(&self.bucket);
        if let Some(ep) = &self.endpoint {
            b = b.with_url(ep);
            if self.allow_http {
                // object_store gates http endpoints behind the same client option
                // as s3; passing allow_http via ClientOptions lets fake-gcs-server
                // work without TLS.
                b = b.with_client_options(object_store::ClientOptions::new().with_allow_http(true));
            }
        }
        if let Some(key) = &self.service_account_key {
            b = b.with_service_account_key(key);
        } else if let Some(path) = &self.service_account_path {
            b = b.with_service_account_path(path);
        }
        b
    }
}
