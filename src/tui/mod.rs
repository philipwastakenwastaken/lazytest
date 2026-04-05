//! Terminal UI layer — ratatui + crossterm application.
//!
//! This module owns the terminal lifecycle, application state machine,
//! event polling, key bindings, and widget rendering.

pub mod app;
pub mod bootstrap;
pub mod clipboard;
pub mod event;
pub mod keys;
pub mod terminal;
pub mod widgets;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Paragraph};

use self::app::{App, FocusedPane};
use self::widgets::command_log::CommandLogWidget;
use self::widgets::copy_popup::CopyPopupWidget;
use self::widgets::help_popup::HelpPopupWidget;
use self::widgets::output_panel::OutputPanelWidget;
use self::widgets::popup::centered_rect;
use self::widgets::summary_panel::SummaryPanelWidget;
use self::widgets::test_tree::TestTreeWidget;

const SUMMARY_HEIGHT: u16 = 3;
const COMMAND_LOG_HEIGHT: u16 = 5;
pub(crate) const STATUS_BAR_TEXT_COLOR: Color = Color::Rgb(140, 180, 230);
pub(crate) const FOCUS_COLOR: Color = Color::Rgb(110, 165, 110);
const STATUS_BAR_SEPARATOR: &str = " | ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppLayout {
    pub(crate) tree: Rect,
    pub(crate) summary: Rect,
    pub(crate) output: Rect,
    pub(crate) command_log: Rect,
    pub(crate) status: Rect,
}

pub(crate) fn app_layout(area: Rect) -> AppLayout {
    let chunks = Layout::vertical([
        Constraint::Min(0),    // main area
        Constraint::Length(1), // status bar
    ])
    .split(area);

    let main_chunks = Layout::horizontal([
        Constraint::Percentage(30), // tree panel
        Constraint::Percentage(70), // output panel + command log
    ])
    .split(chunks[0]);

    let right_chunks = Layout::vertical([
        Constraint::Length(SUMMARY_HEIGHT),     // summary band
        Constraint::Min(0),                     // output panel
        Constraint::Length(COMMAND_LOG_HEIGHT), // command log
    ])
    .split(main_chunks[1]);

    AppLayout {
        tree: main_chunks[0],
        summary: right_chunks[0],
        output: right_chunks[1],
        command_log: right_chunks[2],
        status: chunks[1],
    }
}

fn tree_content_area(area: Rect) -> Rect {
    pane_inner_area(area, FocusedPane::Tree)
}

pub(crate) fn pane_area(area: Rect, pane: FocusedPane) -> Rect {
    let layout = app_layout(area);
    match pane {
        FocusedPane::Tree => layout.tree,
        FocusedPane::Output => layout.output,
        FocusedPane::CommandLog => layout.command_log,
    }
}

pub(crate) fn pane_inner_area(area: Rect, pane: FocusedPane) -> Rect {
    Block::default()
        .borders(Borders::ALL)
        .inner(pane_area(area, pane))
}

pub(crate) fn pane_at_position(area: Rect, column: u16, row: u16) -> Option<FocusedPane> {
    [
        FocusedPane::Tree,
        FocusedPane::Output,
        FocusedPane::CommandLog,
    ]
    .into_iter()
    .find(|pane| {
        let rect = pane_area(area, *pane);
        rect.width > 0
            && rect.height > 0
            && column >= rect.x
            && column < rect.x.saturating_add(rect.width)
            && row >= rect.y
            && row < rect.y.saturating_add(rect.height)
    })
}

pub fn tree_row_at_position(
    area: Rect,
    column: u16,
    row: u16,
    visible_rows: usize,
    scroll: usize,
) -> Option<usize> {
    let tree_content = tree_content_area(area);
    let max_x = tree_content.x.saturating_add(tree_content.width);
    let max_y = tree_content.y.saturating_add(tree_content.height);

    if column < tree_content.x || column >= max_x || row < tree_content.y || row >= max_y {
        return None;
    }

    let local_row = usize::from(row - tree_content.y);
    let visible_count = visible_rows
        .saturating_sub(scroll)
        .min(usize::from(tree_content.height));
    (local_row < visible_count).then_some(scroll + local_row)
}

