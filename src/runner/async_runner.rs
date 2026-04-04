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
        .arg("normal")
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
                    // Always try to parse structured results (Passed/Failed lines)
                    if let Some(event) = output_parser::parse_line(&line) {
                        let _ = tx_stdout.send(event);
                    }
                    // Only display non-noise lines in the output panel
                    if !is_stdout_noise(&line) {
                        let _ = tx_stdout.send(TestEvent::OutputLine(line));
                    }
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

/// Returns `true` for stdout lines that are MSBuild build noise.
///
/// Filters out MSBuild node-prefixed lines, target output, restore/NuGet output,
/// build lifecycle messages, test runner boilerplate, and xUnit/NUnit lifecycle
/// lines (which are duplicated in VSTest console output for failures).
/// Keeps test results, error messages, stack traces, and build errors/warnings.
fn is_stdout_noise(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }

    // MSBuild node-prefixed lines (e.g. "1>...", "3:6>...") unless they
    // contain actual build errors or warnings we want to surface.
    if has_msbuild_prefix(trimmed) {
        if trimmed.contains(": error ") || trimmed.contains(": warning ") {
            return false;
        }
        return true;
    }

    // xUnit/NUnit framework lines — all lifecycle info is duplicated in the
    // VSTest console logger output, so filter them from the output panel.
    if trimmed.starts_with("[xUnit.net ") || trimmed.starts_with("[NUnit") {
        return true;
    }

    // "No test matches" noise from multi-project solutions (also on stderr,
    // but dotnet test may route it through stdout too).
    if trimmed.starts_with("No test matches the given testcase filter") {
        return true;
    }

    // MSBuild target output without node prefix:
    //   "CoreCompile:", "_GenerateSourceLinkFile: Source Link is empty, ..."
    // These are PascalCase compound words (or _Prefixed) followed by ":"
    if is_msbuild_target_name(trimmed) {
        return true;
    }

    // MSBuild "Skipping target" messages
    if trimmed.starts_with("Skipping target ") {
        return true;
    }

    // Source Link messages
    if trimmed.starts_with("Source Link") {
        return true;
    }

    // Build lifecycle noise
    if trimmed.starts_with("Build started")
        || trimmed == "Build succeeded."
        || trimmed == "Build completed."
    {
        return true;
    }

    // Build output paths: "ProjectName -> /path/to/output.dll"
    if trimmed.contains(" -> ") && (trimmed.ends_with(".dll") || trimmed.ends_with(".exe")) {
        return true;
    }

    // MSBuild summary lines
    if trimmed.ends_with("Warning(s)") || trimmed.ends_with("Error(s)") {
        return true;
    }
    if trimmed.starts_with("Time Elapsed") {
        return true;
    }

    // MSBuild diagnostic codes (e.g. "MSB4181: ...")
    if trimmed.starts_with("MSB") && trimmed.chars().nth(3).is_some_and(|c| c.is_ascii_digit()) {
        return true;
    }

    // Restore and NuGet noise
    if trimmed.starts_with("Restore:")
        || trimmed.starts_with("Assets file has not changed")
        || trimmed.starts_with("Restored ")
        || trimmed.starts_with("NuGet Config files used:")
        || trimmed.starts_with("Feeds used:")
        || trimmed.starts_with("All projects are up-to-date")
        || trimmed.starts_with("Determining projects to restore")
        || trimmed.starts_with("Building solution configuration")
        || trimmed.contains("certificate chain validation")
    {
        return true;
    }

    // Standalone NuGet config paths and feed URLs
    if trimmed.contains(".nuget/NuGet/NuGet.Config")
        || (trimmed.starts_with("https://") && !trimmed.contains(' '))
        || (trimmed.starts_with("http://") && !trimmed.contains(' '))
    {
        return true;
    }

    // Test runner boilerplate header
    if trimmed.starts_with("Microsoft (R) Test Execution Command Line Tool")
        || trimmed.starts_with("Copyright (c) Microsoft Corporation")
        || trimmed == "Starting test execution, please wait..."
        || trimmed.starts_with("A total of")
            && trimmed.ends_with("test files matched the specified pattern.")
    {
        return true;
    }

    // Test run file path (informational, not useful)
    if trimmed.starts_with("Test run for ") && trimmed.contains(".dll") {
        return true;
    }

    false
}

