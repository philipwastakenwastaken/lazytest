//! Scrollable output panel widget for the right panel.
//!
//! A stateless widget that renders lines of test output with
//! scroll support.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

/// A stateless widget rendering scrollable test output.
pub struct OutputPanelWidget<'a> {
    /// The output lines to display.
    pub lines: &'a [String],
    /// The scroll offset (line index of the top visible line).
    pub scroll: usize,
    /// Whether tests are currently running.
    pub running: bool,
    /// Block decoration.
    pub block: Option<Block<'a>>,
}

impl<'a> OutputPanelWidget<'a> {
    /// Create a new `OutputPanelWidget`.
    pub fn new(lines: &'a [String], scroll: usize, running: bool) -> Self {
        Self {
            lines,
            scroll,
            running,
            block: None,
        }
    }

    /// Set the block decoration.
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }
}

impl Widget for OutputPanelWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let text_lines: Vec<Line> = self
            .lines
            .iter()
            .map(|l| {
                let style = if l.contains("✗") || l.contains("Failed") {
                    Style::default().fg(Color::Red)
                } else if l.contains("✓") || l.contains("Passed") {
                    Style::default().fg(Color::Green)
                } else {
                    Style::default()
                };
                Line::styled(l.as_str(), style)
            })
            .collect();

        let mut paragraph = Paragraph::new(text_lines)
            .wrap(Wrap { trim: false })
            .scroll((self.scroll as u16, 0));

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
        let backend = TestBackend::new(60, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines = vec![
            "Running tests...".to_string(),
            "  ✓ Test1 (42ms)".to_string(),
            "  ✗ Test2".to_string(),
        ];

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = OutputPanelWidget::new(&lines, 0, false)
                    .block(Block::default().borders(Borders::ALL).title("Output"));
                frame.render_widget(widget, area);
            })
            .unwrap();
    }

    #[test]
    fn renders_empty_output() {
        let backend = TestBackend::new(60, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines: Vec<String> = vec![];

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = OutputPanelWidget::new(&lines, 0, false);
                frame.render_widget(widget, area);
            })
            .unwrap();
    }
}
