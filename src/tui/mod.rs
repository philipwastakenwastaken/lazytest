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

use self::app::App;
use self::widgets::command_log::CommandLogWidget;
use self::widgets::copy_popup::CopyPopupWidget;
use self::widgets::output_panel::OutputPanelWidget;
use self::widgets::summary_panel::SummaryPanelWidget;
use self::widgets::test_tree::TestTreeWidget;

const SUMMARY_HEIGHT: u16 = 3;
const COMMAND_LOG_HEIGHT: u16 = 3;
const STATUS_BAR_TEXT_COLOR: Color = Color::Rgb(140, 180, 230);
const STATUS_BAR_SEPARATOR: &str = " | ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AppLayout {
    tree: Rect,
    summary: Rect,
    output: Rect,
    command_log: Rect,
    status: Rect,
}

fn app_layout(area: Rect) -> AppLayout {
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
    Block::default()
        .borders(Borders::ALL)
        .inner(app_layout(area).tree)
}

pub fn tree_row_at_position(
    area: Rect,
    column: u16,
    row: u16,
    visible_rows: usize,
) -> Option<usize> {
    let tree_content = tree_content_area(area);
    let max_x = tree_content.x.saturating_add(tree_content.width);
    let max_y = tree_content.y.saturating_add(tree_content.height);

    if column < tree_content.x || column >= max_x || row < tree_content.y || row >= max_y {
        return None;
    }

    let row_index = usize::from(row - tree_content.y);
    let rendered_rows = visible_rows.min(usize::from(tree_content.height));
    (row_index < rendered_rows).then_some(row_index)
}

/// Draw the full application UI onto the given frame.
pub fn draw(frame: &mut Frame, app: &App) {
    let layout = app_layout(frame.area());
    let (passed, failed, running, not_run) = app.test_counts();

    // Left panel: test tree
    let tree_title = if app.running {
        " Tests ⟳ "
    } else {
        " Tests "
    };
    let tree_block = Block::default().borders(Borders::ALL).title(tree_title);
    let tree_widget = TestTreeWidget::new(&app.visible, app.cursor).block(tree_block);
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
    let output_block = Block::default().borders(Borders::ALL).title(" Output ");
    let output_widget = OutputPanelWidget::new(&app.output_lines, app.output_scroll, app.running)
        .block(output_block);
    frame.render_widget(output_widget, layout.output);

    // Right bottom: command log
    let log_block = Block::default()
        .borders(Borders::ALL)
        .title(" Command Log ");
    let log_widget = CommandLogWidget::new(&app.command_log).block(log_block);
    frame.render_widget(log_widget, layout.command_log);

    // Status bar
    let status_bar = Paragraph::new(status_bar_text(
        layout.status.width,
        app.status_message.as_deref(),
    ))
    .style(Style::default().fg(STATUS_BAR_TEXT_COLOR));
    frame.render_widget(status_bar, layout.status);

    // Copy popup overlay
    if app.show_copy_popup {
        let popup_area = CopyPopupWidget::centered_rect(frame.area(), 30, 7);
        frame.render_widget(CopyPopupWidget, popup_area);
    }
}

fn status_bar_text(width: u16, status_message: Option<&str>) -> String {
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
        for help in help_variants {
            let candidate = format!("{message}{STATUS_BAR_SEPARATOR}{help}");
            if fits_width(&candidate, max_width) {
                return candidate;
            }
        }

        return truncate_text(message, max_width);
    }

    for help in help_variants {
        if fits_width(help, max_width) {
            return help.to_string();
        }
    }

    truncate_text(keys::minimal_help_text(), max_width)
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
            tree_row_at_position(area, tree_content.x, tree_content.y, 3),
            Some(0)
        );
        assert_eq!(
            tree_row_at_position(area, tree_content.x + 1, tree_content.y + 2, 3),
            Some(2)
        );
    }

    #[test]
    fn tree_row_at_position_ignores_borders_and_right_panel() {
        let area = Rect::new(0, 0, 100, 20);
        let layout = app_layout(area);

        assert_eq!(
            tree_row_at_position(area, layout.tree.x, layout.tree.y + 1, 3),
            None
        );
        assert_eq!(
            tree_row_at_position(area, layout.output.x, layout.output.y, 3),
            None
        );
    }

    #[test]
    fn tree_row_at_position_ignores_blank_rows_below_visible_nodes() {
        let area = Rect::new(0, 0, 100, 20);
        let tree_content = tree_content_area(area);

        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y + 2, 2),
            None
        );
    }

    #[test]
    fn tree_row_at_position_ignores_rows_beyond_rendered_height() {
        let area = Rect::new(0, 0, 20, 4);
        let tree_content = tree_content_area(area);

        assert!(tree_content.height > 0);
        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y, 5),
            Some(0)
        );
        assert_eq!(
            tree_row_at_position(area, tree_content.x, tree_content.y + 1, 5),
            None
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
        let text = status_bar_text(120, None);
        assert_eq!(text, keys::help_text());
    }

    #[test]
    fn status_bar_text_uses_compact_help_for_medium_widths() {
        let text = status_bar_text(70, None);
        assert_eq!(text, keys::compact_help_text());
    }

    #[test]
    fn status_bar_text_falls_back_to_minimal_help_for_narrow_widths() {
        let text = status_bar_text(50, None);
        assert_eq!(text, keys::minimal_help_text());
    }

    #[test]
    fn status_bar_text_truncates_status_messages_when_needed() {
        let text = status_bar_text(20, Some("Copied output to clipboard"));
        assert_eq!(text.chars().count(), 20);
        assert!(text.ends_with("..."));
    }

    #[test]
    fn status_bar_text_keeps_message_and_minimal_help_when_possible() {
        let text = status_bar_text(60, Some("Copied"));
        assert_eq!(
            text,
            format!("Copied{STATUS_BAR_SEPARATOR}{}", keys::minimal_help_text())
        );
    }
}
