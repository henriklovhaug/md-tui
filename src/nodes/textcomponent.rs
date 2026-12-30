use std::{cmp, ops::Range};

use itertools::Itertools;
use mermaid_text::render_with_width;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use ratatui::style::Color;
use tree_sitter_highlight::HighlightEvent;

use crate::{
    highlight::{HighlightInfo, highlight_code},
    nodes::word::MetaData,
    util::{colors::highlight_colors, general::GENERAL_CONFIG},
};

use super::word::{Word, WordType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextNode {
    Image,
    Paragraph,
    LineBreak,
    Heading,
    List,
    Footnote,
    /// (`widths_by_column`, `heights_by_row`)
    Table(Vec<u16>, Vec<u16>),
    CodeBlock,
    Quote,
    HorizontalSeparator,
    DetailsSummary {
        id: u32,
        folded: bool,
        body_len: usize,
    },
}

pub(crate) const TABLE_CELL_PADDING: u16 = 1;

/// Glyph rows of a big (double-height) heading: the 8-row font at half height
/// or quadrant pixels. The component adds one blank row above them.
pub const BIG_HEADING_HEIGHT: u16 = 4;

/// Blank rows above the big heading's glyph.
pub const BIG_HEADING_PADDING: u16 = 1;

/// Columns one character of big heading text occupies at half-height pixels,
/// the roomy size used when the title fits.
pub const BIG_HEADING_CHAR_WIDTH: usize = 8;

/// Columns one character occupies at quadrant pixels, the compact size that
/// fits twice as many characters.
pub const BIG_HEADING_CHAR_WIDTH_COMPACT: usize = 4;

/// Column alignment of a markdown table, read from the `:` markers of its
/// separator row (`:---` left, `:---:` center, `---:` right).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TableAlignment {
    #[default]
    Left,
    Center,
    Right,
}

