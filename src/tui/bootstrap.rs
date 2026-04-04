//! Startup and rediscover orchestration for the TUI application.
//!
//! This keeps terminal lifecycle in `main`, while moving project discovery,
//! client selection, test discovery, and root-expansion behavior into a small
//! module that can be integration-tested without a real terminal or `dotnet`.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

use crate::domain::TestNode;
use crate::error::{LazyTestError, Result};
use crate::runner::discovery::{self, ProjectInfo};
use crate::runner::dotnet::{DiscoveryReporter, DiscoveryStage, OutputStream};
use crate::runner::launcher::DotnetLauncher;
use crate::runner::{DotnetClient, TestClient};

use super::app::App;

/// Observable milestones during startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartupStage {
    /// The application is locating the project or solution to load.
    DiscoveringProject,
    /// The application is discovering tests from the selected project.
    DiscoveringTests,
    /// The application is restoring packages before test discovery.
    RestoringTests,
    /// The application is building the project before test discovery.
    BuildingTests,
    /// A streamed build output line surfaced before startup completes.
    BuildOutputLine {
        /// Which stream produced the line.
        stream: OutputStream,
        /// The raw build output line.
        line: String,
    },
    /// The application is listing tests from a specific DLL.
    ListingTests { dll_path: PathBuf },
    /// Startup completed successfully and the initial tree is ready.
    Ready { test_count: usize },
    /// Startup failed before the UI was ready.
    Failed { message: String },
}

impl fmt::Display for StartupStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartupStage::DiscoveringProject => write!(f, "Starting up: discovering project..."),
            StartupStage::DiscoveringTests => write!(f, "Starting up: discovering tests..."),
            StartupStage::RestoringTests => write!(f, "Starting up: restoring test project..."),
            StartupStage::BuildingTests => write!(f, "Starting up: building test project..."),
            StartupStage::BuildOutputLine { stream, line } => match stream {
                OutputStream::Stdout => write!(f, "build stdout: {line}"),
                OutputStream::Stderr => write!(f, "build stderr: {line}"),
            },
            StartupStage::ListingTests { dll_path } => {
                write!(
                    f,
                    "Starting up: listing tests from {}...",
                    dll_path.display()
                )
            }
            StartupStage::Ready { test_count } => {
                write!(f, "Startup complete: found {test_count} tests.")
            }
            StartupStage::Failed { message } => write!(f, "Startup failed: {message}"),
        }
    }
}

/// Reports observable startup milestones.
pub trait StartupReporter {
    /// Report a startup milestone.
    fn report(&self, stage: StartupStage);
}

/// Ignores startup milestones.
pub struct SilentStartupReporter;

impl StartupReporter for SilentStartupReporter {
    fn report(&self, _stage: StartupStage) {}
}

/// Writes startup milestones to stderr and flushes each line.
pub struct StderrStartupReporter;

impl StartupReporter for StderrStartupReporter {
    fn report(&self, stage: StartupStage) {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "{stage}");
        let _ = stderr.flush();
    }
}

/// A test client that can also report the directory used for test execution.
pub trait BootstrapClient: TestClient {
    /// Directory used for `dotnet test` execution.
    fn run_dir(&self) -> &Path;

    /// The resolved dotnet launcher, if this client has one.
    fn dotnet_launcher(&self) -> Option<DotnetLauncher> {
        None
    }

    /// Discover tests while optionally reporting deeper runner phases.
    fn discover_tests_with_reporter(
        &self,
        reporter: &dyn DiscoveryReporter,
    ) -> Result<Vec<String>> {
        let _ = reporter;
        self.discover_tests()
    }
}

impl BootstrapClient for DotnetClient {
    fn run_dir(&self) -> &Path {
        self.run_dir()
    }

    fn dotnet_launcher(&self) -> Option<DotnetLauncher> {
        self.dotnet_launcher()
    }

    fn discover_tests_with_reporter(
        &self,
        reporter: &dyn DiscoveryReporter,
    ) -> Result<Vec<String>> {
        DotnetClient::discover_tests_with_reporter(self, reporter)
    }
}

/// Dependencies needed to bootstrap the application from a working directory.
pub trait BootstrapDeps {
    /// The concrete client type constructed for the discovered project.
    type Client: BootstrapClient;

