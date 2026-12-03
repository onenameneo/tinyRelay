use thiserror::Error;

/// Errors emitted by platform notification collectors.
#[derive(Debug, Error)]
pub enum CollectorError {
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("unsupported platform or schema: {0}")]
    Unsupported(String),

    #[error("database or bus unavailable: {0}")]
    Unavailable(String),

    #[error("invalid notification payload: {0}")]
    ParseError(String),

    #[error("event sink failed: {0}")]
    SinkFailed(String),

    #[error("collector already running")]
    AlreadyRunning,
}

/// Errors emitted by webhook providers and delivery dispatcher.
#[derive(Debug, Error)]
pub enum DeliveryError {
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    #[error("authentication or signature failure: {0}")]
    AuthFailed(String),

    #[error("rate limited (retry_after_secs={retry_after_secs:?}): {message}")]
    RateLimited {
        retry_after_secs: Option<u64>,
        message: String,
    },

    #[error("transient network or server error: {0}")]
    Transient(String),

    #[error("permanent delivery failure: {0}")]
    Permanent(String),
}

impl DeliveryError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::RateLimited { .. } | Self::Transient(_))
    }

    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after_secs, .. } => *retry_after_secs,
            _ => None,
        }
    }
}

/// Errors emitted by local SQLite storage, encryption, or OS credential store.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Database(String),

    #[error("credential store unavailable: {0}")]
    CredentialStoreUnavailable(String),

    #[error("encryption/decryption failed: {0}")]
    Crypto(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("validation error: {0}")]
    Validation(String),
}
