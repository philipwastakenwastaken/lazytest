//! Concrete [`TestClient`] implementation for .NET (`dotnet test` / `dotnet vstest`).

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::{fs, io};

use tempfile::NamedTempFile;

use crate::error::{LazyTestError, Result};
use crate::runner::client::TestClient;
use crate::runner::launcher::{DotnetLauncher, RequiredRuntime, resolve_dotnet_launcher};

/// Observable phases while discovering tests from a .NET project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryStage {
    /// Running `dotnet restore`.
    Restoring,
    /// Running `dotnet build -c Debug`.
    Building,
    /// Running `dotnet vstest /ListFullyQualifiedTests` for a specific DLL.
    ListingTests { dll_path: PathBuf },
    /// A newly discovered batch of fully-qualified tests ready for incremental UI updates.
    DiscoveredTests {
        /// The discovered fully-qualified test names.
        test_names: Vec<String>,
    },
    /// A shell command that was executed.
    CommandExecuted {
        /// The formatted command string (e.g. `$ dotnet restore`).
        command: String,
    },
    /// A streamed output line from one of the discovery commands.
    OutputLine {
        /// The step that produced the line, e.g. `build`.
        step: &'static str,
        /// Whether the line came from stdout or stderr.
        stream: OutputStream,
        /// The raw output line.
        line: String,
    },
    /// Discovery completed successfully.
    Finished { test_count: usize },
    /// Discovery failed at a specific step.
    Failed {
        /// The failing step name, e.g. `restore`, `build`, or `vstest`.
        step: &'static str,
        /// Human-readable failure details.
        message: String,
    },
}

/// Which output stream a discovery line came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Reports progress while discovering tests.
pub trait DiscoveryReporter {
    /// Report a test-discovery milestone.
    fn report(&self, stage: DiscoveryStage);
}

/// Ignores test-discovery milestones.
pub struct SilentDiscoveryReporter;

impl DiscoveryReporter for SilentDiscoveryReporter {
    fn report(&self, _stage: DiscoveryStage) {}
}

trait DotnetCommandRunner: Send + Sync {
    fn run(
        &self,
        launcher: &DotnetLauncher,
        run_dir: &Path,
        args: &[OsString],
        on_stdout: &mut dyn FnMut(String),
        on_stderr: &mut dyn FnMut(String),
    ) -> io::Result<Output>;
}

struct ProcessDotnetCommandRunner;

const POST_EXIT_DRAIN_TIMEOUT: Duration = Duration::from_millis(50);

