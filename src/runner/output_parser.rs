//! Parsing of `dotnet test` console output into structured [`TestEvent`]s.
//!
//! The parser recognizes common patterns from `dotnet test` stdout/stderr
//! and converts them to [`TestEvent::TestResult`] events.

use crate::domain::TestEvent;

/// Attempt to parse a single line of dotnet test output into a [`TestEvent`].
///
/// Returns `Some(TestEvent::TestResult { .. })` if the line matches a
/// known pass/fail pattern, or `None` otherwise.
///
/// # Recognized patterns
///
/// - `  Passed TestName [< 1 ms]`
/// - `  Passed TestName [42 ms]`
/// - `  Failed TestName [42 ms]`
/// - `  Skipped TestName`
pub fn parse_line(line: &str) -> Option<TestEvent> {
    let trimmed = line.trim();

    if let Some(rest) = trimmed.strip_prefix("Passed ") {
        let (fqn, duration_ms) = split_fqn_duration(rest);
        return Some(TestEvent::TestResult {
            fqn,
            passed: true,
            duration_ms,
        });
    }

    if let Some(rest) = trimmed.strip_prefix("Failed ") {
        let (fqn, duration_ms) = split_fqn_duration(rest);
        return Some(TestEvent::TestResult {
            fqn,
            passed: false,
            duration_ms,
        });
    }

    None
}

/// Split `"TestName [42 ms]"` into `("TestName", 42)`.
fn split_fqn_duration(s: &str) -> (String, u64) {
    // Look for a trailing `[...]`
    if let Some(bracket_start) = s.rfind('[') {
        let fqn = s[..bracket_start].trim().to_string();
        let duration_str = &s[bracket_start + 1..];
        let duration_ms = parse_duration(duration_str);
        (fqn, duration_ms)
    } else {
        (s.trim().to_string(), 0)
    }
}

/// Parse a duration string like `"42 ms]"` or `"< 1 ms]"` into milliseconds.
fn parse_duration(s: &str) -> u64 {
    let s = s.trim_end_matches(']').trim();

    // Handle "< 1 ms"
    if s.starts_with('<') {
        return 0;
    }

    // Handle "1.234 s" (seconds)
    if s.ends_with(" s") {
        let num_str = s.trim_end_matches(" s").trim();
        if let Ok(secs) = num_str.parse::<f64>() {
            return (secs * 1000.0) as u64;
        }
        return 0;
    }

    // Handle "42 ms"
    let num_str = s.trim_end_matches(" ms").trim();
    num_str.parse::<u64>().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_passed_with_duration() {
        let event = parse_line("  Passed MyProject.Tests.Auth.LoginTest [42 ms]");
        assert_eq!(
            event,
            Some(TestEvent::TestResult {
                fqn: "MyProject.Tests.Auth.LoginTest".into(),
                passed: true,
                duration_ms: 42,
            })
        );
    }

    #[test]
    fn parse_failed_with_duration() {
        let event = parse_line("  Failed MyProject.Tests.Auth.LogoutTest [100 ms]");
        assert_eq!(
            event,
            Some(TestEvent::TestResult {
                fqn: "MyProject.Tests.Auth.LogoutTest".into(),
                passed: false,
                duration_ms: 100,
            })
        );
    }

    #[test]
    fn parse_passed_sub_millisecond() {
        let event = parse_line("  Passed QuickTest [< 1 ms]");
        assert_eq!(
            event,
            Some(TestEvent::TestResult {
                fqn: "QuickTest".into(),
                passed: true,
                duration_ms: 0,
            })
        );
    }

    #[test]
    fn parse_passed_seconds() {
        let event = parse_line("  Passed SlowTest [1.234 s]");
        assert_eq!(
            event,
            Some(TestEvent::TestResult {
                fqn: "SlowTest".into(),
                passed: true,
                duration_ms: 1234,
            })
        );
    }

    #[test]
    fn parse_unrecognized_line() {
        assert_eq!(parse_line("Starting test execution..."), None);
        assert_eq!(parse_line("Total tests: 10"), None);
        assert_eq!(parse_line(""), None);
    }

    #[test]
    fn parse_passed_no_duration() {
        let event = parse_line("  Passed MyTest");
        assert_eq!(
            event,
            Some(TestEvent::TestResult {
                fqn: "MyTest".into(),
                passed: true,
                duration_ms: 0,
            })
        );
    }

    #[test]
    fn split_fqn_duration_with_bracket() {
        let (fqn, ms) = split_fqn_duration("A.B.C [55 ms]");
        assert_eq!(fqn, "A.B.C");
        assert_eq!(ms, 55);
    }

    #[test]
    fn split_fqn_duration_without_bracket() {
        let (fqn, ms) = split_fqn_duration("A.B.C");
        assert_eq!(fqn, "A.B.C");
        assert_eq!(ms, 0);
    }
}
