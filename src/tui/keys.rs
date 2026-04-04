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
    /// Toggle expand/collapse on the selected namespace.
    ToggleExpand,
    /// Collapse current or move to parent namespace.
    CollapseOrParent,
    /// Run tests for the selected node.
    RunTests,
    /// Re-discover tests from the project.
    Rediscover,
    /// Open the copy popup menu.
    OpenCopyPopup,
    /// Jump to the top of the tree.
    GoTop,
    /// Jump to the bottom of the tree.
    GoBottom,
    /// Scroll output panel up.
    ScrollOutputUp,
    /// Scroll output panel down.
    ScrollOutputDown,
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

    match key.code {
        KeyCode::Char('q') => Some(Action::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Action::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Action::MoveUp),
        KeyCode::Char('l') | KeyCode::Right | KeyCode::Char(' ') => Some(Action::ToggleExpand),
        KeyCode::Char('h') | KeyCode::Left => Some(Action::CollapseOrParent),
        KeyCode::Enter => Some(Action::RunTests),
        KeyCode::Char('r') => Some(Action::Rediscover),
        KeyCode::Char('y') => Some(Action::OpenCopyPopup),
        KeyCode::Char('g') => Some(Action::GoTop),
        KeyCode::Char('G') => Some(Action::GoBottom),
        KeyCode::PageUp => Some(Action::ScrollOutputUp),
        KeyCode::PageDown => Some(Action::ScrollOutputDown),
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
    "Select: Click | Navigate: j/k | Run: Enter | Expand: Space | Copy: y | Rediscover: r | Quit: q"
}

/// Medium-length help text for narrower status bars.
pub fn compact_help_text() -> &'static str {
    "Select: Click | Navigate: j/k | Run: Enter | Expand: Space | Quit: q"
}

/// Minimal help text for very narrow status bars.
pub fn minimal_help_text() -> &'static str {
    "Move: j/k | Run: Enter | Expand: Space | Quit: q"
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
    fn expand_collapse_keys() {
        assert_eq!(
            action_from_key(key(KeyCode::Char(' '))),
            Some(Action::ToggleExpand)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Right)),
            Some(Action::ToggleExpand)
        );
        assert_eq!(
            action_from_key(key(KeyCode::Left)),
            Some(Action::CollapseOrParent)
        );
    }

    #[test]
    fn action_keys() {
        assert_eq!(action_from_key(key(KeyCode::Enter)), Some(Action::RunTests));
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
            "Select: Click | Navigate: j/k | Run: Enter | Expand: Space | Copy: y | Rediscover: r | Quit: q"
        );
    }

    #[test]
    fn compact_help_text_is_shorter() {
        assert!(compact_help_text().len() < help_text().len());
        assert_eq!(
            compact_help_text(),
            "Select: Click | Navigate: j/k | Run: Enter | Expand: Space | Quit: q"
        );
    }

    #[test]
    fn minimal_help_text_is_shortest() {
        assert!(minimal_help_text().len() < compact_help_text().len());
        assert_eq!(
            minimal_help_text(),
            "Move: j/k | Run: Enter | Expand: Space | Quit: q"
        );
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
