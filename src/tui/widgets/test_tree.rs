//! Tree widget for the left panel showing test namespaces.
//!
//! A stateless widget that renders the flattened visible test tree
//! with indentation, expand/collapse arrows, status icons, and
//! cursor highlighting.

use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Alignment;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, Paragraph, Widget, Wrap};

use crate::domain::TestStatus;
use crate::domain::test_node::FlatNode;
use crate::tui::STATUS_BAR_TEXT_COLOR;

use super::scroll;

/// A stateless widget rendering the test namespace tree.
pub struct TestTreeWidget<'a> {
    /// The visible (flattened) nodes to display.
    pub nodes: &'a [FlatNode],
    /// The currently selected cursor index.
    pub cursor: usize,
    /// The first visible row in the tree viewport.
    pub scroll: usize,
    /// FQNs currently marked for multi-select runs.
    pub marked_fqns: &'a HashSet<String>,
    /// Block decoration for the widget.
    pub block: Option<Block<'a>>,
    /// Placeholder text shown when the tree is empty.
    pub empty_message: Option<&'a str>,
    /// Style applied to the scrollbar.
    pub scrollbar_style: Style,
}

impl<'a> TestTreeWidget<'a> {
    /// Create a new `TestTreeWidget`.
    pub fn new(
        nodes: &'a [FlatNode],
        cursor: usize,
        scroll: usize,
        marked_fqns: &'a HashSet<String>,
    ) -> Self {
        Self {
            nodes,
            cursor,
            scroll,
            marked_fqns,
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

    /// Set placeholder text to show when there are no nodes.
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

impl Widget for TestTreeWidget<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        // Render the block border first, then use the inner area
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

        if self.nodes.is_empty() {
            if let Some(message) = self.empty_message {
                Paragraph::new(message)
                    .alignment(Alignment::Center)
                    .style(
                        Style::default()
                            .fg(STATUS_BAR_TEXT_COLOR)
                            .add_modifier(Modifier::ITALIC),
                    )
                    .wrap(Wrap { trim: true })
                    .render(inner, buf);
            }
            return;
        }

        let show_scrollbar =
            scroll::needs_scrollbar(self.nodes.len(), usize::from(inner.height)) && inner.width > 1;
        let content_area = scroll::content_area(inner, show_scrollbar);
        let viewport_height = usize::from(content_area.height);

        let items: Vec<ListItem> = self
            .nodes
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(viewport_height)
            .map(|(i, node)| {
                let indent = "  ".repeat(node.depth);
                let marked = self.marked_fqns.contains(&node.fqn);
                let arrow = if node.is_leaf {
                    " "
                } else if node.is_expanded {
                    "▼"
                } else {
                    "▶"
                };

                let icon = node.status.icon();
                let icon_color = status_color(node.status);

                let spans = vec![
                    Span::raw(indent),
                    Span::styled(
                        if marked { "* " } else { "  " },
                        Style::default()
                            .fg(STATUS_BAR_TEXT_COLOR)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("{arrow} ")),
                    Span::styled(format!("{icon} "), Style::default().fg(icon_color)),
                    Span::styled(node.name.as_str(), Style::default().fg(icon_color)),
                ];

                let style = if i == self.cursor {
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };

                ListItem::new(Line::from(spans)).style(style)
            })
            .collect();

        let list = List::new(items);
        list.render(content_area, buf);

        if show_scrollbar {
            scroll::render_vertical_scrollbar(
                buf,
                inner,
                self.scroll,
                self.nodes.len(),
                viewport_height,
                self.scrollbar_style,
            );
        }
    }
}

/// Map a [`TestStatus`] to a display color.
fn status_color(status: TestStatus) -> Color {
    match status {
        TestStatus::NotRun => Color::Gray,
        TestStatus::Running => Color::Yellow,
        TestStatus::Passed => Color::Green,
        TestStatus::Failed => Color::Red,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Borders;
    use std::collections::HashSet;

    fn sample_nodes() -> Vec<FlatNode> {
        vec![
            FlatNode {
                depth: 0,
                name: "MyProject".into(),
                fqn: "MyProject".into(),
                is_leaf: false,
                is_expanded: true,
                status: TestStatus::NotRun,
            },
            FlatNode {
                depth: 1,
                name: "Test1".into(),
                fqn: "MyProject.Test1".into(),
                is_leaf: true,
                is_expanded: false,
                status: TestStatus::Passed,
            },
            FlatNode {
                depth: 1,
                name: "Test2".into(),
                fqn: "MyProject.Test2".into(),
                is_leaf: true,
                is_expanded: false,
                status: TestStatus::Failed,
            },
        ]
    }

    #[test]
    fn renders_without_panic() {
        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        let nodes = sample_nodes();
        let marked = HashSet::new();

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = TestTreeWidget::new(&nodes, 0, 0, &marked)
                    .block(Block::default().borders(Borders::ALL).title("Tests"));
                frame.render_widget(widget, area);
            })
            .unwrap();
    }

    #[test]
    fn status_colors_are_distinct() {
        let colors: Vec<Color> = [
            TestStatus::NotRun,
            TestStatus::Running,
            TestStatus::Passed,
            TestStatus::Failed,
        ]
        .iter()
        .map(|s| status_color(*s))
        .collect();

        // All colors should be unique
        for (i, c1) in colors.iter().enumerate() {
            for (j, c2) in colors.iter().enumerate() {
                if i != j {
                    assert_ne!(c1, c2, "status colors should be distinct");
                }
            }
        }
    }

    #[test]
    fn renders_empty_message_when_tree_has_no_nodes() {
        let backend = TestBackend::new(30, 6);
        let mut terminal = Terminal::new(backend).unwrap();
        let nodes: Vec<FlatNode> = vec![];
        let marked = HashSet::new();

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = TestTreeWidget::new(&nodes, 0, 0, &marked)
                    .block(Block::default().borders(Borders::ALL).title("Tests"))
                    .empty_message(Some("Discovering tests /\n0 found so far"));
                frame.render_widget(widget, area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered = (0..6)
            .map(|y| (0..30).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("Discovering tests /"));
        assert!(rendered.contains("0 found so far"));
    }

    #[test]
    fn renders_marked_rows_with_indicator() {
        let backend = TestBackend::new(40, 10);
        let mut terminal = Terminal::new(backend).unwrap();
        let nodes = sample_nodes();
        let marked = HashSet::from(["MyProject.Test2".to_string()]);

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = TestTreeWidget::new(&nodes, 0, 0, &marked)
                    .block(Block::default().borders(Borders::ALL).title("Tests"));
                frame.render_widget(widget, area);
            })
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered = (0..10)
            .map(|y| (0..40).map(|x| buffer[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("*"));
        assert!(rendered.contains("Test2"));
    }
}
