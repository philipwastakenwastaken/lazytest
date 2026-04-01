//! Core domain types — pure logic with no I/O or TUI dependencies.
//!
//! This module contains the fundamental data structures used throughout
//! lazytest: the test namespace tree, test status tracking, and test
//! event types for streaming results.

pub mod test_event;
pub mod test_node;
pub mod test_status;

pub use test_event::TestEvent;
pub use test_node::TestNode;
pub use test_status::TestStatus;
