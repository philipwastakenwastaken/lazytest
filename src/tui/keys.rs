//! Key binding constants and help text.
//!
//! All key bindings are defined here so they can be referenced from both
//! the event handler and the help/status bar.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// High-level actions the user can trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Move cursor up in the tree.
    MoveUp,
    /// Move cursor down in the tree.
    MoveDown,
    /// Move pane focus to the previous pane.
    FocusPrev,
    /// Move pane focus to the next pane.
    FocusNext,
    /// Toggle expand/collapse on the selected namespace.
    ToggleExpand,
    /// Collapse current or move to parent namespace.
    CollapseOrParent,
    /// Run tests for the selected node.
    RunTests,
    /// Toggle mark on the current tree row.
    ToggleMark,
    /// Run all currently marked rows together.
    RunMarked,
    /// Toggle failures-only tree mode.
    ToggleFailuresOnly,
    /// Toggle the output pane between all output and selected-node output.
    ToggleOutputScope,
    /// Re-run the failed tests from the last completed run.
    RerunFailed,
    /// Re-discover tests from the project.
    Rediscover,
    /// Open the copy popup menu.
    OpenCopyPopup,
    /// Jump to the top of the tree.
    GoTop,
    /// Jump to the bottom of the tree.
    GoBottom,
    /// Scroll the focused pane up by roughly one page.
    PageUp,
    /// Scroll the focused pane down by roughly one page.
    PageDown,
    /// Quit the application.
    Quit,
}

/// Actions available inside the copy popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupAction {
    /// Copy the output log to the clipboard.
    CopyOutput,
    /// Copy the selected test node's FQN to the clipboard.
    CopySelectedNode,
    /// Dismiss the popup without copying.
    Dismiss,
}

/// Map a crossterm [`KeyEvent`] to an [`Action`], if any.
pub fn action_from_key(key: KeyEvent) -> Option<Action> {
    // Ctrl+C always quits
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Some(Action::Quit);
    }

    // Vim-style single-line scrolling for the focused pane.
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('y') {
        return Some(Action::MoveUp);
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('e') {
        return Some(Action::MoveDown);
    }

    match key.code {
        KeyCode::Char('q') => Some(Action::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::MoveUp),
        KeyCode::Char('l') | KeyCode::Right => Some(Action::FocusNext),
        KeyCode::Char('h') | KeyCode::Left => Some(Action::FocusPrev),
        KeyCode::Char(' ') => Some(Action::ToggleExpand),
        KeyCode::Backspace => Some(Action::CollapseOrParent),
        KeyCode::Enter => Some(Action::RunTests),
        KeyCode::Char('m') => Some(Action::ToggleMark),
        KeyCode::Char('M') => Some(Action::RunMarked),
        KeyCode::Char('f') => Some(Action::ToggleFailuresOnly),
        KeyCode::Char('o') => Some(Action::ToggleOutputScope),
        KeyCode::Char('R') => Some(Action::RerunFailed),
        KeyCode::Char('r') => Some(Action::Rediscover),
        KeyCode::Char('y') => Some(Action::OpenCopyPopup),
        KeyCode::Char('g') => Some(Action::GoTop),
        KeyCode::Char('G') => Some(Action::GoBottom),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::PageDown => Some(Action::PageDown),
        _ => None,
    }
}

/// Map a crossterm [`KeyEvent`] to a [`PopupAction`] inside the copy popup.
///
/// Unknown keys dismiss the popup.
pub fn popup_action_from_key(key: KeyEvent) -> PopupAction {
    match key.code {
        KeyCode::Char('o') => PopupAction::CopyOutput,
        KeyCode::Char('t') => PopupAction::CopySelectedNode,
        _ => PopupAction::Dismiss,
    }
}

/// Full-length help text for wide status bars.
pub fn help_text() -> &'static str {
    "Filter: / | Mark: m | Run marked: M | Failures: f | Output: o | Rerun: R | Focus: h/l | Move: j/k | Scroll: Ctrl+Y/Ctrl+E | Expand: Space | Copy: y | Run: Enter | Quit: q"
}

/// Medium-length help text for narrower status bars.
pub fn compact_help_text() -> &'static str {
    "Filter: / | Mark: m | Run marked: M | Failures: f | Output: o | Rerun: R | Focus: h/l | Move: j/k | Run: Enter | Quit: q"
}