impl DotnetCommandRunner for ProcessDotnetCommandRunner {
    fn run(
        &self,
        launcher: &DotnetLauncher,
        run_dir: &Path,
        args: &[OsString],
        on_stdout: &mut dyn FnMut(String),
        on_stderr: &mut dyn FnMut(String),
    ) -> io::Result<Output> {
        let mut cmd = launcher.command();
        cmd.current_dir(run_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for arg in args {
            cmd.arg(arg);
        }

        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (tx, rx) = mpsc::channel();

        stdout.map(|stdout| {
            let tx = tx.clone();
            thread::spawn(move || read_stream_lines(stdout, OutputStream::Stdout, tx))
        });
        stderr.map(|stderr| {
            let tx = tx.clone();
            thread::spawn(move || read_stream_lines(stderr, OutputStream::Stderr, tx))
        });
        let wait_tx = tx.clone();
        thread::spawn(move || {
            let _ = wait_tx.send(CommandEvent::Exited(child.wait()));
        });
        drop(tx);

        collect_command_output(rx, POST_EXIT_DRAIN_TIMEOUT, on_stdout, on_stderr)
    }
}

/// A test client that shells out to `dotnet` for build, restore, and test execution.
pub struct DotnetClient {
    /// Directory to run `dotnet restore`, `dotnet build`, and `dotnet test` from.
    run_dir: PathBuf,
    /// DLL paths for test discovery via `dotnet vstest` (one per test project).
    dll_paths: Vec<PathBuf>,
    /// Required runtimes inferred from the project target frameworks.
    required_runtimes: Vec<RequiredRuntime>,
    /// The selected dotnet launcher for this client, if resolution succeeded.
    launcher: Option<DotnetLauncher>,
    /// Human-readable resolution diagnostics for launcher selection.
    launcher_diagnostics: Vec<String>,
    /// Command runner used for external `dotnet` invocations.
    command_runner: Box<dyn DotnetCommandRunner>,
}

fn parse_xml_tag(content: &str, tag_name: &str) -> Option<String> {
    let start_tag = format!("<{tag_name}>");
    let end_tag = format!("</{tag_name}>");
    let start = content.find(&start_tag)? + start_tag.len();
    let end = content[start..].find(&end_tag)? + start;
    Some(content[start..end].trim().to_string())
}

/// Parse `<TargetFramework>` or `<TargetFrameworks>` from a `.csproj` file.
fn parse_target_frameworks(csproj_path: &Path) -> Vec<String> {
    let Ok(content) = fs::read_to_string(csproj_path) else {
        return Vec::new();
    };
    if let Some(target_frameworks) = parse_xml_tag(&content, "TargetFrameworks") {
        return target_frameworks
            .split(';')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(String::from)
            .collect();
    }

    parse_xml_tag(&content, "TargetFramework")
        .into_iter()
        .collect()
}

/// Parse the first target framework from a `.csproj` file.
fn parse_target_framework(csproj_path: &Path) -> Option<String> {
    parse_target_frameworks(csproj_path).into_iter().next()
}

fn required_runtimes_for_projects(csproj_paths: &[PathBuf]) -> Vec<RequiredRuntime> {
    let mut required_runtimes = Vec::new();
    for csproj_path in csproj_paths {
        for target_framework in parse_target_frameworks(csproj_path) {
            if let Some(required_runtime) =
                RequiredRuntime::from_target_framework(&target_framework)
            {
                if !required_runtimes.contains(&required_runtime) {
                    required_runtimes.push(required_runtime);
                }
            }
        }
    }
    required_runtimes
}

/// Find a DLL by scanning `bin/Debug/*/name.dll` directories.
fn find_dll_by_glob(project_dir: &Path, project_name: &str) -> Option<PathBuf> {
    let debug_dir = project_dir.join("bin").join("Debug");
    let entries = fs::read_dir(&debug_dir).ok()?;
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            let candidate = entry.path().join(format!("{project_name}.dll"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Compute the expected DLL path for a `.csproj` file.
///
/// Tries to detect the target framework from the `.csproj` XML, then falls back
/// to globbing `bin/Debug/*/Name.dll`, and finally defaults to `net8.0`.
fn dll_path_for_csproj(csproj_path: &Path) -> PathBuf {
    let project_dir = csproj_path
        .parent()
        .expect("a .csproj should have a parent directory");
    let project_name = csproj_path
        .file_stem()
        .expect("csproj should have a file name")
        .to_string_lossy();

    if let Some(tfm) = parse_target_framework(csproj_path) {
        return project_dir
            .join("bin/Debug")
            .join(&tfm)
            .join(format!("{project_name}.dll"));
    }

    if let Some(dll) = find_dll_by_glob(project_dir, &project_name) {
        return dll;
    }

    // Best-effort fallback
    project_dir
        .join("bin/Debug/net8.0")
        .join(format!("{project_name}.dll"))
}

impl DotnetClient {
    /// Create a client for a single `.csproj` test project.
    pub fn from_project(csproj_path: &Path) -> Self {
        let run_dir = csproj_path
            .parent()
            .expect("a .csproj should have a parent directory")
            .to_path_buf();
        let dll_path = dll_path_for_csproj(csproj_path);
        let required_runtimes = required_runtimes_for_projects(&[csproj_path.to_path_buf()]);
        Self::new(run_dir, vec![dll_path], required_runtimes)
    }

    /// Create a client for a solution with one or more test projects.
    ///
    /// Restore and build are run from the solution directory so that all
    /// projects are built together. Discovery is done per-DLL.
    pub fn from_solution(sln_path: &Path, test_csproj_paths: &[PathBuf]) -> Self {
        let run_dir = sln_path
            .parent()
            .expect("a .sln should have a parent directory")
            .to_path_buf();
        let dll_paths = test_csproj_paths
            .iter()
            .map(|p| dll_path_for_csproj(p))
            .collect();
        let required_runtimes = required_runtimes_for_projects(test_csproj_paths);
        Self::new(run_dir, dll_paths, required_runtimes)
    }

    fn new(
        run_dir: PathBuf,
        dll_paths: Vec<PathBuf>,
        required_runtimes: Vec<RequiredRuntime>,
    ) -> Self {
        let resolution = resolve_dotnet_launcher(&required_runtimes);
        Self {
            run_dir,
            dll_paths,
            required_runtimes,
            launcher: resolution.launcher,
            launcher_diagnostics: resolution.diagnostics,
            command_runner: Box::new(ProcessDotnetCommandRunner),
        }
    }

    #[cfg(test)]
    fn with_command_runner(
        run_dir: PathBuf,
        dll_paths: Vec<PathBuf>,
        command_runner: Box<dyn DotnetCommandRunner>,
    ) -> Self {
        Self {
            run_dir,
            dll_paths,
            required_runtimes: Vec::new(),
            launcher: Some(DotnetLauncher::inherited_path()),
            launcher_diagnostics: vec![
                "Selected dotnet (inherited PATH) for test command runner.".to_string(),
            ],
            command_runner,
        }
    }

    /// The directory used for `dotnet test` execution.
    pub fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    /// The resolved dotnet launcher used by this client, if selection succeeded.
    pub fn dotnet_launcher(&self) -> Option<DotnetLauncher> {
        self.launcher.clone()
    }

    fn ensure_launcher(&self) -> Result<&DotnetLauncher> {
        self.launcher
            .as_ref()
            .ok_or_else(|| LazyTestError::DotnetFailed {
                message: self.launcher_resolution_message(),
            })
    }

    fn launcher_resolution_message(&self) -> String {
        let mut message = if self.required_runtimes.is_empty() {
            "Unable to select a `dotnet` launcher. The project target runtime could not be determined."
                .to_string()
        } else {
            format!(
                "Unable to find a `dotnet` launcher that can run {}.",
                display_required_runtimes(&self.required_runtimes)
            )
        };

        if !self.launcher_diagnostics.is_empty() {
            message.push_str("\nLauncher resolution details:");
            for line in &self.launcher_diagnostics {
                message.push_str("\n- ");
                message.push_str(line);
            }
        }

        message
    }

    /// Discover tests while reporting the internal restore/build/vstest phases.
    pub fn discover_tests_with_reporter(
        &self,
        reporter: &dyn DiscoveryReporter,
    ) -> Result<Vec<String>> {
        self.ensure_launcher().inspect_err(|err| {
            reporter.report(DiscoveryStage::Failed {
                step: "launcher",
                message: err.to_string(),
            });
        })?;
        self.run_checked_step(
            "restore",
            DiscoveryStage::Restoring,
            &[OsString::from("restore")],
            reporter,
        )?;
        self.run_checked_step(
            "build",
            DiscoveryStage::Building,
            &[
                OsString::from("build"),
                OsString::from("-c"),
                OsString::from("Debug"),
                OsString::from("--no-restore"),
            ],
            reporter,
        )?;

        let mut all_tests = Vec::new();

        for dll_path in &self.dll_paths {
            let tmp = NamedTempFile::new()?;
            let list_path = tmp.path().to_owned();
            let list_arg = {
                let mut s = OsString::from("/ListTestsTargetPath:");
                s.push(&list_path);
                s
            };

            let dll_str = dll_path.to_string_lossy();
            self.run_checked_step(
                "vstest",
                DiscoveryStage::ListingTests {
                    dll_path: dll_path.clone(),
                },
                &[
                    OsString::from("vstest"),
                    OsString::from(dll_str.as_ref()),
                    OsString::from("/ListFullyQualifiedTests"),
                    list_arg,
                ],
                reporter,
            )?;

            let content = fs::read_to_string(&list_path).inspect_err(|err| {
                reporter.report(DiscoveryStage::Failed {
                    step: "vstest-output",
                    message: err.to_string(),
                });
            })?;
            let names: Vec<String> = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            all_tests.extend(names.iter().cloned());
            reporter.report(DiscoveryStage::DiscoveredTests { test_names: names });
        }

        reporter.report(DiscoveryStage::Finished {
            test_count: all_tests.len(),
        });
        Ok(all_tests)
    }

    fn run_checked_step(
        &self,
        step: &'static str,
        stage: DiscoveryStage,
        args: &[OsString],
        reporter: &dyn DiscoveryReporter,
    ) -> Result<Output> {
        reporter.report(stage);

        let launcher = self.ensure_launcher().inspect_err(|err| {
            reporter.report(DiscoveryStage::Failed {
                step,
                message: err.to_string(),
            });
        })?;

        // Log the command being executed
        let cmd_display = format_dotnet_command(launcher, args);
        reporter.report(DiscoveryStage::CommandExecuted {
            command: cmd_display,
        });

        let mut on_stdout = |line: String| {
            reporter.report(DiscoveryStage::OutputLine {
                step,
                stream: OutputStream::Stdout,
                line,
            });
        };
        let mut on_stderr = |line: String| {
            reporter.report(DiscoveryStage::OutputLine {
                step,
                stream: OutputStream::Stderr,
                line,
            });
        };

        let output = self
            .command_runner
            .run(
                launcher,
                &self.run_dir,
                args,
                &mut on_stdout,
                &mut on_stderr,
            )
            .inspect_err(|err| {
                reporter.report(DiscoveryStage::Failed {
                    step,
                    message: err.to_string(),
                });
            })?;
        if output.status.success() {
            return Ok(output);
        }

        let message = command_failure_message(step, &output, launcher, &self.launcher_diagnostics);
        reporter.report(DiscoveryStage::Failed {
            step,
            message: message.clone(),
        });
        Err(LazyTestError::DotnetFailed { message })
    }
}

impl TestClient for DotnetClient {
    fn discover_tests(&self) -> Result<Vec<String>> {
        let reporter = SilentDiscoveryReporter;
        self.discover_tests_with_reporter(&reporter)
    }

    fn run_tests(&self, filter: Option<&str>) -> Result<String> {
        let launcher = self.ensure_launcher()?;
        let mut cmd = launcher.command();
        cmd.arg("test").current_dir(&self.run_dir);

        if let Some(f) = filter {
            cmd.arg("--filter").arg(f);
        }

        let output = cmd.output()?;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        if !output.status.success() {
            // Tests failing is not an error — the output still has results.
            // Only return an error if dotnet itself crashed.
            if stderr.contains("Build FAILED")
                || indicates_missing_runtime(&stdout)
                || indicates_missing_runtime(&stderr)
            {
                return Err(LazyTestError::DotnetFailed {
                    message: command_failure_message(
                        "test",
                        &output,
                        launcher,
                        &self.launcher_diagnostics,
                    ),
                });
            }
        }

        Ok(format!("{stdout}\n{stderr}"))
    }
}

fn command_failure_message(
    step: &str,
    output: &Output,
    launcher: &DotnetLauncher,
    launcher_diagnostics: &[String],
) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    let mut message = format!("dotnet {step} exited with {}", output.status);
    message.push_str("\nlauncher:\n");
    message.push_str(&format!("{}\n", launcher.display_name()));
    if !launcher_diagnostics.is_empty() {
        message.push_str("launcher resolution:\n");
        for line in launcher_diagnostics {
            message.push_str("- ");
            message.push_str(line);
            message.push('\n');
        }
    }
    if !stdout.trim().is_empty() {
        message.push_str("\nstdout:\n");
        message.push_str(stdout.trim_end());
    }
    if !stderr.trim().is_empty() {
        message.push_str("\nstderr:\n");
        message.push_str(stderr.trim_end());
    }
    message
}

fn indicates_missing_runtime(output: &str) -> bool {
    output.contains("You must install or update .NET to run this application.")
        || (output.contains("Framework: 'Microsoft.NETCore.App'")
            && output.contains(".NET location:"))
}

fn display_required_runtimes(required_runtimes: &[RequiredRuntime]) -> String {
    required_runtimes
        .iter()
        .map(RequiredRuntime::display_name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Format a dotnet command as a human-readable shell string for the command log.
/// Uses just the binary name (e.g. `dotnet`) instead of the full path.
fn format_dotnet_command(launcher: &DotnetLauncher, args: &[OsString]) -> String {
    let program = Path::new(launcher.program())
        .file_name()
        .unwrap_or(launcher.program().as_os_str())
        .to_string_lossy();
    let args_str: Vec<String> = args
        .iter()
        .map(|a| {
            let s = a.to_string_lossy();
            if s.contains(' ') {
                format!("\"{s}\"")
            } else {
                s.into_owned()
            }
        })
        .collect();

    if args_str.is_empty() {
        format!("$ {program}")
    } else {
        format!("$ {program} {}", args_str.join(" "))
    }
}

enum CommandEvent {
    Output { stream: OutputStream, line: String },
    Exited(io::Result<ExitStatus>),
}

fn read_stream_lines<R: io::Read>(
    reader: R,
    stream: OutputStream,
    tx: mpsc::Sender<CommandEvent>,
) -> io::Result<()> {
    let reader = BufReader::new(reader);

    for line in reader.lines() {
        let line = line?;
        if tx
            .send(CommandEvent::Output {
                stream,
                line: line.clone(),
            })
            .is_err()
        {
            return Ok(());
        }
    }

    Ok(())
}

fn collect_command_output(
    rx: mpsc::Receiver<CommandEvent>,
    post_exit_drain_timeout: Duration,
    on_stdout: &mut dyn FnMut(String),
    on_stderr: &mut dyn FnMut(String),
) -> io::Result<Output> {
    let mut stdout_lines = Vec::new();
    let mut stderr_lines = Vec::new();
    let mut exit_status: Option<ExitStatus> = None;

    loop {
        let next_event = if exit_status.is_some() {
            match rx.recv_timeout(post_exit_drain_timeout) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => None,
            }
        } else {
            match rx.recv() {
                Ok(event) => Some(event),
                Err(_) => None,
            }
        };

        match next_event {
            Some(CommandEvent::Output {
                stream: OutputStream::Stdout,
                line,
            }) => {
                on_stdout(line.clone());
                stdout_lines.push(line);
            }
            Some(CommandEvent::Output {
                stream: OutputStream::Stderr,
                line,
            }) => {
                on_stderr(line.clone());
                stderr_lines.push(line);
            }
            Some(CommandEvent::Exited(status)) => {
                exit_status = Some(status?);
            }
            None => {
                if let Some(status) = exit_status {
                    return Ok(Output {
                        status,
                        stdout: join_lines(stdout_lines),
                        stderr: join_lines(stderr_lines),
                    });
                }

                return Err(io::Error::other("dotnet command ended without exit status"));
            }
        }
    }
}

fn join_lines(lines: Vec<String>) -> Vec<u8> {
    if lines.is_empty() {
        Vec::new()
    } else {
        let mut joined = lines.join("\n");
        joined.push('\n');
        joined.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::Duration;
    use tempfile::TempDir;

    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;

    #[derive(Default)]
    struct TrackingReporter {
        stages: Mutex<Vec<DiscoveryStage>>,
        changed: Condvar,
    }

    impl TrackingReporter {
        #[allow(dead_code)]
        fn stages(&self) -> Vec<DiscoveryStage> {
            self.stages.lock().unwrap().clone()
        }

        /// Return stages excluding `CommandExecuted` entries, for tests
        /// that only care about phase ordering.
        fn stages_without_commands(&self) -> Vec<DiscoveryStage> {
            self.stages
                .lock()
                .unwrap()
                .iter()
                .filter(|s| !matches!(s, DiscoveryStage::CommandExecuted { .. }))
                .cloned()
                .collect()
        }

        fn wait_until<F>(&self, timeout: Duration, predicate: F) -> bool
        where
            F: Fn(&[DiscoveryStage]) -> bool,
        {
            let stages = self.stages.lock().unwrap();
            let (stages, _) = self
                .changed
                .wait_timeout_while(stages, timeout, |stages| !predicate(stages))
                .unwrap();
            predicate(&stages)
        }
    }

    impl DiscoveryReporter for TrackingReporter {
        fn report(&self, stage: DiscoveryStage) {
            let mut stages = self.stages.lock().unwrap();
            stages.push(stage);
            self.changed.notify_all();
        }
    }

    #[derive(Clone, Default)]
    struct BlockGate {
        entered: Arc<(Mutex<bool>, Condvar)>,
        released: Arc<(Mutex<bool>, Condvar)>,
    }

    impl BlockGate {
        fn new() -> Self {
            Self::default()
        }

        fn enter_and_wait(&self) {
            let (entered_lock, entered_cv) = &*self.entered;
            *entered_lock.lock().unwrap() = true;
            entered_cv.notify_all();

            let (released_lock, released_cv) = &*self.released;
            let released = released_lock.lock().unwrap();
            let _released = released_cv
                .wait_while(released, |released| !*released)
                .unwrap();
        }

        fn wait_until_entered(&self, timeout: Duration) -> bool {
            let (entered_lock, entered_cv) = &*self.entered;
            let entered = entered_lock.lock().unwrap();
            let (entered, _) = entered_cv
                .wait_timeout_while(entered, timeout, |entered| !*entered)
                .unwrap();
            *entered
        }

        fn release(&self) {
            let (released_lock, released_cv) = &*self.released;
            *released_lock.lock().unwrap() = true;
            released_cv.notify_all();
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct CallRecord {
        args: Vec<String>,
    }

    struct ScriptedCommand {
        expected_head: &'static str,
        output: Output,
        list_file_lines: Vec<String>,
        stdout_lines: Vec<String>,
        stderr_lines: Vec<String>,
        gate: Option<BlockGate>,
    }

    struct ScriptedCommandRunner {
        scripted: Mutex<VecDeque<ScriptedCommand>>,
        calls: Arc<Mutex<Vec<CallRecord>>>,
    }

    impl ScriptedCommandRunner {
        fn new(
            scripted: Vec<ScriptedCommand>,
        ) -> (Box<dyn DotnetCommandRunner>, Arc<Mutex<Vec<CallRecord>>>) {
            let calls = Arc::new(Mutex::new(Vec::new()));
            (
                Box::new(Self {
                    scripted: Mutex::new(scripted.into()),
                    calls: Arc::clone(&calls),
                }),
                calls,
            )
        }
    }

    impl DotnetCommandRunner for ScriptedCommandRunner {
        fn run(
            &self,
            _launcher: &DotnetLauncher,
            _run_dir: &Path,
            args: &[OsString],
            on_stdout: &mut dyn FnMut(String),
            on_stderr: &mut dyn FnMut(String),
        ) -> io::Result<Output> {
            let args_as_strings: Vec<String> = args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            self.calls.lock().unwrap().push(CallRecord {
                args: args_as_strings.clone(),
            });

            let scripted = self
                .scripted
                .lock()
                .unwrap()
                .pop_front()
                .expect("expected scripted command");
            assert_eq!(args_as_strings[0], scripted.expected_head);

            for line in &scripted.stdout_lines {
                on_stdout(line.clone());
            }
            for line in &scripted.stderr_lines {
                on_stderr(line.clone());
            }

            if let Some(gate) = &scripted.gate {
                gate.enter_and_wait();
            }

            if scripted.expected_head == "vstest" && !scripted.list_file_lines.is_empty() {
                let list_arg = args_as_strings
                    .iter()
                    .find(|arg| arg.starts_with("/ListTestsTargetPath:"))
                    .expect("expected ListTestsTargetPath arg");
                let list_path = PathBuf::from(list_arg.trim_start_matches("/ListTestsTargetPath:"));
                fs::write(list_path, scripted.list_file_lines.join("\n")).unwrap();
            }

            Ok(scripted.output)
        }
    }

    fn success_output() -> Output {
        Output {
            status: exit_status(0),
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }

    fn failure_output(stderr: &str) -> Output {
        Output {
            status: exit_status(1),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    struct HoldOpenBuildRunner {
        gate: BlockGate,
    }

    impl DotnetCommandRunner for HoldOpenBuildRunner {
        fn run(
            &self,
            _launcher: &DotnetLauncher,
            _run_dir: &Path,
            args: &[OsString],
            on_stdout: &mut dyn FnMut(String),
            on_stderr: &mut dyn FnMut(String),
        ) -> io::Result<Output> {
            let head = args
                .first()
                .expect("expected command head")
                .to_string_lossy()
                .into_owned();

            match head.as_str() {
                "restore" => Ok(success_output()),
                "build" => {
                    let (tx, rx) = mpsc::channel();
                    let gate = self.gate.clone();
                    thread::spawn(move || {
                        tx.send(CommandEvent::Output {
                            stream: OutputStream::Stdout,
                            line: "Build succeeded.".to_string(),
                        })
                        .unwrap();
                        tx.send(CommandEvent::Exited(Ok(exit_status(0)))).unwrap();
                        gate.enter_and_wait();
                    });
                    collect_command_output(rx, Duration::from_millis(10), on_stdout, on_stderr)
                }
                "vstest" => {
                    let args_as_strings: Vec<String> = args
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect();
                    let list_arg = args_as_strings
                        .iter()
                        .find(|arg| arg.starts_with("/ListTestsTargetPath:"))
                        .expect("expected ListTestsTargetPath arg");
                    let list_path =
                        PathBuf::from(list_arg.trim_start_matches("/ListTestsTargetPath:"));
                    fs::write(list_path, "A.Test1\n").unwrap();
                    Ok(success_output())
                }
                other => panic!("unexpected command head {other}"),
            }
        }
    }

    #[cfg(unix)]
    fn exit_status(code: i32) -> std::process::ExitStatus {
        std::process::ExitStatus::from_raw(code << 8)
    }

    #[cfg(windows)]
    fn exit_status(code: u32) -> std::process::ExitStatus {
        std::process::ExitStatus::from_raw(code)
    }

    #[test]
    fn collect_command_output_returns_after_exit_even_when_stdout_sender_stays_open() {
        let (tx, rx) = mpsc::channel();
        let gate = BlockGate::new();
        let worker_gate = gate.clone();
        let handle = thread::spawn(move || {
            tx.send(CommandEvent::Output {
                stream: OutputStream::Stdout,
                line: "Build succeeded.".to_string(),
            })
            .unwrap();
            tx.send(CommandEvent::Exited(Ok(exit_status(0)))).unwrap();
            worker_gate.enter_and_wait();
        });

        let mut seen_stdout = Vec::new();
        let mut seen_stderr = Vec::new();
        let output = collect_command_output(
            rx,
            Duration::from_millis(10),
            &mut |line| seen_stdout.push(line),
            &mut |line| seen_stderr.push(line),
        )
        .unwrap();

        assert!(output.status.success());
        assert_eq!(seen_stdout, vec!["Build succeeded.".to_string()]);
        assert!(seen_stderr.is_empty());
        gate.release();
        handle.join().unwrap();
    }

    #[test]
    fn collect_command_output_returns_after_exit_even_when_stderr_sender_stays_open() {
        let (tx, rx) = mpsc::channel();
        let gate = BlockGate::new();
        let worker_gate = gate.clone();
        let handle = thread::spawn(move || {
            tx.send(CommandEvent::Output {
                stream: OutputStream::Stderr,
                line: "warning text".to_string(),
            })
            .unwrap();
            tx.send(CommandEvent::Exited(Ok(exit_status(0)))).unwrap();
            worker_gate.enter_and_wait();
        });

        let mut seen_stdout = Vec::new();
        let mut seen_stderr = Vec::new();
        let output = collect_command_output(
            rx,
            Duration::from_millis(10),
            &mut |line| seen_stdout.push(line),
            &mut |line| seen_stderr.push(line),
        )
        .unwrap();

        assert!(output.status.success());
        assert!(seen_stdout.is_empty());
        assert_eq!(seen_stderr, vec!["warning text".to_string()]);
        gate.release();
        handle.join().unwrap();
    }

    #[test]
    fn collect_command_output_preserves_nonzero_exit_even_when_sender_stays_open() {
        let (tx, rx) = mpsc::channel();
        let gate = BlockGate::new();
        let worker_gate = gate.clone();
        let handle = thread::spawn(move || {
            tx.send(CommandEvent::Output {
                stream: OutputStream::Stderr,
                line: "build failed".to_string(),
            })
            .unwrap();
            tx.send(CommandEvent::Exited(Ok(exit_status(1)))).unwrap();
            worker_gate.enter_and_wait();
        });

        let mut seen_stdout = Vec::new();
        let mut seen_stderr = Vec::new();
        let output = collect_command_output(
            rx,
            Duration::from_millis(10),
            &mut |line| seen_stdout.push(line),
            &mut |line| seen_stderr.push(line),
        )
        .unwrap();

        assert!(!output.status.success());
        assert!(seen_stdout.is_empty());
        assert_eq!(seen_stderr, vec!["build failed".to_string()]);
        gate.release();
        handle.join().unwrap();
    }

    #[test]
    fn discover_tests_reaches_listing_after_build_child_exits_even_if_sender_stays_open() {
        let reporter = Arc::new(TrackingReporter::default());
        let gate = BlockGate::new();
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            Box::new(HoldOpenBuildRunner { gate: gate.clone() }),
        );
        let worker_reporter = Arc::clone(&reporter);

        let handle =
            thread::spawn(move || client.discover_tests_with_reporter(worker_reporter.as_ref()));

        assert!(
            gate.wait_until_entered(Duration::from_secs(1)),
            "build sender never reached the hold-open gate"
        );
        assert!(
            reporter.wait_until(Duration::from_secs(1), |stages| {
                stages.iter().any(|stage| {
                    matches!(
                        stage,
                        DiscoveryStage::ListingTests { dll_path }
                        if dll_path == &PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")
                    )
                })
            }),
            "discovery never advanced to ListingTests after build child exit"
        );

        gate.release();
        let test_names = handle.join().unwrap().unwrap();
        assert_eq!(test_names, vec!["A.Test1".to_string()]);
    }

    #[test]
    fn parse_target_framework_net8() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(
            &csproj,
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
</Project>"#,
        )
        .unwrap();
        assert_eq!(parse_target_framework(&csproj), Some("net8.0".to_string()));
    }

    #[test]
    fn parse_target_framework_net6() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(
            &csproj,
            r#"<Project><PropertyGroup><TargetFramework>net6.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();
        assert_eq!(parse_target_framework(&csproj), Some("net6.0".to_string()));
    }

    #[test]
    fn parse_target_frameworks_multiple() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(
            &csproj,
            r#"<Project><PropertyGroup><TargetFrameworks>net8.0;net9.0</TargetFrameworks></PropertyGroup></Project>"#,
        )
        .unwrap();
        assert_eq!(
            parse_target_frameworks(&csproj),
            vec!["net8.0".to_string(), "net9.0".to_string()]
        );
    }

    #[test]
    fn parse_target_framework_missing() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(&csproj, "<Project/>").unwrap();
        assert_eq!(parse_target_framework(&csproj), None);
    }

    #[test]
    fn dll_path_uses_detected_framework() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.Test.csproj");
        fs::write(
            &csproj,
            r#"<Project><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.to_string_lossy().contains("net9.0"));
        assert!(dll.to_string_lossy().ends_with("MyApp.Test.dll"));
    }

    #[test]
    fn dll_path_falls_back_to_glob() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.Test.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        // Create a DLL in an unexpected framework dir
        let dll_dir = dir.path().join("bin/Debug/net7.0");
        fs::create_dir_all(&dll_dir).unwrap();
        fs::write(dll_dir.join("MyApp.Test.dll"), "fake").unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.exists());
        assert!(dll.to_string_lossy().contains("net7.0"));
    }

    #[test]
    fn dll_path_defaults_to_net8_when_nothing_found() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("MyApp.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let dll = dll_path_for_csproj(&csproj);
        assert!(dll.to_string_lossy().contains("net8.0"));
        assert!(dll.to_string_lossy().ends_with("MyApp.dll"));
    }

    #[test]
    fn from_project_sets_run_dir() {
        let dir = TempDir::new().unwrap();
        let csproj = dir.path().join("Test.csproj");
        fs::write(&csproj, "<Project/>").unwrap();

        let client = DotnetClient::from_project(&csproj);
        assert_eq!(client.run_dir(), dir.path());
    }

    #[test]
    fn from_solution_sets_run_dir_to_sln_parent() {
        let dir = TempDir::new().unwrap();
        let sln = dir.path().join("MySolution.sln");
        fs::write(&sln, "").unwrap();

        let test_proj = dir.path().join("tests/My.Test/My.Test.csproj");
        fs::create_dir_all(test_proj.parent().unwrap()).unwrap();
        fs::write(
            &test_proj,
            r#"<Project><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
        )
        .unwrap();

        let client = DotnetClient::from_solution(&sln, &[test_proj]);
        assert_eq!(client.run_dir(), dir.path());
    }

    #[test]
    fn discover_tests_reports_each_phase_before_running_commands() {
        let run_dir = PathBuf::from("/workspace");
        let dll = PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll");
        let reporter = TrackingReporter::default();
        let (runner, calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["A.Test1".to_string(), "B.Test2".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(run_dir, vec![dll.clone()], runner);

        let test_names = client.discover_tests_with_reporter(&reporter).unwrap();

        assert_eq!(
            test_names,
            vec!["A.Test1".to_string(), "B.Test2".to_string()]
        );
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::ListingTests {
                    dll_path: dll.clone(),
                },
                DiscoveryStage::DiscoveredTests {
                    test_names: vec!["A.Test1".to_string(), "B.Test2".to_string()],
                },
                DiscoveryStage::Finished { test_count: 2 },
            ]
        );

        let call_args = calls.lock().unwrap().clone();
        assert_eq!(call_args.len(), 3);
        assert_eq!(call_args[0].args[0], "restore");
        assert_eq!(
            call_args[1].args,
            vec![
                "build".to_string(),
                "-c".to_string(),
                "Debug".to_string(),
                "--no-restore".to_string(),
            ]
        );
        assert_eq!(call_args[2].args[0], "vstest");
    }

    #[test]
    fn discover_build_uses_no_restore_after_restore_step() {
        let (runner, calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["A.Test1".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            runner,
        );

        let test_names = client.discover_tests().unwrap();

        assert_eq!(test_names, vec!["A.Test1".to_string()]);
        let calls = calls.lock().unwrap().clone();
        let build_call = calls
            .iter()
            .find(|call| call.args.first().map(String::as_str) == Some("build"))
            .expect("expected build call");
        assert!(build_call.args.iter().any(|arg| arg == "--no-restore"));
    }

    #[test]
    fn discover_tests_reports_build_stdout_lines_before_build_exits() {
        let reporter = Arc::new(TrackingReporter::default());
        let gate = BlockGate::new();
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: vec!["build stdout marker".to_string()],
                stderr_lines: Vec::new(),
                gate: Some(gate.clone()),
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["A.Test1".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            runner,
        );
        let worker_reporter = Arc::clone(&reporter);

        let handle =
            thread::spawn(move || client.discover_tests_with_reporter(worker_reporter.as_ref()));

        assert!(
            gate.wait_until_entered(Duration::from_secs(1)),
            "build step never reached the scripted gate"
        );
        assert!(
            reporter.wait_until(Duration::from_secs(1), |stages| {
                stages.contains(&DiscoveryStage::OutputLine {
                    step: "build",
                    stream: OutputStream::Stdout,
                    line: "build stdout marker".to_string(),
                })
            }),
            "did not observe streamed build stdout before build completed"
        );
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::OutputLine {
                    step: "build",
                    stream: OutputStream::Stdout,
                    line: "build stdout marker".to_string(),
                },
            ]
        );

        gate.release();
        let test_names = handle.join().unwrap().unwrap();
        assert_eq!(test_names, vec!["A.Test1".to_string()]);
    }

    #[test]
    fn discover_tests_reports_build_stderr_lines_before_build_exits() {
        let reporter = Arc::new(TrackingReporter::default());
        let gate = BlockGate::new();
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: vec!["build stderr marker".to_string()],
                gate: Some(gate.clone()),
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["A.Test1".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            runner,
        );
        let worker_reporter = Arc::clone(&reporter);

        let handle =
            thread::spawn(move || client.discover_tests_with_reporter(worker_reporter.as_ref()));

        assert!(
            gate.wait_until_entered(Duration::from_secs(1)),
            "build step never reached the scripted gate"
        );
        assert!(
            reporter.wait_until(Duration::from_secs(1), |stages| {
                stages.contains(&DiscoveryStage::OutputLine {
                    step: "build",
                    stream: OutputStream::Stderr,
                    line: "build stderr marker".to_string(),
                })
            }),
            "did not observe streamed build stderr before build completed"
        );
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::OutputLine {
                    step: "build",
                    stream: OutputStream::Stderr,
                    line: "build stderr marker".to_string(),
                },
            ]
        );

        gate.release();
        let test_names = handle.join().unwrap().unwrap();
        assert_eq!(test_names, vec!["A.Test1".to_string()]);
    }

    #[test]
    fn discover_tests_still_proceeds_to_listing_after_successful_streamed_build() {
        let reporter = TrackingReporter::default();
        let dll = PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll");
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: vec!["Compiling project".to_string()],
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["A.Test1".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![dll.clone()],
            runner,
        );

        let test_names = client.discover_tests_with_reporter(&reporter).unwrap();

        assert_eq!(test_names, vec!["A.Test1".to_string()]);
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::OutputLine {
                    step: "build",
                    stream: OutputStream::Stdout,
                    line: "Compiling project".to_string(),
                },
                DiscoveryStage::ListingTests { dll_path: dll },
                DiscoveryStage::DiscoveredTests {
                    test_names: vec!["A.Test1".to_string()],
                },
                DiscoveryStage::Finished { test_count: 1 },
            ]
        );
    }

    #[test]
    fn discover_tests_reports_listing_stage_for_each_solution_dll() {
        let reporter = TrackingReporter::default();
        let dll_one = PathBuf::from("/workspace/bin/Debug/net8.0/Core.Tests.dll");
        let dll_two = PathBuf::from("/workspace/bin/Debug/net8.0/Api.Tests.dll");
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["Core.Test1".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: success_output(),
                list_file_lines: vec!["Api.Test2".to_string()],
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![dll_one.clone(), dll_two.clone()],
            runner,
        );

        let test_names = client.discover_tests_with_reporter(&reporter).unwrap();

        assert_eq!(
            test_names,
            vec!["Core.Test1".to_string(), "Api.Test2".to_string()]
        );
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::ListingTests { dll_path: dll_one },
                DiscoveryStage::DiscoveredTests {
                    test_names: vec!["Core.Test1".to_string()],
                },
                DiscoveryStage::ListingTests { dll_path: dll_two },
                DiscoveryStage::DiscoveredTests {
                    test_names: vec!["Api.Test2".to_string()],
                },
                DiscoveryStage::Finished { test_count: 2 },
            ]
        );
    }

    #[test]
    fn discover_tests_reports_restore_failures_with_context() {
        let reporter = TrackingReporter::default();
        let (runner, _calls) = ScriptedCommandRunner::new(vec![ScriptedCommand {
            expected_head: "restore",
            output: failure_output("restore failed"),
            list_file_lines: Vec::new(),
            stdout_lines: Vec::new(),
            stderr_lines: Vec::new(),
            gate: None,
        }]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            runner,
        );

        let result = client.discover_tests_with_reporter(&reporter);

        assert!(matches!(result, Err(LazyTestError::DotnetFailed { .. })));
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Failed {
                    step: "restore",
                    message: "dotnet restore exited with exit status: 1\nlauncher:\ndotnet (inherited PATH)\nlauncher resolution:\n- Selected dotnet (inherited PATH) for test command runner.\n\nstderr:\nrestore failed".to_string(),
                },
            ]
        );
    }

    #[test]
    fn discover_tests_reports_build_failures_with_context() {
        let reporter = TrackingReporter::default();
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: failure_output("build failed"),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll")],
            runner,
        );

        let result = client.discover_tests_with_reporter(&reporter);

        assert!(matches!(result, Err(LazyTestError::DotnetFailed { .. })));
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::Failed {
                    step: "build",
                    message: "dotnet build exited with exit status: 1\nlauncher:\ndotnet (inherited PATH)\nlauncher resolution:\n- Selected dotnet (inherited PATH) for test command runner.\n\nstderr:\nbuild failed".to_string(),
                },
            ]
        );
    }

    #[test]
    fn discover_tests_reports_vstest_failures_with_context() {
        let reporter = TrackingReporter::default();
        let dll = PathBuf::from("/workspace/bin/Debug/net8.0/App.Tests.dll");
        let (runner, _calls) = ScriptedCommandRunner::new(vec![
            ScriptedCommand {
                expected_head: "restore",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "build",
                output: success_output(),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
            ScriptedCommand {
                expected_head: "vstest",
                output: failure_output("listing failed"),
                list_file_lines: Vec::new(),
                stdout_lines: Vec::new(),
                stderr_lines: Vec::new(),
                gate: None,
            },
        ]);
        let client = DotnetClient::with_command_runner(
            PathBuf::from("/workspace"),
            vec![dll.clone()],
            runner,
        );

        let result = client.discover_tests_with_reporter(&reporter);

        assert!(matches!(result, Err(LazyTestError::DotnetFailed { .. })));
        assert_eq!(
            reporter.stages_without_commands(),
            vec![
                DiscoveryStage::Restoring,
                DiscoveryStage::Building,
                DiscoveryStage::ListingTests { dll_path: dll },
                DiscoveryStage::Failed {
                    step: "vstest",
                    message: "dotnet vstest exited with exit status: 1\nlauncher:\ndotnet (inherited PATH)\nlauncher resolution:\n- Selected dotnet (inherited PATH) for test command runner.\n\nstderr:\nlisting failed".to_string(),
                },
            ]
        );
    }
}
