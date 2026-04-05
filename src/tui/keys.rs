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
    /// Open the full keybindings help popup.
    OpenHelpPopup,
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

/// Actions available inside the help popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpPopupAction {
    /// Dismiss the popup.
    Dismiss,
}

/// A single keybinding/help row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpEntry {
    /// Short action label.
    pub action: &'static str,
    /// Keys that trigger the action.
    pub keys: &'static str,
}

/// A grouped section of keybindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpSection {
    /// Section heading.
    pub title: &'static str,
    /// Rows in this section.
    pub entries: &'static [HelpEntry],
}

const HELP_GENERAL: &[HelpEntry] = &[
    HelpEntry {
        action: "Show help",
        keys: "?",
    },
    HelpEntry {
        action: "Quit",
        keys: "q / Ctrl+C",
    },
];

const HELP_NAVIGATION: &[HelpEntry] = &[
    HelpEntry {
        action: "Move selection",
        keys: "j/k/↑/↓",
    },
    HelpEntry {
        action: "Focus pane",
        keys: "h/l/←/→",
    },
    HelpEntry {
        action: "Scroll pane",
        keys: "Ctrl+Y / Ctrl+E",
    },
    HelpEntry {
        action: "Page up/down",
        keys: "PageUp / PageDown",
    },
    HelpEntry {
        action: "Go top/bottom",
        keys: "g / G",
    },
];

const HELP_TREE: &[HelpEntry] = &[
    HelpEntry {
        action: "Toggle namespace",
        keys: "Space",
    },
    HelpEntry {
        action: "Parent namespace",
        keys: "Backspace",
    },
    HelpEntry {
        action: "Select/focus row",
        keys: "Left click",
    },
    HelpEntry {
        action: "Wheel-scroll pane",
        keys: "Mouse wheel",
    },
];

const HELP_RUNS: &[HelpEntry] = &[
    HelpEntry {
        action: "Run selected",
        keys: "Enter",
    },
    HelpEntry {
        action: "Mark row",
        keys: "m",
    },
    HelpEntry {
        action: "Run marked",
        keys: "M",
    },
    HelpEntry {
        action: "Failures-only",
        keys: "f",
    },
    HelpEntry {
        action: "Rerun failed",
        keys: "R",
    },
    HelpEntry {
        action: "Re-discover",
        keys: "r",
    },
];

const HELP_OUTPUT: &[HelpEntry] = &[
    HelpEntry {
        action: "Output scope",
        keys: "o",
    },
    HelpEntry {
        action: "Open copy menu",
        keys: "y",
    },
    HelpEntry {
        action: "Copy output",
        keys: "o (in copy menu)",
    },
    HelpEntry {
        action: "Copy selected",
        keys: "t (in copy menu)",
    },
];

const HELP_FILTER: &[HelpEntry] = &[
    HelpEntry {
        action: "Open filter",
        keys: "/",
    },
    HelpEntry {
        action: "Apply filter",
        keys: "Enter",
    },
    HelpEntry {
        action: "Clear filter",
        keys: "Esc",
    },
];

const HELP_SECTIONS: &[HelpSection] = &[
    HelpSection {
        title: "General",
        entries: HELP_GENERAL,
    },
    HelpSection {
        title: "Navigation",
        entries: HELP_NAVIGATION,
    },
    HelpSection {
        title: "Tree",
        entries: HELP_TREE,
    },
    HelpSection {
        title: "Runs",
        entries: HELP_RUNS,
    },
    HelpSection {
        title: "Output & Copy",
        entries: HELP_OUTPUT,
    },
    HelpSection {
        title: "Filter",
        entries: HELP_FILTER,
    },
];

