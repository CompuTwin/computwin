//! Error types for native model evaluation.

use thiserror::Error;

/// Result type alias using DslError.
pub type Result<T> = std::result::Result<T, DslError>;

/// Errors that can occur during native model evaluation.
#[derive(Error, Debug)]
pub enum DslError {
    #[error("Parse error: {0}")]
    Parse(String),

    #[error("Evaluation error: {0}")]
    Eval(String),

    #[error("Type error: expected {expected}, got {got}")]
    Type { expected: String, got: String },

    #[error("Missing required field: {0}")]
    MissingField(String),

    #[error("Invalid topology: {0}")]
    InvalidTopology(String),

    #[error("Duplicate identifier: {0}")]
    DuplicateId(String),

    #[error("Unknown reference: {0}")]
    UnknownRef(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