    /// Discover the project to load from the current working directory.
    fn discover_project(&self, cwd: &Path) -> Result<ProjectInfo>;

    /// Build a client for a single discovered test project.
    fn client_from_project(&self, csproj_path: &Path) -> Self::Client;

    /// Build a client for a discovered solution and its test projects.
    fn client_from_solution(&self, sln_path: &Path, test_projects: &[PathBuf]) -> Self::Client;
}

/// Production bootstrap dependencies.
pub struct DefaultBootstrapDeps;

impl BootstrapDeps for DefaultBootstrapDeps {
    type Client = DotnetClient;

    fn discover_project(&self, cwd: &Path) -> Result<ProjectInfo> {
        discovery::discover_project(cwd)
    }

    fn client_from_project(&self, csproj_path: &Path) -> Self::Client {
        DotnetClient::from_project(csproj_path)
    }

    fn client_from_solution(&self, sln_path: &Path, test_projects: &[PathBuf]) -> Self::Client {
        DotnetClient::from_solution(sln_path, test_projects)
    }
}

/// A fully bootstrapped application together with its selected client.
pub struct BootstrappedApp<C: BootstrapClient> {
    /// The project discovery result used to construct the client.
    pub project_info: ProjectInfo,
    /// The selected client for discovery and future rediscovery.
    pub client: C,
    /// The initialized app with its initial tree loaded and root namespaces expanded.
    pub app: App,
    /// Number of tests discovered during startup.
    pub test_count: usize,
}

/// An application bootstrapped for immediate UI startup with background discovery.
pub struct StreamingBootstrappedApp<C: BootstrapClient> {
    /// The project discovery result used to construct the clients.
    pub project_info: ProjectInfo,
    /// The selected client retained for future rediscovery.
    pub client: C,
    /// The initialized app with background discovery already attached.
    pub app: App,
}

/// Discover the current project, create the appropriate client, and build the initial app.
pub fn bootstrap_app<D: BootstrapDeps>(cwd: &Path, deps: &D) -> Result<BootstrappedApp<D::Client>> {
    let reporter = SilentStartupReporter;
    bootstrap_app_with_reporter(cwd, deps, &reporter)
}

/// Discover the current project, initialize an empty app immediately, and stream
/// restore/build/test-listing progress into it from a background thread.
pub fn bootstrap_streaming_app<D: BootstrapDeps>(
    cwd: &Path,
    deps: &D,
) -> Result<StreamingBootstrappedApp<D::Client>>
where
    D::Client: Send + 'static,
{
    let reporter = SilentStartupReporter;
    bootstrap_streaming_app_with_reporter(cwd, deps, &reporter)
}

/// Discover the current project, create the appropriate client, and report
/// visible startup milestones before each blocking step.
pub fn bootstrap_app_with_reporter<D: BootstrapDeps>(
    cwd: &Path,
    deps: &D,
    reporter: &dyn StartupReporter,
) -> Result<BootstrappedApp<D::Client>> {
    let discovery_reporter = StartupDiscoveryReporter::new(reporter);
    reporter.report(StartupStage::DiscoveringProject);
    let project_info = deps
        .discover_project(cwd)
        .inspect_err(|err| report_startup_failure(reporter, err))?;
    let client = match &project_info {
        ProjectInfo::Project { csproj_path } => deps.client_from_project(csproj_path),
        ProjectInfo::Solution {
            path,
            test_projects,
        } => deps.client_from_solution(path, test_projects),
    };

    reporter.report(StartupStage::DiscoveringTests);
    let test_names = client
        .discover_tests_with_reporter(&discovery_reporter)
        .inspect_err(|err| report_startup_failure(reporter, err))?;
    let test_count = test_names.len();
    reporter.report(StartupStage::Ready { test_count });

    let discovery_commands = discovery_reporter.into_commands();

    let mut app = app_from_test_names(
        client.run_dir().to_path_buf(),
        &test_names,
        client.dotnet_launcher(),
    );
    app.command_log = discovery_commands;

    Ok(BootstrappedApp {
        project_info,
        client,
        app,
        test_count,
    })
}

