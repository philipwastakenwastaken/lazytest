//! Application state machine.
//!
//! The [`App`] struct holds all mutable state for the TUI: the test tree,
//! which nodes are expanded, the cursor position, output buffer, and the
//! currently running test process (if any).

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc;
use std::thread::JoinHandle;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::domain::test_node::FlatNode;
use crate::domain::{TestEvent, TestNode, TestStatus};
use crate::runner::dotnet::{DiscoveryStage, OutputStream};
use crate::runner::launcher::DotnetLauncher;
use crate::runner::output_parser;
use crate::runner::{self, TestRunHandle};
use crate::tui::clipboard::{Clipboard, SystemClipboard};
use crate::tui::keys::{Action, HelpPopupAction, PopupAction};
use crate::tui::widgets::scroll;
use crate::tui::{pane_at_position, pane_inner_area, tree_row_at_position};

/// Starts a test run and returns a stream of [`TestEvent`]s for the app to consume.
pub trait TestRunStarter {
    /// Start a new test run for the given project directory and optional filter.
    fn start(&self, project_dir: PathBuf, filter: Option<String>) -> io::Result<TestRunHandle>;
}

struct AsyncTestRunStarter {
    launcher: DotnetLauncher,
}

impl AsyncTestRunStarter {
    fn new(launcher: DotnetLauncher) -> Self {
        Self { launcher }
    }
}

impl Default for AsyncTestRunStarter {
    fn default() -> Self {
        Self::new(DotnetLauncher::inherited_path())
    }
}

impl TestRunStarter for AsyncTestRunStarter {
    fn start(&self, project_dir: PathBuf, filter: Option<String>) -> io::Result<TestRunHandle> {
        runner::async_runner::run_tests_async(project_dir, filter, self.launcher.clone())
    }
}

/// A focusable main pane in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedPane {
    /// The test tree on the left.
    Tree,
    /// The output panel in the upper-right.
    Output,
    /// The command log at the bottom-right.
    CommandLog,
}

