//! Events emitted by the async test runner.
//!
//! These events flow from the background test thread through an `mpsc`
//! channel to the TUI event loop.

/// An event produced during a test run, sent over an `mpsc` channel.
#[derive(Debug, Clone, PartialEq)]
pub enum TestEvent {
    /// A raw line of output from the test process (stdout or stderr).
    OutputLine(String),

    /// A parsed individual test result.
    TestResult {
        /// Fully qualified test name (e.g., `MyProject.Tests.Auth.LoginTest`).
        fqn: String,
        /// Whether the test passed.
        passed: bool,
        /// Duration in milliseconds (0 if unknown).
        duration_ms: u64,
    },

    /// A shell command that was executed (e.g. `dotnet test --filter ...`).
    CommandLog(String),

    /// The test run has finished (process exited).
    Finished,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_line_stores_string() {
        let event = TestEvent::OutputLine("hello world".into());
        if let TestEvent::OutputLine(s) = event {
            assert_eq!(s, "hello world");
        } else {
            panic!("expected OutputLine");
        }
    }

    #[test]
    fn test_result_fields() {
        let event = TestEvent::TestResult {
            fqn: "A.B.Test".into(),
            passed: true,
            duration_ms: 42,
        };
        if let TestEvent::TestResult {
            fqn,
            passed,
            duration_ms,
        } = event
        {
            assert_eq!(fqn, "A.B.Test");
            assert!(passed);
            assert_eq!(duration_ms, 42);
        } else {
            panic!("expected TestResult");
        }
    }

    #[test]
    fn finished_variant() {
        let event = TestEvent::Finished;
        assert_eq!(event, TestEvent::Finished);
    }

    #[test]
    fn clone_and_eq() {
        let a = TestEvent::OutputLine("x".into());
        let b = a.clone();
        assert_eq!(a, b);
    }
}