/// Discover the current project, create an empty/loading app immediately, and
/// attach background discovery that reports progress through the app itself.
pub fn bootstrap_streaming_app_with_reporter<D: BootstrapDeps>(
    cwd: &Path,
    deps: &D,
    reporter: &dyn StartupReporter,
) -> Result<StreamingBootstrappedApp<D::Client>>
where
    D::Client: Send + 'static,
{
    reporter.report(StartupStage::DiscoveringProject);
    let project_info = deps
        .discover_project(cwd)
        .inspect_err(|err| report_startup_failure(reporter, err))?;
    let client = client_from_project_info(deps, &project_info);
    let discovery_client = client_from_project_info(deps, &project_info);

    reporter.report(StartupStage::DiscoveringTests);
    let (discovery_rx, discovery_thread) = spawn_background_discovery(discovery_client);

    let mut app = app_from_test_names(
        client.run_dir().to_path_buf(),
        &[],
        client.dotnet_launcher(),
    );
    app.begin_discovery(discovery_rx, discovery_thread);

    Ok(StreamingBootstrappedApp {
        project_info,
        client,
        app,
    })
}

/// Re-discover tests and replace the app tree, re-expanding root namespaces.
pub fn rediscover_app<C: BootstrapClient>(app: &mut App, client: &C) -> Result<usize> {
    let reporter = CommandCollectingReporter::new();
    let test_names = client.discover_tests_with_reporter(&reporter)?;
    app.command_log.extend(reporter.into_commands());
    app.install_test_tree(&test_names);
    Ok(test_names.len())
}

/// Build a new app from discovered test names and expand all root namespaces.
pub fn app_from_test_names(
    project_dir: PathBuf,
    test_names: &[String],
    dotnet_launcher: Option<DotnetLauncher>,
) -> App {
    let tree = TestNode::new(&[]);
    let mut app = if let Some(launcher) = dotnet_launcher {
        App::with_dotnet_launcher(tree, project_dir, launcher)
    } else {
        App::new(tree, project_dir)
    };
    app.install_test_tree(test_names);
    app
}

fn report_startup_failure(reporter: &dyn StartupReporter, err: &LazyTestError) {
    reporter.report(StartupStage::Failed {
        message: err.to_string(),
    });
}

fn client_from_project_info<D: BootstrapDeps>(deps: &D, project_info: &ProjectInfo) -> D::Client {
    match project_info {
        ProjectInfo::Project { csproj_path } => deps.client_from_project(csproj_path),
        ProjectInfo::Solution {
            path,
            test_projects,
        } => deps.client_from_solution(path, test_projects),
    }
}

fn spawn_background_discovery<C: BootstrapClient + Send + 'static>(
    client: C,
) -> (mpsc::Receiver<DiscoveryStage>, thread::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let reporter = ChannelDiscoveryReporter::new(tx);
        match client.discover_tests_with_reporter(&reporter) {
            Ok(test_names) => {
                if !reporter.saw_batch() {
                    reporter.report(DiscoveryStage::DiscoveredTests { test_names });
                }
                if !reporter.saw_terminal_stage() {
                    reporter.report(DiscoveryStage::Finished {
                        test_count: reporter.discovered_count(),
                    });
                }
            }
            Err(err) => {
                if !reporter.saw_terminal_stage() {
                    reporter.report(DiscoveryStage::Failed {
                        step: "discover",
                        message: err.to_string(),
                    });
                }
            }
        }
    });
    (rx, handle)
}

struct StartupDiscoveryReporter<'a> {
    startup: &'a dyn StartupReporter,
    commands: RefCell<Vec<String>>,
}

impl<'a> StartupDiscoveryReporter<'a> {
    fn new(startup: &'a dyn StartupReporter) -> Self {
        Self {
            startup,
            commands: RefCell::new(Vec::new()),
        }
    }

    fn into_commands(self) -> Vec<String> {
        self.commands.into_inner()
    }
}