impl FocusedPane {
    fn next(self) -> Self {
        match self {
            Self::Tree => Self::Output,
            Self::Output => Self::CommandLog,
            Self::CommandLog => Self::Tree,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Tree => Self::CommandLog,
            Self::Output => Self::Tree,
            Self::CommandLog => Self::Output,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputScope {
    All,
    Selected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveModal {
    Copy,
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AttributedOutputLine {
    fqn: String,
    line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FailureOutputCapture {
    fqn: String,
    saw_detail: bool,
}

/// The main application state.
pub struct App {
    /// The test namespace tree with statuses.
    pub tree: TestNode,
    /// FQNs of currently expanded namespace nodes.
    pub expanded: HashSet<String>,
    /// Index into the flattened visible node list.
    pub cursor: usize,
    /// Cached flattened visible nodes (rebuilt on expand/collapse).
    pub visible: Vec<FlatNode>,
    /// The first visible row in the tree viewport.
    pub tree_scroll: usize,
    /// Lines of test output shown in the right panel.
    pub output_lines: Vec<String>,
    /// Scroll offset for the output panel.
    pub output_scroll: usize,
    /// Which output view is active in the output panel.
    output_scope: OutputScope,
    /// Cached lines for the selected-node output view.
    selected_output_lines: Vec<String>,
    /// Per-test lines that can be correlated confidently.
    attributed_output_lines: Vec<AttributedOutputLine>,
    /// Failed test whose detail block is currently being correlated.
    failure_output_capture: Option<FailureOutputCapture>,
    /// Whether startup discovery is currently running in the background.
    pub discovery_in_progress: bool,
    /// Whether the current tree is fully ready for test execution.
    tests_ready: bool,
    /// Whether tests are currently running.
    pub running: bool,
    /// Whether the app should exit.
    pub should_quit: bool,
    /// Path to the test project directory.
    pub project_dir: PathBuf,
    /// Most recent status-bar notice from a user action.
    pub status_message: Option<String>,
    /// Background discovery progress shown in the status bar while startup is loading.
    pub discovery_status: Option<String>,
    /// Shell commands executed by the dotnet client (displayed in the command log panel).
    pub command_log: Vec<String>,
    /// Scroll offset for the command log panel.
    pub command_log_scroll: usize,
    /// Whether the command log should stay pinned to the newest entry.
    pub command_log_follow_tail: bool,
    /// The currently focused main pane.
    pub focused_pane: FocusedPane,
    /// The currently active modal overlay.
    active_modal: Option<ActiveModal>,
    /// The active test-name filter query.
    filter_query: String,
    /// Whether the footer is currently editing the filter query.
    filter_editing: bool,
    /// Whether the tree is narrowed to failed tests and their ancestors.
    failures_only_mode: bool,
    /// FQNs currently marked for multi-select runs.
    marked_fqns: HashSet<String>,
    /// All test names accumulated so far during background discovery.
    discovered_test_names: Vec<String>,
    /// Animation frame for the startup discovery indicator.
    discovery_indicator_frame: usize,
    /// Root namespaces that have already been auto-expanded once.
    known_root_namespaces: HashSet<String>,
    /// Starts new test runs for the selected node.
    test_run_starter: Rc<dyn TestRunStarter>,
    /// Clipboard service used for copying output.
    clipboard: Rc<dyn Clipboard>,
    /// Receiver for startup discovery events from the background bootstrap thread.
    discovery_rx: Option<mpsc::Receiver<DiscoveryStage>>,
    /// Join handle for the startup discovery thread.
    discovery_thread: Option<JoinHandle<()>>,
    /// Join handle for the background test thread.
    test_thread: Option<JoinHandle<()>>,
    /// Receiver for test events from the background runner.
    test_rx: Option<mpsc::Receiver<TestEvent>>,
    /// Exact test FQNs being executed by the current run.
    run_target_fqns: Option<Vec<String>>,
    /// Failed test FQNs from the last completed run.
    last_run_failed_tests: Option<Vec<String>>,
    /// Index of the first test result line (`✓`/`✗`) in `output_lines`.
    first_result_line: Option<usize>,
}

impl App {
    /// Create a new `App` with the given test tree and project directory.
    pub fn new(tree: TestNode, project_dir: PathBuf) -> Self {
        Self::with_services(
            tree,
            project_dir,
            Rc::new(AsyncTestRunStarter::default()),
            Rc::new(SystemClipboard),
        )
    }

    /// Create a new `App` that runs tests with a specific resolved dotnet launcher.
    pub fn with_dotnet_launcher(
        tree: TestNode,
        project_dir: PathBuf,
        launcher: DotnetLauncher,
    ) -> Self {
        Self::with_services(
            tree,
            project_dir,
            Rc::new(AsyncTestRunStarter::new(launcher)),
            Rc::new(SystemClipboard),
        )
    }

    /// Create a new `App` with a custom test-run starter.
    pub fn with_test_run_starter(
        tree: TestNode,
        project_dir: PathBuf,
        test_run_starter: Rc<dyn TestRunStarter>,
    ) -> Self {
        Self::with_services(
            tree,
            project_dir,
            test_run_starter,
            Rc::new(SystemClipboard),
        )
    }

    /// Create a new `App` with custom test-run and clipboard services.
    pub fn with_services(
        tree: TestNode,
        project_dir: PathBuf,
        test_run_starter: Rc<dyn TestRunStarter>,
        clipboard: Rc<dyn Clipboard>,
    ) -> Self {
        let expanded = HashSet::new();
        let visible = tree.flatten_visible(&expanded);
        Self {
            tree,
            expanded,
            cursor: 0,
            visible,
            tree_scroll: 0,
            output_lines: Vec::new(),
            output_scroll: 0,
            output_scope: OutputScope::All,
            selected_output_lines: Vec::new(),
            attributed_output_lines: Vec::new(),
            failure_output_capture: None,
            discovery_in_progress: false,
            tests_ready: true,
            running: false,
            should_quit: false,
            project_dir,
            status_message: None,
            discovery_status: None,
            command_log: Vec::new(),
            command_log_scroll: 0,
            command_log_follow_tail: true,
            focused_pane: FocusedPane::Tree,
            active_modal: None,
            filter_query: String::new(),
            filter_editing: false,
            failures_only_mode: false,
            marked_fqns: HashSet::new(),
            discovered_test_names: Vec::new(),
            discovery_indicator_frame: 0,
            known_root_namespaces: HashSet::new(),
            test_run_starter,
            clipboard,
            discovery_rx: None,
            discovery_thread: None,
            test_thread: None,
            test_rx: None,
            run_target_fqns: None,
            last_run_failed_tests: None,
            first_result_line: None,
        }
    }

    /// Dispatch a user action using a default viewport size.
    ///
    /// This preserves the simple action API for tests and non-rendering callers.
    pub fn handle_action(&mut self, action: Action) {
        self.handle_action_in_area(action, Rect::new(0, 0, 100, 20));
    }

    /// Dispatch a user action to the appropriate handler for a specific terminal area.
    pub fn handle_action_in_area(&mut self, action: Action, area: Rect) {
        self.clear_status_message();
        match action {
            Action::Quit => self.should_quit = true,
            Action::MoveUp => self.move_up_action(area),
            Action::MoveDown => self.move_down_action(area),
            Action::FocusPrev => self.focus_prev(),
            Action::FocusNext => self.focus_next(),
            Action::ToggleExpand => {
                if self.focused_pane == FocusedPane::Tree && !self.has_derived_tree_view() {
                    self.toggle_expand();
                    self.ensure_tree_cursor_visible(area);
                }
            }
            Action::CollapseOrParent => {
                if self.focused_pane == FocusedPane::Tree && !self.has_derived_tree_view() {
                    self.collapse_or_parent();
                    self.ensure_tree_cursor_visible(area);
                }
            }
            Action::RunTests => {
                if self.focused_pane == FocusedPane::Tree {
                    self.run_selected();
                }
            }
            Action::ToggleMark => {
                if self.focused_pane == FocusedPane::Tree {
                    self.toggle_mark();
                }
            }
            Action::RunMarked => {
                if self.focused_pane == FocusedPane::Tree {
                    self.run_marked();
                }
            }
            Action::ToggleFailuresOnly => self.toggle_failures_only(),
            Action::ToggleOutputScope => self.toggle_output_scope(),
            Action::RerunFailed => self.rerun_failed(),
            Action::OpenCopyPopup => self.open_copy_popup(),
            Action::OpenHelpPopup => self.open_help_popup(),
            Action::GoTop => self.go_top_action(area),
            Action::GoBottom => self.go_bottom_action(area),
            Action::PageUp => self.page_up(area),
            Action::PageDown => self.page_down(area),
            Action::Rediscover => {} // handled in main loop
        }
    }

    /// Clear the current status-bar notice.
    pub fn clear_status_message(&mut self) {
        self.status_message = None;
    }

    /// Return whether a non-empty test filter is currently applied.
    pub fn has_active_filter(&self) -> bool {
        !self.filter_query.is_empty()
    }

    /// Return whether the failures-only tree mode is active.
    pub fn failures_only_enabled(&self) -> bool {
        self.failures_only_mode
    }

    /// Return whether the filter footer should currently be visible.
    pub fn is_filter_visible(&self) -> bool {
        self.filter_editing || self.has_active_filter()
    }

    /// Return whether the filter bar is actively editing text.
    pub fn is_filter_editing(&self) -> bool {
        self.filter_editing
    }

    /// Return whether any modal overlay is currently open.
    pub fn has_active_modal(&self) -> bool {
        self.active_modal.is_some()
    }

    /// Return whether the copy popup is currently open.
    pub fn is_copy_popup_open(&self) -> bool {
        self.active_modal == Some(ActiveModal::Copy)
    }

    /// Return whether the help popup is currently open.
    pub fn is_help_popup_open(&self) -> bool {
        self.active_modal == Some(ActiveModal::Help)
    }

    /// Return the current test filter query.
    pub fn filter_query(&self) -> &str {
        &self.filter_query
    }

    /// Return how many rows are currently marked for multi-select.
    pub fn marked_count(&self) -> usize {
        self.marked_fqns.len()
    }

    /// Return the currently marked FQNs.
    pub fn marked_fqns(&self) -> &HashSet<String> {
        &self.marked_fqns
    }

    /// Return the current status-bar text, preferring explicit user notices.
    pub fn status_text(&self) -> Option<&str> {
        self.status_message
            .as_deref()
            .or(self.discovery_status.as_deref())
    }

    /// Attach a background startup-discovery stream to the app.
    pub fn begin_discovery(
        &mut self,
        discovery_rx: mpsc::Receiver<DiscoveryStage>,
        discovery_thread: JoinHandle<()>,
    ) {
        self.discovery_in_progress = true;
        self.tests_ready = false;
        self.discovery_status = Some("Starting up: discovering tests...".to_string());
        self.discovered_test_names.clear();
        self.discovery_indicator_frame = 0;
        self.discovery_rx = Some(discovery_rx);
        self.discovery_thread = Some(discovery_thread);
    }

    /// Replace the full test tree and reset namespace auto-expansion.
    pub fn install_test_tree(&mut self, test_names: &[String]) {
        self.discovery_in_progress = false;
        self.tests_ready = true;
        self.discovery_status = None;
        self.discovery_rx = None;
        self.discovery_thread = None;
        self.discovered_test_names = test_names.to_vec();
        self.discovery_indicator_frame = 0;
        self.rebuild_tree_from_names(test_names, true);
    }

    /// Handle a key intended for the slash filter, returning whether it was consumed.
    pub fn handle_filter_key(&mut self, key: KeyEvent) -> bool {
        if self.filter_editing {
            if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
                return false;
            }

            match key.code {
                KeyCode::Enter => {
                    self.filter_editing = false;
                    true
                }
                KeyCode::Esc => {
                    self.clear_filter();
                    true
                }
                KeyCode::Backspace => {
                    self.filter_query.pop();
                    self.refresh_visible_preserving_selection();
                    true
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.filter_query.push(c);
                    self.refresh_visible_preserving_selection();
                    true
                }
                _ => true,
            }
        } else if key.code == KeyCode::Esc && self.has_active_filter() {
            self.clear_filter();
            true
        } else if key.code == KeyCode::Char('/')
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            self.filter_editing = true;
            true
        } else {
            false
        }
    }

    /// Handle a key while a modal popup is open, returning whether it was consumed.
    pub fn handle_modal_key(&mut self, key: KeyEvent) -> bool {
        if matches!(crate::tui::keys::action_from_key(key), Some(Action::Quit)) {
            return false;
        }

        match self.active_modal {
            Some(ActiveModal::Copy) => {
                self.handle_popup_action(crate::tui::keys::popup_action_from_key(key));
                true
            }
            Some(ActiveModal::Help) => {
                if matches!(
                    crate::tui::keys::help_popup_action_from_key(key),
                    Some(HelpPopupAction::Dismiss)
                ) {
                    self.close_modal();
                }
                true
            }
            None => false,
        }
    }

    /// Advance any lightweight UI animations.
    pub fn tick(&mut self) {
        if self.discovery_in_progress {
            self.discovery_indicator_frame = self.discovery_indicator_frame.wrapping_add(1);
        }
    }

    /// Return the current discovery spinner frame.
    pub fn discovery_indicator(&self) -> char {
        const FRAMES: [char; 4] = ['|', '/', '-', '\\'];
        FRAMES[self.discovery_indicator_frame % FRAMES.len()]
    }

    /// Return how many tests have been discovered so far.
    pub fn discovered_test_count(&self) -> usize {
        self.discovered_test_names.len()
    }

    /// Move the cursor up one row.
    pub fn move_up(&mut self) {
        let previous_selection = self.selected_node_text();
        if self.cursor > 0 {
            self.cursor -= 1;
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    /// Move the cursor down one row.
    pub fn move_down(&mut self) {
        let previous_selection = self.selected_node_text();
        if !self.visible.is_empty() && self.cursor < self.visible.len() - 1 {
            self.cursor += 1;
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    /// Jump to the first row.
    pub fn go_top(&mut self) {
        let previous_selection = self.selected_node_text();
        self.cursor = 0;
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    /// Jump to the last row.
    pub fn go_bottom(&mut self) {
        let previous_selection = self.selected_node_text();
        if !self.visible.is_empty() {
            self.cursor = self.visible.len() - 1;
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    /// Handle a mouse event in the terminal.
    pub fn handle_mouse(&mut self, mouse: MouseEvent, area: Rect) {
        if self.has_active_modal() {
            return;
        }

        let Some(pane) = pane_at_position(area, mouse.column, mouse.row) else {
            return;
        };

        self.clear_status_message();

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.focused_pane = pane;
                if pane == FocusedPane::Tree {
                    if let Some(row) = tree_row_at_position(
                        area,
                        mouse.column,
                        mouse.row,
                        self.visible.len(),
                        self.tree_scroll,
                    ) {
                        self.select_visible_row(row);
                    }
                }
            }
            MouseEventKind::ScrollUp => self.scroll_pane_up(pane, area, 3),
            MouseEventKind::ScrollDown => self.scroll_pane_down(pane, area, 3),
            _ => {}
        }
    }

    /// Toggle expand/collapse on the selected namespace node.
    pub fn toggle_expand(&mut self) {
        if let Some(node) = self.visible.get(self.cursor) {
            if !node.is_leaf {
                let fqn = node.fqn.clone();
                if self.expanded.contains(&fqn) {
                    // Also remove any child expansions
                    let prefix = format!("{fqn}.");
                    self.expanded
                        .retain(|k| k != &fqn && !k.starts_with(&prefix));
                } else {
                    self.expanded.insert(fqn);
                }
                self.refresh_visible();
            }
        }
    }

    /// Collapse the selected namespace, or move to its parent if already collapsed.
    pub fn collapse_or_parent(&mut self) {
        let previous_selection = self.selected_node_text();
        if let Some(node) = self.visible.get(self.cursor) {
            if !node.is_leaf && self.expanded.contains(&node.fqn) {
                // Collapse this node
                let fqn = node.fqn.clone();
                let prefix = format!("{fqn}.");
                self.expanded
                    .retain(|k| k != &fqn && !k.starts_with(&prefix));
                self.refresh_visible();
            } else {
                // Move to parent: find the last `.` in the FQN
                let fqn = &node.fqn;
                if let Some(dot_pos) = fqn.rfind('.') {
                    let parent_fqn = &fqn[..dot_pos];
                    // Find the parent in visible list
                    if let Some(idx) = self.visible.iter().position(|n| n.fqn == parent_fqn) {
                        self.cursor = idx;
                    }
                }
            }
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    /// Run tests for the selected node.
    pub fn run_selected(&mut self) {
        if !self.tests_ready {
            self.status_message = Some(if self.discovery_in_progress {
                "Wait for discovery to finish".to_string()
            } else {
                "Test discovery is not ready".to_string()
            });
            return;
        }

        if self.block_if_running() {
            return;
        }

        let Some(node) = self.visible.get(self.cursor) else {
            return;
        };

        let fqn = node.fqn.clone();
        let is_leaf = node.is_leaf;

        let target_fqns = self.run_targets_for_fqn(&fqn);
        let filter = if is_leaf {
            Some(format!("FullyQualifiedName={fqn}"))
        } else {
            Some(format!("FullyQualifiedName~{fqn}"))
        };
        self.start_test_run(
            target_fqns,
            filter,
            format!("Running tests: {fqn}"),
            format!("Failed to start tests for {fqn}"),
        );
    }

    /// Serialize the current output panel contents for clipboard use.
    pub fn output_text(&self) -> Option<String> {
        let lines = self.displayed_output_lines();
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    /// Return the lines currently shown in the output panel.
    pub fn displayed_output_lines(&self) -> &[String] {
        match self.output_scope {
            OutputScope::All => &self.output_lines,
            OutputScope::Selected => &self.selected_output_lines,
        }
    }

    /// Return whether the output pane is showing selected-node output.
    pub fn output_scope_is_selected(&self) -> bool {
        self.output_scope == OutputScope::Selected
    }

    /// Return the selected node label driving the selected-output view.
    pub fn selected_output_target_label(&self) -> Option<String> {
        self.output_scope_is_selected()
            .then(|| self.selected_node_text())
            .flatten()
    }

    /// Return placeholder text for the output panel when the current view has no lines.
    pub fn output_empty_message(&self) -> Option<String> {
        if !self.output_scope_is_selected() || !self.displayed_output_lines().is_empty() {
            return None;
        }

        Some(match self.selected_node_text() {
            Some(fqn) => format!("No correlated output for {fqn}\nPress o to show all output"),
            None => "No test selected\nPress o to show all output".to_string(),
        })
    }

    /// Apply a single test event to the app state.
    pub fn apply_test_event(&mut self, event: TestEvent) {
        match event {
            TestEvent::OutputLine(line) => {
                self.append_output_line(line.clone());
                self.capture_failure_output(line);
            }
            TestEvent::TestResult {
                fqn,
                passed,
                duration_ms,
            } => {
                let status = if passed {
                    TestStatus::Passed
                } else {
                    TestStatus::Failed
                };
                self.tree.set_status(&fqn, status);
                self.refresh_visible();

                let icon = status.icon();
                let result_line = format!("  {icon} {fqn} ({duration_ms}ms)");
                if self.first_result_line.is_none() {
                    self.first_result_line = Some(self.output_lines.len());
                }
                self.append_output_line(result_line.clone());
                self.append_attributed_output_line(&fqn, result_line);
                self.failure_output_capture = (!passed).then_some(FailureOutputCapture {
                    fqn,
                    saw_detail: false,
                });
            }
            TestEvent::CommandLog(cmd) => {
                self.command_log.push(cmd);
            }
            TestEvent::Finished => {
                self.failure_output_capture = None;
                self.last_run_failed_tests = Some(self.snapshot_failed_run_targets());
                self.reset_stale_running();
                self.running = false;
                self.test_thread = None;
                if !self.output_lines.is_empty() {
                    self.append_output_line(String::new());
                }
                self.append_output_line("Test run finished.".to_string());
                self.output_scroll = if self.output_scope_is_selected() {
                    0
                } else {
                    // Scroll to the first test result so results are always visible.
                    self.first_result_line
                        .unwrap_or_else(|| self.output_lines.len().saturating_sub(1))
                };
                self.refresh_visible();
            }
        }
    }

    /// Apply a single background discovery update to the app state.
    pub fn apply_discovery_stage(&mut self, stage: DiscoveryStage) {
        match stage {
            DiscoveryStage::Restoring => {
                self.discovery_status = Some("Starting up: restoring test project...".to_string());
            }
            DiscoveryStage::Building => {
                self.discovery_status = Some("Starting up: building test project...".to_string());
            }
            DiscoveryStage::ListingTests { dll_path } => {
                self.discovery_status = Some(format!(
                    "Starting up: listing tests from {}...",
                    dll_path.display()
                ));
            }
            DiscoveryStage::DiscoveredTests { test_names } => {
                if test_names.is_empty() {
                    return;
                }

                self.discovered_test_names.extend(test_names);
                let all_test_names = self.discovered_test_names.clone();
                self.rebuild_tree_from_names(&all_test_names, false);

                let count = self.discovered_test_names.len();
                self.discovery_status = Some(format!(
                    "Starting up: found {count} test{} so far...",
                    if count == 1 { "" } else { "s" }
                ));
            }
            DiscoveryStage::CommandExecuted { command } => {
                self.command_log.push(command);
            }
            DiscoveryStage::OutputLine { step, stream, line } => {
                self.append_output_line(Self::format_discovery_output(step, stream, line));
            }
            DiscoveryStage::Finished { test_count } => {
                self.discovery_in_progress = false;
                self.tests_ready = true;
                self.discovery_status = None;
                self.discovery_thread = None;
                self.status_message = Some(format!("Found {test_count} tests"));
                if !self.output_lines.is_empty() {
                    self.append_output_line(String::new());
                }
                self.append_output_line(format!("Discovery complete: found {test_count} tests."));
            }
            DiscoveryStage::Failed { step, message } => {
                self.discovery_in_progress = false;
                self.tests_ready = false;
                self.discovery_status = None;
                self.discovery_thread = None;
                self.status_message = Some("Test discovery failed".to_string());
                if !self.output_lines.is_empty() {
                    self.append_output_line(String::new());
                }
                self.append_output_line(format!("Discovery failed during {step}."));
                for line in message.lines() {
                    self.append_output_line(line.to_string());
                }
            }
        }
    }

    /// Poll for test events from the background runner (non-blocking).
    pub fn poll_test_events(&mut self) {
        let Some(rx) = self.test_rx.take() else {
            return;
        };

        loop {
            match rx.try_recv() {
                Ok(event) => {
                    let finished = matches!(event, TestEvent::Finished);
                    self.apply_test_event(event);
                    if finished {
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.test_rx = Some(rx);
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.reset_stale_running();
                    self.running = false;
                    self.test_thread = None;
                    self.refresh_visible();
                    return;
                }
            }
        }
    }

    /// Poll for startup discovery events from the background bootstrap thread.
    pub fn poll_discovery_events(&mut self) {
        let Some(rx) = self.discovery_rx.take() else {
            return;
        };

        loop {
            match rx.try_recv() {
                Ok(stage) => {
                    let finished = matches!(
                        stage,
                        DiscoveryStage::Finished { .. } | DiscoveryStage::Failed { .. }
                    );
                    self.apply_discovery_stage(stage);
                    if finished {
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.discovery_rx = Some(rx);
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.discovery_in_progress = false;
                    self.tests_ready = false;
                    self.discovery_status = None;
                    self.discovery_thread = None;
                    self.status_message = Some("Test discovery stopped unexpectedly".to_string());
                    if !self.output_lines.is_empty() {
                        self.append_output_line(String::new());
                    }
                    self.append_output_line("Discovery stopped unexpectedly.".to_string());
                    return;
                }
            }
        }
    }

    /// Scroll the output panel up by one page-ish amount.
    pub fn scroll_output_up(&mut self) {
        self.output_scroll = self.output_scroll.saturating_sub(10);
    }

    /// Scroll the output panel down.
    pub fn scroll_output_down(&mut self) {
        let max = self.displayed_output_lines().len().saturating_sub(1);
        self.output_scroll = (self.output_scroll + 10).min(max);
    }

    /// Returns whether the given pane should display the active focus styling.
    pub fn is_pane_focused(&self, pane: FocusedPane) -> bool {
        !self.has_active_modal() && self.focused_pane == pane
    }

    fn close_modal(&mut self) {
        self.active_modal = None;
    }

    fn focus_prev(&mut self) {
        self.focused_pane = self.focused_pane.previous();
    }

    fn focus_next(&mut self) {
        self.focused_pane = self.focused_pane.next();
    }

    fn move_up_action(&mut self, area: Rect) {
        match self.focused_pane {
            FocusedPane::Tree => {
                self.move_tree_up(1);
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.scroll_output_up_by(area, 1),
            FocusedPane::CommandLog => self.scroll_command_log_up(area, 1),
        }
    }

    fn move_down_action(&mut self, area: Rect) {
        match self.focused_pane {
            FocusedPane::Tree => {
                self.move_tree_down(1);
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.scroll_output_down_by(area, 1),
            FocusedPane::CommandLog => self.scroll_command_log_down(area, 1),
        }
    }

    fn go_top_action(&mut self, area: Rect) {
        match self.focused_pane {
            FocusedPane::Tree => {
                self.go_top();
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.output_scroll = 0,
            FocusedPane::CommandLog => {
                self.command_log_scroll = 0;
                self.command_log_follow_tail = false;
            }
        }
    }

    fn go_bottom_action(&mut self, area: Rect) {
        match self.focused_pane {
            FocusedPane::Tree => {
                self.go_bottom();
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.output_scroll = self.max_output_scroll_index(area),
            FocusedPane::CommandLog => {
                self.command_log_scroll = self.effective_command_log_scroll(area);
                self.command_log_follow_tail = true;
            }
        }
    }

    fn page_up(&mut self, area: Rect) {
        let amount = self.page_step(area);
        self.scroll_pane_up(self.focused_pane, area, amount);
    }

    fn page_down(&mut self, area: Rect) {
        let amount = self.page_step(area);
        self.scroll_pane_down(self.focused_pane, area, amount);
    }

    fn page_step(&self, area: Rect) -> usize {
        usize::from(pane_inner_area(area, self.focused_pane).height)
            .saturating_sub(1)
            .max(1)
    }

    fn move_tree_up(&mut self, amount: usize) {
        let previous_selection = self.selected_node_text();
        self.cursor = self.cursor.saturating_sub(amount);
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    fn move_tree_down(&mut self, amount: usize) {
        let previous_selection = self.selected_node_text();
        if !self.visible.is_empty() {
            self.cursor = self
                .cursor
                .saturating_add(amount)
                .min(self.visible.len() - 1);
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    fn ensure_tree_cursor_visible(&mut self, area: Rect) {
        let viewport = usize::from(pane_inner_area(area, FocusedPane::Tree).height);
        if viewport == 0 {
            return;
        }

        if self.cursor < self.tree_scroll {
            self.tree_scroll = self.cursor;
        } else if self.cursor >= self.tree_scroll + viewport {
            self.tree_scroll = self.cursor + 1 - viewport;
        }

        self.tree_scroll = self.tree_scroll.min(self.tree_max_scroll(area));
    }

    fn tree_max_scroll(&self, area: Rect) -> usize {
        self.visible
            .len()
            .saturating_sub(usize::from(pane_inner_area(area, FocusedPane::Tree).height).max(1))
    }

    fn output_metrics(&self, area: Rect) -> (u16, usize, usize) {
        let lines = self.displayed_output_lines();
        let inner = pane_inner_area(area, FocusedPane::Output);
        if inner.width == 0 || inner.height == 0 {
            return (1, 0, 0);
        }

        let total_rows = scroll::wrapped_row_count(lines.iter().map(String::as_str), inner.width);
        let show_scrollbar =
            scroll::needs_scrollbar(total_rows, usize::from(inner.height)) && inner.width > 1;
        let content_area = scroll::content_area(inner, show_scrollbar);
        let total_rows =
            scroll::wrapped_row_count(lines.iter().map(String::as_str), content_area.width);
        let viewport_rows = usize::from(content_area.height);
        let max_scroll_rows = scroll::max_scroll(total_rows, viewport_rows);

        (content_area.width, viewport_rows, max_scroll_rows)
    }

    fn max_output_scroll_index(&self, area: Rect) -> usize {
        let (width, viewport_rows, max_scroll_rows) = self.output_metrics(area);
        let lines = self.displayed_output_lines();
        if lines.is_empty() || viewport_rows == 0 {
            return 0;
        }

        let mut row_offset = 0;
        let mut max_index = 0;
        for (i, line) in lines.iter().enumerate() {
            if row_offset > max_scroll_rows {
                break;
            }
            max_index = i;
            row_offset += scroll::wrapped_rows(line, width);
        }

        max_index
    }

    fn effective_output_scroll(&self, area: Rect) -> usize {
        self.output_scroll.min(self.max_output_scroll_index(area))
    }

    fn scroll_output_up_by(&mut self, area: Rect, amount: usize) {
        self.output_scroll = self.effective_output_scroll(area).saturating_sub(amount);
    }

    fn scroll_output_down_by(&mut self, area: Rect, amount: usize) {
        let max = self.max_output_scroll_index(area);
        self.output_scroll = self
            .effective_output_scroll(area)
            .saturating_add(amount)
            .min(max);
    }

    fn scroll_pane_up(&mut self, pane: FocusedPane, area: Rect, amount: usize) {
        match pane {
            FocusedPane::Tree => {
                self.move_tree_up(amount);
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.scroll_output_up_by(area, amount),
            FocusedPane::CommandLog => self.scroll_command_log_up(area, amount),
        }
    }

    fn scroll_pane_down(&mut self, pane: FocusedPane, area: Rect, amount: usize) {
        match pane {
            FocusedPane::Tree => {
                self.move_tree_down(amount);
                self.ensure_tree_cursor_visible(area);
            }
            FocusedPane::Output => self.scroll_output_down_by(area, amount),
            FocusedPane::CommandLog => self.scroll_command_log_down(area, amount),
        }
    }

    fn command_log_metrics(&self, area: Rect) -> (usize, usize) {
        let inner = pane_inner_area(area, FocusedPane::CommandLog);
        if inner.width == 0 || inner.height == 0 {
            return (0, 0);
        }

        let total_rows =
            scroll::wrapped_row_count(self.command_log.iter().map(String::as_str), inner.width);
        let show_scrollbar =
            scroll::needs_scrollbar(total_rows, usize::from(inner.height)) && inner.width > 1;
        let content_area = scroll::content_area(inner, show_scrollbar);
        let total_rows = scroll::wrapped_row_count(
            self.command_log.iter().map(String::as_str),
            content_area.width,
        );
        (total_rows, usize::from(content_area.height))
    }

    fn effective_command_log_scroll(&self, area: Rect) -> usize {
        let (total_rows, viewport_rows) = self.command_log_metrics(area);
        if self.command_log_follow_tail {
            scroll::max_scroll(total_rows, viewport_rows)
        } else {
            scroll::clamp_scroll(self.command_log_scroll, total_rows, viewport_rows)
        }
    }

    fn scroll_command_log_up(&mut self, area: Rect, amount: usize) {
        let (total_rows, viewport_rows) = self.command_log_metrics(area);
        let next = self
            .effective_command_log_scroll(area)
            .saturating_sub(amount);
        self.command_log_scroll = next;
        self.command_log_follow_tail = next == scroll::max_scroll(total_rows, viewport_rows);
    }

    fn scroll_command_log_down(&mut self, area: Rect, amount: usize) {
        let (total_rows, viewport_rows) = self.command_log_metrics(area);
        let max = scroll::max_scroll(total_rows, viewport_rows);
        let next = self
            .effective_command_log_scroll(area)
            .saturating_add(amount)
            .min(max);
        self.command_log_scroll = next;
        self.command_log_follow_tail = next == max;
    }

    fn append_output_line(&mut self, line: String) {
        if !Self::push_line(&mut self.output_lines, line) {
            return;
        }

        if self.output_scope == OutputScope::All {
            self.output_scroll = self.output_lines.len().saturating_sub(1);
        }
    }

    fn format_discovery_output(step: &'static str, stream: OutputStream, line: String) -> String {
        match stream {
            OutputStream::Stdout => format!("[{step}] {line}"),
            OutputStream::Stderr => format!("[{step} stderr] {line}"),
        }
    }

    fn rebuild_tree_from_names(&mut self, test_names: &[String], reset_root_expansion_state: bool) {
        let selected_fqn = self.selected_node_text();
        self.tree = TestNode::new(test_names).compress();

        if reset_root_expansion_state {
            self.expanded.clear();
            self.known_root_namespaces.clear();
        }

        self.sync_root_namespace_expansions();
        self.refresh_visible();

        if let Some(ref selected_fqn) = selected_fqn {
            if let Some(index) = self
                .visible
                .iter()
                .position(|node| node.fqn == *selected_fqn)
            {
                self.cursor = index;
            }
        }

        self.refresh_visible();
    }

    fn clear_filter(&mut self) {
        self.filter_query.clear();
        self.filter_editing = false;
        self.refresh_visible_preserving_selection();
    }

    fn has_derived_tree_view(&self) -> bool {
        self.has_active_filter() || self.failures_only_mode
    }

    fn refresh_visible_preserving_selection(&mut self) {
        let selected_fqn = self.selected_node_text();
        self.refresh_visible();

        if let Some(ref selected_fqn) = selected_fqn {
            if let Some(index) = self
                .visible
                .iter()
                .position(|node| node.fqn == *selected_fqn)
            {
                self.cursor = index;
            } else {
                self.cursor = 0;
            }
        } else {
            self.cursor = 0;
        }

        self.tree_scroll = self.tree_scroll.min(self.visible.len().saturating_sub(1));
        self.refresh_selected_output_after_selection_change(selected_fqn);
    }

    fn sync_root_namespace_expansions(&mut self) {
        self.expanded = self
            .expanded
            .iter()
            .filter(|fqn| matches!(self.tree.find(fqn), Some(TestNode::Namespace(_))))
            .cloned()
            .collect();

        for root in self.root_namespace_fqns() {
            if self.known_root_namespaces.insert(root.clone()) {
                self.expanded.insert(root);
            }
        }
    }

    fn root_namespace_fqns(&self) -> Vec<String> {
        self.tree
            .flatten_visible(&HashSet::new())
            .into_iter()
            .filter(|node| !node.is_leaf)
            .map(|node| node.fqn)
            .collect()
    }

    /// Rebuild the visible node list from the tree and expanded set.
    pub fn refresh_visible(&mut self) {
        let previous_selection = self.selected_node_text();
        let normalized_filter = self.filter_query.trim().to_lowercase();
        let failures_only = self.failures_only_mode;
        let running_targets: HashSet<String> = self
            .run_target_fqns
            .clone()
            .unwrap_or_default()
            .into_iter()
            .collect();

        self.visible = if self.has_derived_tree_view() {
            self.tree.flatten_matching_visible(|fqn, node| {
                let text_matches =
                    normalized_filter.is_empty() || fqn.to_lowercase().contains(&normalized_filter);
                let failure_matches = !failures_only
                    || node.aggregate_status() == TestStatus::Failed
                    || (node.aggregate_status() == TestStatus::Running
                        && running_targets.contains(fqn));
                text_matches && failure_matches
            })
        } else {
            self.tree.flatten_visible(&self.expanded)
        };
        self.prune_marked_fqns();
        // Clamp cursor
        if !self.visible.is_empty() && self.cursor >= self.visible.len() {
            self.cursor = self.visible.len() - 1;
        }
        self.tree_scroll = self.tree_scroll.min(self.visible.len().saturating_sub(1));
        if self.output_scope == OutputScope::Selected {
            let selection_changed = self.selected_node_text() != previous_selection;
            self.refresh_selected_output_lines();
            if selection_changed {
                self.output_scroll = 0;
            }
        }
    }

    fn select_visible_row(&mut self, row: usize) {
        let previous_selection = self.selected_node_text();
        if row < self.visible.len() {
            self.cursor = row;
        }
        self.refresh_selected_output_after_selection_change(previous_selection);
    }

    fn copy_output(&mut self) {
        let Some(output) = self.output_text() else {
            self.status_message = Some("No output to copy".to_string());
            return;
        };

        self.status_message = Some(match self.clipboard.copy_text(&output) {
            Ok(()) => "Copied output to clipboard".to_string(),
            Err(err) => format!("Failed to copy output: {err}"),
        });
    }

    fn open_copy_popup(&mut self) {
        self.active_modal = Some(ActiveModal::Copy);
    }

    fn open_help_popup(&mut self) {
        self.active_modal = Some(ActiveModal::Help);
    }

    fn toggle_failures_only(&mut self) {
        self.failures_only_mode = !self.failures_only_mode;
        self.refresh_visible_preserving_selection();
    }

    fn toggle_output_scope(&mut self) {
        match self.output_scope {
            OutputScope::All => {
                self.output_scope = OutputScope::Selected;
                self.refresh_selected_output_lines();
                self.output_scroll = 0;
                self.status_message = Some(match self.selected_node_text() {
                    Some(fqn) => format!("Showing correlated output for {fqn}"),
                    None => "Showing selected output".to_string(),
                });
            }
            OutputScope::Selected => {
                self.output_scope = OutputScope::All;
                self.output_scroll = if self.running {
                    self.output_lines.len().saturating_sub(1)
                } else {
                    self.first_result_line
                        .unwrap_or_else(|| self.output_lines.len().saturating_sub(1))
                };
                self.status_message = Some("Showing all output".to_string());
            }
        }
    }

    fn toggle_mark(&mut self) {
        let Some(fqn) = self.selected_node_text() else {
            return;
        };

        if !self.marked_fqns.remove(&fqn) {
            self.marked_fqns.insert(fqn);
        }
    }

    /// Return the FQN of the currently selected node, if any.
    pub fn selected_node_text(&self) -> Option<String> {
        self.visible.get(self.cursor).map(|node| node.fqn.clone())
    }

    fn copy_selected_node(&mut self) {
        let Some(fqn) = self.selected_node_text() else {
            self.status_message = Some("No node selected".to_string());
            return;
        };

        self.status_message = Some(match self.clipboard.copy_text(&fqn) {
            Ok(()) => format!("Copied \"{fqn}\" to clipboard"),
            Err(err) => format!("Failed to copy: {err}"),
        });
    }

    /// Handle a key press inside the copy popup.
    pub fn handle_popup_action(&mut self, action: PopupAction) {
        self.close_modal();
        match action {
            PopupAction::CopyOutput => self.copy_output(),
            PopupAction::CopySelectedNode => self.copy_selected_node(),
            PopupAction::Dismiss => {}
        }
    }

    fn set_test_statuses(&mut self, test_fqns: &[String], status: TestStatus) {
        for test_fqn in test_fqns {
            self.tree.set_status(test_fqn, status);
        }
    }

    fn run_targets_for_fqn(&self, fqn: &str) -> Vec<String> {
        match self.tree.find(fqn) {
            Some(TestNode::Test(_)) => vec![fqn.to_string()],
            Some(subtree) => subtree.get_all_test_fqns(fqn),
            None => Vec::new(),
        }
    }

    fn marked_run_targets(&self) -> Vec<String> {
        let mut marked = self.marked_fqns.iter().cloned().collect::<Vec<_>>();
        marked.sort();

        let mut target_fqns = Vec::new();
        for fqn in marked {
            target_fqns.extend(self.run_targets_for_fqn(&fqn));
        }

        target_fqns
    }

    fn prune_marked_fqns(&mut self) {
        self.marked_fqns.retain(|fqn| self.tree.find(fqn).is_some());
    }

    fn start_test_run(
        &mut self,
        mut target_fqns: Vec<String>,
        filter: Option<String>,
        heading: String,
        failure_prefix: String,
    ) {
        target_fqns.sort();
        target_fqns.dedup();
        if target_fqns.is_empty() {
            self.status_message = Some("No tests to run".to_string());
            return;
        }

        match self
            .test_run_starter
            .start(self.project_dir.clone(), filter)
        {
            Ok(handle) => {
                self.run_target_fqns = Some(target_fqns.clone());
                self.set_test_statuses(&target_fqns, TestStatus::Running);
                self.refresh_visible();
                self.clear_correlated_output_for_targets(&target_fqns);

                self.output_lines.clear();
                self.output_scroll = 0;
                self.first_result_line = None;
                self.failure_output_capture = None;
                self.output_lines.push(heading);
                self.output_lines.push(String::new());

                self.test_rx = Some(handle.receiver);
                self.test_thread = handle.join_handle;
                self.running = true;
            }
            Err(e) => {
                self.output_lines.clear();
                self.failure_output_capture = None;
                self.output_lines.push(format!("{failure_prefix}: {e}"));
                self.output_scroll = self.output_lines.len().saturating_sub(1);
            }
        }
    }

    fn push_line(lines: &mut Vec<String>, line: String) -> bool {
        let is_blank = line.trim().is_empty();
        let last_blank = lines
            .last()
            .is_some_and(|existing| existing.trim().is_empty());
        if is_blank && last_blank {
            return false;
        }

        lines.push(line);
        true
    }

    fn refresh_selected_output_lines(&mut self) {
        self.selected_output_lines.clear();
        if self.output_scope != OutputScope::Selected {
            return;
        }

        let Some(selected_fqn) = self.selected_node_text() else {
            return;
        };
        let target_fqns: HashSet<String> = self
            .run_targets_for_fqn(&selected_fqn)
            .into_iter()
            .collect();
        if target_fqns.is_empty() {
            return;
        }

        for entry in &self.attributed_output_lines {
            if target_fqns.contains(&entry.fqn) {
                Self::push_line(&mut self.selected_output_lines, entry.line.clone());
            }
        }

        self.output_scroll = self
            .output_scroll
            .min(self.selected_output_lines.len().saturating_sub(1));
    }

    fn refresh_selected_output_after_selection_change(
        &mut self,
        previous_selection: Option<String>,
    ) {
        if self.output_scope != OutputScope::Selected {
            return;
        }

        if self.selected_node_text() != previous_selection {
            self.refresh_selected_output_lines();
            self.output_scroll = 0;
        }
    }

    fn clear_correlated_output_for_targets(&mut self, target_fqns: &[String]) {
        if target_fqns.is_empty() {
            return;
        }

        let targets: HashSet<&str> = target_fqns.iter().map(String::as_str).collect();
        self.attributed_output_lines
            .retain(|entry| !targets.contains(entry.fqn.as_str()));

        if self.output_scope == OutputScope::Selected {
            self.refresh_selected_output_lines();
        }
    }

    fn append_attributed_output_line(&mut self, fqn: &str, line: String) {
        let is_duplicate_blank = line.trim().is_empty()
            && self
                .attributed_output_lines
                .last()
                .is_some_and(|existing| existing.fqn == fqn && existing.line.trim().is_empty());
        if is_duplicate_blank {
            return;
        }

        self.attributed_output_lines.push(AttributedOutputLine {
            fqn: fqn.to_string(),
            line,
        });

        if self.output_scope == OutputScope::Selected {
            let previous_len = self.selected_output_lines.len();
            self.refresh_selected_output_lines();
            if self.selected_output_lines.len() > previous_len {
                self.output_scroll = self.selected_output_lines.len().saturating_sub(1);
            }
        }
    }

    fn capture_failure_output(&mut self, line: String) {
        let Some(mut capture) = self.failure_output_capture.clone() else {
            return;
        };

        if Self::is_matching_failed_result_line(&line, &capture.fqn) {
            return;
        }

        if Self::is_failure_detail_line(&line, capture.saw_detail) {
            if !line.trim().is_empty() {
                capture.saw_detail = true;
            }
            self.append_attributed_output_line(&capture.fqn, line);
            self.failure_output_capture = Some(capture);
            return;
        }

        self.failure_output_capture = None;
    }

    fn is_matching_failed_result_line(line: &str, fqn: &str) -> bool {
        matches!(
            output_parser::parse_line(line),
            Some(TestEvent::TestResult {
                fqn: parsed_fqn,
                passed: false,
                ..
            }) if parsed_fqn == fqn
        )
    }

    fn is_failure_detail_line(line: &str, saw_detail: bool) -> bool {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            return saw_detail;
        }

        trimmed.starts_with("Error Message:")
            || trimmed.starts_with("Stack Trace:")
            || trimmed.starts_with("Inner Stack Trace:")
            || trimmed.starts_with("Message:")
            || trimmed.starts_with("Expected:")
            || trimmed.starts_with("Actual:")
            || trimmed.starts_with("Assert.")
            || trimmed.starts_with("Standard Output Messages:")
            || trimmed.starts_with("Standard Error Messages:")
            || trimmed.starts_with("at ")
            || trimmed.starts_with("---")
            || line.starts_with(' ')
            || line.starts_with('\t')
    }

    fn block_if_running(&mut self) -> bool {
        if self.running {
            self.status_message = Some("Wait for the current test run to finish".to_string());
            true
        } else {
            false
        }
    }

    fn rerun_failed(&mut self) {
        if !self.tests_ready {
            self.status_message = Some(if self.discovery_in_progress {
                "Wait for discovery to finish".to_string()
            } else {
                "Test discovery is not ready".to_string()
            });
            return;
        }

        if self.block_if_running() {
            return;
        }

        let Some(target_fqns) = self.last_run_failed_tests.clone() else {
            self.status_message = Some("No completed run to rerun failures from".to_string());
            return;
        };

        if target_fqns.is_empty() {
            self.status_message = Some("Last run had no failed tests".to_string());
            return;
        }

        let count = target_fqns.len();
        let heading = if count == 1 {
            format!("Re-running failed test: {}", target_fqns[0])
        } else {
            format!("Re-running {count} failed tests")
        };
        self.start_test_run(
            target_fqns.clone(),
            Self::exact_filter_for_tests(&target_fqns),
            heading,
            "Failed to rerun failed tests".to_string(),
        );
    }

    fn run_marked(&mut self) {
        if !self.tests_ready {
            self.status_message = Some(if self.discovery_in_progress {
                "Wait for discovery to finish".to_string()
            } else {
                "Test discovery is not ready".to_string()
            });
            return;
        }

        if self.block_if_running() {
            return;
        }

        if self.marked_fqns.is_empty() {
            self.status_message = Some("No marked items to run".to_string());
            return;
        }

        let target_fqns = self.marked_run_targets();
        if target_fqns.is_empty() {
            self.status_message = Some("No marked items to run".to_string());
            return;
        }

        let heading = if target_fqns.len() == 1 {
            format!("Running marked test: {}", target_fqns[0])
        } else {
            format!("Running {} marked tests", target_fqns.len())
        };

        self.start_test_run(
            target_fqns.clone(),
            Self::exact_filter_for_tests(&target_fqns),
            heading,
            "Failed to run marked tests".to_string(),
        );
    }

    fn exact_filter_for_tests(test_fqns: &[String]) -> Option<String> {
        if test_fqns.is_empty() {
            None
        } else {
            let mut normalized = test_fqns.to_vec();
            normalized.sort();
            normalized.dedup();
            Some(
                normalized
                    .iter()
                    .map(|fqn| format!("FullyQualifiedName={fqn}"))
                    .collect::<Vec<_>>()
                    .join("|"),
            )
        }
    }

    fn snapshot_failed_run_targets(&self) -> Vec<String> {
        let Some(target_fqns) = self.run_target_fqns.as_ref() else {
            return Vec::new();
        };

        let mut failed = target_fqns
            .iter()
            .filter(|fqn| {
                self.tree
                    .find(fqn)
                    .is_some_and(|node| node.aggregate_status() == TestStatus::Failed)
            })
            .cloned()
            .collect::<Vec<_>>();
        failed.sort();
        failed.dedup();
        failed
    }

    /// Reset any tests still marked `Running` back to `NotRun`.
    ///
    /// Called when a test run finishes to handle tests that never reported
    /// a result (e.g. due to output parsing gaps or process errors).
    fn reset_stale_running(&mut self) {
        let Some(test_fqns) = self.run_target_fqns.take() else {
            return;
        };
        for test_fqn in &test_fqns {
            if let Some(node) = self.tree.find(test_fqn) {
                if node.aggregate_status() == TestStatus::Running {
                    self.tree.set_status(test_fqn, TestStatus::NotRun);
                }
            }
        }
    }

    /// Count tests by status for the status bar.
    pub fn test_counts(&self) -> (usize, usize, usize, usize) {
        let all_fqns = self.tree.get_all_test_fqns("");
        let mut passed = 0;
        let mut failed = 0;
        let mut running = 0;
        let mut not_run = 0;

        for fqn in &all_fqns {
            if let Some(node) = self.tree.find(fqn) {
                match node.aggregate_status() {
                    TestStatus::Passed => passed += 1,
                    TestStatus::Failed => failed += 1,
                    TestStatus::Running => running += 1,
                    TestStatus::NotRun => not_run += 1,
                }
            }
        }

        (passed, failed, running, not_run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::thread;

    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    use crate::tui::clipboard::Clipboard;

    #[derive(Default)]
    struct RecordingClipboard {
        copies: RefCell<Vec<String>>,
        next_error: RefCell<Option<String>>,
    }

    impl RecordingClipboard {
        fn fail_next(&self, message: impl Into<String>) {
            *self.next_error.borrow_mut() = Some(message.into());
        }
    }

    impl Clipboard for RecordingClipboard {
        fn copy_text(&self, text: &str) -> Result<(), String> {
            if let Some(message) = self.next_error.borrow_mut().take() {
                return Err(message);
            }

            self.copies.borrow_mut().push(text.to_string());
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingTestRunStarter {
        starts: RefCell<Vec<(PathBuf, Option<String>)>>,
    }

    impl RecordingTestRunStarter {
        fn filters(&self) -> Vec<Option<String>> {
            self.starts
                .borrow()
                .iter()
                .map(|(_project_dir, filter)| filter.clone())
                .collect()
        }
    }

    impl TestRunStarter for RecordingTestRunStarter {
        fn start(&self, project_dir: PathBuf, filter: Option<String>) -> io::Result<TestRunHandle> {
            self.starts.borrow_mut().push((project_dir, filter));
            let (_tx, rx) = mpsc::channel();
            Ok(TestRunHandle {
                receiver: rx,
                join_handle: None,
            })
        }
    }

    fn test_app() -> App {
        let names = vec![
            "A.B.Test1".to_string(),
            "A.B.Test2".to_string(),
            "A.C.Test3".to_string(),
            "D.Test4".to_string(),
        ];
        let tree = TestNode::new(&names);
        App::new(tree, PathBuf::from("/tmp"))
    }

    fn test_app_with_run_starter(test_run_starter: Rc<dyn TestRunStarter>) -> App {
        let names = vec![
            "A.B.Test1".to_string(),
            "A.B.Test2".to_string(),
            "A.C.Test3".to_string(),
            "D.Test4".to_string(),
        ];
        let tree = TestNode::new(&names);
        App::with_services(
            tree,
            PathBuf::from("/tmp"),
            test_run_starter,
            Rc::new(RecordingClipboard::default()),
        )
    }

    fn test_app_with_clipboard(clipboard: Rc<dyn Clipboard>) -> App {
        let names = vec![
            "A.B.Test1".to_string(),
            "A.B.Test2".to_string(),
            "A.C.Test3".to_string(),
            "D.Test4".to_string(),
        ];
        let tree = TestNode::new(&names);
        App::with_services(
            tree,
            PathBuf::from("/tmp"),
            Rc::new(AsyncTestRunStarter::default()),
            clipboard,
        )
    }

    fn left_click_for_row(area: Rect, target_row: usize, visible_rows: usize) -> MouseEvent {
        for row in area.y..area.y.saturating_add(area.height) {
            for column in area.x..area.x.saturating_add(area.width) {
                if crate::tui::tree_row_at_position(area, column, row, visible_rows, 0)
                    == Some(target_row)
                {
                    return MouseEvent {
                        kind: MouseEventKind::Down(MouseButton::Left),
                        column,
                        row,
                        modifiers: KeyModifiers::NONE,
                    };
                }
            }
        }

        panic!("no click target found for row {target_row}");
    }

    fn test_area() -> Rect {
        Rect::new(0, 0, 100, 20)
    }

    fn visible_fqns(app: &App) -> Vec<String> {
        app.visible.iter().map(|node| node.fqn.clone()).collect()
    }

    fn filter_key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn initial_state() {
        let app = test_app();
        assert_eq!(app.cursor, 0);
        assert!(!app.should_quit);
        assert!(!app.discovery_in_progress);
        assert!(app.tests_ready);
        assert!(!app.running);
        assert_eq!(app.marked_count(), 0);
        assert_eq!(app.focused_pane, FocusedPane::Tree);
        assert!(app.command_log_follow_tail);
        assert!(app.discovery_status.is_none());
        // Only top-level nodes visible
        assert_eq!(app.visible.len(), 2);
    }

    #[test]
    fn streamed_discovery_batches_populate_tree_before_finish() {
        let mut app = App::new(TestNode::new(&[]), PathBuf::from("/tmp"));
        let (tx, rx) = mpsc::channel();
        app.begin_discovery(rx, thread::spawn(|| {}));

        tx.send(DiscoveryStage::DiscoveredTests {
            test_names: vec!["A.B.Test1".to_string(), "A.C.Test2".to_string()],
        })
        .unwrap();
        app.poll_discovery_events();

        assert!(app.discovery_in_progress);
        assert_eq!(
            visible_fqns(&app),
            vec![
                "A".to_string(),
                "A.B.Test1".to_string(),
                "A.C.Test2".to_string(),
            ]
        );

        tx.send(DiscoveryStage::Finished { test_count: 2 }).unwrap();
        drop(tx);
        app.poll_discovery_events();

        assert!(!app.discovery_in_progress);
        assert_eq!(app.status_message.as_deref(), Some("Found 2 tests"));
    }

    #[test]
    fn streamed_discovery_preserves_collapsed_root_namespaces() {
        let mut app = App::new(TestNode::new(&[]), PathBuf::from("/tmp"));
        let (tx, rx) = mpsc::channel();
        app.begin_discovery(rx, thread::spawn(|| {}));

        tx.send(DiscoveryStage::DiscoveredTests {
            test_names: vec!["A.B.Test1".to_string(), "A.C.Test2".to_string()],
        })
        .unwrap();
        app.poll_discovery_events();
        assert_eq!(
            visible_fqns(&app),
            vec![
                "A".to_string(),
                "A.B.Test1".to_string(),
                "A.C.Test2".to_string(),
            ]
        );

        app.toggle_expand();
        assert_eq!(visible_fqns(&app), vec!["A".to_string()]);

        tx.send(DiscoveryStage::DiscoveredTests {
            test_names: vec!["A.D.Test3".to_string()],
        })
        .unwrap();
        app.poll_discovery_events();

        assert_eq!(visible_fqns(&app), vec!["A".to_string()]);
    }

    #[test]
    fn run_selected_waits_for_discovery_to_finish() {
        let mut app = test_app();
        let (_tx, rx) = mpsc::channel();
        app.begin_discovery(rx, thread::spawn(|| {}));

        app.run_selected();

        assert_eq!(
            app.status_message.as_deref(),
            Some("Wait for discovery to finish")
        );
        assert!(!app.running);
    }

    #[test]
    fn run_selected_shows_notice_when_run_is_already_in_progress() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());
        app.running = true;

        app.run_selected();

        assert_eq!(
            app.status_message.as_deref(),
            Some("Wait for the current test run to finish")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn failed_discovery_keeps_tests_blocked() {
        let mut app = test_app();

        app.apply_discovery_stage(DiscoveryStage::Failed {
            step: "build",
            message: "boom".to_string(),
        });
        app.run_selected();

        assert_eq!(
            app.status_message.as_deref(),
            Some("Test discovery is not ready")
        );
        assert!(!app.running);
    }

    #[test]
    fn toggle_mark_marks_and_unmarks_current_row() {
        let mut app = test_app();

        app.handle_action(Action::ToggleMark);

        assert_eq!(app.marked_count(), 1);
        assert!(app.marked_fqns.contains("A"));

        app.handle_action(Action::ToggleMark);

        assert_eq!(app.marked_count(), 0);
        assert!(app.marked_fqns.is_empty());
    }

    #[test]
    fn run_marked_shows_notice_when_nothing_is_marked() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());

        app.handle_action(Action::RunMarked);

        assert_eq!(
            app.status_message.as_deref(),
            Some("No marked items to run")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn run_marked_shows_notice_when_run_is_already_in_progress() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());
        app.running = true;
        app.marked_fqns.insert("A".to_string());

        app.handle_action(Action::RunMarked);

        assert_eq!(
            app.status_message.as_deref(),
            Some("Wait for the current test run to finish")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn run_marked_builds_exact_filter_for_mixed_namespace_and_leaf_marks() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());

        app.handle_action(Action::ToggleExpand);
        app.handle_action(Action::MoveDown);
        assert_eq!(app.visible[app.cursor].fqn, "A.B");
        app.handle_action(Action::ToggleMark);

        app.handle_action(Action::GoBottom);
        assert_eq!(app.visible[app.cursor].fqn, "D");
        app.handle_action(Action::ToggleMark);

        app.handle_action(Action::RunMarked);

        assert_eq!(
            starter.filters(),
            vec![Some(
                "FullyQualifiedName=A.B.Test1|FullyQualifiedName=A.B.Test2|FullyQualifiedName=D.Test4"
                    .to_string()
            )]
        );
        assert!(app.running);
        assert_eq!(
            app.output_lines.first().map(String::as_str),
            Some("Running 3 marked tests")
        );
        assert_eq!(
            app.run_target_fqns.clone().unwrap(),
            vec![
                "A.B.Test1".to_string(),
                "A.B.Test2".to_string(),
                "D.Test4".to_string()
            ]
        );
    }

    #[test]
    fn hidden_marks_can_still_run_from_filtered_view() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());

        app.handle_action(Action::GoBottom);
        app.handle_action(Action::ToggleMark);
        assert_eq!(app.marked_count(), 1);

        app.handle_filter_key(filter_key(KeyCode::Char('/')));
        app.handle_filter_key(filter_key(KeyCode::Char('x')));
        app.handle_filter_key(filter_key(KeyCode::Enter));

        assert!(app.visible.is_empty());
        assert_eq!(app.marked_count(), 1);

        app.handle_action(Action::RunMarked);

        assert_eq!(
            starter.filters(),
            vec![Some("FullyQualifiedName=D.Test4".to_string())]
        );
    }

    #[test]
    fn marks_survive_tree_rebuild_when_the_fqn_still_exists() {
        let mut app = test_app();

        app.handle_action(Action::ToggleExpand);
        app.handle_action(Action::MoveDown);
        app.handle_action(Action::ToggleExpand);
        app.handle_action(Action::MoveDown);
        assert_eq!(app.visible[app.cursor].fqn, "A.B.Test1");
        app.handle_action(Action::ToggleMark);

        app.install_test_tree(&[
            "A.B.Test1".to_string(),
            "A.C.Test3".to_string(),
            "D.Test4".to_string(),
        ]);

        assert_eq!(app.marked_count(), 1);
        assert!(app.marked_fqns.contains("A.B.Test1"));
    }

    #[test]
    fn marks_are_pruned_when_the_node_disappears() {
        let mut app = test_app();

        app.handle_action(Action::GoBottom);
        app.handle_action(Action::ToggleMark);
        assert_eq!(app.marked_count(), 1);

        app.install_test_tree(&["A.B.Test1".to_string()]);

        assert_eq!(app.marked_count(), 0);
        assert!(app.marked_fqns.is_empty());
    }

    #[test]
    fn failures_only_toggle_shows_failed_tests_and_ancestors() {
        let mut app = test_app();
        app.tree.set_status("A.B.Test2", TestStatus::Failed);
        app.tree.set_status("D.Test4", TestStatus::Failed);

        app.handle_action(Action::ToggleFailuresOnly);

        assert_eq!(
            visible_fqns(&app),
            vec!["A", "A.B", "A.B.Test2", "D", "D.Test4"]
        );

        app.handle_action(Action::ToggleFailuresOnly);

        assert_eq!(visible_fqns(&app), vec!["A", "D"]);
    }

    #[test]
    fn failures_only_mode_composes_with_text_filter() {
        let mut app = test_app();
        app.tree.set_status("A.B.Test2", TestStatus::Failed);
        app.tree.set_status("D.Test4", TestStatus::Failed);
        app.handle_action(Action::ToggleFailuresOnly);

        app.handle_filter_key(filter_key(KeyCode::Char('/')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('e')));
        app.handle_filter_key(filter_key(KeyCode::Char('s')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('4')));
        app.handle_filter_key(filter_key(KeyCode::Enter));

        assert_eq!(visible_fqns(&app), vec!["D", "D.Test4"]);
    }

    #[test]
    fn finished_run_snapshots_only_current_run_failures() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter);
        app.tree.set_status("D.Test4", TestStatus::Failed);

        app.run_selected();
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".to_string(),
            passed: false,
            duration_ms: 12,
        });
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test2".to_string(),
            passed: true,
            duration_ms: 8,
        });
        app.apply_test_event(TestEvent::Finished);

        assert_eq!(
            app.last_run_failed_tests,
            Some(vec!["A.B.Test1".to_string()])
        );
    }

    #[test]
    fn rerun_failed_starts_exact_failed_snapshot() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());
        app.last_run_failed_tests = Some(vec!["D.Test4".to_string(), "A.B.Test2".to_string()]);

        app.handle_action(Action::RerunFailed);

        assert_eq!(
            starter.filters(),
            vec![Some(
                "FullyQualifiedName=A.B.Test2|FullyQualifiedName=D.Test4".to_string()
            )]
        );
        assert!(app.running);
        assert_eq!(
            app.output_lines.first().map(String::as_str),
            Some("Re-running 2 failed tests")
        );
    }

    #[test]
    fn rerun_failed_shows_notice_before_any_run_completes() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());

        app.handle_action(Action::RerunFailed);

        assert_eq!(
            app.status_message.as_deref(),
            Some("No completed run to rerun failures from")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn rerun_failed_shows_notice_when_run_is_already_in_progress() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());
        app.running = true;
        app.last_run_failed_tests = Some(vec!["A.B.Test1".to_string()]);

        app.handle_action(Action::RerunFailed);

        assert_eq!(
            app.status_message.as_deref(),
            Some("Wait for the current test run to finish")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn rerun_failed_shows_notice_when_last_run_had_no_failures() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter.clone());
        app.last_run_failed_tests = Some(Vec::new());

        app.handle_action(Action::RerunFailed);

        assert_eq!(
            app.status_message.as_deref(),
            Some("Last run had no failed tests")
        );
        assert!(starter.filters().is_empty());
    }

    #[test]
    fn failures_only_view_keeps_rerun_targets_visible_while_running() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter);
        app.tree.set_status("A.B.Test2", TestStatus::Failed);
        app.last_run_failed_tests = Some(vec!["A.B.Test2".to_string()]);
        app.handle_action(Action::ToggleFailuresOnly);

        app.handle_action(Action::RerunFailed);

        assert_eq!(visible_fqns(&app), vec!["A", "A.B", "A.B.Test2"]);
        assert_eq!(
            app.tree.find("A.B.Test2").map(TestNode::aggregate_status),
            Some(TestStatus::Running)
        );
    }

    #[test]
    fn filter_typing_updates_visible_live() {
        let mut app = test_app();

        assert!(app.handle_filter_key(filter_key(KeyCode::Char('/'))));
        assert!(app.handle_filter_key(filter_key(KeyCode::Char('t'))));
        assert!(app.handle_filter_key(filter_key(KeyCode::Char('e'))));
        assert!(app.handle_filter_key(filter_key(KeyCode::Char('s'))));
        assert!(app.handle_filter_key(filter_key(KeyCode::Char('t'))));
        assert!(app.handle_filter_key(filter_key(KeyCode::Char('1'))));

        assert!(app.is_filter_visible());
        assert!(app.is_filter_editing());
        assert_eq!(app.filter_query(), "test1");
        assert_eq!(visible_fqns(&app), vec!["A", "A.B", "A.B.Test1"]);
    }

    #[test]
    fn enter_keeps_filter_applied_and_escape_clears_it() {
        let mut app = test_app();

        app.handle_filter_key(filter_key(KeyCode::Char('/')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('e')));
        app.handle_filter_key(filter_key(KeyCode::Char('s')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('1')));
        app.handle_filter_key(filter_key(KeyCode::Enter));

        assert!(app.has_active_filter());
        assert!(app.is_filter_visible());
        assert!(!app.is_filter_editing());
        assert_eq!(visible_fqns(&app), vec!["A", "A.B", "A.B.Test1"]);

        app.handle_filter_key(filter_key(KeyCode::Esc));

        assert!(!app.has_active_filter());
        assert!(!app.is_filter_visible());
        assert_eq!(app.filter_query(), "");
        assert_eq!(visible_fqns(&app), vec!["A", "D"]);
    }

    #[test]
    fn expand_actions_do_nothing_while_filter_is_active() {
        let mut app = test_app();

        app.handle_filter_key(filter_key(KeyCode::Char('/')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('e')));
        app.handle_filter_key(filter_key(KeyCode::Char('s')));
        app.handle_filter_key(filter_key(KeyCode::Char('t')));
        app.handle_filter_key(filter_key(KeyCode::Char('1')));
        app.handle_filter_key(filter_key(KeyCode::Enter));

        let filtered_before = visible_fqns(&app);
        app.handle_action_in_area(Action::ToggleExpand, test_area());
        app.handle_action_in_area(Action::CollapseOrParent, test_area());

        assert_eq!(visible_fqns(&app), filtered_before);
    }

    #[test]
    fn move_down_and_up() {
        let mut app = test_app();
        app.move_down();
        assert_eq!(app.cursor, 1);
        app.move_up();
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn move_up_at_top_stays() {
        let mut app = test_app();
        app.move_up();
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn move_down_at_bottom_stays() {
        let mut app = test_app();
        app.move_down();
        app.move_down();
        app.move_down(); // beyond end
        assert_eq!(app.cursor, 1); // clamped to last item
    }

    #[test]
    fn toggle_expand_namespace() {
        let mut app = test_app();
        assert_eq!(app.visible.len(), 2); // A, D
        app.toggle_expand(); // expand A
        assert!(app.expanded.contains("A"));
        assert_eq!(app.visible.len(), 4); // A, B, C, D
    }

    #[test]
    fn toggle_expand_collapse() {
        let mut app = test_app();
        app.toggle_expand(); // expand A
        assert_eq!(app.visible.len(), 4);
        app.toggle_expand(); // collapse A
        assert!(!app.expanded.contains("A"));
        assert_eq!(app.visible.len(), 2);
    }

    #[test]
    fn toggle_expand_on_leaf_does_nothing() {
        let mut app = test_app();
        // Expand A, then D, then move to a Test leaf
        app.toggle_expand(); // expand A (cursor at 0)
        app.cursor = 1; // B
        app.toggle_expand(); // expand B
        app.cursor = 2; // Test1 (leaf)
        let len_before = app.visible.len();
        app.toggle_expand(); // should do nothing
        assert_eq!(app.visible.len(), len_before);
    }

    #[test]
    fn go_top_and_bottom() {
        let mut app = test_app();
        app.go_bottom();
        assert_eq!(app.cursor, 1);
        app.go_top();
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn handle_mouse_selects_clicked_row() {
        let mut app = test_app();
        let area = test_area();
        let click = left_click_for_row(area, 1, app.visible.len());

        app.handle_mouse(click, area);

        assert_eq!(app.cursor, 1);
        assert_eq!(app.focused_pane, FocusedPane::Tree);
    }

    #[test]
    fn handle_mouse_ignores_clicks_outside_tree() {
        let mut app = test_app();
        let area = test_area();
        app.cursor = 1;

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: area.x + area.width - 1,
                row: area.y + 1,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );

        assert_eq!(app.cursor, 1);
    }

    #[test]
    fn handle_mouse_ignores_non_left_clicks() {
        let mut app = test_app();
        let area = test_area();

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Right),
                column: 1,
                row: 1,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );

        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn handle_mouse_ignores_clicks_while_popup_is_open() {
        let mut app = test_app();
        let area = test_area();
        let click = left_click_for_row(area, 1, app.visible.len());
        app.handle_action_in_area(Action::OpenCopyPopup, area);

        app.handle_mouse(click, area);

        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn collapse_or_parent_collapses() {
        let mut app = test_app();
        app.toggle_expand(); // expand A
        assert_eq!(app.visible.len(), 4);
        app.collapse_or_parent(); // collapse A (cursor at A)
        assert_eq!(app.visible.len(), 2);
    }

    #[test]
    fn collapse_or_parent_moves_to_parent() {
        let mut app = test_app();
        app.toggle_expand(); // expand A
        app.cursor = 1; // B (collapsed child of A)
        app.collapse_or_parent(); // should move cursor to A
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn handle_action_quit() {
        let mut app = test_app();
        app.handle_action_in_area(Action::Quit, test_area());
        assert!(app.should_quit);
    }

    #[test]
    fn test_counts_initial() {
        let app = test_app();
        let (passed, failed, running, not_run) = app.test_counts();
        assert_eq!(passed, 0);
        assert_eq!(failed, 0);
        assert_eq!(running, 0);
        assert_eq!(not_run, 4);
    }

    #[test]
    fn test_counts_after_status_update() {
        let mut app = test_app();
        app.tree.set_status("A.B.Test1", TestStatus::Passed);
        app.tree.set_status("A.B.Test2", TestStatus::Failed);
        let (passed, failed, _running, not_run) = app.test_counts();
        assert_eq!(passed, 1);
        assert_eq!(failed, 1);
        assert_eq!(not_run, 2);
    }

    #[test]
    fn scroll_output() {
        let mut app = test_app();
        for i in 0..20 {
            app.output_lines.push(format!("line {i}"));
        }
        app.scroll_output_down();
        assert_eq!(app.output_scroll, 10);
        app.scroll_output_up();
        assert_eq!(app.output_scroll, 0);
    }

    #[test]
    fn output_text_joins_lines_with_newlines() {
        let mut app = test_app();
        app.output_lines = vec![
            "Running tests: A.B".to_string(),
            String::new(),
            "Test run finished.".to_string(),
        ];

        assert_eq!(
            app.output_text().as_deref(),
            Some("Running tests: A.B\n\nTest run finished.")
        );
    }

    #[test]
    fn selected_output_view_filters_to_the_selected_node() {
        let mut app = test_app();
        app.apply_test_event(TestEvent::OutputLine("shared before".into()));
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::TestResult {
            fqn: "D.Test4".into(),
            passed: false,
            duration_ms: 7,
        });
        app.apply_test_event(TestEvent::OutputLine("  Failed D.Test4 [7 ms]".into()));
        app.apply_test_event(TestEvent::OutputLine("Error Message:".into()));
        app.apply_test_event(TestEvent::OutputLine("  boom".into()));
        app.apply_test_event(TestEvent::OutputLine("shared after".into()));

        app.handle_action(Action::ToggleOutputScope);

        assert!(app.output_scope_is_selected());
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );
        assert_eq!(
            app.output_empty_message(),
            None,
            "selected view should show the correlated output for root namespace A"
        );
    }

    #[test]
    fn selected_output_view_updates_when_tree_selection_changes() {
        let mut app = test_app();
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::TestResult {
            fqn: "D.Test4".into(),
            passed: false,
            duration_ms: 7,
        });
        app.apply_test_event(TestEvent::OutputLine("  Failed D.Test4 [7 ms]".into()));
        app.apply_test_event(TestEvent::OutputLine("Error Message:".into()));
        app.apply_test_event(TestEvent::OutputLine("  boom".into()));

        app.handle_action(Action::ToggleOutputScope);
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );

        app.handle_action(Action::GoBottom);
        app.handle_action(Action::ToggleExpand);
        app.handle_action(Action::MoveDown);

        assert_eq!(app.selected_node_text().as_deref(), Some("D.Test4"));
        assert_eq!(
            app.displayed_output_lines(),
            &[
                "  ✗ D.Test4 (7ms)".to_string(),
                "Error Message:".to_string(),
                "  boom".to_string(),
            ]
        );
    }

    #[test]
    fn selected_output_view_has_placeholder_for_uncorrelated_nodes() {
        let mut app = test_app();
        app.handle_action(Action::GoBottom);
        app.handle_action(Action::ToggleExpand);
        app.handle_action(Action::MoveDown);
        assert_eq!(app.selected_node_text().as_deref(), Some("D.Test4"));

        app.handle_action(Action::ToggleOutputScope);

        assert!(app.displayed_output_lines().is_empty());
        assert_eq!(
            app.output_empty_message().as_deref(),
            Some("No correlated output for D.Test4\nPress o to show all output")
        );
    }

    #[test]
    fn starting_unrelated_run_preserves_other_nodes_correlated_output() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter);
        let area = test_area();

        app.handle_action_in_area(Action::RunTests, area);
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::Finished);

        app.handle_action_in_area(Action::ToggleOutputScope, area);
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );

        app.handle_action_in_area(Action::GoBottom, area);
        assert_eq!(app.selected_node_text().as_deref(), Some("D"));
        app.handle_action_in_area(Action::RunTests, area);
        assert!(app.displayed_output_lines().is_empty());

        app.handle_action_in_area(Action::GoTop, area);
        assert_eq!(app.selected_node_text().as_deref(), Some("A"));
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );
    }

    #[test]
    fn starting_run_clears_correlated_output_for_targeted_node() {
        let starter = Rc::new(RecordingTestRunStarter::default());
        let mut app = test_app_with_run_starter(starter);
        let area = test_area();

        app.handle_action_in_area(Action::RunTests, area);
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::Finished);

        app.handle_action_in_area(Action::ToggleOutputScope, area);
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );

        app.handle_action_in_area(Action::RunTests, area);

        assert!(app.displayed_output_lines().is_empty());
        assert_eq!(
            app.output_empty_message().as_deref(),
            Some("No correlated output for A\nPress o to show all output")
        );
    }

    #[test]
    fn open_copy_popup_sets_modal() {
        let mut app = test_app();
        assert!(!app.is_copy_popup_open());
        app.handle_action_in_area(Action::OpenCopyPopup, test_area());
        assert!(app.is_copy_popup_open());
    }

    #[test]
    fn open_help_popup_sets_modal() {
        let mut app = test_app();
        assert!(!app.is_help_popup_open());
        app.handle_action_in_area(Action::OpenHelpPopup, test_area());
        assert!(app.is_help_popup_open());
    }

    #[test]
    fn focus_navigation_cycles_between_main_panes() {
        let mut app = test_app();
        let area = test_area();

        app.handle_action_in_area(Action::FocusNext, area);
        assert_eq!(app.focused_pane, FocusedPane::Output);
        app.handle_action_in_area(Action::FocusNext, area);
        assert_eq!(app.focused_pane, FocusedPane::CommandLog);
        app.handle_action_in_area(Action::FocusNext, area);
        assert_eq!(app.focused_pane, FocusedPane::Tree);
        app.handle_action_in_area(Action::FocusPrev, area);
        assert_eq!(app.focused_pane, FocusedPane::CommandLog);
    }

    #[test]
    fn output_focus_routes_move_keys_to_output_scroll() {
        let mut app = test_app();
        let area = test_area();
        app.focused_pane = FocusedPane::Output;
        for i in 0..20 {
            app.output_lines.push(format!("line {i}"));
        }

        app.handle_action_in_area(Action::MoveDown, area);
        app.handle_action_in_area(Action::MoveDown, area);
        app.handle_action_in_area(Action::MoveUp, area);

        assert_eq!(app.output_scroll, 1);
    }

    #[test]
    fn tree_navigation_updates_selected_output_view() {
        let mut app = test_app();
        let area = test_area();
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::TestResult {
            fqn: "D.Test4".into(),
            passed: false,
            duration_ms: 7,
        });
        app.apply_test_event(TestEvent::OutputLine("  Failed D.Test4 [7 ms]".into()));
        app.apply_test_event(TestEvent::OutputLine("Error Message:".into()));

        app.handle_action_in_area(Action::ToggleOutputScope, area);
        assert_eq!(
            app.displayed_output_lines(),
            &["  ✓ A.B.Test1 (1ms)".to_string()]
        );

        app.handle_action_in_area(Action::MoveDown, area);

        assert_eq!(app.selected_node_text().as_deref(), Some("D"));
        assert_eq!(
            app.displayed_output_lines(),
            &[
                "  ✗ D.Test4 (7ms)".to_string(),
                "Error Message:".to_string()
            ]
        );
    }

