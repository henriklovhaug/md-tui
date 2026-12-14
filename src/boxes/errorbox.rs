use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    widgets::{Block, Borders, Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct ErrorBox {
    message: String,
}

impl ErrorBox {
    #[must_use]
    pub fn new(message: String) -> Self {
        Self { message }
    }

    /// Returns `(height, width)` for the bordered popup. The height counts
    /// *wrapped lines*, not raw bytes, so multi-line messages aren't clipped.
    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        const WIDTH: u16 = 30;
        let inner = (WIDTH - 2) as usize;
        let height: usize = self
            .message
            .lines()
            .map(|line| line.width().max(1).div_ceil(inner))
            .sum::<usize>()
            .saturating_add(4); // borders plus a small margin
        (height.try_into().unwrap_or(u16::MAX), WIDTH)
    }

    pub fn set_message(&mut self, message: String) {
        self.message = message;
    }
}

impl Default for ErrorBox {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl Widget for ErrorBox {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let paragraph = Paragraph::new(self.message)
            .block(Block::default().borders(Borders::ALL))
            .wrap(Wrap { trim: true })
            .alignment(Alignment::Center);
        paragraph.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_line_message_gets_a_compact_box() {
        let (height, width) = ErrorBox::new("No links found".to_string()).dimensions();
        assert_eq!(width, 30);
        // One content row plus the top/bottom borders, with a little margin.
        assert!((3..=6).contains(&height), "height {height}");
    }

    #[test]
    fn a_multiline_message_is_tall_enough_to_avoid_clipping() {
        // Ten short lines: the old `len / 30 + 4` estimate gave a box far
        // shorter than the ten rows this renders to, clipping the message.
        let message = (0..10)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (height, _) = ErrorBox::new(message).dimensions();
        // 10 content rows + 2 border rows is the minimum to show everything.
        assert!(height >= 12, "height {height} too small to fit 10 lines");
    }

    #[test]
    fn a_long_line_is_counted_as_wrapped_rows() {
        // 60 display columns wrap to 3 rows inside the 28-column interior.
        let long = "x".repeat(60);
        let (height, _) = ErrorBox::new(long).dimensions();
        assert!(
            height >= 3 + 2,
            "height {height} too small for wrapped rows"
        );
    }
}