/// Returns `true` if the line starts with an MSBuild target name.
///
/// MSBuild target names are PascalCase compound words (e.g. `CoreCompile:`,
/// `CopyFilesToOutputDirectory:`) or underscore-prefixed (e.g. `_GenerateSourceLinkFile:`).
/// Distinguished from normal words like `Expected:` by requiring at least one
/// non-initial uppercase letter (indicating a compound PascalCase name).
fn is_msbuild_target_name(line: &str) -> bool {
    let Some(colon_pos) = line.find(':') else {
        return false;
    };
    let word = &line[..colon_pos];
    if word.is_empty() || word.contains(' ') {
        return false;
    }
    let first = word.as_bytes()[0];
    if !first.is_ascii_uppercase() && first != b'_' {
        return false;
    }
    if !word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return false;
    }
    // Underscore-prefixed targets (e.g. _GenerateSourceLinkFile)
    if first == b'_' {
        return true;
    }
    // PascalCase compound word: must have an uppercase letter after position 0
    word.as_bytes()[1..].iter().any(|b| b.is_ascii_uppercase())
}

/// Returns `true` if the line starts with an MSBuild node prefix like `1>`, `3:6>`.
fn has_msbuild_prefix(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    // Must start with at least one digit
    if i >= bytes.len() || !bytes[i].is_ascii_digit() {
        return false;
    }
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    // Optional ":digits" segment
    if i < bytes.len() && bytes[i] == b':' {
        i += 1;
        if i >= bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    // Must end with '>'
    i < bytes.len() && bytes[i] == b'>'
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

    // ── stdout noise filter tests ──

    #[test]
    fn msbuild_node_prefix_is_noise() {
        assert!(is_stdout_noise("1>ValidateSolutionConfiguration:"));
        assert!(is_stdout_noise(
            "3:6>Project \"/path/to/proj\" (3:6) is building"
        ));
        assert!(is_stdout_noise(
            "2>GenerateTargetFrameworkMonikerAttribute: Skipping target"
        ));
        assert!(is_stdout_noise(
            "3>CopyFilesToOutputDirectory: Sandbox.Core.Tests -> /path/to/dll"
        ));
        assert!(is_stdout_noise(
            "1>Done Building Project \"/path/to/sln\" (Restore target(s))."
        ));
    }

    #[test]
    fn msbuild_build_error_kept() {
        assert!(!is_stdout_noise(
            "2>/path/to/file.cs(10,5): error CS1002: ; expected"
        ));
        assert!(!is_stdout_noise(
            "2>/path/to/file.cs(10,5): warning CS0168: variable declared but never used"
        ));
    }

    #[test]
    fn build_lifecycle_noise() {
        assert!(is_stdout_noise("Build started 4/4/2026 12:13:03 AM."));
        assert!(is_stdout_noise("Build succeeded."));
    }

    #[test]
    fn build_failed_is_kept() {
        assert!(!is_stdout_noise("Build FAILED."));
    }

    #[test]
    fn msbuild_summary_is_noise() {
        assert!(is_stdout_noise("    0 Warning(s)"));
        assert!(is_stdout_noise("    0 Error(s)"));
        assert!(is_stdout_noise("Time Elapsed 00:00:01.60"));
    }

    #[test]
    fn restore_nuget_noise() {
        assert!(is_stdout_noise("Restore:"));
        assert!(is_stdout_noise(
            "  Assets file has not changed. Skipping assets file writing."
        ));
        assert!(is_stdout_noise(
            "  Restored /path/to/proj.csproj (in 16 ms)."
        ));
        assert!(is_stdout_noise("  NuGet Config files used:"));
        assert!(is_stdout_noise("  Feeds used:"));
        assert!(is_stdout_noise(
            "  All projects are up-to-date for restore."
        ));
        assert!(is_stdout_noise("  Determining projects to restore..."));
        assert!(is_stdout_noise(
            "  Building solution configuration \"Debug|Any CPU\"."
        ));
        assert!(is_stdout_noise(
            "  X.509 certificate chain validation will use the fallback"
        ));
    }

    #[test]
    fn test_runner_boilerplate_is_noise() {
        assert!(is_stdout_noise(
            "Microsoft (R) Test Execution Command Line Tool Version 17.8.0 (arm64)"
        ));
        assert!(is_stdout_noise(
            "Copyright (c) Microsoft Corporation. All rights reserved."
        ));
        assert!(is_stdout_noise("Starting test execution, please wait..."));
        assert!(is_stdout_noise(
            "A total of 1 test files matched the specified pattern."
        ));
        assert!(is_stdout_noise(
            "Test run for /path/to/Tests.dll (.NETCoreApp,Version=v8.0)"
        ));
    }

    #[test]
    fn test_results_are_not_noise() {
        assert!(!is_stdout_noise(
            "  Passed MyProject.Tests.Auth.LoginTest [42 ms]"
        ));
        assert!(!is_stdout_noise(
            "  Failed MyProject.Tests.Auth.LogoutTest [100 ms]"
        ));
    }

    #[test]
    fn error_message_and_stack_trace_not_noise() {
        assert!(!is_stdout_noise("  Error Message:"));
        assert!(!is_stdout_noise("   Assert.Equal() Failure"));
        assert!(!is_stdout_noise("   Expected: 3"));
        assert!(!is_stdout_noise("   Actual:   3.3333333333333335"));
        assert!(!is_stdout_noise("  Stack Trace:"));
        assert!(!is_stdout_noise(
            "   at Namespace.Class.Method() in /path/file.cs:line 38"
        ));
    }

    #[test]
    fn test_summary_lines_not_noise() {
        assert!(!is_stdout_noise("Test Run Successful."));
        assert!(!is_stdout_noise("Test Run Failed."));
        assert!(!is_stdout_noise("Total tests: 4"));
        assert!(!is_stdout_noise("  Passed: 4"));
        assert!(!is_stdout_noise("  Failed: 1"));
        assert!(!is_stdout_noise("Total time: 0.5110 Seconds"));
    }

    #[test]
    fn blank_lines_kept() {
        assert!(!is_stdout_noise(""));
        assert!(!is_stdout_noise("  "));
    }

    #[test]
    fn has_msbuild_prefix_detection() {
        assert!(has_msbuild_prefix("1>Something"));
        assert!(has_msbuild_prefix("12>Something"));
        assert!(has_msbuild_prefix("3:6>Something"));
        assert!(has_msbuild_prefix("12:34>Something"));
        assert!(!has_msbuild_prefix("Something else"));
        assert!(!has_msbuild_prefix(""));
        assert!(!has_msbuild_prefix(">No number"));
        assert!(!has_msbuild_prefix("1:>Missing second number"));
        assert!(!has_msbuild_prefix("0 Warning(s)"));
    }

    // ── MSBuild target name detection ──

    #[test]
    fn msbuild_target_names_are_noise() {
        assert!(is_stdout_noise("CoreGenerateAssemblyInfo:"));
        assert!(is_stdout_noise("CoreCompile:"));
        assert!(is_stdout_noise("CopyFilesToOutputDirectory:"));
        assert!(is_stdout_noise(
            "CopyFilesToOutputDirectory: Sandbox.Core -> /path/to/dll"
        ));
        assert!(is_stdout_noise("GenerateBuildDependencyFile:"));
        assert!(is_stdout_noise("GenerateBuildRuntimeConfigurationFiles:"));
        assert!(is_stdout_noise("GenerateTargetFrameworkMonikerAttribute:"));
        assert!(is_stdout_noise("_GenerateSourceLinkFile:"));
        assert!(is_stdout_noise(
            "_GenerateSourceLinkFile: Source Link is empty, file '...' does not exist."
        ));
        assert!(is_stdout_noise(
            "_CopyOutOfDateSourceItemsToOutputDirectory:"
        ));
        assert!(is_stdout_noise("BuildProject:"));
        assert!(is_stdout_noise(
            "BuildProject: Build started, please wait..."
        ));
        assert!(is_stdout_noise("BuildProject: Build completed."));
    }

    #[test]
    fn target_name_does_not_match_test_output() {
        // These look like target names but are actually test output
        assert!(!is_stdout_noise("  Expected: 3"));
        assert!(!is_stdout_noise("  Actual:   3.333"));
        assert!(!is_stdout_noise("  Error Message:"));
        assert!(!is_stdout_noise("  Stack Trace:"));
        assert!(!is_stdout_noise("  Passed: 4"));
        assert!(!is_stdout_noise("  Failed: 1"));
    }

    #[test]
    fn skipping_target_is_noise() {
        assert!(is_stdout_noise(
            "Skipping target \"GenerateTargetFrameworkMonikerAttribute\" because all output files are up-to-date with respect to the input files."
        ));
        assert!(is_stdout_noise(
            "Skipping target \"CoreCompile\" because all output files are up-to-date with respect to the input files."
        ));
    }

    #[test]
    fn source_link_is_noise() {
        assert!(is_stdout_noise(
            "Source Link is empty, file 'obj/Debug/net8.0/Sandbox.Core.sourcelink.json' does not exist."
        ));
    }

    #[test]
    fn build_completed_is_noise() {
        assert!(is_stdout_noise("Build completed."));
    }

    #[test]
    fn build_output_path_is_noise() {
        assert!(is_stdout_noise(
            "Sandbox.Core -> /Users/user/dev/project/bin/Debug/net8.0/Sandbox.Core.dll"
        ));
        assert!(is_stdout_noise(
            "Sandbox.Core.Tests -> /path/to/Sandbox.Core.Tests.dll"
        ));
    }

    #[test]
    fn msbuild_diagnostic_code_is_noise() {
        assert!(is_stdout_noise(
            "MSB4181: The \"Microsoft.TestPlatform.Build.Tasks.VSTestTask\" task returned false but did not log an error."
        ));
    }

    #[test]
    fn xunit_lines_in_stdout_are_noise() {
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.00] xUnit.net VSTest Adapter v2.4.5+1caef2f33e (64-bit .NET 8.0.15)"
        ));
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.16] Discovering: Sandbox.Core.Tests"
        ));
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.18] Discovered: Sandbox.Core.Tests"
        ));
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.18] Starting: Sandbox.Core.Tests"
        ));
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.22] Finished: Sandbox.Core.Tests"
        ));
        // Even failure lines are filtered (duplicated in VSTest console output)
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.28] Sandbox.Core.Tests.Math.CalculatorDivideTests.Divide [FAIL]"
        ));
        assert!(is_stdout_noise(
            "[xUnit.net 00:00:00.28] Assert.Equal() Failure"
        ));
    }

    #[test]
    fn no_test_matches_in_stdout_is_noise() {
        assert!(is_stdout_noise(
            "No test matches the given testcase filter `FullyQualifiedName=Foo.Bar` in /path/to/Other.dll"
        ));
    }

    #[test]
    fn nuget_paths_and_urls_are_noise() {
        assert!(is_stdout_noise("/Users/user/.nuget/NuGet/NuGet.Config"));
        assert!(is_stdout_noise("https://api.nuget.org/v3/index.json"));
    }

    #[test]
    fn is_msbuild_target_name_detection() {
        assert!(is_msbuild_target_name("CoreCompile:"));
        assert!(is_msbuild_target_name("BuildProject: Build started"));
        assert!(is_msbuild_target_name("_GenerateSourceLinkFile: something"));
        assert!(!is_msbuild_target_name("Expected: 3"));
        assert!(!is_msbuild_target_name("Actual: 5"));
        assert!(!is_msbuild_target_name("Error Message:"));
        assert!(!is_msbuild_target_name("Stack Trace:"));
        assert!(!is_msbuild_target_name("no colon here"));
        assert!(!is_msbuild_target_name("lowercase:"));
        assert!(!is_msbuild_target_name(""));
        assert!(!is_msbuild_target_name("Passed: 4"));
        assert!(!is_msbuild_target_name("Failed: 1"));
        assert!(!is_msbuild_target_name("Total: 5"));
    }
}
