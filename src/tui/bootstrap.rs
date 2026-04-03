//! Startup and rediscover orchestration for the TUI application.
//!
//! This keeps terminal lifecycle in `main`, while moving project discovery,
//! client selection, test discovery, and root-expansion behavior into a small
//! module that can be integration-tested without a real terminal or `dotnet`.

use std::cell::RefCell;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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

/// Discover the current project, create the appropriate client, and build the initial app.
pub fn bootstrap_app<D: BootstrapDeps>(cwd: &Path, deps: &D) -> Result<BootstrappedApp<D::Client>> {
    let reporter = SilentStartupReporter;
    bootstrap_app_with_reporter(cwd, deps, &reporter)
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

/// Re-discover tests and replace the app tree, re-expanding root namespaces.
pub fn rediscover_app<C: BootstrapClient>(app: &mut App, client: &C) -> Result<usize> {
    let reporter = CommandCollectingReporter::new();
    let test_names = client.discover_tests_with_reporter(&reporter)?;
    app.command_log.extend(reporter.into_commands());
    install_test_tree(app, &test_names);
    Ok(test_names.len())
}

/// Build a new app from discovered test names and expand all root namespaces.
pub fn app_from_test_names(
    project_dir: PathBuf,
    test_names: &[String],
    dotnet_launcher: Option<DotnetLauncher>,
) -> App {
    let tree = TestNode::new(test_names).compress();
    let mut app = if let Some(launcher) = dotnet_launcher {
        App::with_dotnet_launcher(tree, project_dir, launcher)
    } else {
        App::new(tree, project_dir)
    };
    expand_root_namespaces(&mut app);
    app
}

fn install_test_tree(app: &mut App, test_names: &[String]) {
    app.tree = TestNode::new(test_names).compress();
    app.expanded.clear();
    expand_root_namespaces(app);
}

fn expand_root_namespaces(app: &mut App) {
    app.refresh_visible();
    let root_namespaces: Vec<String> = app
        .visible
        .iter()
        .filter(|node| !node.is_leaf)
        .map(|node| node.fqn.clone())
        .collect();
    app.expanded.extend(root_namespaces);
    app.refresh_visible();
}

fn report_startup_failure(reporter: &dyn StartupReporter, err: &LazyTestError) {
    reporter.report(StartupStage::Failed {
        message: err.to_string(),
    });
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