const FOOTER_HELP_WIDE: &[HelpEntry] = &[
    HelpEntry {
        action: "Help",
        keys: "?",
    },
    HelpEntry {
        action: "Navigate",
        keys: "j/k h/l",
    },
    HelpEntry {
        action: "Scroll",
        keys: "Ctrl+Y/Ctrl+E",
    },
    HelpEntry {
        action: "Run",
        keys: "Enter / M",
    },
    HelpEntry {
        action: "Filter",
        keys: "/",
    },
    HelpEntry {
        action: "Copy",
        keys: "y",
    },
    HelpEntry {
        action: "Quit",
        keys: "q",
    },
];

const FOOTER_HELP_COMPACT: &[HelpEntry] = &[
    HelpEntry {
        action: "Help",
        keys: "?",
    },
    HelpEntry {
        action: "Navigate",
        keys: "j/k h/l",
    },
    HelpEntry {
        action: "Run",
        keys: "Enter / M",
    },
    HelpEntry {
        action: "Filter",
        keys: "/",
    },
    HelpEntry {
        action: "Quit",
        keys: "q",
    },
];

const FOOTER_HELP_MINIMAL: &[HelpEntry] = &[
    HelpEntry {
        action: "Help",
        keys: "?",
    },
    HelpEntry {
        action: "Run",
        keys: "Enter",
    },
    HelpEntry {
        action: "Quit",
        keys: "q",
    },
];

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
        KeyCode::Char('?') => Some(Action::OpenHelpPopup),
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

/// Map a crossterm [`KeyEvent`] to a [`HelpPopupAction`] inside the help popup.
pub fn help_popup_action_from_key(key: KeyEvent) -> Option<HelpPopupAction> {
    match key.code {
        KeyCode::Esc => Some(HelpPopupAction::Dismiss),
        _ => None,
    }
}

/// Return the grouped keybindings reference used by the help popup.
pub fn help_sections() -> &'static [HelpSection] {
    HELP_SECTIONS
}

fn join_help_entries(entries: &[HelpEntry]) -> String {
    entries
        .iter()
        .map(|entry| format!("{}: {}", entry.action, entry.keys))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Full-length footer help for wide status bars.
pub fn help_text() -> String {
    join_help_entries(FOOTER_HELP_WIDE)
}

/// Medium-length footer help for narrower status bars.
pub fn compact_help_text() -> String {
    join_help_entries(FOOTER_HELP_COMPACT)
}

/// Minimal footer help for very narrow status bars.
pub fn minimal_help_text() -> String {
    join_help_entries(FOOTER_HELP_MINIMAL)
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
        assert_eq!(
            action_from_key(key(KeyCode::Char('?'))),
            Some(Action::OpenHelpPopup)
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
    fn help_text_is_broad_footer_summary() {
        assert_eq!(
            help_text(),
            "Help: ? | Navigate: j/k h/l | Scroll: Ctrl+Y/Ctrl+E | Run: Enter / M | Filter: / | Copy: y | Quit: q"
        );
    }

    #[test]
    fn compact_help_text_is_shorter() {
        assert!(compact_help_text().len() < help_text().len());
        assert_eq!(
            compact_help_text(),
            "Help: ? | Navigate: j/k h/l | Run: Enter / M | Filter: / | Quit: q"
        );
    }

    #[test]
    fn minimal_help_text_is_shortest() {
        assert!(minimal_help_text().len() < compact_help_text().len());
        assert_eq!(minimal_help_text(), "Help: ? | Run: Enter | Quit: q");
    }

    #[test]
    fn help_sections_include_help_opener() {
        let sections = help_sections();
        assert!(
            sections
                .iter()
                .flat_map(|section| section.entries.iter())
                .any(|entry| entry.action == "Show help" && entry.keys == "?")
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

    #[test]
    fn help_popup_dismiss_on_esc() {
        assert_eq!(
            help_popup_action_from_key(key(KeyCode::Esc)),
            Some(HelpPopupAction::Dismiss)
        );
    }

    #[test]
    fn help_popup_ignores_other_keys() {
        assert_eq!(help_popup_action_from_key(key(KeyCode::Char('x'))), None);
        assert_eq!(help_popup_action_from_key(key(KeyCode::Char('?'))), None);
    }
}
