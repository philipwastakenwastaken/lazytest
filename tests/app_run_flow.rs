use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;

use lazytest::domain::{TestEvent, TestNode, TestStatus};
use lazytest::runner::TestRunHandle;
use lazytest::tui::app::{App, TestRunStarter};
use lazytest::tui::clipboard::Clipboard;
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

#[derive(Default)]
struct ScriptedClipboard {
    copies: RefCell<Vec<String>>,
    next_error: RefCell<Option<String>>,
}

impl ScriptedClipboard {
    fn fail_next(&self, message: impl Into<String>) {
        *self.next_error.borrow_mut() = Some(message.into());
    }
}

impl Clipboard for ScriptedClipboard {
    fn copy_text(&self, text: &str) -> Result<(), String> {
        if let Some(message) = self.next_error.borrow_mut().take() {
            return Err(message);
        }

        self.copies.borrow_mut().push(text.to_string());
        Ok(())
    }
}

fn test_app(starter: Rc<dyn TestRunStarter>) -> App {
    test_app_with_clipboard(starter, Rc::new(ScriptedClipboard::default()))
}

fn test_app_with_clipboard(starter: Rc<dyn TestRunStarter>, clipboard: Rc<dyn Clipboard>) -> App {
    let names = vec![
        "A.B.Test1".to_string(),
        "A.B.Test2".to_string(),
        "A.C.Test3".to_string(),
        "D.Test4".to_string(),
    ];
    let tree = TestNode::new(&names).compress();
    App::with_services(tree, PathBuf::from("/tmp/project"), starter, clipboard)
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

#[test]
fn copy_output_uses_the_full_current_output_buffer() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let clipboard = Rc::new(ScriptedClipboard::default());
    let mut app = test_app_with_clipboard(starter.clone(), clipboard.clone());

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);
    starter.send(TestEvent::OutputLine("starting run".to_string()));
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test1".to_string(),
        passed: true,
        duration_ms: 42,
    });
    starter.send(TestEvent::Finished);
    app.poll_test_events();

    app.handle_action(Action::OpenCopyPopup);
    assert!(app.is_copy_popup_open());
    app.handle_popup_action(lazytest::tui::keys::PopupAction::CopyOutput);

    let expected_output = [
        "Running tests: A.B",
        "",
        "starting run",
        "  ✓ A.B.Test1 (42ms)",
        "",
        "Test run finished.",
    ]
    .join("\n");
    let copies = clipboard.copies.borrow();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0], expected_output);
    assert_eq!(
        app.status_message.as_deref(),
        Some("Copied output to clipboard")
    );
}

#[test]
fn copy_output_uses_the_selected_node_view_when_toggled() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let clipboard = Rc::new(ScriptedClipboard::default());
    let mut app = test_app_with_clipboard(starter.clone(), clipboard.clone());

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);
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
    starter.send(TestEvent::OutputLine(
        "  Failed A.B.Test2 [7 ms]".to_string(),
    ));
    starter.send(TestEvent::OutputLine("Error Message:".to_string()));
    starter.send(TestEvent::OutputLine(
        "  Expected true but was false".to_string(),
    ));
    starter.send(TestEvent::OutputLine("shared line".to_string()));
    app.poll_test_events();

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B.Test2");

    app.handle_action(Action::ToggleOutputScope);
    assert_eq!(
        app.displayed_output_lines(),
        &[
            "  ✗ A.B.Test2 (7ms)".to_string(),
            "Error Message:".to_string(),
            "  Expected true but was false".to_string(),
        ]
    );

    app.handle_action(Action::OpenCopyPopup);
    app.handle_popup_action(lazytest::tui::keys::PopupAction::CopyOutput);

    let expected_output = [
        "  ✗ A.B.Test2 (7ms)",
        "Error Message:",
        "  Expected true but was false",
    ]
    .join("\n");
    let copies = clipboard.copies.borrow();
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0], expected_output);
    assert_eq!(
        app.status_message.as_deref(),
        Some("Copied output to clipboard")
    );
}