/// Draw the full application UI onto the given frame.
pub fn draw(frame: &mut Frame, app: &App) {
    let layout = app_layout(frame.area());
    let (passed, failed, running, not_run) = app.test_counts();

    // Left panel: test tree
    let tree_title = tree_title(app);
    let tree_placeholder = tree_placeholder_message(app);
    let tree_style = pane_style(app.is_pane_focused(FocusedPane::Tree));
    let tree_block = Block::default()
        .borders(Borders::ALL)
        .title(tree_title)
        .border_style(tree_style)
        .title_style(tree_style);
    let tree_widget =
        TestTreeWidget::new(&app.visible, app.cursor, app.tree_scroll, app.marked_fqns())
            .block(tree_block)
            .empty_message(tree_placeholder.as_deref())
            .scrollbar_style(tree_style);
    frame.render_widget(tree_widget, layout.tree);

    // Right top: run overview
    let total = passed + failed + running + not_run;
    let summary_block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Run Overview ({total}) "));
    let summary_widget =
        SummaryPanelWidget::new(passed, failed, running, not_run).block(summary_block);
    frame.render_widget(summary_widget, layout.summary);

    // Right middle: output
    let output_style = pane_style(app.is_pane_focused(FocusedPane::Output));
    let output_empty_message = app.output_empty_message();
    let output_block = Block::default()
        .borders(Borders::ALL)
        .title(output_title(app))
        .border_style(output_style)
        .title_style(output_style);
    let output_widget =
        OutputPanelWidget::new(app.displayed_output_lines(), app.output_scroll, app.running)
            .block(output_block)
            .empty_message(output_empty_message.as_deref())
            .scrollbar_style(output_style);
    frame.render_widget(output_widget, layout.output);

    // Right bottom: command log
    let log_style = pane_style(app.is_pane_focused(FocusedPane::CommandLog));
    let log_block = Block::default()
        .borders(Borders::ALL)
        .title(" Command Log ")
        .border_style(log_style)
        .title_style(log_style);
    let log_widget = CommandLogWidget::new(
        &app.command_log,
        app.command_log_scroll,
        app.command_log_follow_tail,
    )
    .block(log_block)
    .scrollbar_style(log_style);
    frame.render_widget(log_widget, layout.command_log);

    // Status bar
    let status_bar = Paragraph::new(footer_text(layout.status.width, app))
        .style(Style::default().fg(STATUS_BAR_TEXT_COLOR));
    frame.render_widget(status_bar, layout.status);

    // Copy popup overlay
    if app.is_copy_popup_open() {
        let popup_area = centered_rect(frame.area(), 30, 7);
        frame.render_widget(CopyPopupWidget, popup_area);
    } else if app.is_help_popup_open() {
        let popup_area = help_popup_area(frame.area());
        frame.render_widget(HelpPopupWidget::new(keys::help_sections()), popup_area);
    }
}

fn pane_style(is_focused: bool) -> Style {
    if is_focused {
        Style::default().fg(FOCUS_COLOR)
    } else {
        Style::default()
    }
}

fn tree_title(app: &App) -> String {
    if app.discovery_in_progress {
        if app.failures_only_enabled() {
            format!(
                " Tests {} discovering ({}) [failures] ",
                app.discovery_indicator(),
                app.discovered_test_count()
            )
        } else {
            format!(
                " Tests {} discovering ({}) ",
                app.discovery_indicator(),
                app.discovered_test_count()
            )
        }
    } else if app.running {
        if app.failures_only_enabled() {
            " Tests ⟳ [failures] ".to_string()
        } else {
            " Tests ⟳ ".to_string()
        }
    } else {
        if app.failures_only_enabled() {
            " Tests [failures] ".to_string()
        } else {
            " Tests ".to_string()
        }
    }
}

