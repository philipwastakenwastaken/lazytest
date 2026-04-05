//! Scrollable output panel widget for the right panel.
//!
//! A stateless widget that renders lines of test output with
//! scroll support.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

use super::scroll;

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
    /// Placeholder text shown when there are no lines for the current output view.
    pub empty_message: Option<&'a str>,
    /// Style applied to the scrollbar.
    pub scrollbar_style: Style,
}

impl<'a> OutputPanelWidget<'a> {
    /// Create a new `OutputPanelWidget`.
    pub fn new(lines: &'a [String], scroll: usize, running: bool) -> Self {
        Self {
            lines,
            scroll,
            running,
            block: None,
            empty_message: None,
            scrollbar_style: Style::default(),
        }
    }

    /// Set the block decoration.
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Set placeholder text to show when there are no lines.
    pub fn empty_message(mut self, message: Option<&'a str>) -> Self {
        self.empty_message = message;
        self
    }

    /// Set the scrollbar style.
    pub fn scrollbar_style(mut self, style: Style) -> Self {
        self.scrollbar_style = style;
        self
    }
}

impl Widget for OutputPanelWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let inner = if let Some(block) = &self.block {
            let inner = block.inner(area);
            block.clone().render(area, buf);
            inner
        } else {
            area
        };

        if inner.width == 0 || inner.height == 0 {
            return;
        }

        if self.lines.is_empty() {
            if let Some(message) = self.empty_message {
                Paragraph::new(message)
                    .style(
                        Style::default()
                            .fg(Color::DarkGray)
                            .add_modifier(Modifier::ITALIC),
                    )
                    .wrap(Wrap { trim: true })
                    .render(inner, buf);
            }
            return;
        }

        let total_rows =
            scroll::wrapped_row_count(self.lines.iter().map(String::as_str), inner.width);
        let show_scrollbar =
            scroll::needs_scrollbar(total_rows, usize::from(inner.height)) && inner.width > 1;
        let content_area = scroll::content_area(inner, show_scrollbar);
        let total_rows =
            scroll::wrapped_row_count(self.lines.iter().map(String::as_str), content_area.width);
        let scroll = scroll::scroll_offset_for_line(
            self.lines.iter().map(String::as_str),
            self.scroll,
            content_area.width,
        );
        let scroll = scroll::clamp_scroll(scroll, total_rows, usize::from(content_area.height));

        let text_lines: Vec<Line> = self
            .lines
            .iter()
            .map(|l| {
                let trimmed = l.trim();
                let style = if l.contains("✗") || trimmed.starts_with("Failed ") {
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                } else if l.contains("✓") || trimmed.starts_with("Passed ") {
                    Style::default().fg(Color::Green)
                } else if trimmed.starts_with("Error Message:")
                    || trimmed.starts_with("Assert.")
                    || trimmed.starts_with("Expected:")
                    || trimmed.starts_with("Actual:")
                {
                    Style::default().fg(Color::Red)
                } else if trimmed.starts_with("Stack Trace:") {
                    Style::default().fg(Color::DarkGray)
                } else if trimmed.starts_with("at ") {
                    Style::default().fg(Color::DarkGray)
                } else if trimmed == "Test Run Failed." {
                    Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
                } else if trimmed == "Test Run Successful." {
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                Line::styled(l.as_str(), style)
            })
            .collect();

        Paragraph::new(text_lines)
            .wrap(Wrap { trim: false })
            .scroll((scroll as u16, 0))
            .render(content_area, buf);

        if show_scrollbar {
            scroll::render_vertical_scrollbar(
                buf,
                inner,
                scroll,
                total_rows,
                usize::from(content_area.height),
                self.scrollbar_style,
            );
        }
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

    #[test]
    fn renders_empty_message_when_view_has_no_lines() {
        let backend = TestBackend::new(40, 6);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines: Vec<String> = vec![];

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = OutputPanelWidget::new(&lines, 0, false)
                    .block(Block::default().borders(Borders::ALL).title("Output"))
                    .empty_message(Some("No correlated output"));
                frame.render_widget(widget, area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered = (0..6)
            .map(|y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("No correlated output"));
    }

    #[test]
    fn renders_scrollbar_when_output_overflows() {
        let backend = TestBackend::new(20, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = OutputPanelWidget::new(&lines, 0, false)
                    .block(Block::default().borders(Borders::ALL).title("Output"));
                frame.render_widget(widget, area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let scrollbar_cells = (1..=3)
            .map(|y| buffer[(18, y)].symbol().to_string())
            .collect::<Vec<_>>();

        assert!(scrollbar_cells.iter().any(|cell| cell == "┃"));
        assert!(
            scrollbar_cells
                .iter()
                .all(|cell| cell == "┃" || cell == "┆")
        );
    }

    #[test]
    fn clamps_rendered_scroll_to_bottom() {
        let backend = TestBackend::new(20, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let lines: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = OutputPanelWidget::new(&lines, 99, false)
                    .block(Block::default().borders(Borders::ALL).title("Output"));
                frame.render_widget(widget, area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let row_text = |y| (1..=6).map(|x| buffer[(x, y)].symbol()).collect::<String>();

        assert_eq!(row_text(1), "line 7");
        assert_eq!(row_text(2), "line 8");
        assert_eq!(row_text(3), "line 9");
    }
}
