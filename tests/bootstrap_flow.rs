use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use lazytest::error::{LazyTestError, Result};
use lazytest::runner::TestClient;
use lazytest::runner::discovery::ProjectInfo;
use lazytest::tui::bootstrap::{self, BootstrapClient, BootstrapDeps};

#[derive(Debug, Clone, PartialEq, Eq)]
enum FactoryCall {
    Project(PathBuf),
    Solution {
        path: PathBuf,
        test_projects: Vec<PathBuf>,
    },
}

#[derive(Clone)]
struct FakeClient {
    run_dir: PathBuf,
    discoveries: Rc<RefCell<VecDeque<Result<Vec<String>>>>>,
}

impl TestClient for FakeClient {
    fn discover_tests(&self) -> Result<Vec<String>> {
        self.discoveries
            .borrow_mut()
            .pop_front()
            .expect("expected scripted discovery result")
    }

    fn run_tests(&self, _filter: Option<&str>) -> Result<String> {
        unreachable!("bootstrap tests never run tests")
    }
}

impl BootstrapClient for FakeClient {
    fn run_dir(&self) -> &Path {
        &self.run_dir
    }
}

struct FakeBootstrapDeps {
    discovery_result: RefCell<Option<Result<ProjectInfo>>>,
    factory_calls: RefCell<Vec<FactoryCall>>,
    discoveries: Rc<RefCell<VecDeque<Result<Vec<String>>>>>,
}

impl FakeBootstrapDeps {
    fn project(project_path: PathBuf, discoveries: Vec<Result<Vec<String>>>) -> Self {
        Self {
            discovery_result: RefCell::new(Some(Ok(ProjectInfo::Project {
                csproj_path: project_path,
            }))),
            factory_calls: RefCell::new(Vec::new()),
            discoveries: Rc::new(RefCell::new(discoveries.into())),
        }
    }

    fn solution(
        solution_path: PathBuf,
        test_projects: Vec<PathBuf>,
        discoveries: Vec<Result<Vec<String>>>,
    ) -> Self {
        Self {
            discovery_result: RefCell::new(Some(Ok(ProjectInfo::Solution {
                path: solution_path,
                test_projects,
            }))),
            factory_calls: RefCell::new(Vec::new()),
            discoveries: Rc::new(RefCell::new(discoveries.into())),
        }
    }

    fn discovery_error(error: LazyTestError) -> Self {
        Self {
            discovery_result: RefCell::new(Some(Err(error))),
            factory_calls: RefCell::new(Vec::new()),
            discoveries: Rc::new(RefCell::new(VecDeque::new())),
        }
    }
}

impl BootstrapDeps for FakeBootstrapDeps {
    type Client = FakeClient;

    fn discover_project(&self, _cwd: &Path) -> Result<ProjectInfo> {
        self.discovery_result
            .borrow_mut()
            .take()
            .expect("expected scripted discovery result")
    }

    fn client_from_project(&self, csproj_path: &Path) -> Self::Client {
        self.factory_calls
            .borrow_mut()
            .push(FactoryCall::Project(csproj_path.to_path_buf()));
        FakeClient {
            run_dir: csproj_path
                .parent()
                .expect("project path should have parent")
                .to_path_buf(),
            discoveries: Rc::clone(&self.discoveries),
        }
    }

    fn client_from_solution(&self, sln_path: &Path, test_projects: &[PathBuf]) -> Self::Client {
        self.factory_calls.borrow_mut().push(FactoryCall::Solution {
            path: sln_path.to_path_buf(),
            test_projects: test_projects.to_vec(),
        });
        FakeClient {
            run_dir: sln_path
                .parent()
                .expect("solution path should have parent")
                .to_path_buf(),
            discoveries: Rc::clone(&self.discoveries),
        }
    }
}

fn visible_fqns(app: &lazytest::tui::app::App) -> Vec<String> {
    app.visible.iter().map(|node| node.fqn.clone()).collect()
}

