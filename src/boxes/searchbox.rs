use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph, Widget, Wrap},
};

use crate::util::colors::color_config;

#[derive(Debug, Clone)]
pub struct SearchBox {
    pub text: String,
    pub cursor: usize,
    regex_mode: bool,
    height: u16,
    width: u16,
    x: u16,
    y: u16,
}

impl SearchBox {
    #[must_use]
    pub fn new() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            regex_mode: false,
            height: 2,
            width: 20,
            x: 0,
            y: 0,
        }
    }

    pub fn insert(&mut self, c: char) {
        self.text.push(c);
        self.cursor += 1;
    }

    pub fn delete(&mut self) {
        if self.cursor > 0 {
            // `String::remove` needs a byte index, not a character count.
            if let Some((byte_idx, _)) = self.text.char_indices().nth(self.cursor - 1) {
                self.text.remove(byte_idx);
            }
            self.cursor -= 1;
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.regex_mode = false;
    }

    pub fn toggle_regex(&mut self) {
        self.regex_mode = !self.regex_mode;
    }

    #[must_use]
    pub fn is_regex(&self) -> bool {
        self.regex_mode
    }

    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        (self.height, self.width)
    }

    pub fn consume(&mut self) -> String {
        let text = self.text.clone();
        self.clear();
        text
    }

    #[must_use]
    pub fn content_str(&self) -> &str {
        &self.text
    }

    #[must_use]
    pub fn content(&self) -> Option<&str> {
        if self.text.is_empty() {
            None
        } else {
            Some(&self.text)
        }
    }

    pub fn set_position(&mut self, x: u16, y: u16) {
        self.x = x;
        self.y = y;
    }

    pub fn set_width(&mut self, width: u16) {
        self.width = width;
    }

    #[must_use]
    pub fn x(&self) -> u16 {
        self.x
    }

    #[must_use]
    pub fn y(&self) -> u16 {
        self.y
    }
}

impl Default for SearchBox {
    fn default() -> Self {
        Self::new()
    }
}

impl Widget for SearchBox {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let content = if self.regex_mode {
            Text::from(Line::from(vec![
                Span::styled("[re] ", Style::default().fg(color_config().link_color)),
                Span::raw(self.text),
            ]))
        } else {
            Text::from(self.text)
        };
        let paragraph = Paragraph::new(content)
            .block(Block::default().borders(Borders::BOTTOM))
            .wrap(Wrap { trim: true });
        paragraph.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_toggle_shows_an_indicator_and_clear_resets_it() {
        let mut search_box = SearchBox::new();
        search_box.insert('x');
        assert!(!search_box.is_regex());

        search_box.toggle_regex();
        assert!(search_box.is_regex());

        let area = Rect::new(0, 0, 20, 2);
        let mut buffer = Buffer::empty(area);
        search_box.clone().render(area, &mut buffer);
        let row: String = (0..area.width)
            .map(|column| buffer[(column, 0)].symbol())
            .collect();
        assert!(row.contains("[re] x"), "{row}");

        search_box.clear();
        assert!(!search_box.is_regex());
    }
}
