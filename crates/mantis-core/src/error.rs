use thiserror::Error;

/// Error type shared across domain crates. Crates may define richer local
/// errors but must convert into this at crate boundaries.
#[derive(Debug, Error)]
pub enum MantisError {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("git error: {0}")]
    Git(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("ai provider error ({provider}): {message}")]
    Provider { provider: String, message: String, retryable: bool },
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("cancelled")]
    Cancelled,
    #[error("sandbox error: {0}")]
    Sandbox(String),
    #[error("integration error: {0}")]
    Integration(String),
    #[error("database error: {0}")]
    Database(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl MantisError {
    pub fn is_retryable(&self) -> bool {
        match self {
            MantisError::Provider { retryable, .. } => *retryable,
            MantisError::Timeout(_) => true,
            _ => false,
        }
    }
}

pub type Result<T, E = MantisError> = std::result::Result<T, E>;