fn tree_placeholder_message(app: &App) -> Option<String> {
    if app.discovery_in_progress && app.visible.is_empty() {
        Some(format!(
            "Discovering tests {}\n{} found so far",
            app.discovery_indicator(),
            app.discovered_test_count()
        ))
    } else if app.failures_only_enabled() && app.visible.is_empty() {
        if app.has_active_filter() {
            Some(format!("No failed tests match \"{}\"", app.filter_query()))
        } else {
            Some("No failed tests".to_string())
        }
    } else if app.has_active_filter() && app.visible.is_empty() {
        Some(format!("No tests match \"{}\"", app.filter_query()))
    } else {
        None
    }
}

fn output_title(app: &App) -> String {
    if let Some(selected) = app.selected_output_target_label() {
        format!(" Output [selected: {selected}] ")
    } else if app.output_scope_is_selected() {
        " Output [selected] ".to_string()
    } else {
        " Output [all] ".to_string()
    }
}

fn help_popup_area(area: Rect) -> Rect {
    let width = area.width.saturating_sub(4).clamp(36, 84);
    let height = area.height.saturating_sub(4).clamp(14, 26);
    centered_rect(area, width, height)
}

fn footer_text(width: u16, app: &App) -> String {
    if app.is_filter_visible() {
        filter_bar_text(width, app.filter_query(), app.is_filter_editing())
    } else {
        status_bar_text(width, app.status_text(), app.marked_count())
    }
}

fn filter_bar_text(width: u16, query: &str, editing: bool) -> String {
    let max_width = usize::from(width);
    if max_width == 0 {
        return String::new();
    }

    let prefix = "Filter: ";
    let suffix = if editing { "_" } else { "" };
    let content = format!("{query}{suffix}");
    let prefix_width = prefix.chars().count();

    if prefix_width >= max_width {
        return truncate_text(prefix, max_width);
    }

    let available = max_width - prefix_width;
    if content.chars().count() <= available {
        return format!("{prefix}{content}");
    }

    if available <= 3 {
        return format!("{prefix}{}", ".".repeat(available));
    }

    let tail: String = content
        .chars()
        .rev()
        .take(available - 3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}...{tail}")
}

fn status_bar_text(width: u16, status_message: Option<&str>, marked_count: usize) -> String {
    let max_width = usize::from(width);
    if max_width == 0 {
        return String::new();
    }

    let help_variants = [
        keys::help_text(),
        keys::compact_help_text(),
        keys::minimal_help_text(),
    ];

    if let Some(message) = status_message {
        for help in &help_variants {
            let candidate = format!("{message}{STATUS_BAR_SEPARATOR}{help}");
            if fits_width(&candidate, max_width) {
                return candidate;
            }
        }

        return truncate_text(message, max_width);
    }

    let mark_summary = (marked_count > 0).then(|| format!("Marked: {marked_count}"));
    for help in &help_variants {
        let candidate = if let Some(mark_summary) = &mark_summary {
            format!("{mark_summary}{STATUS_BAR_SEPARATOR}{help}")
        } else {
            help.clone()
        };
        if fits_width(&candidate, max_width) {
            return candidate;
        }
    }

    if let Some(mark_summary) = mark_summary {
        return truncate_text(&mark_summary, max_width);
    }

    truncate_text(&keys::minimal_help_text(), max_width)
}

fn fits_width(text: &str, max_width: usize) -> bool {
    text.chars().count() <= max_width
}