#[test]
fn bootstrap_project_builds_app_and_expands_root_namespaces() {
    let project_path = PathBuf::from("/workspace/tests/App.Tests/App.Tests.csproj");
    let deps = FakeBootstrapDeps::project(
        project_path.clone(),
        vec![Ok(vec![
            "A.B.Test1".to_string(),
            "A.C.Test2".to_string(),
            "D.Test3".to_string(),
        ])],
    );

    let loaded = bootstrap::bootstrap_app(Path::new("/workspace"), &deps).unwrap();

    assert_eq!(
        deps.factory_calls.borrow().as_slice(),
        &[FactoryCall::Project(project_path)]
    );
    assert_eq!(loaded.test_count, 3);
    assert_eq!(
        loaded.app.project_dir,
        PathBuf::from("/workspace/tests/App.Tests")
    );
    assert!(loaded.app.expanded.contains("A"));
    assert_eq!(
        visible_fqns(&loaded.app),
        vec![
            "A".to_string(),
            "A.B.Test1".to_string(),
            "A.C.Test2".to_string(),
            "D.Test3".to_string(),
        ]
    );
}

#[test]
fn bootstrap_solution_uses_solution_client_path() {
    let solution_path = PathBuf::from("/workspace/MyApp.sln");
    let test_projects = vec![
        PathBuf::from("/workspace/tests/Core.Test/Core.Test.csproj"),
        PathBuf::from("/workspace/tests/Api.Test/Api.Test.csproj"),
    ];
    let deps = FakeBootstrapDeps::solution(
        solution_path.clone(),
        test_projects.clone(),
        vec![Ok(vec![
            "Suite.Auth.Login".to_string(),
            "Suite.Payments.Checkout".to_string(),
        ])],
    );

    let loaded = bootstrap::bootstrap_app(Path::new("/workspace"), &deps).unwrap();

    assert_eq!(
        deps.factory_calls.borrow().as_slice(),
        &[FactoryCall::Solution {
            path: solution_path.clone(),
            test_projects: test_projects.clone(),
        }]
    );
    assert!(matches!(
        loaded.project_info,
        ProjectInfo::Solution {
            path,
            test_projects: projects,
        } if path == solution_path && projects == test_projects
    ));
    assert_eq!(loaded.app.project_dir, PathBuf::from("/workspace"));
    assert!(loaded.app.expanded.contains("Suite"));
}

#[test]
fn bootstrap_propagates_discovery_errors_without_building_client() {
    let deps = FakeBootstrapDeps::discovery_error(LazyTestError::NoProjectFound(
        "nothing found".to_string(),
    ));

    let result = bootstrap::bootstrap_app(Path::new("/workspace"), &deps);

    assert!(matches!(result, Err(LazyTestError::NoProjectFound(_))));
    assert!(deps.factory_calls.borrow().is_empty());
}

#[test]
fn rediscover_replaces_tree_and_reexpands_new_root_namespaces() {
    let project_path = PathBuf::from("/workspace/tests/App.Tests/App.Tests.csproj");
    let deps = FakeBootstrapDeps::project(
        project_path,
        vec![
            Ok(vec!["A.B.Test1".to_string(), "A.C.Test2".to_string()]),
            Ok(vec!["Z.B.Test3".to_string(), "Z.C.Test4".to_string()]),
        ],
    );

    let mut loaded = bootstrap::bootstrap_app(Path::new("/workspace"), &deps).unwrap();
    assert!(loaded.app.expanded.contains("A"));

    let count = bootstrap::rediscover_app(&mut loaded.app, &loaded.client).unwrap();

    assert_eq!(count, 2);
    assert!(!loaded.app.expanded.contains("A"));
    assert!(loaded.app.expanded.contains("Z"));
    assert_eq!(
        visible_fqns(&loaded.app),
        vec![
            "Z".to_string(),
            "Z.B.Test3".to_string(),
            "Z.C.Test4".to_string(),
        ]
    );
}