    #[test]
    fn output_focus_stops_scrolling_at_bottom() {
        let mut app = test_app();
        let area = test_area();
        app.focused_pane = FocusedPane::Output;
        for i in 0..20 {
            app.output_lines.push(format!("line {i}"));
        }

        for _ in 0..50 {
            app.handle_action_in_area(Action::MoveDown, area);
        }

        assert_eq!(app.output_scroll, app.max_output_scroll_index(area));
    }

    #[test]
    fn mouse_scroll_uses_hovered_output_pane_without_changing_focus() {
        let mut app = test_app();
        let area = test_area();
        let output = crate::tui::pane_area(area, FocusedPane::Output);
        app.focused_pane = FocusedPane::Tree;
        for i in 0..20 {
            app.output_lines.push(format!("line {i}"));
        }

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::ScrollDown,
                column: output.x + 1,
                row: output.y + 1,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );

        assert_eq!(app.focused_pane, FocusedPane::Tree);
        assert_eq!(app.output_scroll, 3);
    }

    #[test]
    fn left_click_focuses_output_pane() {
        let mut app = test_app();
        let area = test_area();
        let output = crate::tui::pane_area(area, FocusedPane::Output);
        app.focused_pane = FocusedPane::Tree;

        app.handle_mouse(
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: output.x + 1,
                row: output.y + 1,
                modifiers: KeyModifiers::NONE,
            },
            area,
        );

        assert_eq!(app.focused_pane, FocusedPane::Output);
    }

    #[test]
    fn popup_suppresses_visible_pane_focus() {
        let mut app = test_app();
        app.focused_pane = FocusedPane::Output;
        app.handle_action_in_area(Action::OpenCopyPopup, test_area());

        assert!(!app.is_pane_focused(FocusedPane::Tree));
        assert!(!app.is_pane_focused(FocusedPane::Output));
        assert!(!app.is_pane_focused(FocusedPane::CommandLog));
    }

    #[test]
    fn popup_dismiss_closes_popup() {
        let mut app = test_app();
        app.handle_action_in_area(Action::OpenCopyPopup, test_area());
        app.handle_popup_action(PopupAction::Dismiss);
        assert!(!app.has_active_modal());
    }

    #[test]
    fn help_popup_dismiss_closes_popup() {
        let mut app = test_app();
        app.handle_action_in_area(Action::OpenHelpPopup, test_area());

        assert!(app.handle_modal_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!app.has_active_modal());
    }

    #[test]
    fn modal_key_handling_allows_global_quit() {
        let mut app = test_app();
        app.handle_action_in_area(Action::OpenHelpPopup, test_area());

        assert!(!app.handle_modal_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL,)));
        assert!(app.is_help_popup_open());
    }

    #[test]
    fn popup_copy_output_copies_and_closes() {
        let clipboard = Rc::new(RecordingClipboard::default());
        let mut app = test_app_with_clipboard(clipboard.clone());
        app.output_lines = vec!["first line".to_string(), "second line".to_string()];
        app.handle_action_in_area(Action::OpenCopyPopup, test_area());

        app.handle_popup_action(PopupAction::CopyOutput);

        assert!(!app.has_active_modal());
        let copies = clipboard.copies.borrow();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0], "first line\nsecond line");
        assert_eq!(
            app.status_message.as_deref(),
            Some("Copied output to clipboard")
        );
    }

    #[test]
    fn popup_copy_output_reports_empty() {
        let clipboard = Rc::new(RecordingClipboard::default());
        let mut app = test_app_with_clipboard(clipboard.clone());

        app.handle_popup_action(PopupAction::CopyOutput);

        assert!(clipboard.copies.borrow().is_empty());
        assert_eq!(app.status_message.as_deref(), Some("No output to copy"));
    }

    #[test]
    fn popup_copy_output_reports_clipboard_failure() {
        let clipboard = Rc::new(RecordingClipboard::default());
        clipboard.fail_next("boom");

        let mut app = test_app_with_clipboard(clipboard);
        app.output_lines = vec!["failed".to_string()];

        app.handle_popup_action(PopupAction::CopyOutput);

        assert_eq!(
            app.status_message.as_deref(),
            Some("Failed to copy output: boom")
        );
    }

    #[test]
    fn popup_copy_selected_node() {
        let clipboard = Rc::new(RecordingClipboard::default());
        let mut app = test_app_with_clipboard(clipboard.clone());
        // cursor is at 0, which is the first visible node ("A")
        app.handle_action_in_area(Action::OpenCopyPopup, test_area());

        app.handle_popup_action(PopupAction::CopySelectedNode);

        assert!(!app.has_active_modal());
        let copies = clipboard.copies.borrow();
        assert_eq!(copies.len(), 1);
        assert_eq!(copies[0], "A");
        assert!(app.status_message.as_deref().unwrap().contains("Copied"));
    }

    #[test]
    fn selected_node_text_returns_fqn() {
        let app = test_app();
        assert_eq!(app.selected_node_text().as_deref(), Some("A"));
    }

    #[test]
    fn finished_scrolls_to_first_failure() {
        let mut app = test_app();
        app.apply_test_event(TestEvent::OutputLine("build output".into()));
        app.apply_test_event(TestEvent::OutputLine("more noise".into()));
        // A passing test first — this is the first result line
        let first_result = app.output_lines.len();
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        // Then a failure
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test2".into(),
            passed: false,
            duration_ms: 3,
        });
        // Finish — should scroll to the first result line
        app.apply_test_event(TestEvent::Finished);
        assert_eq!(app.output_scroll, first_result);
    }

    #[test]
    fn finished_scrolls_to_results_when_all_pass() {
        let mut app = test_app();
        app.apply_test_event(TestEvent::OutputLine("output".into()));
        let first_result = app.output_lines.len();
        app.apply_test_event(TestEvent::TestResult {
            fqn: "A.B.Test1".into(),
            passed: true,
            duration_ms: 1,
        });
        app.apply_test_event(TestEvent::Finished);
        // Should scroll to the first result, not the bottom
        assert_eq!(app.output_scroll, first_result);
    }

    #[test]
    fn first_result_line_reset_on_new_run() {
        let mut app = test_app();
        app.first_result_line = Some(5);
        app.output_lines.clear();
        app.output_scroll = 0;
        app.first_result_line = None;
        assert!(app.first_result_line.is_none());
    }
}