#[test]
fn copy_output_failure_keeps_output_visible_and_reports_error() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let clipboard = Rc::new(ScriptedClipboard::default());
    clipboard.fail_next("clipboard unavailable");
    let mut app = test_app_with_clipboard(starter, clipboard);
    app.output_lines = vec!["failure details".to_string()];

    app.handle_popup_action(lazytest::tui::keys::PopupAction::CopyOutput);

    assert_eq!(app.output_lines, vec!["failure details".to_string()]);
    assert_eq!(
        app.status_message.as_deref(),
        Some("Failed to copy output: clipboard unavailable")
    );
}

#[test]
fn stale_running_tests_reset_to_not_run_on_finished() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let mut app = test_app(starter.clone());

    // Expand A, select A.B namespace (contains Test1 and Test2)
    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);

    // Both tests marked Running
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Running);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Running);

    // Only Test1 reports back — Test2 gets no result (simulates missing output)
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test1".to_string(),
        passed: true,
        duration_ms: 10,
    });
    starter.send(TestEvent::Finished);
    app.poll_test_events();

    // Test1 passed, Test2 should be reset to NotRun (not stuck at Running)
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Passed);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::NotRun);
    assert!(!app.running);
}

#[test]
fn all_passed_namespace_shows_passed_status() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let mut app = test_app(starter.clone());

    // Expand A, select A.B namespace
    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);

    // Both tests pass
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test1".to_string(),
        passed: true,
        duration_ms: 5,
    });
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test2".to_string(),
        passed: true,
        duration_ms: 3,
    });
    starter.send(TestEvent::Finished);
    app.poll_test_events();

    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Passed);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Passed);
    assert_eq!(
        app.tree.find("A.B").unwrap().aggregate_status(),
        TestStatus::Passed
    );
    assert!(!app.running);
}

#[test]
fn marked_run_processes_mixed_namespace_and_leaf_marks() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let mut app = test_app(starter.clone());

    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");
    app.handle_action(Action::ToggleMark);

    app.handle_action(Action::GoBottom);
    assert_eq!(app.visible[app.cursor].fqn, "D.Test4");
    app.handle_action(Action::ToggleMark);

    app.handle_action(Action::RunMarked);

    assert!(app.running);
    assert_eq!(
        starter.last_request().filter.as_deref(),
        Some(
            "FullyQualifiedName=A.B.Test1|FullyQualifiedName=A.B.Test2|FullyQualifiedName=D.Test4"
        )
    );
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Running);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Running);
    assert_eq!(status(&app, "D.Test4"), TestStatus::Running);
    assert_eq!(
        app.output_lines,
        vec!["Running 3 marked tests".to_string(), String::new()]
    );

    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test1".to_string(),
        passed: true,
        duration_ms: 5,
    });
    starter.send(TestEvent::TestResult {
        fqn: "A.B.Test2".to_string(),
        passed: true,
        duration_ms: 7,
    });
    starter.send(TestEvent::TestResult {
        fqn: "D.Test4".to_string(),
        passed: false,
        duration_ms: 9,
    });
    starter.send(TestEvent::Finished);
    app.poll_test_events();

    assert!(!app.running);
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Passed);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Passed);
    assert_eq!(status(&app, "D.Test4"), TestStatus::Failed);
}

#[test]
fn disconnected_channel_resets_running_tests() {
    let starter = Rc::new(ScriptedTestRunStarter::default());
    let mut app = test_app(starter.clone());

    // Expand A, select A.B namespace
    app.handle_action(Action::ToggleExpand);
    app.handle_action(Action::MoveDown);
    assert_eq!(app.visible[app.cursor].fqn, "A.B");

    app.handle_action(Action::RunTests);
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::Running);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::Running);

    // Drop the sender without sending Finished (simulates process crash)
    drop(starter.sender.borrow_mut().take());

    app.poll_test_events();

    // Tests should be reset to NotRun, not stuck at Running
    assert_eq!(status(&app, "A.B.Test1"), TestStatus::NotRun);
    assert_eq!(status(&app, "A.B.Test2"), TestStatus::NotRun);
    assert!(!app.running);
}
