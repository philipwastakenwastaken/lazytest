//! LazyTest — a terminal UI test explorer for C# projects.
//!
//! This crate provides a ratatui-based TUI for discovering and running
//! .NET tests, organized as an expandable namespace tree with live
//! streaming output.
//!
//! # Architecture
//!
//! The crate is organized into three layers with strict dependency
//! direction: `tui → runner → domain`.
//!
//! - **[`domain`]** — Pure business types (`TestNode`, `TestStatus`, `TestEvent`).
//!   No I/O, no TUI dependencies. Fully unit-testable with plain data.
//! - **[`runner`]** — Test execution behind the [`runner::client::TestClient`] trait.
//!   Handles dotnet interaction, project discovery, and async streaming.
//! - **[`tui`]** — Terminal UI: application state, event loop, widgets, and rendering.
//!
//! # Quick Start
//!
//! ```bash
//! cd /path/to/dotnet-test-project
//! lazytest
//! ```

pub mod domain;
pub mod error;
pub mod runner;
pub mod tui;