impl TableAlignment {
    #[must_use]
    pub fn from_separator(separator: &str) -> Self {
        let cell = separator
            .trim()
            .trim_start_matches('|')
            .trim_end_matches('|')
            .trim();
        match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Self::Center,
            (false, true) => Self::Right,
            _ => Self::Left,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextComponent {
    kind: TextNode,
    content: Vec<Vec<Word>>,
    meta_info: Vec<Word>,
    height: u16,
    offset: u16,
    scroll_offset: u16,
    /// Horizontal (sideways) scroll offset, used when a code block is wider
    /// than the viewport. Only meaningful for a focused `CodeBlock`.
    h_scroll: u16,
    /// Whether a `Heading` renders as big (double-height) text; decided by
    /// `transform` so the layout height and the renderer agree.
    big_heading: bool,
    focused: bool,
    focused_index: usize,
    owning_details_ids: Vec<u32>,
    hidden: bool,
    /// Lines of the markdown file this block was parsed from; empty for a block mdt added.
    source_lines: Range<usize>,
    /// The first and last source lines each rendered row shows, set by `map_rows_to_source`
    /// after `transform`.
    row_lines: Vec<(usize, usize)>,
}

impl TextComponent {
    #[must_use]
    pub fn new(kind: TextNode, content: Vec<Word>) -> Self {
        let meta_info: Vec<Word> = content
            .iter()
            .filter(|c| {
                !c.is_renderable()
                    || matches!(
                        c.kind(),
                        WordType::FootnoteInline | WordType::CriticHighlight
                    )
            })
            .cloned()
            .collect();

        let content = content.into_iter().filter(Word::is_renderable).collect();

        Self {
            kind,
            content: vec![content],
            meta_info,
            height: 0,
            offset: 0,
            scroll_offset: 0,
            h_scroll: 0,
            big_heading: false,
            focused: false,
            focused_index: 0,
            owning_details_ids: Vec::new(),
            hidden: false,
            source_lines: 0..0,
            row_lines: Vec::new(),
        }
    }

    #[must_use]
    pub fn new_formatted(kind: TextNode, content: Vec<Vec<Word>>) -> Self {
        Self::new_formatted_with_meta(kind, content, Vec::new())
    }

    #[must_use]
    pub fn new_formatted_with_meta(
        kind: TextNode,
        content: Vec<Vec<Word>>,
        mut meta_info: Vec<Word>,
    ) -> Self {
        meta_info.extend(
            content
                .iter()
                .flatten()
                .filter(|c| !c.is_renderable() || c.kind() == WordType::CriticHighlight)
                .cloned(),
        );

        let content: Vec<Vec<Word>> = content
            .into_iter()
            .map(|c| c.into_iter().filter(Word::is_renderable).collect())
            .collect();

        Self {
            kind,
            height: content.len() as u16,
            meta_info,
            content,
            offset: 0,
            scroll_offset: 0,
            h_scroll: 0,
            big_heading: false,
            focused: false,
            focused_index: 0,
            owning_details_ids: Vec::new(),
            hidden: false,
            source_lines: 0..0,
            row_lines: Vec::new(),
        }
    }

    #[must_use]
    pub fn kind(&self) -> TextNode {
        self.kind.clone()
    }

    /// Borrowed kind: the per-frame render path must not clone table widths
    /// and heights just to match on the variant.
    #[must_use]
    pub fn kind_ref(&self) -> &TextNode {
        &self.kind
    }

    #[must_use]
    pub fn content(&self) -> &Vec<Vec<Word>> {
        &self.content
    }

    #[must_use]
    pub fn source_lines(&self) -> Range<usize> {
        self.source_lines.clone()
    }

    pub fn set_source_lines(&mut self, source_lines: Range<usize>) {
        self.source_lines = source_lines;
    }

    /// Records the source lines each rendered row shows. A range past the file's `line_count`
    /// lines (a trailing separator) is cut to it.
    pub fn map_rows_to_source(&mut self, line_count: usize) {
        let lines = self.source_lines.start.max(1)..self.source_lines.end.min(line_count + 1);
        let rows = usize::from(self.height);
        if lines.is_empty() || rows == 0 {
            self.source_lines = 0..0;
            self.row_lines = Vec::new();
            return;
        }
        self.row_lines = match &self.kind {
            TextNode::Paragraph | TextNode::Quote | TextNode::List => {
                rows_by_words(&self.content, &lines)
            }
            TextNode::Table(_, row_heights) if !row_heights.is_empty() => {
                table_rows(&lines, row_heights)
            }
            TextNode::CodeBlock => code_rows(&lines, rows),
            _ => spread(&lines, rows),
        };
        self.row_lines.resize(rows, (lines.end - 1, lines.end - 1));
        self.source_lines = lines;
    }

    /// The row of this block where `source_line` starts, even mid-row.
    #[must_use]
    pub fn row_for_source_line(&self, source_line: usize) -> u16 {
        let row = self
            .row_lines
            .partition_point(|&(_, last)| last < source_line)
            .min(self.row_lines.len().saturating_sub(1));
        row as u16
    }

    /// The source line `row` of this block starts with.
    #[must_use]
    pub fn source_line_at_row(&self, row: u16) -> usize {
        self.row_lines
            .get(usize::from(row))
            .or(self.row_lines.last())
            .map_or(self.source_lines.start, |&(first, _)| first)
            .max(self.source_lines.start)
    }

    #[must_use]
    pub fn content_as_lines(&self) -> Vec<String> {
        if let TextNode::Table(widths, _) = self.kind() {
            let column_count = widths.len();

            // Malformed tables have no columns (see `transform_table`) and
            // `chunks` panics on a chunk size of zero
            if column_count == 0 {
                return Vec::new();
            }

            let moved_content = self.content.chunks(column_count).collect::<Vec<_>>();

            let mut lines = Vec::new();

            moved_content.iter().for_each(|line| {
                let temp = line
                    .iter()
                    .map(|c| c.iter().map(Word::content).join(""))
                    .join(" ");
                lines.push(temp);
            });

            lines
        } else {
            self.content
                .iter()
                .map(|c| c.iter().map(Word::content).collect::<Vec<_>>().join(""))
                .collect()
        }
    }

    #[must_use]
    pub fn content_as_bytes(&self) -> Vec<u8> {
        match self.kind() {
            TextNode::CodeBlock => self.content_as_lines().join("").as_bytes().to_vec(),
            _ => {
                let strings = self.content_as_lines();
                let string = strings.join("\n");
                string.as_bytes().to_vec()
            }
        }
    }

    #[must_use]
    pub fn meta_info(&self) -> &Vec<Word> {
        &self.meta_info
    }

    #[must_use]
    pub fn height(&self) -> u16 {
        if self.hidden { 0 } else { self.height }
    }

    #[must_use]
    pub fn raw_height(&self) -> u16 {
        self.height
    }

    #[must_use]
    pub fn owning_details_ids(&self) -> &[u32] {
        &self.owning_details_ids
    }

    pub fn prepend_owning_details_id(&mut self, id: u32) {
        self.owning_details_ids.insert(0, id);
    }

    pub fn set_owning_details_ids(&mut self, ids: Vec<u32>) {
        self.owning_details_ids = ids;
    }

    #[must_use]
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    /// If this component is a `DetailsSummary`, set its `folded` field.
    /// Returns the new folded state on success, `None` if the component
    /// is not a `DetailsSummary`.
    pub fn set_details_folded(&mut self, folded: bool) -> Option<bool> {
        if let TextNode::DetailsSummary {
            id,
            folded: _,
            body_len,
        } = self.kind.clone()
        {
            self.kind = TextNode::DetailsSummary {
                id,
                folded,
                body_len,
            };
            Some(folded)
        } else {
            None
        }
    }

    #[must_use]
    pub fn y_offset(&self) -> u16 {
        self.offset
    }

    #[must_use]
    pub fn scroll_offset(&self) -> u16 {
        self.scroll_offset
    }

    pub fn set_y_offset(&mut self, y_offset: u16) {
        self.offset = y_offset;
    }

    pub fn set_scroll_offset(&mut self, offset: u16) {
        self.scroll_offset = offset;
    }

    #[must_use]
    pub fn h_scroll(&self) -> u16 {
        self.h_scroll
    }

    pub fn set_h_scroll(&mut self, offset: u16) {
        self.h_scroll = offset;
    }

    /// Whether this heading renders as big (double-height) text; set by
    /// [`TextComponent::transform`].
    #[must_use]
    pub fn is_big_heading(&self) -> bool {
        self.big_heading
    }

    /// The heading's level from its meta info, defaulting to 1.
    fn heading_level(&self) -> u8 {
        self.meta_info
            .iter()
            .find_map(|word| match word.kind() {
                WordType::MetaInfo(MetaData::HeadingLevel(level)) => Some(level),
                _ => None,
            })
            .unwrap_or(1)
    }

    /// The heading's title with its hash prefix stripped.
    #[must_use]
    pub fn heading_title(&self) -> String {
        self.content_as_lines()
            .join(" ")
            .trim_start_matches('#')
            .trim()
            .to_owned()
    }

    /// Whether the component renders as a big heading: the option enabled, a
    /// level-1 heading, and even the compact double-width glyphs fitting
    /// `width`.
    fn fits_big_heading(&self, width: u16, enabled: bool) -> bool {
        if !enabled || !matches!(self.kind, TextNode::Heading) || self.heading_level() != 1 {
            return false;
        }
        display_width(&self.heading_title()).saturating_mul(BIG_HEADING_CHAR_WIDTH_COMPACT)
            <= width as usize
    }

    #[must_use]
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn deselect(&mut self) {
        self.focused = false;
        self.focused_index = 0;
        self.content
            .iter_mut()
            .flatten()
            .filter(|c| c.kind() == WordType::Selected)
            .for_each(|c| {
                c.clear_kind();
            });
    }

    /// Mark a `DetailsSummary` component as focused. Unlike
    /// `visually_select`, no inner word changes kind — the renderer
    /// reads `is_focused()` directly to apply selection styling to the
    /// whole header line.
    pub fn visually_select_summary(&mut self) {
        self.focused = true;
    }

    /// Clear focus on a `DetailsSummary` component.
    pub fn deselect_summary(&mut self) {
        self.focused = false;
    }

    /// Mark a `CodeBlock` component as focused. Like `visually_select_summary`,
    /// no inner word changes kind — the renderer reads `is_focused()` to apply
    /// selection styling to the whole block.
    pub fn visually_select_code_block(&mut self) {
        self.focused = true;
    }

    /// `(row, first word, length)` of every inline `code` span — a run of
    /// consecutive `Code` words — in document order. Spans already marked
    /// `Selected` still count, so enumeration is stable while one is selected.
    fn inline_code_spans(&self) -> Vec<(usize, usize, usize)> {
        let is_span_word = |word: &Word| {
            word.kind() == WordType::Code
                || (word.kind() == WordType::Selected && word.previous_type() == WordType::Code)
        };
        let mut spans: Vec<(usize, usize, usize)> = Vec::new();
        let mut start: Option<(usize, usize)> = None;
        let mut len = 0;
        let is_table = matches!(self.kind_ref(), TextNode::Table(_, _));
        for (row, words) in self.content.iter().enumerate() {
            for (index, word) in words.iter().enumerate() {
                if is_span_word(word) {
                    start.get_or_insert((row, index));
                    len += 1;
                } else if let Some((start_row, start_index)) = start.take() {
                    spans.push((start_row, start_index, len));
                    len = 0;
                }
            }
            // Spans cannot cross a cell boundary; wrapped paragraph rows are one span.
            if is_table && let Some((start_row, start_index)) = start.take() {
                spans.push((start_row, start_index, len));
                len = 0;
            }
        }
        // A span that ends the content has no trailing word to flush it.
        if let Some((start_row, start_index)) = start {
            spans.push((start_row, start_index, len));
        }
        spans
    }

    /// The row each inline `code` span starts on, in document order.
    #[must_use]
    pub fn inline_code_span_rows(&self) -> Vec<usize> {
        self.inline_code_spans()
            .iter()
            .map(|(row, start, _)| self.rendered_row_of_word(*row, *start) as usize)
            .collect()
    }

    /// The rendered screen row of the word at `word_index` in content entry
    /// `entry`. Most nodes store one row per entry; a table lays cells out
    /// across rows — top border, each row's wrapped cell lines, the separator
    /// after the header — so entries map through the table's geometry.
    fn rendered_row_of_word(&self, entry: usize, word_index: usize) -> u16 {
        let TextNode::Table(widths, heights) = self.kind_ref() else {
            return entry as u16;
        };
        let column_count = widths.len();
        if column_count == 0 {
            return entry as u16;
        }
        // The top border, then every earlier row's wrapped lines plus the
        // separator that follows the header row.
        let mut line = 1;
        for (r, height) in heights.iter().enumerate().take(entry / column_count) {
            line += height;
            if r == 0 {
                line += 1;
            }
        }
        // Within the cell, the word sits on the wrap line that holds it.
        let width = widths[entry % column_count] as usize;
        let mut seen = 0;
        for (cell_line_i, cell_line) in word_wrapping(self.content[entry].iter(), width, true)
            .into_iter()
            .enumerate()
        {
            if word_index < seen + cell_line.len() {
                return line + cell_line_i as u16;
            }
            seen += cell_line.len();
        }
        line
    }

    #[must_use]
    pub fn num_inline_code_spans(&self) -> usize {
        self.inline_code_spans().len()
    }

    pub fn visually_select_inline_code(&mut self, index: usize) -> Result<u16, String> {
        let (row, start, len) = *self
            .inline_code_spans()
            .get(index)
            .ok_or_else(|| format!("Inline code index out of bounds: {index}"))?;
        // Wrapping can split a span over several rows; mark every row it
        // occupies, not just the first.
        let mut remaining = len;
        let (mut row_index, mut word_index) = (row, start);
        while remaining > 0 {
            let take = remaining.min(self.content[row_index].len() - word_index);
            self.content[row_index]
                .iter_mut()
                .skip(word_index)
                .take(take)
                .for_each(|word| {
                    // Re-marking would stack another previous_type and lose
                    // the Code kind on deselect.
                    if word.kind() != WordType::Selected {
                        word.set_kind(WordType::Selected);
                    }
                });
            remaining -= take;
            row_index += 1;
            word_index = 0;
        }
        Ok(self.rendered_row_of_word(row, start))
    }

    /// The text of the first selected inline `code` span, if any. Word wrapping
    /// trims the space where a word moves to a new row, so the rows are
    /// rejoined with that space restored.
    #[must_use]
    pub fn selected_inline_code(&self) -> Option<String> {
        let mut text = String::new();
        let mut previous_row: Option<usize> = None;
        for (row_index, words) in self.content.iter().enumerate() {
            for word in words {
                if word.kind() == WordType::Selected {
                    if previous_row.is_some_and(|r| r != row_index)
                        && !text.ends_with(char::is_whitespace)
                        && !text.ends_with('-')
                        && !word.content().starts_with(char::is_whitespace)
                    {
                        text.push(' ');
                    }
                    text.push_str(word.content());
                    previous_row = Some(row_index);
                } else if !text.is_empty() {
                    return Some(text);
                }
            }
        }
        if text.is_empty() { None } else { Some(text) }
    }

    pub fn visually_select(&mut self, index: usize) -> Result<(), String> {
        self.focused = true;
        self.focused_index = index;

        if index >= self.num_links() {
            return Err(format!(
                "Index out of bounds: {} >= {}",
                index,
                self.num_links()
            ));
        }

        // Transform nth link to selected
        self.link_words_mut()
            .get_mut(index)
            .ok_or("index out of bounds")?
            .iter_mut()
            .for_each(|c| {
                c.set_kind(WordType::Selected);
            });
        Ok(())
    }

    fn link_words_mut(&mut self) -> Vec<Vec<&mut Word>> {
        let mut selection: Vec<Vec<&mut Word>> = Vec::new();
        let mut iter = self.content.iter_mut().flatten().peekable();
        while let Some(e) = iter.peek() {
            if WordType::is_link_kind(e.kind()) {
                selection.push(
                    iter.by_ref()
                        .take_while(|c| WordType::is_link_kind(c.kind()))
                        .collect(),
                );
            } else {
                iter.next();
            }
        }
        selection
    }

    pub fn visually_select_annotation(&mut self, index: usize) -> Result<(), String> {
        self.focused = true;
        self.focused_index = index;

        if index >= self.num_annotations() {
            return Err(format!(
                "Annotation index out of bounds: {} >= {}",
                index,
                self.num_annotations()
            ));
        }

        self.annotation_words_mut()
            .get_mut(index)
            .ok_or("annotation index out of bounds")?
            .iter_mut()
            .for_each(|word| word.set_kind(WordType::Selected));
        Ok(())
    }

    fn annotation_words_mut(&mut self) -> Vec<Vec<&mut Word>> {
        let mut selection = Vec::new();
        let mut iter = self.content.iter_mut().flatten().peekable();
        while let Some(word) = iter.peek() {
            if word.kind() == WordType::CriticHighlight {
                selection.push(
                    iter.by_ref()
                        .take_while(|word| word.kind() == WordType::CriticHighlight)
                        .collect(),
                );
            } else {
                iter.next();
            }
        }
        selection
    }

    #[must_use]
    pub fn num_annotations(&self) -> usize {
        if self.hidden {
            return 0;
        }
        self.meta_info
            .iter()
            .filter(|word| word.kind() == WordType::CriticComment)
            .count()
    }

    #[must_use]
    pub fn annotation_heights(&self) -> Vec<u16> {
        if self.hidden {
            return Vec::new();
        }

        let mut heights = Vec::new();
        let mut in_annotation = false;
        for (row, words) in self.content.iter().enumerate() {
            for word in words {
                let highlighted = word.kind() == WordType::CriticHighlight
                    || (word.kind() == WordType::Selected
                        && word.previous_type() == WordType::CriticHighlight);
                if highlighted && !in_annotation {
                    heights.push(self.y_offset().saturating_add(row as u16));
                }
                in_annotation = highlighted;
            }
        }
        heights
    }

    pub fn selected_annotation(&self) -> Result<(String, &str), String> {
        let quote = self
            .meta_info
            .iter()
            .filter(|word| word.kind() == WordType::CriticHighlight)
            .nth(self.focused_index)
            .ok_or("annotation quote not found")?
            .content()
            .to_owned();
        let comment = self
            .meta_info
            .iter()
            .filter(|word| word.kind() == WordType::CriticComment)
            .nth(self.focused_index)
            .ok_or("annotation comment not found")?
            .content();
        Ok((quote, comment))
    }

    #[must_use]
    pub fn get_footnote(&self, search: &str) -> String {
        self.content()
            .iter()
            .flatten()
            .skip_while(|c| c.kind() != WordType::FootnoteData && c.content() != search)
            .take_while(|c| c.kind() == WordType::Footnote)
            .map(Word::content)
            .collect()
    }

    pub fn highlight_link(&self) -> Result<&str, String> {
        Ok(self
            .meta_info()
            .iter()
            .filter(|c| matches!(c.kind(), WordType::LinkData | WordType::FootnoteInline))
            .nth(self.focused_index)
            .ok_or("index out of bounds")?
            .content())
    }

    #[must_use]
    pub fn num_links(&self) -> usize {
        if self.hidden {
            return 0;
        }
        self.meta_info
            .iter()
            .filter(|c| matches!(c.kind(), WordType::LinkData | WordType::FootnoteInline))
            .count()
    }

    #[must_use]
    pub fn selected_heights(&self) -> Vec<usize> {
        let mut heights = Vec::new();
        if self.hidden {
            return heights;
        }

        if let TextNode::Table(widths, row_heights) = self.kind() {
            let column_count = widths.len();

            // Malformed tables have no columns (see `transform_table`) and
            // render as a placeholder, so there are no positions to select.
            // `chunks` panics on a chunk size of zero
            if column_count == 0 {
                return heights;
            }

            let iter = self.content.chunks(column_count).enumerate();

            for (i, line) in iter {
                if line
                    .iter()
                    .flatten()
                    .any(|c| c.kind() == WordType::Selected)
                {
                    let offset = 1
                        + row_heights.iter().take(i).copied().sum::<u16>() as usize
                        + usize::from(i > 0);
                    heights.push(offset);
                }
            }
            return heights;
        }

        for (i, line) in self.content.iter().enumerate() {
            if line.iter().any(|c| c.kind() == WordType::Selected) {
                heights.push(i);
            }
        }
        heights
    }

    pub fn words_mut(&mut self) -> Vec<&mut Word> {
        self.content.iter_mut().flatten().collect()
    }

    pub fn transform(&mut self, width: u16) {
        match self.kind {
            TextNode::List => {
                transform_list(self, width);
            }
            TextNode::CodeBlock => {
                transform_codeblock(self, width);
            }
            TextNode::Paragraph | TextNode::Quote => {
                transform_paragraph(self, width);
            }
            TextNode::Heading => {
                self.big_heading = self.fits_big_heading(width, GENERAL_CONFIG.big_headings);
                self.height = if self.big_heading {
                    BIG_HEADING_HEIGHT + BIG_HEADING_PADDING
                } else {
                    1
                };
            }
            TextNode::LineBreak | TextNode::DetailsSummary { .. } => {
                self.height = 1;
            }
            TextNode::Table(_, _) => {
                transform_table(self, width);
            }
            TextNode::HorizontalSeparator => self.height = 1,
            TextNode::Image => unreachable!("Image should not be transformed"),
            TextNode::Footnote => self.height = 0,
        }
    }
}

/// The source lines of each row's first and last parsed words. A row with none (a quote's empty
/// line) holds on to the line before it.
fn rows_by_words(rows: &[Vec<Word>], lines: &Range<usize>) -> Vec<(usize, usize)> {
    let mut line = lines.start;
    rows.iter()
        .map(|row| {
            let mut parsed = row
                .iter()
                .filter(|word| word.source_line() > 0 && !word.content().trim().is_empty())
                .map(Word::source_line);
            let first = parsed.next().unwrap_or(line).max(line);
            line = parsed.next_back().unwrap_or(first).max(first);
            (first, line)
        })
        .collect()
}

/// A table draws a border, the header row, a separator, the body rows and a border; each body
/// row may wrap over several rows. The top border belongs to the line before (0 before line 1),
/// so the header line lands on the header row.
fn table_rows(lines: &Range<usize>, row_heights: &[u16]) -> Vec<(usize, usize)> {
    let line = |n: usize| (lines.start + n).min(lines.end - 1);
    let mut rows = vec![lines.start - 1];
    for (index, &height) in row_heights.iter().enumerate() {
        let row_line = if index == 0 { line(0) } else { line(index + 1) };
        rows.extend(std::iter::repeat_n(row_line, usize::from(height)));
        if index == 0 {
            rows.push(line(1));
        }
    }
    rows.push(lines.end - 1);
    rows.into_iter().map(|line| (line, line)).collect()
}

/// A fenced code block draws one row per line, its fences as blank rows. An indented block has
/// no fence lines but still gets a blank row above and below them.
fn code_rows(lines: &Range<usize>, rows: usize) -> Vec<(usize, usize)> {
    if rows != lines.len() + 2 {
        return spread(lines, rows);
    }
    let mut out = vec![(lines.start - 1, lines.start - 1)];
    out.extend(lines.clone().map(|line| (line, line)));
    out.push((lines.end - 1, lines.end - 1));
    out
}

/// Lines spread evenly over the rows: one row per line when the counts match (a fenced code
/// block, a heading), else an estimate (a mermaid diagram).
fn spread(lines: &Range<usize>, rows: usize) -> Vec<(usize, usize)> {
    (0..rows)
        .map(|row| lines.start + row * lines.len() / rows)
        .map(|line| (line, line))
        .collect()
}

pub(crate) fn word_wrapping<'a>(
    words: impl IntoIterator<Item = &'a Word>,
    width: usize,
    allow_hyphen: bool,
) -> Vec<Vec<Word>> {
    let enable_hyphen = allow_hyphen && width > 4;

    let mut lines = Vec::new();
    let mut line = Vec::new();
    let mut line_len = 0;
    let mut after_break = false;
    for word in words {
        if word.kind() == WordType::HardBreak {
            if !line.is_empty() {
                lines.push(line);
                line = Vec::new();
                line_len = 0;
            }
            after_break = true;
            continue;
        }
        // A forced break already started a fresh row; a separator space after
        // it would add a leading space to the content. The emptied word stays,
        // it keeps the links before and after the break apart.
        if after_break && word.content().trim().is_empty() {
            let mut separator = word.clone();
            separator.set_content(String::new());
            line.push(separator);
            continue;
        }
        after_break = false;
        let word_len = display_width(word.content());
        if line_len + word_len <= width {
            line_len += word_len;
            line.push(word.clone());
        } else if word_len <= width {
            lines.push(line);
            let mut word = word.clone();
            let content = word.content().trim_start().to_owned();
            word.set_content(content);

            line_len = display_width(word.content());
            line = vec![word];
        } else {
            let content = word.content().to_owned();

            if width - line_len < 4 {
                line_len = 0;
                lines.push(line);
                line = Vec::new();
            }

            let split_width = if enable_hyphen && !content.ends_with('-') {
                width - line_len - 1
            } else {
                width - line_len
            };

            let (mut content, mut newline_content) = split_by_width(&content, split_width);
            if enable_hyphen && !content.ends_with('-') && !content.is_empty() {
                if let Some(last_char) = content.pop() {
                    newline_content.insert(0, last_char);
                }
                content.push('-');
            }

            line.push(word_piece(word, content));
            lines.push(line);

            while display_width(&newline_content) > width {
                let split_width = if enable_hyphen && !newline_content.ends_with('-') {
                    width - 1
                } else {
                    width
                };
                let (mut content, mut next_newline_content) =
                    split_by_width(&newline_content, split_width);
                if enable_hyphen && !newline_content.ends_with('-') && !content.is_empty() {
                    if let Some(last_char) = content.pop() {
                        next_newline_content.insert(0, last_char);
                    }
                    content.push('-');
                }

                line = vec![word_piece(word, content)];
                lines.push(line);
                newline_content = next_newline_content;
            }

            if newline_content.is_empty() {
                line_len = 0;
                line = Vec::new();
            } else {
                line_len = display_width(&newline_content);
                line = vec![word_piece(word, newline_content)];
            }
        }
    }

    if !line.is_empty() {
        lines.push(line);
    }

    lines
}

/// Part of `word` split off by wrapping; it keeps the word's kind and source line.
fn word_piece(word: &Word, content: String) -> Word {
    Word::new(content, word.kind()).at_line(word.source_line())
}

fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

fn split_by_width(text: &str, max_width: usize) -> (String, String) {
    if max_width == 0 {
        return (String::new(), text.to_string());
    }

    let mut width = 0;
    let mut split_idx = 0;
    // Track the byte index where the visible width reaches (or just exceeds) max_width.
    for (i, c) in text.char_indices() {
        let char_width = UnicodeWidthChar::width(c).unwrap_or(0);
        if width + char_width > max_width {
            if split_idx == 0 {
                split_idx = i + c.len_utf8();
            }
            break;
        }
        width += char_width;
        split_idx = i + c.len_utf8();
        if width == max_width {
            break;
        }
    }

    let (head, tail) = text.split_at(split_idx);
    (head.to_string(), tail.to_string())
}

fn transform_paragraph(component: &mut TextComponent, width: u16) {
    // Clamp to at least 1 so `word_wrapping` always makes progress at any width.
    let width = match component.kind {
        TextNode::Paragraph => (width as usize).saturating_sub(1).max(1),
        TextNode::Quote => (width as usize).saturating_sub(2).max(1),
        _ => unreachable!(),
    };

    let mut lines = word_wrapping(component.content.iter().flatten(), width, true);

    if component.kind() == TextNode::Quote {
        let is_special_quote = !component.meta_info.is_empty();

        for line in lines.iter_mut().skip(usize::from(is_special_quote)) {
            line.insert(0, Word::new(" ".to_string(), WordType::Normal));
        }
    }

    component.height = lines.len() as u16;
    component.content = lines;
}

fn transform_codeblock(component: &mut TextComponent, width: u16) {
    let language = if let Some(word) = component.meta_info().first() {
        word.content()
    } else {
        ""
    };

    let highlight = highlight_code(language, &component.content_as_bytes());

    let content = component.content_as_lines().join("");

    let mut new_content = Vec::new();

    if language.is_empty() {
        component.content.insert(
            0,
            vec![Word::new(String::new(), WordType::CodeBlock(Color::Reset))],
        );
    }
    match highlight {
        HighlightInfo::Highlighted(e) => {
            let highlight_colors = highlight_colors();
            let mut color = Color::Reset;
            for event in e {
                match event {
                    HighlightEvent::Source { start, end } => {
                        let word =
                            Word::new(content[start..end].to_string(), WordType::CodeBlock(color));
                        new_content.push(word);
                    }
                    HighlightEvent::HighlightStart(index) => {
                        color = highlight_colors[index.0];
                    }
                    HighlightEvent::HighlightEnd => color = Color::Reset,
                }
            }

            // Find all the new lines to split the content correctly
            let mut final_content = Vec::new();
            let mut inner_content = Vec::new();
            for word in new_content {
                if word.content().contains('\n') {
                    let mut start = 0;
                    for (i, c) in word.content().char_indices() {
                        if c == '\n' {
                            let new_word =
                                Word::new(word.content()[start..i].to_string(), word.kind());
                            inner_content.push(new_word);
                            start = i + 1;
                            final_content.push(inner_content);
                            inner_content = Vec::new();
                        }
                    }
                    // The loop emits only on newlines; flush what remains.
                    if start < word.content().len() {
                        let new_word = Word::new(word.content()[start..].to_string(), word.kind());
                        inner_content.push(new_word);
                    }
                } else {
                    inner_content.push(word);
                }
            }

            final_content.push(vec![Word::new(String::new(), WordType::CodeBlock(color))]);

            component.content = final_content;
        }
        HighlightInfo::Unhighlighted => (),
        HighlightInfo::Mermaid => {
            // The block's content starts one column in; the hint is advisory
            // (some diagram kinds ignore it), so the renderer still clips.
            let width = (width as usize).saturating_sub(1);
            let Ok(output) = render_with_width(&content, Some(width)) else {
                return;
            };

            let mut final_content = Vec::new();

            final_content.push(vec![Word::new(String::new(), WordType::Normal)]);

            for line in output.lines() {
                final_content.push(vec![Word::new(line.to_owned(), WordType::Normal)]);
            }

            final_content.push(vec![Word::new(String::new(), WordType::Normal)]);

            component.content = final_content;
        }
    }

    // FInd the longest line

    let max_line_len = component
        .content()
        .iter()
        .map(|inner| inner.iter().fold(0, |acc, x| acc + x.content().width()))
        .max()
        .unwrap_or(0);

    let height = component.content.len() as u16;
    component.height = height;
    component.meta_info.push(Word::new(
        String::new(),
        WordType::MetaInfo(MetaData::LineLength(max_line_len as u16)),
    ));
}

pub(crate) const BULLET: &str = "• ";
pub(crate) const TASK_OPEN: &str = "❌ ";
pub(crate) const TASK_DONE: &str = "✅ ";

fn is_unordered_marker(content: &str) -> bool {
    matches!(content, BULLET | TASK_OPEN | TASK_DONE)
}

fn transform_list(component: &mut TextComponent, width: u16) {
    // The counter can grow while rendering (9. to 10., etc.). Reserve the
    // largest possible alignment increase before wrapping, so the list only
    // needs one wrapping pass. This scans markers, not the formatted content.
    let width = width
        .saturating_sub(list_alignment_reserve(component))
        .max(1);
    transform_list_with_width(component, width);
}

fn list_alignment_reserve(component: &TextComponent) -> u16 {
    let list_types = component.meta_info.iter().filter(|word| {
        matches!(
            word.kind(),
            WordType::MetaInfo(MetaData::OList | MetaData::UList)
        )
    });
    let markers = component
        .content
        .iter()
        .flatten()
        .filter(|word| word.kind() == WordType::ListMarker);
    let mut count = 0u64;
    let mut largest_start = 0u64;
    for (marker, list_type) in markers.zip(list_types) {
        if list_type.kind() != WordType::MetaInfo(MetaData::OList) {
            continue;
        }
        count = count.saturating_add(1);
        largest_start = largest_start.max(
            marker
                .content()
                .trim_end_matches(['.', ' '])
                .parse::<u64>()
                .unwrap_or(1),
        );
    }
    if count == 0 {
        return 0;
    }
    // A generated counter cannot exceed the largest explicit start plus the
    // remaining ordered items. Each extra digit can add one column to the
    // alignment padding (including continuation lines).
    let largest_possible_counter = largest_start.saturating_add(count - 1);
    let extra_digits = largest_possible_counter.to_string().len().saturating_sub(1);
    u16::try_from(extra_digits).unwrap_or(u16::MAX)
}

fn transform_list_with_width(component: &mut TextComponent, width: u16) {
    let mut len = 0;
    let mut lines = Vec::new();
    let mut line = Vec::new();
    let indent_iter = component
        .meta_info
        .iter()
        .filter(|c| c.content().trim() == "");
    let list_type_iter = component.meta_info.iter().filter(|c| {
        matches!(
            c.kind(),
            WordType::MetaInfo(MetaData::OList | MetaData::UList)
        )
    });

    let mut zip_iter = indent_iter.zip(list_type_iter);

    let mut o_list_counter_stack = vec![None];
    let mut max_stack_len = 1;
    let mut indent = 0;
    let mut extra_indent = 0;
    let mut tmp = indent;
    let mut after_break = false;
    for word in component.content.iter_mut().flatten() {
        if word.kind() == WordType::HardBreak {
            if !line.is_empty() {
                lines.push(line);
            }
            line = vec![Word::new(
                " ".repeat(indent + 2 + extra_indent),
                WordType::Normal,
            )];
            len = display_width(line[0].content());
            after_break = true;
            continue;
        }
        // A forced break already started a fresh row; a separator space after
        // it would add a leading space to the content.
        if after_break && word.content().trim().is_empty() {
            continue;
        }
        after_break = false;
        let word_len = display_width(word.content());
        if word_len + len < width as usize && word.kind() != WordType::ListMarker {
            len += word_len;
            line.push(word.clone());
        } else {
            let filler_content = if word.kind() == WordType::ListMarker {
                indent = if let Some((meta, list_type)) = zip_iter.next() {
                    match tmp.cmp(&display_width(meta.content())) {
                        cmp::Ordering::Less => {
                            o_list_counter_stack.push(None);
                            max_stack_len += 1;
                        }
                        cmp::Ordering::Greater => {
                            // Guard: decreasing indents must not empty the stack.
                            if o_list_counter_stack.len() > 1 {
                                o_list_counter_stack.pop();
                            }
                        }
                        cmp::Ordering::Equal => (),
                    }
                    if list_type.kind() == WordType::MetaInfo(MetaData::OList) {
                        let counter = o_list_counter_stack
                            .last_mut()
                            .expect("List parse error. Stack is empty");
                        let source_index = word
                            .content()
                            .trim_end_matches(['.', ' '])
                            .parse::<u64>()
                            .unwrap_or(1);
                        let next_index = counter.map_or(source_index, |index| index + 1);
                        *counter = Some(next_index);

                        word.set_content(format!("{next_index}. "));

                        extra_indent = 1; // Ordered list is longer than unordered and needs extra space
                    } else {
                        // Continuation lines align with the text after the marker
                        extra_indent = display_width(word.content()).saturating_sub(2);
                    }
                    tmp = display_width(meta.content());
                    tmp
                } else {
                    0
                };

                " ".repeat(indent)
            } else {
                " ".repeat(indent + 2 + extra_indent)
            };

            let filler = Word::new(filler_content, WordType::Normal);

            lines.push(line);
            let content = word.content().trim_start().to_owned();
            word.set_content(content);
            len = display_width(word.content()) + display_width(filler.content());
            line = vec![filler, word.to_owned()];
        }
    }
    lines.push(line);
    // Drop blank rows; a trailing hard break leaves an indent-only row.
    lines.retain(|l| l.iter().any(|c| !c.content().trim().is_empty()));

    // Find out if there are ordered indexes longer than 3 chars. F.ex. `1. ` is three chars, but `10. ` is four chars.
    // To align the list on the same column, we need to find the longest index and add the difference to the shorter indexes.
    let mut indent_correction = vec![0; max_stack_len];
    let mut indent_index: u32 = 0;
    let mut indent_len = 0;

    for line in &lines {
        if !line[1]
            .content()
            .strip_prefix(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
            .is_some_and(|c| c.ends_with(". "))
        {
            continue;
        }

        match indent_len.cmp(&display_width(line[0].content())) {
            cmp::Ordering::Less => {
                indent_index += 1;
                indent_len = display_width(line[0].content());
            }
            cmp::Ordering::Greater => {
                indent_index = indent_index.saturating_sub(1);
                indent_len = display_width(line[0].content());
            }
            cmp::Ordering::Equal => (),
        }

        indent_correction[indent_index as usize] = cmp::max(
            indent_correction[indent_index as usize],
            display_width(line[1].content()),
        );
    }

    // Finally, apply the indent correction to the list for each ordered index which is shorter
    // than the longest index.

    indent_index = 0;
    indent_len = 0;
    let mut unordered_list_skip = true; // Skip unordered list items. They are already aligned.
    for line in &mut lines {
        if line[1]
            .content()
            .strip_prefix(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
            .is_some_and(|c| c.ends_with(". "))
        {
            unordered_list_skip = false;
        }

        if is_unordered_marker(line[1].content()) || unordered_list_skip {
            unordered_list_skip = true;
            continue;
        }

        let amount = if line[1]
            .content()
            .strip_prefix(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
            .is_some_and(|c| c.ends_with(". "))
        {
            match indent_len.cmp(&display_width(line[0].content())) {
                cmp::Ordering::Less => {
                    indent_index += 1;
                    indent_len = display_width(line[0].content());
                }
                cmp::Ordering::Greater => {
                    indent_index = indent_index.saturating_sub(1);
                    indent_len = display_width(line[0].content());
                }
                cmp::Ordering::Equal => (),
            }
            indent_correction[indent_index as usize]
                .saturating_sub(display_width(line[1].content()))
                + display_width(line[0].content())
        } else {
            // -3 because that is the length of the shortest ordered index (1. )
            (indent_correction[indent_index as usize] + display_width(line[0].content()))
                .saturating_sub(3)
        };

        line[0].set_content(" ".repeat(amount));
    }

    component.height = lines.len() as u16;
    component.content = lines;
}

fn table_styling_width(column_count: usize) -> u16 {
    1 + column_count as u16 * (TABLE_CELL_PADDING * 2 + 1)
}

fn transform_table(component: &mut TextComponent, width: u16) {
    // Subtract 1 to match the actual render area width (consistent with transform_paragraph)
    let width = width.saturating_sub(1);
    let content = &mut component.content;

    let column_count = component
        .meta_info
        .iter()
        .filter(|w| w.kind() == WordType::MetaInfo(MetaData::ColumnsCount))
        .count();

    if !content.len().is_multiple_of(column_count) || column_count == 0 {
        component.height = 1;
        component.kind = TextNode::Table(vec![], vec![]);
        return;
    }

    assert!(
        content.len().is_multiple_of(column_count),
        "Invalid table cell distribution: content.len() = {}, column_count = {}",
        content.len(),
        column_count
    );

    let row_count = content.len() / column_count;

    ///////////////////////////
    // Find unbalanced width //
    ///////////////////////////
    let widths = {
        let mut widths = vec![0; column_count];
        content.chunks(column_count).for_each(|row| {
            row.iter().enumerate().for_each(|(col_i, entry)| {
                let len = content_entry_len(entry);
                if len > widths[col_i] as usize {
                    widths[col_i] = len as u16;
                }
            });
        });

        widths
    };

    let styling_width = table_styling_width(column_count);
    let unbalanced_cells_width = widths.iter().sum::<u16>();

    /////////////////////////////////////
    // Return if unbalanced width fits //
    /////////////////////////////////////
    if width >= unbalanced_cells_width + styling_width {
        component.height = row_count as u16 + 3;
        component.kind = TextNode::Table(widths, vec![1; row_count]);
        return;
    }

    //////////////////////////////
    // Find overflowing columns //
    //////////////////////////////
    let overflow_threshold = width.saturating_sub(styling_width) / column_count as u16;
    let mut overflowing_columns = vec![];

    let (overflowing_width, non_overflowing_width) = {
        let mut overflowing_width = 0;
        let mut non_overflowing_width = 0;

        for (column_i, column_width) in widths.iter().enumerate() {
            if *column_width > overflow_threshold {
                overflowing_columns.push((column_i, column_width));

                overflowing_width += column_width;
            } else {
                non_overflowing_width += column_width;
            }
        }

        (overflowing_width, non_overflowing_width)
    };

    if overflowing_columns.is_empty() {
        component.height = row_count as u16 + 3;
        component.kind = TextNode::Table(widths, vec![1; row_count]);
        return;
    }

    /////////////////////////////////////////////
    // Assign new width to overflowing columns //
    /////////////////////////////////////////////
    let mut available_balanced_width = width.saturating_sub(non_overflowing_width + styling_width);
    let mut available_overflowing_width = overflowing_width;

    let overflowing_column_min_width =
        (available_balanced_width / (2 * overflowing_columns.len() as u16)).max(1);

    let mut widths_balanced: Vec<u16> = widths.clone();
    for (column_i, old_column_width) in overflowing_columns
        .iter()
        // Sorting ensures the smallest overflowing cells receive minimum area without the
        // need for recalculating the larger cells
        .sorted_by(|a, b| Ord::cmp(a.1, b.1))
    {
        // Ensure the longest cell gets the most amount of area
        let ratio = f32::from(**old_column_width) / f32::from(available_overflowing_width);
        let mut balanced_column_width =
            (ratio * f32::from(available_balanced_width)).floor() as u16;

        if balanced_column_width < overflowing_column_min_width {
            balanced_column_width = overflowing_column_min_width;
            available_overflowing_width -= **old_column_width;
            available_balanced_width =
                available_balanced_width.saturating_sub(balanced_column_width);
        }

        widths_balanced[*column_i] = balanced_column_width;
    }

    ////////////////////////////////////////
    // Wrap words based on balanced width //
    ////////////////////////////////////////
    let mut heights = vec![1; row_count];
    for (row_i, row) in content
        .iter_mut()
        .chunks(column_count)
        .into_iter()
        .enumerate()
    {
        for (column_i, entry) in row.into_iter().enumerate() {
            let lines = word_wrapping(
                entry.drain(..).as_ref(),
                widths_balanced[column_i] as usize,
                true,
            );

            if heights[row_i] < lines.len() as u16 {
                heights[row_i] = lines.len() as u16;
            }

            let _drop = std::mem::replace(entry, lines.into_iter().flatten().collect());
        }
    }

    component.height = heights.iter().copied().sum::<u16>() + 3;

    component.kind = TextNode::Table(widths_balanced, heights);
}

#[must_use]
pub fn content_entry_len(words: &[Word]) -> usize {
    words.iter().map(|word| display_width(word.content())).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separator_colons_select_the_column_alignment() {
        assert_eq!(
            TableAlignment::from_separator("| :--- |"),
            TableAlignment::Left
        );
        assert_eq!(
            TableAlignment::from_separator(" :---: |"),
            TableAlignment::Center
        );
        assert_eq!(
            TableAlignment::from_separator(" ---: |"),
            TableAlignment::Right
        );
        assert_eq!(
            TableAlignment::from_separator(" --- |"),
            TableAlignment::Left
        );
        assert_eq!(TableAlignment::default(), TableAlignment::Left);
    }

    #[test]
    fn separator_borders_do_not_count_as_alignment_markers() {
        assert_eq!(
            TableAlignment::from_separator("|---|"),
            TableAlignment::Left
        );
        assert_eq!(TableAlignment::from_separator("---|"), TableAlignment::Left);
        assert_eq!(TableAlignment::from_separator("|-|"), TableAlignment::Left);
    }

    #[test]
    fn inline_code_in_a_table_maps_to_the_rendered_row_not_the_cell_index() {
        let markdown = crate::parser::parse_markdown(
            None,
            "| a | b | c |\n|---|---|---|\n| 1 | 2 | `code` |\n",
            80,
        );
        let table = markdown
            .components()
            .into_iter()
            .find(|c| matches!(c.kind_ref(), TextNode::Table(_, _)))
            .expect("a table");
        // Top border, header row, separator, then the body row holding the
        // span. The span lives in cell 5, which is no longer the row to scroll
        // to.
        assert_eq!(table.inline_code_span_rows(), vec![3]);
    }

    #[test]
    fn adjacent_code_cells_do_not_merge_into_one_span() {
        let markdown =
            crate::parser::parse_markdown(None, "| a | b |\n|---|---|\n| `x` | `y` |\n", 80);
        let table = markdown
            .components()
            .into_iter()
            .find(|c| matches!(c.kind_ref(), TextNode::Table(_, _)))
            .expect("a table");
        assert_eq!(table.num_inline_code_spans(), 2);
        assert_eq!(table.inline_code_span_rows(), vec![3, 3]);
    }

    #[test]
    fn an_inline_code_span_on_a_wrapped_table_line_maps_to_that_line() {
        let component = TextComponent::new_formatted_with_meta(
            TextNode::Table(vec![10], vec![2, 1]),
            vec![
                vec![
                    Word::new("alpha".to_string(), WordType::Normal),
                    Word::new(" ".to_string(), WordType::Normal),
                    Word::new("beta".to_string(), WordType::Normal),
                    Word::new(" ".to_string(), WordType::Normal),
                    Word::new("gamma".to_string(), WordType::Code),
                ],
                vec![Word::new("delta".to_string(), WordType::Normal)],
            ],
            Vec::new(),
        );
        // "alpha beta" fills the first 10-column line, so "gamma" wraps to the
        // second: the span renders on row 2 (the top border, then the wrapped
        // line), not on the cell's first line.
        assert_eq!(component.inline_code_span_rows(), vec![2]);
    }

    #[test]
    fn a_mermaid_block_renders_within_the_document_width() {
        let mut component = TextComponent::new_formatted_with_meta(
            TextNode::CodeBlock,
            vec![vec![Word::new(
                "pie title Pie\n \"A\" : 1\n \"B\" : 2".to_string(),
                WordType::Normal,
            )]],
            vec![Word::new(
                "mermaid".to_string(),
                WordType::MetaInfo(MetaData::Other),
            )],
        );
        component.transform(30);

        let widest = component
            .content()
            .iter()
            .map(|row| row.iter().map(|w| w.content().width()).sum::<usize>())
            .max()
            .unwrap_or(0);
        assert!(
            widest <= 29,
            "diagram lines must fit the 30-column document, got {widest}"
        );
    }

    fn heading_component(level: u8, title: &str) -> TextComponent {
        TextComponent::new_formatted_with_meta(
            TextNode::Heading,
            vec![vec![
                Word::new("# ".to_string(), WordType::Normal),
                Word::new(title.to_string(), WordType::Normal),
            ]],
            vec![Word::new(
                String::new(),
                WordType::MetaInfo(MetaData::HeadingLevel(level)),
            )],
        )
    }

    #[test]
    fn a_level_1_heading_renders_big_only_when_enabled_and_it_fits() {
        let heading = heading_component(1, "Hi");
        assert!(heading.fits_big_heading(100, true));
        assert!(!heading.fits_big_heading(100, false));
        // Two characters at the compact four columns each need eight.
        assert!(!heading.fits_big_heading(7, true));
        assert!(heading.fits_big_heading(8, true));
    }

    #[test]
    fn deeper_headings_never_render_big() {
        assert!(!heading_component(2, "Hi").fits_big_heading(100, true));
    }

    #[test]
    fn heading_title_strips_the_hash_prefix() {
        let heading = heading_component(1, "Hello World");
        assert_eq!(heading.heading_title(), "Hello World");
    }
}
