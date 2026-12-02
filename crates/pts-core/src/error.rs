use thiserror::Error;

/// Structured error type shared across PTS crates.
#[derive(Debug, Error)]
pub enum PtsError {
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("capture failed: {0}")]
    CaptureFailed(String),

    #[error("locator not found: {0}")]
    LocatorNotFound(String),

    #[error("ambiguous locator: {0}")]
    AmbiguousLocator(String),

    #[error("execution aborted by user: {0}")]
    AbortedByUser(String),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

impl PtsError {
    /// Returns a stable machine-readable snake_case error code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidArgument(_) => "invalid_argument",
            Self::CaptureFailed(_) => "capture_failed",
            Self::LocatorNotFound(_) => "locator_not_found",
            Self::AmbiguousLocator(_) => "ambiguous_locator",
            Self::AbortedByUser(_) => "aborted_by_user",
            Self::Io(_) => "io_error",
            Self::Serialization(_) => "serialization_error",
        }
    }
}
