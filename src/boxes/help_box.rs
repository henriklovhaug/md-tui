use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Stylize,
    text::Text,
    widgets::{Row, Table, Widget},
};

use crate::util::{Mode, colors::color_config, keys::KEY_CONFIG};

/// Lines in the expanded document help: the header and one per key.
pub const MARKDOWN_HELP_ROWS: u16 = 24;

#[derive(Debug, Clone, Copy, Default)]
pub struct HelpBox {
    mode: Mode,
    expanded: bool,
}

impl HelpBox {
    pub fn close(&mut self) {
        self.expanded = false;
    }

    pub fn toggle(&mut self) {
        self.expanded = !self.expanded;
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    #[must_use]
    pub fn expanded(&self) -> bool {
        self.expanded
    }
}

impl Widget for HelpBox {
    fn render(self, area: Rect, buf: &mut Buffer)
    where
        Self: Sized,
    {
        match self.mode {
            Mode::View => render_markdown_help(self.expanded, area, buf),
            Mode::FileTree => render_file_tree_help(self.expanded, area, buf),
        }
    }
}

fn render_file_tree_help(expanded: bool, area: Rect, buf: &mut Buffer) {
    if !expanded {
        let text = Text::from("? - Help")
            .fg(color_config().help_title_color)
            .bold();
        text.render(area, buf);
        return;
    }

    let header = Row::new(vec!["Key", "Action"]);

    let key_actions = [
        Row::new(vec![
            format!("{} or \u{2193}", KEY_CONFIG.down),
            "Move down".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2191}", KEY_CONFIG.up),
            "Move up".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2190}", KEY_CONFIG.page_up),
            "Go to previous page".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2192}", KEY_CONFIG.page_down),
            "Go to next page".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.top),
            "Move to first file".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.bottom),
            "Move to last file".to_string(),
        ]),
        Row::new(vec![
            format!("/ or {}", KEY_CONFIG.search),
            "Search".to_string(),
        ]),
        Row::new(vec!["\u{21b5}", "Open file"]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.theme),
            "Choose theme".to_string(),
        ]),
        Row::new(vec!["q", "Quit"]),
    ];

    let widths = [12, 20];

    let table = Table::new(key_actions, widths)
        .header(header.fg(color_config().table_header_fg_color))
        .fg(color_config().help_fg_color);
    table.render(area, buf);
}

fn render_markdown_help(expandend: bool, area: Rect, buf: &mut Buffer) {
    if !expandend {
        let text = Text::from("? - Help")
            .fg(color_config().help_title_color)
            .bold();
        text.render(area, buf);
        return;
    }

    let header = Row::new(vec!["Key", "Action"]);

    let key_actions = [
        Row::new(vec![
            format!("{} or \u{2193}", KEY_CONFIG.down),
            "Move down".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2191}", KEY_CONFIG.up),
            "Move up".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.half_page_down),
            "Move half page down".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.half_page_up),
            "Move half page up".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2192}", KEY_CONFIG.page_down),
            "Move full page down".to_string(),
        ]),
        Row::new(vec![
            format!("{} or \u{2190}", KEY_CONFIG.page_up),
            "Move full page up".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.bottom),
            "Move to bottom".to_string(),
        ]),
        Row::new(vec![
            format!("<n>{}", KEY_CONFIG.bottom),
            "Move to source line n".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.top),
            "Move to top".to_string(),
        ]),
        Row::new(vec![
            format!("/ or {}", KEY_CONFIG.search),
            "Search".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.back),
            "Go back to previous file".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.file_tree),
            "To file tree".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.select_link),
            "Select links".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.select_annotation),
            "Select annotations".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.select_code),
            "Select code".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.select_code_blocks),
            "Select code blocks only".to_string(),
        ]),
        Row::new(vec![
            format!(
                "\u{2190}/\u{2192} {}/{}",
                KEY_CONFIG.half_page_up, KEY_CONFIG.half_page_down
            ),
            "Scroll wide code block".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.copy),
            "Copy selection or code".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.headings),
            "Browse headings".to_string(),
        ]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.theme),
            "Choose theme".to_string(),
        ]),
        Row::new(vec!["\u{21b5}", "Open link/file"]),
        Row::new(vec![
            format!("{}", KEY_CONFIG.edit),
            "Edit file".to_string(),
        ]),
        Row::new(vec!["q", "Quit"]),
    ];

    let widths = [12, 25];

    let table = Table::new(key_actions, widths)
        .header(header.fg(color_config().table_header_fg_color))
        .fg(color_config().help_fg_color);

    table.render(area, buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_document_help_fits_its_declared_height() {
        let area = Rect::new(0, 0, 60, MARKDOWN_HELP_ROWS);
        let mut buffer = Buffer::empty(area);
        render_markdown_help(true, area, &mut buffer);
        let last_row = (0..area.width)
            .map(|column| buffer[(column, area.height - 1)].symbol())
            .collect::<String>();
        assert!(last_row.contains("Quit"), "{last_row}");
    }
}
