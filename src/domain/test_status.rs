//! Test status tracking with display icons.
//!
//! Each test leaf in the tree has a [`TestStatus`]. Namespaces derive
//! their status by aggregating child statuses via [`TestStatus::aggregate`].

use std::fmt;

/// The execution status of a test or namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TestStatus {
    /// Test has not been run yet.
    NotRun,
    /// Test is currently executing.
    Running,
    /// Test completed successfully.
    Passed,
    /// Test completed with a failure.
    Failed,
}

impl TestStatus {
    /// Icon character used in the TUI tree view.
    pub fn icon(self) -> &'static str {
        match self {
            TestStatus::NotRun => "○",
            TestStatus::Running => "⟳",
            TestStatus::Passed => "✓",
            TestStatus::Failed => "✗",
        }
    }

    /// Aggregate multiple child statuses into a single namespace status.
    ///
    /// Priority (highest wins): `Failed` > `Running` > `NotRun` > `Passed`.
    /// An empty iterator yields `NotRun`.
    pub fn aggregate(statuses: impl IntoIterator<Item = TestStatus>) -> TestStatus {
        let mut result = None;
        for s in statuses {
            result = Some(match result {
                None => s,
                Some(prev) => Self::worst(prev, s),
            });
        }
        result.unwrap_or(TestStatus::NotRun)
    }

    /// Return the "worst" of two statuses.
    fn worst(a: TestStatus, b: TestStatus) -> TestStatus {
        fn priority(s: TestStatus) -> u8 {
            match s {
                TestStatus::Passed => 0,
                TestStatus::NotRun => 1,
                TestStatus::Running => 2,
                TestStatus::Failed => 3,
            }
        }
        if priority(a) >= priority(b) { a } else { b }
    }
}

impl fmt::Display for TestStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.icon())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_correct() {
        assert_eq!(TestStatus::NotRun.icon(), "○");
        assert_eq!(TestStatus::Running.icon(), "⟳");
        assert_eq!(TestStatus::Passed.icon(), "✓");
        assert_eq!(TestStatus::Failed.icon(), "✗");
    }

    #[test]
    fn display_matches_icon() {
        for status in [
            TestStatus::NotRun,
            TestStatus::Running,
            TestStatus::Passed,
            TestStatus::Failed,
        ] {
            assert_eq!(format!("{status}"), status.icon());
        }
    }

    #[test]
    fn aggregate_empty_is_not_run() {
        assert_eq!(
            TestStatus::aggregate(std::iter::empty()),
            TestStatus::NotRun
        );
    }

    #[test]
    fn aggregate_all_passed() {
        let statuses = vec![TestStatus::Passed, TestStatus::Passed, TestStatus::Passed];
        assert_eq!(TestStatus::aggregate(statuses), TestStatus::Passed);
    }

    #[test]
    fn aggregate_failed_wins() {
        let statuses = vec![TestStatus::Passed, TestStatus::Failed, TestStatus::Running];
        assert_eq!(TestStatus::aggregate(statuses), TestStatus::Failed);
    }

    #[test]
    fn aggregate_running_over_not_run() {
        let statuses = vec![TestStatus::NotRun, TestStatus::Running, TestStatus::Passed];
        assert_eq!(TestStatus::aggregate(statuses), TestStatus::Running);
    }

    #[test]
    fn aggregate_not_run_over_passed() {
        let statuses = vec![TestStatus::Passed, TestStatus::NotRun];
        assert_eq!(TestStatus::aggregate(statuses), TestStatus::NotRun);
    }

    #[test]
    fn aggregate_single_element() {
        assert_eq!(
            TestStatus::aggregate(std::iter::once(TestStatus::Failed)),
            TestStatus::Failed
        );
    }
}
