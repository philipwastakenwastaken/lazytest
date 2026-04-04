//! Summary widget for the persistent test-run overview band.

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Paragraph, Widget};

#[derive(Clone, Copy)]
struct SummaryMetric {
    icon: &'static str,
    wide_label: &'static str,
    compact_label: &'static str,
    count: usize,
    color: Color,
}

/// A stateless widget rendering a compact run overview band.
pub struct SummaryPanelWidget<'a> {
    /// Passed test count.
    pub passed: usize,
    /// Failed test count.
    pub failed: usize,
    /// Running test count.
    pub running: usize,
    /// Not-run test count.
    pub not_run: usize,
    /// Block decoration.
    pub block: Option<Block<'a>>,
}

impl<'a> SummaryPanelWidget<'a> {
    /// Create a new `SummaryPanelWidget`.
    pub fn new(passed: usize, failed: usize, running: usize, not_run: usize) -> Self {
        Self {
            passed,
            failed,
            running,
            not_run,
            block: None,
        }
    }

    /// Set the block decoration.
    pub fn block(mut self, block: Block<'a>) -> Self {
        self.block = Some(block);
        self
    }
}

impl Widget for SummaryPanelWidget<'_> {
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

        let metrics = [
            SummaryMetric {
                icon: "✓",
                wide_label: "Passed",
                compact_label: "Pass",
                count: self.passed,
                color: Color::Green,
            },
            SummaryMetric {
                icon: "✗",
                wide_label: "Failed",
                compact_label: "Fail",
                count: self.failed,
                color: Color::Red,
            },
            SummaryMetric {
                icon: "⟳",
                wide_label: "Running",
                compact_label: "Run",
                count: self.running,
                color: Color::Yellow,
            },
            SummaryMetric {
                icon: "○",
                wide_label: "Not run",
                compact_label: "Idle",
                count: self.not_run,
                color: Color::Gray,
            },
        ];

        let columns = Layout::horizontal([
            Constraint::Percentage(25),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
            Constraint::Percentage(25),
        ])
        .split(inner);

        for (metric, column) in metrics.iter().zip(columns.iter()) {
            let paragraph = Paragraph::new(metric_text(*metric, column.width))
                .alignment(Alignment::Center)
                .style(
                    Style::default()
                        .fg(metric.color)
                        .add_modifier(Modifier::BOLD),
                );
            paragraph.render(*column, buf);
        }
    }
}

fn metric_text(metric: SummaryMetric, width: u16) -> String {
    let count = metric.count.to_string();
    let wide = format!("{} {} {}", metric.icon, metric.wide_label, count);
    if fits_width(&wide, width) {
        return wide;
    }

    let compact = format!("{} {} {}", metric.icon, metric.compact_label, count);
    if fits_width(&compact, width) {
        return compact;
    }

    let minimal = format!("{} {}", metric.icon, count);
    if fits_width(&minimal, width) {
        return minimal;
    }

    truncate_text(&count, usize::from(width))
}

fn fits_width(text: &str, width: u16) -> bool {
    text.chars().count() <= usize::from(width)
}

fn truncate_text(text: &str, max_width: usize) -> String {
    text.chars().take(max_width).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::widgets::Borders;

    fn passed_metric(count: usize) -> SummaryMetric {
        SummaryMetric {
            icon: "✓",
            wide_label: "Passed",
            compact_label: "Pass",
            count,
            color: Color::Green,
        }
    }

    #[test]
    fn metric_text_prefers_wide_label_when_it_fits() {
        assert_eq!(metric_text(passed_metric(12), 16), "✓ Passed 12");
    }

    #[test]
    fn metric_text_falls_back_to_compact_label_on_narrow_cells() {
        assert_eq!(metric_text(passed_metric(12), 9), "✓ Pass 12");
    }

    #[test]
    fn metric_text_falls_back_to_count_only_when_necessary() {
        assert_eq!(metric_text(passed_metric(1234), 3), "123");
    }

    #[test]
    fn renders_without_panic() {
        let backend = TestBackend::new(60, 3);
        let mut terminal = Terminal::new(backend).unwrap();

        terminal
            .draw(|frame| {
                let area = frame.area();
                let widget = SummaryPanelWidget::new(12, 1, 3, 40)
                    .block(Block::default().borders(Borders::ALL).title("Overview"));
                frame.render_widget(widget, area);
            })
            .unwrap();
    }
}
