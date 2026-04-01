//! Unified error types for the lazytest crate.

use thiserror::Error;

/// The main error type for lazytest operations.
#[derive(Debug, Error)]
pub enum LazyTestError {
    /// An I/O error occurred (file access, process spawning, etc.).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A dotnet command failed with a non-zero exit code.
    #[error("dotnet command failed: {message}")]
    DotnetFailed {
        /// Human-readable description of what went wrong.
        message: String,
    },

    /// No test project was found in the directory hierarchy.
    #[error("no test project found: {0}")]
    NoProjectFound(String),

    /// Failed to parse expected output.
    #[error("parse error: {0}")]
    Parse(String),
}

/// A convenience `Result` alias using [`LazyTestError`].
pub type Result<T> = std::result::Result<T, LazyTestError>;