impl DiscoveryReporter for StartupDiscoveryReporter<'_> {
    fn report(&self, stage: DiscoveryStage) {
        match stage {
            DiscoveryStage::Restoring => self.startup.report(StartupStage::RestoringTests),
            DiscoveryStage::Building => self.startup.report(StartupStage::BuildingTests),
            DiscoveryStage::DiscoveredTests { .. } => {}
            DiscoveryStage::CommandExecuted { command } => {
                self.commands.borrow_mut().push(command);
            }
            DiscoveryStage::OutputLine { step, stream, line } if step == "build" => self
                .startup
                .report(StartupStage::BuildOutputLine { stream, line }),
            DiscoveryStage::ListingTests { dll_path } => {
                self.startup.report(StartupStage::ListingTests { dll_path })
            }
            DiscoveryStage::Finished { .. } | DiscoveryStage::Failed { .. } => {}
            DiscoveryStage::OutputLine { .. } => {}
        }
    }
}

/// A discovery reporter that only collects executed commands (used during rediscovery).
struct CommandCollectingReporter {
    commands: RefCell<Vec<String>>,
}

impl CommandCollectingReporter {
    fn new() -> Self {
        Self {
            commands: RefCell::new(Vec::new()),
        }
    }

    fn into_commands(self) -> Vec<String> {
        self.commands.into_inner()
    }
}

impl DiscoveryReporter for CommandCollectingReporter {
    fn report(&self, stage: DiscoveryStage) {
        if let DiscoveryStage::CommandExecuted { command } = stage {
            self.commands.borrow_mut().push(command);
        }
    }
}

struct ChannelDiscoveryReporter {
    sender: mpsc::Sender<DiscoveryStage>,
    mirror_progress: bool,
    saw_batch: Cell<bool>,
    saw_terminal_stage: Cell<bool>,
    discovered_count: Cell<usize>,
}

impl ChannelDiscoveryReporter {
    fn new(sender: mpsc::Sender<DiscoveryStage>) -> Self {
        Self {
            sender,
            mirror_progress: !io::stderr().is_terminal(),
            saw_batch: Cell::new(false),
            saw_terminal_stage: Cell::new(false),
            discovered_count: Cell::new(0),
        }
    }

    fn saw_batch(&self) -> bool {
        self.saw_batch.get()
    }

    fn saw_terminal_stage(&self) -> bool {
        self.saw_terminal_stage.get()
    }

    fn discovered_count(&self) -> usize {
        self.discovered_count.get()
    }

    fn mirror_stage(&self, stage: &DiscoveryStage) {
        if !self.mirror_progress {
            return;
        }

        match stage {
            DiscoveryStage::Restoring => {
                eprintln!("{}", StartupStage::RestoringTests);
            }
            DiscoveryStage::Building => {
                eprintln!("{}", StartupStage::BuildingTests);
            }
            DiscoveryStage::OutputLine { step, stream, line } if *step == "build" => {
                eprintln!(
                    "{}",
                    StartupStage::BuildOutputLine {
                        stream: *stream,
                        line: line.clone(),
                    }
                );
            }
            DiscoveryStage::ListingTests { dll_path } => {
                eprintln!(
                    "{}",
                    StartupStage::ListingTests {
                        dll_path: dll_path.clone(),
                    }
                );
            }
            DiscoveryStage::Finished { test_count } => {
                eprintln!("Found {test_count} tests");
            }
            DiscoveryStage::Failed { message, .. } => {
                eprintln!(
                    "{}",
                    StartupStage::Failed {
                        message: message.clone(),
                    }
                );
            }
            DiscoveryStage::DiscoveredTests { .. } | DiscoveryStage::CommandExecuted { .. } => {}
            DiscoveryStage::OutputLine { .. } => {}
        }
    }
}

impl DiscoveryReporter for ChannelDiscoveryReporter {
    fn report(&self, stage: DiscoveryStage) {
        self.mirror_stage(&stage);

        match &stage {
            DiscoveryStage::DiscoveredTests { test_names } => {
                self.saw_batch.set(true);
                self.discovered_count
                    .set(self.discovered_count.get() + test_names.len());
            }
            DiscoveryStage::Finished { test_count } => {
                self.saw_terminal_stage.set(true);
                self.discovered_count.set(*test_count);
            }
            DiscoveryStage::Failed { .. } => {
                self.saw_terminal_stage.set(true);
            }
            _ => {}
        }

        let _ = self.sender.send(stage);
    }
}
