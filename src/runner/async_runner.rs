//! Background test runner that streams [`TestEvent`]s over an `mpsc` channel.
//!
//! Spawns `dotnet test` in a background thread and sends parsed events
//! to the TUI event loop via a channel.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use crate::domain::TestEvent;
use crate::runner::launcher::DotnetLauncher;
use crate::runner::output_parser;

/// A handle to a running test process and its event stream.
pub struct TestRunHandle {
    /// The background thread running the test process, if any.
    ///
    /// Tests can construct a handle with only a receiver and no thread.
    pub join_handle: Option<JoinHandle<()>>,
    /// Receiver for [`TestEvent`]s from the running tests.
    pub receiver: mpsc::Receiver<TestEvent>,
}

impl TestRunHandle {
    /// Create a handle for a run driven entirely by an injected receiver.
    pub fn new(receiver: mpsc::Receiver<TestEvent>) -> Self {
        Self {
            join_handle: None,
            receiver,
        }
    }

    /// Create a handle for a background thread and its event receiver.
    pub fn with_thread(receiver: mpsc::Receiver<TestEvent>, join_handle: JoinHandle<()>) -> Self {
        Self {
            join_handle: Some(join_handle),
            receiver,
        }
    }
}

/// Start a `dotnet test` run in a background thread.
///
/// Returns a [`TestRunHandle`] with a channel receiver for events and a
/// join handle for the spawned thread.
///
/// # Arguments
///
/// * `project_dir` — path to the directory containing the test project.
/// * `filter` — optional `--filter` argument for `dotnet test`.
pub fn run_tests_async(
    project_dir: std::path::PathBuf,
    filter: Option<String>,
    launcher: DotnetLauncher,
) -> std::io::Result<TestRunHandle> {
    let (tx, rx) = mpsc::channel();

    let handle = thread::spawn(move || {
        let result = run_and_stream(&project_dir, filter.as_deref(), launcher, &tx);
        if let Err(e) = result {
            let _ = tx.send(TestEvent::OutputLine(format!("Error: {e}")));
        }
        let _ = tx.send(TestEvent::Finished);
    });

    Ok(TestRunHandle::with_thread(rx, handle))
}

/// Internal: spawn dotnet test and stream output over the channel.
fn run_and_stream(
    project_dir: &std::path::Path,
    filter: Option<&str>,
    launcher: DotnetLauncher,
    tx: &mpsc::Sender<TestEvent>,
) -> std::io::Result<()> {
    let mut cmd = launcher.command();
    cmd.arg("test")
        .arg("-v")
        .arg("quiet")
        .current_dir(project_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(f) = filter {
        cmd.arg("--filter").arg(f);
    }

    // Log the command being run
    let cmd_display = format_command(&cmd);
    let _ = tx.send(TestEvent::CommandLog(cmd_display));

    let mut child = cmd.spawn()?;

    // Read stdout in a separate thread
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let tx_stdout = tx.clone();
    let stdout_thread = stdout.map(|s| {
        thread::spawn(move || {
            let reader = BufReader::new(s);
            for line in reader.lines() {
                if let Ok(line) = line {
                    // Try to parse structured result
                    if let Some(event) = output_parser::parse_line(&line) {
                        let _ = tx_stdout.send(event);
                    }
                    let _ = tx_stdout.send(TestEvent::OutputLine(line));
                }
            }
        })
    });

    let tx_stderr = tx.clone();
    let stderr_thread = stderr.map(|s| {
        thread::spawn(move || {
            let reader = BufReader::new(s);
            for line in reader.lines() {
                if let Ok(line) = line {
                    if is_stderr_noise(&line) {
                        continue;
                    }
                    let _ = tx_stderr.send(TestEvent::OutputLine(line));
                }
            }
        })
    });

    // Wait for both reader threads
    if let Some(h) = stdout_thread {
        let _ = h.join();
    }
    if let Some(h) = stderr_thread {
        let _ = h.join();
    }

    child.wait()?;
    Ok(())
}

/// Returns `true` for stderr lines that are noise from multi-project solutions.
///
/// Filters out "No test matches the given testcase filter" messages and
/// xUnit informational lifecycle lines (Discovering, Discovered, Starting,
/// Finished) that come from assemblies with no matching tests.
fn is_stderr_noise(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.starts_with("No test matches the given testcase filter") {
        return true;
    }
    // xUnit lifecycle lines look like: [xUnit.net 00:00:00.16] Discovering: ...
    if let Some(rest) = trimmed.strip_prefix("[xUnit.net ") {
        if let Some(after_ts) = rest.find(']') {
            let msg = rest[after_ts + 1..].trim();
            if msg.starts_with("Discovering:")
                || msg.starts_with("Discovered:")
                || msg.starts_with("Starting:")
                || msg.starts_with("Finished:")
            {
                return true;
            }
        }
    }
    false
}

/// Format a `Command` as a human-readable shell string for the command log.
/// Uses just the binary name (e.g. `dotnet`) instead of the full path.
fn format_command(cmd: &Command) -> String {
    let program_os = cmd.get_program();
    let program = Path::new(program_os)
        .file_name()
        .unwrap_or(program_os)
        .to_string_lossy();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| {
            let s = a.to_string_lossy();
            if s.contains(' ') {
                format!("\"{s}\"")
            } else {
                s.into_owned()
            }
        })
        .collect();

    if args.is_empty() {
        format!("$ {program}")
    } else {
        format!("$ {program} {}", args.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_test_matches_is_noise() {
        assert!(is_stderr_noise(
            "No test matches the given testcase filter `FullyQualifiedName=Foo.Bar` in /path/to/Other.dll"
        ));
    }

    #[test]
    fn xunit_discovering_is_noise() {
        assert!(is_stderr_noise(
            "[xUnit.net 00:00:00.16] Discovering: Sandbox.Core.Tests"
        ));
    }

    #[test]
    fn xunit_discovered_is_noise() {
        assert!(is_stderr_noise(
            "[xUnit.net 00:00:00.18] Discovered: Sandbox.Core.Tests"
        ));
    }

    #[test]
    fn xunit_starting_is_noise() {
        assert!(is_stderr_noise(
            "[xUnit.net 00:00:00.18] Starting: Sandbox.Core.Tests"
        ));
    }

    #[test]
    fn xunit_finished_is_noise() {
        assert!(is_stderr_noise(
            "[xUnit.net 00:00:00.20] Finished: Sandbox.Core.Tests"
        ));
    }

    #[test]
    fn xunit_fail_is_not_noise() {
        assert!(!is_stderr_noise(
            "[xUnit.net 00:00:00.28] Sandbox.Core.Tests.Math.CalculatorDivideTests.Divide [FAIL]"
        ));
    }

    #[test]
    fn xunit_assertion_is_not_noise() {
        assert!(!is_stderr_noise(
            "[xUnit.net 00:00:00.28] Assert.Equal() Failure"
        ));
    }

    #[test]
    fn regular_output_is_not_noise() {
        assert!(!is_stderr_noise("Test run started"));
        assert!(!is_stderr_noise("Passed MyTest [1 ms]"));
        assert!(!is_stderr_noise(""));
    }
}
