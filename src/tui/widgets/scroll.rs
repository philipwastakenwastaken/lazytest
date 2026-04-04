//! Shared scrolling helpers for pane widgets.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};

pub fn max_scroll(content_length: usize, viewport_length: usize) -> usize {
    content_length.saturating_sub(viewport_length.max(1))
}

pub fn clamp_scroll(position: usize, content_length: usize, viewport_length: usize) -> usize {
    position.min(max_scroll(content_length, viewport_length))
}

fn scrollbar_position(position: usize, content_length: usize, viewport_length: usize) -> usize {
    let position = clamp_scroll(position, content_length, viewport_length);
    let max_scroll = max_scroll(content_length, viewport_length);
    let max_position = content_length.saturating_sub(1);

    if max_scroll == 0 || max_position == 0 {
        0
    } else {
        position.saturating_mul(max_position) / max_scroll
    }
}

pub fn needs_scrollbar(content_length: usize, viewport_length: usize) -> bool {
    viewport_length > 0 && content_length > viewport_length
}

pub fn content_area(inner: Rect, show_scrollbar: bool) -> Rect {
    if show_scrollbar && inner.width > 1 {
        Rect::new(
            inner.x,
            inner.y,
            inner.width.saturating_sub(1),
            inner.height,
        )
    } else {
        inner
    }
}

pub fn wrapped_rows(text: &str, width: u16) -> usize {
    let width = usize::from(width.max(1));
    let len = Line::raw(text).width().max(1);
    (len + width - 1) / width
}

pub fn wrapped_row_count<'a, I>(lines: I, width: u16) -> usize
where
    I: IntoIterator<Item = &'a str>,
{
    lines
        .into_iter()
        .map(|line| wrapped_rows(line, width))
        .sum()
}

pub fn scroll_offset_for_line<'a, I>(lines: I, line_index: usize, width: u16) -> usize
where
    I: IntoIterator<Item = &'a str>,
{
    lines
        .into_iter()
        .take(line_index)
        .map(|line| wrapped_rows(line, width))
        .sum()
}

pub fn render_vertical_scrollbar(
    buf: &mut Buffer,
    inner: Rect,
    position: usize,
    content_length: usize,
    viewport_length: usize,
    style: Style,
) {
    if !needs_scrollbar(content_length, viewport_length) || inner.width == 0 {
        return;
    }

    let mut state = ScrollbarState::new(content_length)
        .position(scrollbar_position(
            position,
            content_length,
            viewport_length,
        ))
        .viewport_content_length(viewport_length.max(1));

    Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(Some("┆"))
        .thumb_symbol("┃")
        .style(style)
        .render(inner, buf, &mut state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrollbar_position_reaches_last_content_row_at_bottom() {
        assert_eq!(scrollbar_position(80, 100, 20), 99);
    }

    #[test]
    fn scrollbar_position_stays_at_top_when_not_scrolled() {
        assert_eq!(scrollbar_position(0, 100, 20), 0);
    }
}
