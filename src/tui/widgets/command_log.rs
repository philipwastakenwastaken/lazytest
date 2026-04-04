//! Passive command log widget for the bottom of the right panel.
//!
//! A stateless widget that renders the shell commands executed by
//! the dotnet client, auto-scrolled to the most recent entry.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

/// A stateless widget rendering a scrollable command log.
pub struct CommandLogWidget<'a> {
    lines: &'a [String],
    block: Option<Block<'a>>,
}

impl<'a> CommandLogWidget<'a> {
    /// Create a new `CommandLogWidget`.
    pub fn new(lines: &'a [String]) -> Self {
        Self { lines, block: None }
    }

    /// Set the block decoration.
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }
}

impl Widget for CommandLogWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let styled_lines: Vec<Line> = self
            .lines
            .iter()
            .map(|l| Line::styled(l.as_str(), Style::default().fg(Color::DarkGray)))
            .collect();

        let inner = if let Some(ref block) = self.block {
            block.inner(area)
        } else {
            area
        };
        let inner_height = inner.height as usize;
        let inner_width = inner.width.max(1) as usize;

        // Calculate total wrapped rows so auto-scroll works correctly.
        let total_rows: usize = self
            .lines
            .iter()
            .map(|l| {
                let len = l.len().max(1);
                (len + inner_width - 1) / inner_width
            })
            .sum();

        let scroll = total_rows.saturating_sub(inner_height);

        let mut paragraph = Paragraph::new(styled_lines)
            .wrap(Wrap { trim: false })
            .scroll((scroll as u16, 0));

        if let Some(block) = self.block {
            paragraph = paragraph.block(block);
        }

        paragraph.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Borders;

    #[test]
    fn renders_without_panic() {
        let backend = TestBackend::new(60, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines = vec![
            "$ dotnet restore".to_string(),
            "$ dotnet build -c Debug".to_string(),
            "$ dotnet test --filter FullyQualifiedName~Foo".to_string(),
        ];

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = CommandLogWidget::new(&lines).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Command Log "),
                );
                frame.render_widget(widget, area);
            })
            .unwrap();
    }

    #[test]
    fn renders_empty_log() {
        let backend = TestBackend::new(60, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines: Vec<String> = vec![];

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = CommandLogWidget::new(&lines);
                frame.render_widget(widget, area);
            })
            .unwrap();
    }
}
