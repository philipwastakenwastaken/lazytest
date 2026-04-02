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
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Borders, Paragraph};

use self::app::App;
use self::widgets::output_panel::OutputPanelWidget;
use self::widgets::test_tree::TestTreeWidget;

/// Draw the full application UI onto the given frame.
pub fn draw(frame: &mut Frame, app: &App) {
    let chunks = Layout::vertical([
        Constraint::Min(0),    // main area
        Constraint::Length(1), // status bar
    ])
    .split(frame.area());

    let main_chunks = Layout::horizontal([
        Constraint::Percentage(30), // tree panel
        Constraint::Percentage(70), // output panel
    ])
    .split(chunks[0]);

    // Left panel: test tree
    let tree_title = if app.running {
        " Tests ⟳ "
    } else {
        " Tests "
    };
    let tree_block = Block::default().borders(Borders::ALL).title(tree_title);
    let tree_widget = TestTreeWidget::new(&app.visible, app.cursor).block(tree_block);
    frame.render_widget(tree_widget, main_chunks[0]);

    // Right panel: output
    let output_block = Block::default().borders(Borders::ALL).title(" Output ");
    let output_widget = OutputPanelWidget::new(&app.output_lines, app.output_scroll, app.running)
        .block(output_block);
    frame.render_widget(output_widget, main_chunks[1]);

    // Status bar
    let (passed, failed, running, not_run) = app.test_counts();
    let counts_text = format!(" ✓{passed}  ✗{failed}  ⟳{running}  ○{not_run}");
    let status_text = match app.status_message.as_deref() {
        Some(message) => format!("{counts_text}  │  {message}  │  {}", keys::help_text()),
        None => format!("{counts_text}  │  {}", keys::help_text()),
    };
    let status_bar =
        Paragraph::new(status_text).style(Style::default().fg(Color::White).bg(Color::DarkGray));
    frame.render_widget(status_bar, chunks[1]);
}
