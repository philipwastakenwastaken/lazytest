//! Passive command log widget for the bottom of the right panel.
//!
//! A stateless widget that renders the shell commands executed by
//! the dotnet client, auto-scrolled to the most recent entry.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Paragraph, Widget, Wrap};

use super::scroll;

/// A stateless widget rendering a scrollable command log.
pub struct CommandLogWidget<'a> {
    lines: &'a [String],
    scroll: usize,
    follow_tail: bool,
    block: Option<Block<'a>>,
    scrollbar_style: Style,
}

impl<'a> CommandLogWidget<'a> {
    /// Create a new `CommandLogWidget`.
    pub fn new(lines: &'a [String], scroll: usize, follow_tail: bool) -> Self {
        Self {
            lines,
            scroll,
            follow_tail,
            block: None,
            scrollbar_style: Style::default(),
        }
    }

    /// Set the block decoration.
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }

    /// Set the scrollbar style.
    pub fn scrollbar_style(mut self, style: Style) -> Self {
        self.scrollbar_style = style;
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

        let total_rows =
            scroll::wrapped_row_count(self.lines.iter().map(String::as_str), inner.width);
        let show_scrollbar =
            scroll::needs_scrollbar(total_rows, usize::from(inner.height)) && inner.width > 1;
        let content_area = scroll::content_area(inner, show_scrollbar);
        let total_rows =
            scroll::wrapped_row_count(self.lines.iter().map(String::as_str), content_area.width);
        let viewport_rows = usize::from(content_area.height);
        let scroll = if self.follow_tail {
            scroll::max_scroll(total_rows, viewport_rows)
        } else {
            scroll::clamp_scroll(self.scroll, total_rows, viewport_rows)
        };

        Paragraph::new(styled_lines)
            .wrap(Wrap { trim: false })
            .scroll((scroll as u16, 0))
            .render(content_area, buf);

        if show_scrollbar {
            scroll::render_vertical_scrollbar(
                buf,
                inner,
                scroll,
                total_rows,
                viewport_rows,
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
                let widget = CommandLogWidget::new(&lines, 0, true).block(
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
                let widget = CommandLogWidget::new(&lines, 0, true);
                frame.render_widget(widget, area);
            })
            .unwrap();
    }
}
