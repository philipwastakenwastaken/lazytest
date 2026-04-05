//! Floating full keybindings reference popup.

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Widget};

use crate::tui::FOCUS_COLOR;
use crate::tui::keys::HelpSection;

/// A centered floating popup that shows the full keybindings reference.
pub struct HelpPopupWidget<'a> {
    sections: &'a [HelpSection],
}

impl<'a> HelpPopupWidget<'a> {
    /// Create a new help popup widget.
    pub fn new(sections: &'a [HelpSection]) -> Self {
        Self { sections }
    }
}

impl Widget for HelpPopupWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let block = Block::default()
            .borders(Borders::ALL)
            .title(" Key Bindings ")
            .border_style(Style::default().fg(FOCUS_COLOR))
            .title_style(Style::default().fg(FOCUS_COLOR))
            .style(Style::default().bg(Color::Black));
        let inner = block.inner(area);

        Clear.render(area, buf);
        block.render(area, buf);

        if inner.width == 0 || inner.height == 0 {
            return;
        }

        let section_style = Style::default()
            .fg(FOCUS_COLOR)
            .add_modifier(Modifier::BOLD);
        let action_style = Style::default().fg(Color::White);
        let key_style = Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD);
        let hint_style = Style::default().fg(Color::DarkGray);
        let hint = Line::from(vec![Span::styled("Esc to close", hint_style)]);
        let content_height = inner.height.saturating_sub(1);
        let content_area = Rect {
            height: content_height,
            ..inner
        };
        let hint_area = Rect {
            y: inner.y + content_height,
            height: inner.height.saturating_sub(content_height),
            ..inner
        };

        if content_area.height == 0 {
            Paragraph::new(vec![hint]).render(inner, buf);
            return;
        }

        let use_two_columns = content_area.width >= 64;
        let mut section_blocks = self
            .sections
            .iter()
            .map(|section| {
                section_lines(
                    section,
                    section_style,
                    action_style,
                    key_style,
                    !use_two_columns,
                )
            })
            .collect::<Vec<_>>();

        if use_two_columns {
            let columns = Layout::horizontal([
                Constraint::Fill(1),
                Constraint::Length(2),
                Constraint::Fill(1),
            ])
            .split(content_area);
            let mut left_lines = Vec::new();
            let mut right_lines = Vec::new();
            let mut left_height = 0usize;
            let mut right_height = 0usize;

            for block in section_blocks.drain(..) {
                let block_height = block.len();
                if left_height <= right_height {
                    append_section_block(&mut left_lines, block);
                    left_height += block_height;
                } else {
                    append_section_block(&mut right_lines, block);
                    right_height += block_height;
                }
            }

            Paragraph::new(left_lines).render(columns[0], buf);
            Paragraph::new(right_lines).render(columns[2], buf);
        } else {
            let mut lines = Vec::new();
            for block in section_blocks {
                append_section_block(&mut lines, block);
            }
            Paragraph::new(lines).render(content_area, buf);
        }

        if hint_area.height > 0 {
            Paragraph::new(vec![hint]).render(hint_area, buf);
        }
    }
}

fn section_lines(
    section: &HelpSection,
    section_style: Style,
    action_style: Style,
    key_style: Style,
    indent_entries: bool,
) -> Vec<Line<'static>> {
    let mut lines = Vec::with_capacity(section.entries.len() + 1);
    lines.push(Line::from(vec![Span::styled(section.title, section_style)]));

    let action_width = section
        .entries
        .iter()
        .map(|entry| entry.action.chars().count())
        .max()
        .unwrap_or(0);
    let entry_prefix = if indent_entries { "  " } else { "" };

    for entry in section.entries {
        let padding = action_width.saturating_sub(entry.action.chars().count());
        lines.push(Line::from(vec![
            Span::raw(entry_prefix),
            Span::styled(entry.action, action_style),
            Span::raw(" ".repeat(padding + 2)),
            Span::styled(entry.keys, key_style),
        ]));
    }

    lines
}

fn append_section_block(lines: &mut Vec<Line<'static>>, block: Vec<Line<'static>>) {
    if !lines.is_empty() {
        lines.push(Line::from(""));
    }
    lines.extend(block);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::keys;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn renders_without_panic() {
        let backend = TestBackend::new(72, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget(HelpPopupWidget::new(keys::help_sections()), area);
            })
            .unwrap();
    }

    #[test]
    fn renders_help_sections_and_hint() {
        let backend = TestBackend::new(72, 20);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                let area = frame.area();
                frame.render_widget(HelpPopupWidget::new(keys::help_sections()), area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered = (0..20)
            .map(|y| (0..72).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("Key Bindings"));
        assert!(rendered.contains("Navigation"));
        assert!(rendered.contains("Show help"));
        assert!(rendered.contains("Esc to close"));
    }
}
