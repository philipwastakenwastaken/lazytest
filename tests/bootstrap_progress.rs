use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use lazytest::error::{LazyTestError, Result};
use lazytest::runner::TestClient;
use lazytest::runner::discovery::ProjectInfo;
use lazytest::tui::bootstrap::{
    self, BootstrapClient, BootstrapDeps, StartupReporter, StartupStage,
};

#[derive(Clone, Default)]
struct TrackingReporter {
    stages: Arc<Mutex<Vec<StartupStage>>>,
    project_stage_seen: Arc<AtomicBool>,
    discover_stage_seen: Arc<AtomicBool>,
}

impl TrackingReporter {
    fn stages(&self) -> Vec<StartupStage> {
        self.stages.lock().unwrap().clone()
    }
}

impl StartupReporter for TrackingReporter {
    fn report(&self, stage: StartupStage) {
        match &stage {
            StartupStage::DiscoveringProject => {
                self.project_stage_seen.store(true, Ordering::SeqCst);
            }
            StartupStage::DiscoveringTests => {
                self.discover_stage_seen.store(true, Ordering::SeqCst);
            }
            _ => {}
        }

        self.stages.lock().unwrap().push(stage);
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

#[derive(Clone)]
struct ScriptedClient {
    run_dir: PathBuf,
    discover_result: Arc<Mutex<Option<Result<Vec<String>>>>>,
    discover_gate: Option<BlockGate>,
    discover_stage_seen: Arc<AtomicBool>,
}

impl TestClient for ScriptedClient {
    fn discover_tests(&self) -> Result<Vec<String>> {
        assert!(
            self.discover_stage_seen.load(Ordering::SeqCst),
            "discover_tests() ran before the DiscoveringTests stage was reported"
        );

        if let Some(gate) = &self.discover_gate {
            gate.enter_and_wait();
        }

        self.discover_result
            .lock()
            .unwrap()
            .take()
            .expect("expected scripted discover_tests result")
    }

    fn run_tests(&self, _filter: Option<&str>) -> Result<String> {
        unreachable!("bootstrap progress tests never run tests")
    }
}

impl BootstrapClient for ScriptedClient {
    fn run_dir(&self) -> &Path {
        &self.run_dir
    }
}

struct ScriptedBootstrapDeps {
    project_result: Mutex<Option<Result<ProjectInfo>>>,
    project_gate: Option<BlockGate>,
    project_stage_seen: Arc<AtomicBool>,
    discover_result: Arc<Mutex<Option<Result<Vec<String>>>>>,
    discover_gate: Option<BlockGate>,
    discover_stage_seen: Arc<AtomicBool>,
}

impl ScriptedBootstrapDeps {
    fn project(reporter: &TrackingReporter, discover_result: Result<Vec<String>>) -> Self {
        Self {
            project_result: Mutex::new(Some(Ok(ProjectInfo::Project {
                csproj_path: PathBuf::from("/workspace/App.Tests.csproj"),
            }))),
            project_gate: None,
            project_stage_seen: Arc::clone(&reporter.project_stage_seen),
            discover_result: Arc::new(Mutex::new(Some(discover_result))),
            discover_gate: None,
            discover_stage_seen: Arc::clone(&reporter.discover_stage_seen),
        }
    }

    fn project_error(reporter: &TrackingReporter, error: LazyTestError) -> Self {
        Self {
            project_result: Mutex::new(Some(Err(error))),
            project_gate: None,
            project_stage_seen: Arc::clone(&reporter.project_stage_seen),
            discover_result: Arc::new(Mutex::new(None)),
            discover_gate: None,
            discover_stage_seen: Arc::clone(&reporter.discover_stage_seen),
        }
    }

    fn with_project_gate(mut self, gate: BlockGate) -> Self {
        self.project_gate = Some(gate);
        self
    }

    fn with_discover_gate(mut self, gate: BlockGate) -> Self {
        self.discover_gate = Some(gate);
        self
    }
}

impl BootstrapDeps for ScriptedBootstrapDeps {
    type Client = ScriptedClient;

    fn discover_project(&self, _cwd: &Path) -> Result<ProjectInfo> {
        assert!(
            self.project_stage_seen.load(Ordering::SeqCst),
            "discover_project() ran before the DiscoveringProject stage was reported"
        );

        if let Some(gate) = &self.project_gate {
            gate.enter_and_wait();
        }

        self.project_result
            .lock()
            .unwrap()
            .take()
            .expect("expected scripted project discovery result")
    }

    fn client_from_project(&self, csproj_path: &Path) -> Self::Client {
        ScriptedClient {
            run_dir: csproj_path
                .parent()
                .expect("project path should have parent")
                .to_path_buf(),
            discover_result: Arc::clone(&self.discover_result),
            discover_gate: self.discover_gate.clone(),
            discover_stage_seen: Arc::clone(&self.discover_stage_seen),
        }
    }

    fn client_from_solution(&self, sln_path: &Path, _test_projects: &[PathBuf]) -> Self::Client {
        ScriptedClient {
            run_dir: sln_path
                .parent()
                .expect("solution path should have parent")
                .to_path_buf(),
            discover_result: Arc::clone(&self.discover_result),
            discover_gate: self.discover_gate.clone(),
            discover_stage_seen: Arc::clone(&self.discover_stage_seen),
        }
    }
}

#[test]
fn bootstrap_reports_discovering_project_before_project_discovery() {
    let reporter = TrackingReporter::default();
    let gate = BlockGate::new();
    let deps = ScriptedBootstrapDeps::project(&reporter, Ok(vec!["A.Test1".to_string()]))
        .with_project_gate(gate.clone());
    let worker_reporter = reporter.clone();

    let handle = thread::spawn(move || {
        bootstrap::bootstrap_app_with_reporter(Path::new("/workspace"), &deps, &worker_reporter)
            .map(|loaded| loaded.test_count)
    });

    assert!(
        gate.wait_until_entered(Duration::from_secs(1)),
        "bootstrap never entered the blocking project-discovery step"
    );
    assert_eq!(reporter.stages(), vec![StartupStage::DiscoveringProject]);

    gate.release();
    let test_count = handle.join().unwrap().unwrap();
    assert_eq!(test_count, 1);
}

#[test]
fn bootstrap_reports_discovering_tests_before_test_discovery() {
    let reporter = TrackingReporter::default();
    let gate = BlockGate::new();
    let deps = ScriptedBootstrapDeps::project(&reporter, Ok(vec!["A.Test1".to_string()]))
        .with_discover_gate(gate.clone());
    let worker_reporter = reporter.clone();

    let handle = thread::spawn(move || {
        bootstrap::bootstrap_app_with_reporter(Path::new("/workspace"), &deps, &worker_reporter)
            .map(|loaded| loaded.test_count)
    });

    assert!(
        gate.wait_until_entered(Duration::from_secs(1)),
        "bootstrap never entered the blocking test-discovery step"
    );
    assert_eq!(
        reporter.stages(),
        vec![
            StartupStage::DiscoveringProject,
            StartupStage::DiscoveringTests
        ]
    );

    gate.release();
    let test_count = handle.join().unwrap().unwrap();
    assert_eq!(test_count, 1);
}

#[test]
fn bootstrap_reports_ready_after_successful_startup() {
    let reporter = TrackingReporter::default();
    let deps = ScriptedBootstrapDeps::project(
        &reporter,
        Ok(vec!["A.Test1".to_string(), "B.Test2".to_string()]),
    );

    let loaded =
        bootstrap::bootstrap_app_with_reporter(Path::new("/workspace"), &deps, &reporter).unwrap();

    assert_eq!(loaded.test_count, 2);
    assert_eq!(
        reporter.stages(),
        vec![
            StartupStage::DiscoveringProject,
            StartupStage::DiscoveringTests,
            StartupStage::Ready { test_count: 2 },
        ]
    );
}

#[test]
fn bootstrap_reports_failed_stage_on_test_discovery_error() {
    let reporter = TrackingReporter::default();
    let error = LazyTestError::DotnetFailed {
        message: "boom".to_string(),
    };
    let error_message = error.to_string();
    let deps = ScriptedBootstrapDeps::project(&reporter, Err(error));

    let result = bootstrap::bootstrap_app_with_reporter(Path::new("/workspace"), &deps, &reporter);

    assert!(matches!(result, Err(LazyTestError::DotnetFailed { .. })));
    assert_eq!(
        reporter.stages(),
        vec![
            StartupStage::DiscoveringProject,
            StartupStage::DiscoveringTests,
            StartupStage::Failed {
                message: error_message
            },
        ]
    );
}

#[test]
fn bootstrap_reports_failed_stage_on_project_discovery_error() {
    let reporter = TrackingReporter::default();
    let error = LazyTestError::NoProjectFound("nothing found".to_string());
    let error_message = error.to_string();
    let deps = ScriptedBootstrapDeps::project_error(&reporter, error);

    let result = bootstrap::bootstrap_app_with_reporter(Path::new("/workspace"), &deps, &reporter);

    assert!(matches!(result, Err(LazyTestError::NoProjectFound(_))));
    assert_eq!(
        reporter.stages(),
        vec![
            StartupStage::DiscoveringProject,
            StartupStage::Failed {
                message: error_message
            },
        ]
    );
}

#[test]
fn streaming_bootstrap_returns_before_background_discovery_completes() {
    let reporter = TrackingReporter::default();
    let gate = BlockGate::new();
    let deps = ScriptedBootstrapDeps::project(&reporter, Ok(vec!["A.Test1".to_string()]))
        .with_discover_gate(gate.clone());

    let mut loaded =
        bootstrap::bootstrap_streaming_app_with_reporter(Path::new("/workspace"), &deps, &reporter)
            .unwrap();

    assert!(loaded.app.discovery_in_progress);
    assert!(
        gate.wait_until_entered(Duration::from_secs(1)),
        "streaming bootstrap never entered the background discovery step"
    );
    assert_eq!(
        reporter.stages(),
        vec![
            StartupStage::DiscoveringProject,
            StartupStage::DiscoveringTests,
        ]
    );

    gate.release();
    for _ in 0..100 {
        loaded.app.poll_discovery_events();
        if !loaded.app.discovery_in_progress {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }

    assert!(!loaded.app.discovery_in_progress);
    assert_eq!(loaded.app.status_message.as_deref(), Some("Found 1 tests"));
    assert_eq!(
        loaded
            .app
            .visible
            .iter()
            .map(|node| node.fqn.as_str())
            .collect::<Vec<_>>(),
        vec!["A.Test1"]
    );
}
