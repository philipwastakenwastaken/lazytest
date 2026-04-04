//! Floating copy-menu popup widget.

use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};

use crate::tui::FOCUS_COLOR;

/// A centered floating popup that shows copy options.
pub struct CopyPopupWidget;

impl CopyPopupWidget {
    /// Compute a centered [`Rect`] inside `area` with the given fixed size.
    pub fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
        let vertical = Layout::vertical([Constraint::Length(height)])
            .flex(Flex::Center)
            .split(area);
        let horizontal = Layout::horizontal([Constraint::Length(width)])
            .flex(Flex::Center)
            .split(vertical[0]);
        horizontal[0]
    }
}

impl Widget for CopyPopupWidget {
    fn render(self, area: Rect, buf: &mut ratatui::buffer::Buffer) {
        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Copy ")
            .border_style(Style::default().fg(FOCUS_COLOR))
            .title_style(Style::default().fg(FOCUS_COLOR))
            .style(Style::default().bg(Color::Black));

        let key_style = Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD);
        let desc_style = Style::default().fg(Color::White);

        let lines = vec![
            Line::from(""),
            Line::from(vec![
                Span::styled("  o", key_style),
                Span::styled("  Output log", desc_style),
            ]),
            Line::from(vec![
                Span::styled("  t", key_style),
                Span::styled("  Selected node", desc_style),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                "  Esc to dismiss",
                Style::default().fg(Color::DarkGray),
            )),
        ];

        Clear.render(area, buf);
        Paragraph::new(lines).block(block).render(area, buf);
    }
}
