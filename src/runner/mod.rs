//! Test execution layer — handles dotnet interaction without TUI concerns.
//!
//! This module provides the [`TestClient`](client::TestClient) trait for
//! test backends, a concrete [`DotnetClient`](dotnet::DotnetClient)
//! implementation, project auto-discovery, and async test streaming.

pub mod async_runner;
pub mod client;
pub mod discovery;
pub mod dotnet;
pub mod launcher;
pub mod output_parser;

pub use async_runner::TestRunHandle;
pub use client::TestClient;
pub use discovery::discover_project;
pub use dotnet::DotnetClient;
pub use launcher::DotnetLauncher;
