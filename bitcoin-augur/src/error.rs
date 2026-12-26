use thiserror::Error;

/// Main error type for the bitcoin-augur library.
#[derive(Error, Debug)]
pub enum AugurError {
    /// Invalid configuration provided.
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),

    /// Invalid input parameter.
    #[error("Invalid parameter: {0}")]
    InvalidParameter(String),
}

/// Type alias for Results in this library.
pub type Result<T> = std::result::Result<T, AugurError>;

impl AugurError {
    /// Creates an InvalidConfig error.
    pub fn invalid_config(msg: impl Into<String>) -> Self {
        Self::InvalidConfig(msg.into())
    }

    /// Creates an InvalidParameter error.
    pub fn invalid_parameter(msg: impl Into<String>) -> Self {
        Self::InvalidParameter(msg.into())
    }
}
