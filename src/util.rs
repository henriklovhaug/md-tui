use std::{cmp, io};

use crossterm::{
    cursor,
    event::DisableMouseCapture,
    execute,
    terminal::{LeaveAlternateScreen, disable_raw_mode},
};
use general::GENERAL_CONFIG;

use crate::boxes::{errorbox::ErrorBox, help_box::HelpBox, linkbox::LinkBox, searchbox::SearchBox};

pub mod colors;
pub mod general;
pub mod keys;
pub mod themes;

/// Copy `text` to the system clipboard.
///
/// Returns `Err` with a human-readable message if the clipboard is unavailable
/// (e.g. a headless environment) or the write fails.
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("clipboard unavailable: {e}"))?;
    clipboard
        .set_text(text)
        .map_err(|e| format!("clipboard write failed: {e}"))?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Mode {
    View,
    #[default]
    FileTree,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Boxes {
    Error,
    Search,
    LinkPreview,
    #[default]
    None,
}

impl From<JumpHistory> for Mode {
    fn from(jump_history: JumpHistory) -> Self {
        match jump_history.history.last() {
            Some(jump) => match jump {
                Jump::File(_) => Mode::View,
                Jump::FileTree => Mode::FileTree,
            },
            None => Mode::FileTree,
        }
    }
}

#[derive(Default, Clone)]
pub struct App {
    pub vertical_scroll: u16,
    /// Sideways scroll offset applied to a code block that is wider than the
    /// viewport. It applies to the focused block in code-select mode, and to the
    /// block named by [`App::horizontal_scroll_target`] in the global view.
    /// Reset whenever the selection changes or the target switches blocks.
    pub horizontal_scroll: u16,
    /// `y_offset` of the code block that `horizontal_scroll` applies to in the
    /// global view (no selection mode active). Set by `h`/`l` when they scroll a
    /// prominent code block sideways; `None` otherwise. `y_offset` is the block's
    /// position in the document, so it stays valid while the view scrolls
    /// vertically.
    pub horizontal_scroll_target: Option<u16>,
    width: u16,
    pub selected: bool,
    pub select_index: usize,
    pub details_selected: bool,
    pub details_select_index: usize,
    pub annotation_selected: bool,
    pub annotation_select_index: usize,
    pub code_selected: bool,
    pub code_select_index: usize,
    /// Whether the active code selection covers inline `code` spans (`x`) or
    /// code blocks only (`X`).
    pub code_select_includes_inline: bool,
    pub headings_open: bool,
    pub heading_index: usize,
    pub mode: Mode,
    pub boxes: Boxes,
    pub history: JumpHistory,
    pub search_box: SearchBox,
    pub message_box: ErrorBox,
    pub help_box: HelpBox,
    pub link_box: LinkBox,
    pub theme: themes::ThemeChooser,
    /// Digits typed before a key, as in vim: `42G` goes to source line 42.
    pub count: Option<usize>,
    /// A line put on screen by a counted bottom, which each `k` right after lowers a row.
    pub placement: Option<Placement>,
}

/// The document row of a placed line, and the screen row it is shown on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// The source line shown, from vim's count before bottom.
    pub line: usize,
    pub screen_row: u16,
    /// Blank rows above the document that bring a line near its top down to `screen_row`.
    pub lead: u16,
}

impl App {
    pub fn reset(&mut self) {
        self.vertical_scroll = 0;
        self.horizontal_scroll = 0;
        self.horizontal_scroll_target = None;
        self.selected = false;
        self.select_index = 0;
        self.details_selected = false;
        self.details_select_index = 0;
        self.annotation_selected = false;
        self.annotation_select_index = 0;
        self.code_selected = false;
        self.code_select_index = 0;
        self.code_select_includes_inline = false;
        self.headings_open = false;
        self.heading_index = 0;
        self.boxes = Boxes::None;
        self.help_box.close();
        // A view-mode search leaves its query in the box; clear it so a stale
        // query can't surface in the file tree's search box.
        self.search_box.clear();
    }

    /// Blank rows drawn above the document so a placed line near its top reaches its screen row.
    #[must_use]
    pub fn lead(&self) -> u16 {
        self.placement.map_or(0, |placed| placed.lead)
    }

    /// The viewport height whose middle row is the screen's middle row once `lead` blank rows
    /// push the document down; positions saved or opened in the editor use it.
    #[must_use]
    pub fn position_height(&self, height: u16) -> u16 {
        height.saturating_sub(self.lead().saturating_mul(2))
    }

    pub fn set_width(&mut self, width: u16) -> bool {
        let temp_width = self.width;
        self.width = cmp::min(width, GENERAL_CONFIG.width);
        temp_width != self.width
    }

    #[must_use]
    pub fn width(&self) -> u16 {
        self.width
    }
}

pub enum LinkType<'a> {
    Internal(&'a str),
    External(&'a str),
    MarkdownFile(&'a str),
}

impl<'a> From<&'a str> for LinkType<'a> {
    fn from(s: &'a str) -> Self {
        if s.starts_with('#') {
            return Self::Internal(s);
        }
        if s.contains("://") {
            return Self::External(s);
        }
        if s.ends_with("md") || !s.contains('.') {
            return Self::MarkdownFile(s);
        }
        Self::External(s)
    }
}

pub fn destruct_terminal() {
    disable_raw_mode().unwrap();
    execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture).unwrap();
    execute!(io::stdout(), cursor::Show).unwrap();
}

#[derive(Debug, Clone)]
pub struct JumpHistory {
    history: Vec<Jump>,
}

impl JumpHistory {
    #[must_use]
    pub fn new() -> Self {
        Self {
            history: Vec::new(),
        }
    }

    pub fn push(&mut self, jump: Jump) {
        self.history.push(jump);
    }

    pub fn pop(&mut self) -> Jump {
        if let Some(jump) = self.history.pop() {
            jump
        } else {
            Jump::FileTree
        }
    }
}

impl Default for JumpHistory {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Jump {
    File(String),
    FileTree,
}

#[cfg(test)]
#[test]
fn test_jump_history() {
    let mut jump_history = JumpHistory::default();
    jump_history.push(Jump::File("file".to_string()));
    jump_history.push(Jump::File("file2".to_string()));
    jump_history.push(Jump::FileTree);
    assert_eq!(jump_history.pop(), Jump::FileTree);
    assert_eq!(jump_history.pop(), Jump::File("file2".to_string()));
    assert_eq!(jump_history.pop(), Jump::File("file".to_string()));
    assert_eq!(jump_history.pop(), Jump::FileTree);
    assert_eq!(jump_history.pop(), Jump::FileTree);
    assert_eq!(jump_history.pop(), Jump::FileTree);
}

#[cfg(test)]
#[test]
fn reset_clears_a_stale_search_query() {
    // A view-mode search leaves its query in the box. After a reset (e.g.
    // opening a file from the tree) the box must be empty, or the stale query
    // leaks into the file tree's live-filter search.
    let mut app = App::default();
    for c in "stale".chars() {
        app.search_box.insert(c);
    }
    assert_eq!(app.search_box.content_str(), "stale");

    app.reset();

    assert_eq!(app.search_box.content_str(), "");
}