fn truncate_text(text: &str, max_width: usize) -> String {
    if fits_width(text, max_width) {
        return text.to_string();
    }

    if max_width == 0 {
        return String::new();
    }

    if max_width <= 3 {
        return ".".repeat(max_width);
    }

    let truncated: String = text.chars().take(max_width - 3).collect();
    format!("{truncated}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_row_at_position_maps_inner_rows() {
        let area = Rect::new(0, 0, 100, 20);
        let tree_content = tree_content_area(area);

        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y, 3, 0),
            Some(0)
        );
        assert_eq!(
            tree_row_at_position(area, tree_content.x + 1, tree_content.y + 2, 3, 0),
            Some(2)
        );
    }

    #[test]
    fn tree_row_at_position_ignores_borders_and_right_panel() {
        let area = Rect::new(0, 0, 100, 20);
        let layout = app_layout(area);

        assert_eq!(
            tree_row_at_position(area, layout.tree.x, layout.tree.y + 1, 3, 0),
            None
        );
        assert_eq!(
            tree_row_at_position(area, layout.output.x, layout.output.y, 3, 0),
            None
        );
    }

    #[test]
    fn tree_row_at_position_ignores_blank_rows_below_visible_nodes() {
        let area = Rect::new(0, 0, 100, 20);
        let tree_content = tree_content_area(area);

        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y + 2, 2, 0),
            None
        );
    }

    #[test]
    fn tree_row_at_position_ignores_rows_beyond_rendered_height() {
        let area = Rect::new(0, 0, 20, 4);
        let tree_content = tree_content_area(area);

        assert!(tree_content.height > 0);
        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y, 5, 0),
            Some(0)
        );
        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y + 1, 5, 0),
            None
        );
    }

    #[test]
    fn tree_row_at_position_accounts_for_scroll_offset() {
        let area = Rect::new(0, 0, 100, 20);
        let tree_content = tree_content_area(area);

        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y + 1, 10, 3),
            Some(4)
        );
    }

    #[test]
    fn app_layout_reserves_summary_band_and_command_log() {
        let area = Rect::new(0, 0, 100, 20);
        let layout = app_layout(area);

        assert_eq!(layout.summary.height, SUMMARY_HEIGHT);
        assert_eq!(layout.command_log.height, COMMAND_LOG_HEIGHT);
        assert_eq!(
            layout.summary.y,
            layout.output.y.saturating_sub(SUMMARY_HEIGHT)
        );
        assert!(layout.output.y >= layout.summary.y + layout.summary.height);
        assert!(layout.command_log.y >= layout.output.y + layout.output.height);
    }

    #[test]
    fn status_bar_text_uses_help_only_when_it_fits() {
        let text = status_bar_text(keys::help_text().chars().count() as u16, None, 0);
        assert_eq!(text, keys::help_text());
    }

    #[test]
    fn status_bar_text_uses_compact_help_for_medium_widths() {
        let text = status_bar_text(keys::compact_help_text().chars().count() as u16, None, 0);
        assert_eq!(text, keys::compact_help_text());
    }

    #[test]
    fn status_bar_text_falls_back_to_minimal_help_for_narrow_widths() {
        let text = status_bar_text(50, None, 0);
        assert_eq!(text, keys::minimal_help_text());
    }

    #[test]
    fn status_bar_text_truncates_status_messages_when_needed() {
        let text = status_bar_text(20, Some("Copied output to clipboard"), 0);
        assert_eq!(text.chars().count(), 20);
        assert!(text.ends_with("..."));
    }

    #[test]
    fn status_bar_text_keeps_message_and_minimal_help_when_possible() {
        let text = status_bar_text(60, Some("Copied"), 0);
        assert_eq!(
            text,
            format!("Copied{STATUS_BAR_SEPARATOR}{}", keys::minimal_help_text())
        );
    }

    #[test]
    fn status_bar_text_shows_mark_count_when_present() {
        let expected = format!(
            "Marked: 2{STATUS_BAR_SEPARATOR}{}",
            keys::minimal_help_text()
        );
        let text = status_bar_text(expected.chars().count() as u16, None, 2);

        assert_eq!(text, expected);
    }

    #[test]
    fn footer_text_prefers_filter_bar_when_filter_is_visible() {
        let mut app = App::new(
            crate::domain::TestNode::new(&[]),
            std::path::PathBuf::from("/tmp"),
        );
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        ));
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('a'),
            crossterm::event::KeyModifiers::NONE,
        ));

        let text = footer_text(40, &app);

        assert_eq!(text, "Filter: a_");
    }

    #[test]
    fn filter_bar_text_truncates_from_the_left() {
        let text = filter_bar_text(12, "very-long-filter", true);

        assert_eq!(text, "Filter: ..._");
    }

    #[test]
    fn tree_title_shows_discovery_progress_and_count() {
        let mut app = App::new(
            crate::domain::TestNode::new(&[]),
            std::path::PathBuf::from("/tmp"),
        );
        let (_tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(|| {});
        app.begin_discovery(rx, handle);
        app.tick();

        let title = tree_title(&app);

        assert!(title.contains("discovering"));
        assert!(title.contains("0"));
        assert!(title.contains("/"));
    }

    #[test]
    fn tree_title_marks_failures_only_mode() {
        let mut app = App::new(
            crate::domain::TestNode::new(&["A.Test1".to_string()]),
            std::path::PathBuf::from("/tmp"),
        );

        app.handle_action(keys::Action::ToggleFailuresOnly);

        assert_eq!(tree_title(&app), " Tests [failures] ");
    }

    #[test]
    fn output_title_defaults_to_all_output() {
        let app = App::new(
            crate::domain::TestNode::new(&["A.Test1".to_string()]),
            std::path::PathBuf::from("/tmp"),
        );

        assert_eq!(output_title(&app), " Output [all] ");
    }

    #[test]
    fn output_title_shows_selected_scope_target() {
        let mut app = App::new(
            crate::domain::TestNode::new(&["A.Test1".to_string()]),
            std::path::PathBuf::from("/tmp"),
        );

        app.handle_action(keys::Action::ToggleOutputScope);

        assert_eq!(output_title(&app), " Output [selected: A] ");
    }

    #[test]
    fn tree_placeholder_message_only_shows_for_empty_discovery_tree() {
        let mut app = App::new(
            crate::domain::TestNode::new(&[]),
            std::path::PathBuf::from("/tmp"),
        );
        let (_tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(|| {});
        app.begin_discovery(rx, handle);

        let placeholder = tree_placeholder_message(&app);
        assert!(
            placeholder
                .as_deref()
                .unwrap()
                .contains("Discovering tests")
        );

        app.install_test_tree(&["A.Test1".to_string()]);
        assert!(tree_placeholder_message(&app).is_none());
    }

    #[test]
    fn tree_placeholder_message_shows_filter_no_results() {
        let mut app = App::new(
            crate::domain::TestNode::new(&[]),
            std::path::PathBuf::from("/tmp"),
        );
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        ));
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('x'),
            crossterm::event::KeyModifiers::NONE,
        ));

        assert_eq!(
            tree_placeholder_message(&app).as_deref(),
            Some("No tests match \"x\"")
        );
    }

    #[test]
    fn tree_placeholder_message_shows_no_failed_tests() {
        let mut app = App::new(
            crate::domain::TestNode::new(&["A.Test1".to_string()]),
            std::path::PathBuf::from("/tmp"),
        );

        app.handle_action(keys::Action::ToggleFailuresOnly);

        assert_eq!(
            tree_placeholder_message(&app).as_deref(),
            Some("No failed tests")
        );
    }

    #[test]
    fn tree_placeholder_message_shows_no_failed_tests_matching_filter() {
        let mut app = App::new(
            crate::domain::TestNode::new(&["A.Test1".to_string()]),
            std::path::PathBuf::from("/tmp"),
        );
        app.handle_action(keys::Action::ToggleFailuresOnly);
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('/'),
            crossterm::event::KeyModifiers::NONE,
        ));
        app.handle_filter_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('x'),
            crossterm::event::KeyModifiers::NONE,
        ));

        assert_eq!(
            tree_placeholder_message(&app).as_deref(),
            Some("No failed tests match \"x\"")
        );
    }
}
