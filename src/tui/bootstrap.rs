//! Startup and rediscover orchestration for the TUI application.
//!
//! This keeps terminal lifecycle in `main`, while moving project discovery,
//! client selection, test discovery, and root-expansion behavior into a small
//! module that can be integration-tested without a real terminal or `dotnet`.

use std::path::{Path, PathBuf};

use crate::domain::TestNode;
use crate::error::Result;
use crate::runner::discovery::{self, ProjectInfo};
use crate::runner::{DotnetClient, TestClient};

use super::app::App;

/// A test client that can also report the directory used for test execution.
pub trait BootstrapClient: TestClient {
    /// Directory used for `dotnet test` execution.
    fn run_dir(&self) -> &Path;
}

impl BootstrapClient for DotnetClient {
    fn run_dir(&self) -> &Path {
        self.run_dir()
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
    let project_info = deps.discover_project(cwd)?;
    let client = match &project_info {
        ProjectInfo::Project { csproj_path } => deps.client_from_project(csproj_path),
        ProjectInfo::Solution {
            path,
            test_projects,
        } => deps.client_from_solution(path, test_projects),
    };

    let test_names = client.discover_tests()?;
    let test_count = test_names.len();
    let app = app_from_test_names(client.run_dir().to_path_buf(), &test_names);

    Ok(BootstrappedApp {
        project_info,
        client,
        app,
        test_count,
    })
}

/// Re-discover tests and replace the app tree, re-expanding root namespaces.
pub fn rediscover_app<C: BootstrapClient>(app: &mut App, client: &C) -> Result<usize> {
    let test_names = client.discover_tests()?;
    install_test_tree(app, &test_names);
    Ok(test_names.len())
}

/// Build a new app from discovered test names and expand all root namespaces.
pub fn app_from_test_names(project_dir: PathBuf, test_names: &[String]) -> App {
    let tree = TestNode::new(test_names).compress();
    let mut app = App::new(tree, project_dir);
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
