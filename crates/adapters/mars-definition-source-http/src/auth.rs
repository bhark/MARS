//! Auth + TLS bundles for the http definition-source adapter.
//!
//! Credentials (basic password, bearer token) and key material are kept as
//! plain `String` / `Vec<u8>`; we never serialise these types and never log
//! their contents.

use crate::HttpConfigError;

/// HTTP authentication mode. Mutually exclusive with the others.
#[derive(Debug, Clone)]
pub enum HttpAuth {
    /// Public URL, no credentials.
    None,
    /// HTTP basic. The adapter forwards via reqwest's `basic_auth`.
    Basic {
        /// Username component.
        username: String,
        /// Password / token.
        password: String,
    },
    /// HTTP bearer. Sent as `Authorization: Bearer <token>`.
    Bearer(String),
}

impl HttpAuth {
    pub(crate) fn validate(&self, url: &str) -> Result<(), HttpConfigError> {
        let is_https = url.starts_with("https://");
        match self {
            Self::None => Ok(()),
            Self::Basic { username, password } => {
                if !is_https {
                    return Err(HttpConfigError::SchemeMismatch {
                        what: "basic auth requires https url",
                    });
                }
                if username.is_empty() {
                    return Err(HttpConfigError::EmptyCredentials { what: "username" });
                }
                if password.is_empty() {
                    return Err(HttpConfigError::EmptyCredentials { what: "password" });
                }
                Ok(())
            }
            Self::Bearer(t) => {
                if !is_https {
                    return Err(HttpConfigError::SchemeMismatch {
                        what: "bearer auth requires https url",
                    });
                }
                if t.is_empty() {
                    return Err(HttpConfigError::EmptyCredentials { what: "bearer token" });
                }
                Ok(())
            }
        }
    }
}

/// mTLS / custom-CA bundle. Layered on top of any auth mode. Either field
/// may be absent; `ca_cert` alone enables custom-CA trust without a client
/// certificate.
#[derive(Debug, Clone, Default)]
pub struct TlsBundle {
    /// Client certificate (PEM). Paired with [`Self::client_key`].
    pub client_cert: Option<Vec<u8>>,
    /// Client key (PEM). Paired with [`Self::client_cert`].
    pub client_key: Option<Vec<u8>>,
    /// Custom CA bundle (PEM) for server verification.
    pub ca_cert: Option<Vec<u8>>,
}

impl TlsBundle {
    pub(crate) fn validate(&self) -> Result<(), HttpConfigError> {
        match (self.client_cert.is_some(), self.client_key.is_some()) {
            (true, false) => Err(HttpConfigError::TlsBundle {
                what: "client_cert set but client_key missing",
            }),
            (false, true) => Err(HttpConfigError::TlsBundle {
                what: "client_key set but client_cert missing",
            }),
            _ => Ok(()),
        }?;
        if self.client_cert.is_none() && self.client_key.is_none() && self.ca_cert.is_none() {
            return Err(HttpConfigError::TlsBundle {
                what: "bundle present but every field is empty",
            });
        }
        Ok(())
    }
}