/// Minimal help text for very narrow status bars.
pub fn minimal_help_text() -> &'static str {
    "Mark: m | Run marked: M | Quit: q"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEventKind;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn key_with_mod(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: crossterm::event::KeyEventState::NONE,
        }
    }

    #[test]
    fn quit_keys() {
        assert_eq!(action_from_key(key(KeyCode::Char('q'))), Some(Action::Quit));
        assert_eq!(
            action_from_key(key_with_mod(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Some(Action::Quit)
        );
    }

    #[test]
    fn navigation_keys() {
        assert_eq!(
            action_from_key(key(KeyCode::Char('j'))),
            Some(Action::MoveDown)
        );
        assert_eq!(action_from_key(key(KeyCode::Down)), Some(Action::MoveDown));
        assert_eq!(
            action_from_key(key(KeyCode::Char('k'))),
            Some(Action::MoveUp)
        );
        assert_eq!(action_from_key(key(KeyCode::Up)), Some(Action::MoveUp));
    }

    #[test]
    fn focus_keys() {
        assert_eq!(
            action_from_key(key(KeyCode::Char('l'))),
            Some(Action::FocusNext)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Right)),
            Some(Action::FocusNext)
        );
        assert_eq!(action_from_key(key(KeyCode::Left)), Some(Action::FocusPrev));
        assert_eq!(
            action_from_key(key(KeyCode::Char('h'))),
            Some(Action::FocusPrev)
        );
    }

    #[test]
    fn expand_collapse_keys() {
        assert_eq!(
            action_from_key(key(KeyCode::Char(' '))),
            Some(Action::ToggleExpand)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Backspace)),
            Some(Action::CollapseOrParent)
        );
    }

    #[test]
    fn action_keys() {
        assert_eq!(action_from_key(key(KeyCode::Enter)), Some(Action::RunTests));
        assert_eq!(
            action_from_key(key(KeyCode::Char('m'))),
            Some(Action::ToggleMark)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('M'))),
            Some(Action::RunMarked)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('f'))),
            Some(Action::ToggleFailuresOnly)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('o'))),
            Some(Action::ToggleOutputScope)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('R'))),
            Some(Action::RerunFailed)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('r'))),
            Some(Action::Rediscover)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('y'))),
            Some(Action::OpenCopyPopup)
        );
    }

    #[test]
    fn ctrl_scroll_keys() {
        assert_eq!(
            action_from_key(key_with_mod(KeyCode::Char('y'), KeyModifiers::CONTROL)),
            Some(Action::MoveUp)
        );
        assert_eq!(
            action_from_key(key_with_mod(KeyCode::Char('e'), KeyModifiers::CONTROL)),
            Some(Action::MoveDown)
        );
    }

    #[test]
    fn go_top_bottom() {
        assert_eq!(
            action_from_key(key(KeyCode::Char('g'))),
            Some(Action::GoTop)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Char('G'))),
            Some(Action::GoBottom)
        );
    }

    #[test]
    fn unknown_key_returns_none() {
        assert_eq!(action_from_key(key(KeyCode::Char('z'))), None);
    }

    #[test]
    fn help_text_uses_action_keybind_format() {
        assert_eq!(
            help_text(),
            "Filter: / | Mark: m | Run marked: M | Failures: f | Output: o | Rerun: R | Focus: h/l | Move: j/k | Scroll: Ctrl+Y/Ctrl+E | Expand: Space | Copy: y | Run: Enter | Quit: q"
        );
    }

    #[test]
    fn compact_help_text_is_shorter() {
        assert!(compact_help_text().len() < help_text().len());
        assert_eq!(
            compact_help_text(),
            "Filter: / | Mark: m | Run marked: M | Failures: f | Output: o | Rerun: R | Focus: h/l | Move: j/k | Run: Enter | Quit: q"
        );
    }

    #[test]
    fn minimal_help_text_is_shortest() {
        assert!(minimal_help_text().len() < compact_help_text().len());
        assert_eq!(minimal_help_text(), "Mark: m | Run marked: M | Quit: q");
    }

    #[test]
    fn popup_action_copy_output() {
        assert_eq!(
            popup_action_from_key(key(KeyCode::Char('o'))),
            PopupAction::CopyOutput
        );
    }

    #[test]
    fn popup_action_copy_selected() {
        assert_eq!(
            popup_action_from_key(key(KeyCode::Char('t'))),
            PopupAction::CopySelectedNode
        );
    }

    #[test]
    fn popup_action_dismiss_on_esc() {
        assert_eq!(
            popup_action_from_key(key(KeyCode::Esc)),
            PopupAction::Dismiss
        );
    }

    #[test]
    fn popup_action_dismiss_on_unknown() {
        assert_eq!(
            popup_action_from_key(key(KeyCode::Char('x'))),
            PopupAction::Dismiss
        );
    }
}
