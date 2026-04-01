//! The [`TestClient`] trait — an abstraction over test backends.
//!
//! Implement this trait to add support for a new test framework
//! (e.g., `cargo test`, `pytest`, `go test`).

use crate::error::Result;

/// A backend that can discover and run tests for a particular ecosystem.
pub trait TestClient {
    /// Discover all fully-qualified test names in the project.
    fn discover_tests(&self) -> Result<Vec<String>>;

    /// Run tests, optionally filtered by a dotted namespace prefix.
    ///
    /// When `filter` is `None`, all tests are run.
    fn run_tests(&self, filter: Option<&str>) -> Result<String>;
}
