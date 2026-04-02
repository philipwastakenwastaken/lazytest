use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use lazytest::domain::{TestEvent, TestNode, TestStatus};
use lazytest::runner::TestRunHandle;
use lazytest::tui::app::{App, TestRunStarter};
use lazytest::tui::keys::Action;

#[derive(Debug, Clone, PartialEq, Eq)]
struct StartRequest {
    project_dir: PathBuf,
    filter: Option<String>,
}

#[derive(Default)]
struct ScriptedTestRunStarter {
    requests: RefCell<Vec<StartRequest>>,
    next_error: RefCell<Option<String>>,
    sender: RefCell<Option<mpsc::Sender<TestEvent>>>,
}

impl ScriptedTestRunStarter {
    fn fail_next(&self, message: impl Into<String>) {
        *self.next_error.borrow_mut() = Some(message.into());
    }

    fn last_request(&self) -> StartRequest {
        self.requests
            .borrow()
            .last()
            .cloned()
            .expect("expected test run request")
    }

    fn send(&self, event: TestEvent) {
        self.sender
            .borrow()
            .as_ref()
            .expect("expected active test run sender")
            .send(event)
            .unwrap();
    }
}

impl TestRunStarter for ScriptedTestRunStarter {
    fn start(&self, project_dir: PathBuf, filter: Option<String>) -> io::Result<TestRunHandle> {
        self.requests.borrow_mut().push(StartRequest {
            project_dir,
            filter,
        });

        if let Some(message) = self.next_error.borrow_mut().take() {
            return Err(io::Error::other(message));
        }

        let (tx, rx) = mpsc::channel();
        *self.sender.borrow_mut() = Some(tx);
        Ok(TestRunHandle::new(rx))
    }
}

fn test_app(starter: Rc<dyn TestRunStarter>) -> App {
    let names = vec![
        "A.B.Test1".to_string(),
        "A.B.Test2".to_string(),
        "A.C.Test3".to_string(),
        "D.Test4".to_string(),
    ];
    let tree = TestNode::new(&names).compress();
    App::with_test_run_starter(tree, PathBuf::from("/tmp/project"), starter)
}

fn status(app: &App, fqn: &str) -> TestStatus {
    app.tree
        .find(fqn)
        .unwrap_or_else(|| panic!("missing node {fqn}"))
        .aggregate_status()
}

#[test]
fn namespace_run_processes_streamed_events_through_app() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let mut app = test_app(starter.clone());

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);

    assert!(app.running);
    assert_eq!(
        starter.last_request().project_dir,
        PathBuf::from("/tmp/project")
    );
    assert_eq!(
        starter.last_request().filter.as_deref(),
        Some("FullyQualifiedName~A.B")
    );
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Running);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Running);
    assert_eq!(status(&app, "A.C.Test3"), TestStatus::NotRun);
    assert_eq!(
        app.output_lines,
        vec!["Running tests: A.B".to_string(), String::new()]
    );

    starter.send(TestEvent::OutputLine("starting run".to_string()));
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test1".to_string(),
        passed: true,
        duration_ms: 42,
    });
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test2".to_string(),
        passed: false,
        duration_ms: 7,
    });

    app.poll_test_events();

    assert!(app.running);
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Passed);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Failed);
    assert_eq!(
        app.tree
            .find("A.B")
            .expect("missing namespace")
            .aggregate_status(),
        TestStatus::Failed
    );
    assert!(app.output_lines.iter().any(|line| line == "starting run"));
    assert!(
        app.output_lines
            .iter()
            .any(|line| line == "  ✓ A.B.Test1 (42ms)")
    );
    assert!(
        app.output_lines
            .iter()
            .any(|line| line == "  ✗ A.B.Test2 (7ms)")
    );

    starter.send(TestEvent::Finished);
    app.poll_test_events();

    assert!(!app.running);
    assert_eq!(
        app.output_lines.last().map(String::as_str),
        Some("Test run finished.")
    );
}

#[test]
fn start_failure_preserves_existing_statuses_and_reports_error() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    starter.fail_next("boom");

    let mut app = test_app(starter.clone());
    app.tree.set_status("A.B.Test1", TestStatus::Passed);
    app.tree.set_status("A.B.Test2", TestStatus::Failed);

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);

    assert!(!app.running);
    assert_eq!(
        starter.last_request().filter.as_deref(),
        Some("FullyQualifiedName~A.B")
    );
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Passed);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Failed);
    assert_eq!(
        app.output_lines,
        vec!["Failed to start tests for A.B: boom".to_string()]
    );
}
