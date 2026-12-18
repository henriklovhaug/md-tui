use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    widgets::{Block, Borders, Paragraph, Widget, Wrap},
};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct LinkBox {
    message: String,
}

impl LinkBox {
    #[must_use]
    pub fn new(message: String) -> Self {
        Self { message }
    }

    /// Returns `(height, width)` for the bordered popup. The height counts
    /// *wrapped lines*, so multi-line messages aren't clipped.
    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        const WIDTH: u16 = 50;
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

impl Default for LinkBox {
    fn default() -> Self {
        Self::new(String::new())
    }
}

impl Widget for LinkBox {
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
    fn a_multiline_preview_is_tall_enough_to_avoid_clipping() {
        // A CriticMarkup comment spans several rows; the box must be tall
        // enough to show all of them plus the borders.
        let message = "CriticMarkup comment on “result”:\n\nfirst line\n\nsecond line";
        let (height, width) = LinkBox::new(message.to_string()).dimensions();
        assert_eq!(width, 50);
        // 4 content rows + 2 border rows is the minimum.
        assert!(height >= 6, "height {height} too small for the comment");
    }
}
