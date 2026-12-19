use std::borrow::Cow;
use std::cmp;

use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{
        Block, List, ListItem, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Widget,
    },
};
use unicode_width::UnicodeWidthStr;

use crate::{
    nodes::{
        textcomponent::{
            TABLE_CELL_PADDING, TableAlignment, TextComponent, TextNode, content_entry_len,
            word_wrapping,
        },
        word::{MetaData, Word, WordType},
    },
    util::{
        colors::{color_config, heading_colors},
        general::{GENERAL_CONFIG, HeadingStyle},
    },
};

fn clips_upper_bound(_area: Rect, component: &TextComponent) -> bool {
    component.scroll_offset() > component.y_offset()
}

fn clips_lower_bound(area: Rect, component: &TextComponent) -> bool {
    (component.y_offset() + component.height()).saturating_sub(component.scroll_offset())
        > area.height
}

#[derive(Clone, Copy)]
enum Clipping {
    Both,
    Upper,
    Lower,
    None,
}

/// Renders one component at its document position, clipped to `area`.
/// By reference: cloning the word tree per frame cost more than the drawing.
pub fn render_text_component(component: &TextComponent, area: Rect, buf: &mut Buffer) {
    let kind = component.kind();

    let y = component
        .y_offset()
        .saturating_sub(component.scroll_offset());

    let clips = if clips_upper_bound(area, component) && clips_lower_bound(area, component) {
        Clipping::Both
    } else if clips_upper_bound(area, component) {
        Clipping::Upper
    } else if clips_lower_bound(area, component) {
        Clipping::Lower
    } else {
        Clipping::None
    };

    let height = match clips {
        Clipping::Both => cmp::min(component.height(), area.height.saturating_sub(y)),

        Clipping::Upper => cmp::min(
            component.height(),
            (component.height() + component.y_offset()).saturating_sub(component.scroll_offset()),
        ),
        Clipping::Lower => cmp::min(component.height(), area.height.saturating_sub(y)),
        Clipping::None => component.height(),
    };

    let area = Rect {
        height,
        y: area.y.saturating_add(y),
        ..area
    };

    match kind {
        TextNode::Paragraph => render_paragraph(area, buf, component, clips),
        TextNode::Heading => render_heading(area, buf, component),
        TextNode::List => render_list(area, buf, component, clips),
        TextNode::CodeBlock => render_code_block(area, buf, component, clips),
        TextNode::Table(widths, heights) => {
            render_table(area, buf, component, clips, widths, heights);
        }
        TextNode::Quote => render_quote(area, buf, component, clips),
        TextNode::LineBreak => (),
        TextNode::HorizontalSeparator => render_horizontal_separator(area, buf),
        TextNode::Image => todo!(),
        TextNode::Footnote => (),
        TextNode::DetailsSummary { folded, .. } => {
            render_details_summary(area, buf, component, folded);
        }
    }
}

/// The rows of `content` the clip keeps.
fn visible_rows(
    content: &[Vec<Word>],
    height: u16,
    y_offset: u16,
    scroll_offset: u16,
    clip: Clipping,
) -> &[Vec<Word>] {
    // Only the Both arm reads the offsets; the others clip on height alone.
    let len = content.len();
    match clip {
        Clipping::Both => {
            let top = scroll_offset.saturating_sub(y_offset) as usize;
            &content[top.min(len)..(top + height as usize).min(len)]
        }
        Clipping::Upper => &content[len.saturating_sub(height as usize)..],
        Clipping::Lower => &content[..(height as usize).min(len)],
        Clipping::None => content,
    }
}

fn marked_style(fg: Color, bg: Color) -> Style {
    if fg == Color::Reset && bg == Color::Reset {
        Style::default().add_modifier(Modifier::REVERSED)
    } else {
        Style::default().fg(fg).bg(bg)
    }
}

fn selected_style() -> Style {
    let colors = color_config();
    marked_style(colors.link_selected_fg_color, colors.link_selected_bg_color)
}

fn style_word_content<'a>(word: &Word, content: impl Into<Cow<'a, str>>) -> Span<'a> {
    match word.kind() {
        WordType::MetaInfo(_)
        | WordType::LinkData
        | WordType::FootnoteData
        | WordType::CriticComment => unreachable!(),
        WordType::Selected => Span::styled(content, selected_style()),
        WordType::Normal => Span::raw(content),
        WordType::CriticHighlight => {
            let colors = color_config();
            Span::styled(
                content,
                marked_style(
                    colors.critic_highlight_fg_color,
                    colors.critic_highlight_bg_color,
                ),
            )
        }
        WordType::Code => Span::styled(content, Style::default().fg(color_config().code_fg_color))
            .bg(color_config().code_bg_color),
        WordType::Link | WordType::FootnoteInline => {
            Span::styled(content, Style::default().fg(color_config().link_color))
        }
        WordType::Italic => Span::styled(
            content,
            Style::default().fg(color_config().italic_color).italic(),
        ),
        WordType::Bold => Span::styled(
            content,
            Style::default().fg(color_config().bold_color).bold(),
        ),
        WordType::Strikethrough | WordType::Footnote => Span::styled(
            content,
            Style::default()
                .fg(color_config().strikethrough_color)
                .add_modifier(Modifier::CROSSED_OUT),
        ),
        WordType::White => Span::styled(content, Style::default().fg(Color::White)),
        WordType::HardBreak => Span::raw(content),
        WordType::ListMarker => Span::styled(
            content,
            Style::default().fg(color_config().list_marker_color),
        ),
        WordType::BoldItalic => Span::styled(
            content,
            Style::default()
                .fg(color_config().bold_italic_color)
                .add_modifier(Modifier::BOLD)
                .add_modifier(Modifier::ITALIC),
        ),
        WordType::CodeBlock(e) => Span::styled(content, e),
    }
}

fn style_word(word: &Word) -> Span<'_> {
    style_word_content(word, word.content())
}

fn style_word_owned(word: &Word) -> Span<'static> {
    style_word_content(word, word.content().to_owned())
}

fn wrap_table_cell(entry: &[Word], width: u16) -> Vec<Vec<Word>> {
    if width == 0 {
        return vec![Vec::new()];
    }

    word_wrapping(entry.iter(), width as usize, true)
}

fn table_border_line(
    widths: &[u16],
    left: &'static str,
    middle: &'static str,
    right: &'static str,
) -> Line<'static> {
    let mut spans = vec![Span::raw(left)];

    for (column_i, width) in widths.iter().enumerate() {
        spans.push(Span::raw(
            "─".repeat((width + TABLE_CELL_PADDING * 2) as usize),
        ));
        spans.push(Span::raw(if column_i + 1 == widths.len() {
            right
        } else {
            middle
        }));
    }

    Line::from(spans)
}

fn build_table_row_lines(
    row: &[Vec<Word>],
    widths: &[u16],
    alignments: &[TableAlignment],
    row_height: u16,
    row_style: Option<Style>,
) -> Vec<Line<'static>> {
    let wrapped_cells = row
        .iter()
        .zip(widths.iter())
        .map(|(entry, width)| wrap_table_cell(entry, *width))
        .collect::<Vec<_>>();

    (0..row_height as usize)
        .map(|line_i| {
            let mut spans = vec![Span::raw("│")];

            for (column_i, cell_lines) in wrapped_cells.iter().enumerate() {
                spans.push(Span::raw(" ".repeat(TABLE_CELL_PADDING as usize)));

                let alignment = alignments.get(column_i).copied().unwrap_or_default();

                if let Some(words) = cell_lines.get(line_i) {
                    let padding =
                        (widths[column_i] as usize).saturating_sub(content_entry_len(words));
                    let (left, right) = match alignment {
                        TableAlignment::Left => (0, padding),
                        TableAlignment::Right => (padding, 0),
                        TableAlignment::Center => (padding / 2, padding - padding / 2),
                    };
                    if left > 0 {
                        spans.push(Span::raw(" ".repeat(left)));
                    }
                    spans.extend(words.iter().map(style_word_owned));
                    if right > 0 {
                        spans.push(Span::raw(" ".repeat(right)));
                    }
                } else {
                    spans.push(Span::raw(" ".repeat(widths[column_i] as usize)));
                }

                spans.push(Span::raw(" ".repeat(TABLE_CELL_PADDING as usize)));
                spans.push(Span::raw("│"));
            }

            let line = Line::from(spans);
            if let Some(style) = row_style {
                line.patch_style(style)
            } else {
                line
            }
        })
        .collect()
}

fn build_table_lines(
    content: &[Vec<Word>],
    widths: &[u16],
    heights: &[u16],
    alignments: &[TableAlignment],
) -> Vec<Line<'static>> {
    let column_count = widths.len();
    let header_style = Style::default()
        .fg(color_config().table_header_fg_color)
        .bg(color_config().table_header_bg_color);

    let mut lines = vec![table_border_line(widths, "╭", "┬", "╮")];

    for (row_i, row) in content.chunks(column_count).enumerate() {
        let row_style = (row_i == 0).then_some(header_style);
        lines.extend(build_table_row_lines(
            row,
            widths,
            alignments,
            heights[row_i],
            row_style,
        ));

        if row_i == 0 {
            lines.push(table_border_line(widths, "├", "┼", "┤"));
        }
    }

    lines.push(table_border_line(widths, "╰", "┴", "╯"));
    lines
}

fn render_quote(area: Rect, buf: &mut Buffer, component: &TextComponent, clip: Clipping) {
    let content = visible_rows(
        component.content(),
        area.height,
        component.y_offset(),
        component.scroll_offset(),
        clip,
    );

    let lines = content
        .iter()
        .map(|c| Line::from(c.iter().map(style_word).collect::<Vec<_>>()))
        .collect::<Vec<_>>();

    let bar_color = if let Some(meta) = component.meta_info().first() {
        meta.content()
            .split_whitespace()
            .next()
            .map(str::to_lowercase)
            .map_or(color_config().quote_bg_color, |c| match c.as_str() {
                "[!tip]" => color_config().quote_tip,
                "[!warning]" => color_config().quote_warning,
                "[!caution]" => color_config().quote_caution,
                "[!important]" => color_config().quote_important,
                "[!note]" => color_config().quote_note,
                _ => color_config().quote_default,
            })
    } else {
        color_config().quote_default
    };
    let vertical_marker = Span::styled("\u{2588}", Style::default().fg(bar_color));

    let marker_paragraph = Paragraph::new(vec![Line::from(vertical_marker); content.len()])
        .bg(color_config().quote_bg_color);
    marker_paragraph.render(area, buf);

    let paragraph = Paragraph::new(lines)
        .block(Block::default().style(Style::default().bg(color_config().quote_bg_color)));

    let area = Rect {
        x: area.x + 1,
        width: cmp::min(area.width, GENERAL_CONFIG.width).saturating_sub(1),
        ..area
    };

    paragraph.render(area, buf);
}

fn heading_color(indent: u8) -> Color {
    match indent {
        2 => heading_colors().level_2,
        3 => heading_colors().level_3,
        4 => heading_colors().level_4,
        5 => heading_colors().level_5,
        6 => heading_colors().level_6,
        _ => color_config().heading_fg_color,
    }
}

fn style_heading(word: &Word, indent: u8) -> Span<'_> {
    if matches!(
        word.kind(),
        WordType::Code | WordType::CriticHighlight | WordType::Selected
    ) {
        return style_word_content(word, word.content());
    }
    Span::styled(word.content(), Style::default().fg(heading_color(indent)))
}

fn heading_line<'a>(mut content: Vec<Span<'a>>, indent: u8, style: HeadingStyle) -> Line<'a> {
    if indent < 2 || style == HeadingStyle::Hashes {
        return Line::from(content);
    }

    let hash_prefix = format!("{} ", "#".repeat(indent as usize));
    if content
        .first()
        .is_some_and(|span| span.content.as_ref() == hash_prefix)
    {
        content.remove(0);
    }
    let prefix = format!("{}▎ ", "  ".repeat(usize::from(indent.saturating_sub(2))));
    content.insert(
        0,
        Span::styled(prefix, Style::default().fg(heading_color(indent))),
    );
    let line = Line::from(content);
    if indent <= 3 { line.bold() } else { line }
}

fn render_heading(area: Rect, buf: &mut Buffer, component: &TextComponent) {
    let indent = if let Some(meta) = component.meta_info().first() {
        match meta.kind() {
            WordType::MetaInfo(MetaData::HeadingLevel(e)) => e,
            _ => 1,
        }
    } else {
        1
    };

    let content: Vec<Span<'_>> = component
        .content()
        .iter()
        .flatten()
        .map(|c| style_heading(c, indent))
        .collect();

    let line = heading_line(content, indent, GENERAL_CONFIG.heading_style);
    let paragraph = match indent {
        1 => Paragraph::new(line)
            .block(Block::default().style(Style::default().bg(color_config().heading_bg_color)))
            .alignment(Alignment::Center),
        _ => Paragraph::new(line),
    };

    paragraph.render(area, buf);
}

fn render_paragraph(area: Rect, buf: &mut Buffer, component: &TextComponent, clip: Clipping) {
    let content = visible_rows(
        component.content(),
        area.height,
        component.y_offset(),
        component.scroll_offset(),
        clip,
    );

    let lines = content
        .iter()
        .map(|c| Line::from(c.iter().map(style_word).collect::<Vec<_>>()))
        .collect::<Vec<_>>();

    let paragraph = Paragraph::new(lines);

    paragraph.render(area, buf);
}

fn render_details_summary(area: Rect, buf: &mut Buffer, component: &TextComponent, folded: bool) {
    let focused = component.is_focused();
    let mut style = Style::default().add_modifier(Modifier::BOLD);
    if focused {
        style = style.patch(selected_style());
    }
    let marker = if folded { "▶ " } else { "▼ " };
    let mut spans: Vec<Span> = vec![Span::styled(marker, style)];
    for word in component.content().iter().flatten() {
        spans.push(Span::styled(word.content().to_string(), style));
    }
    Paragraph::new(Line::from(spans)).render(area, buf);
}

fn render_list(area: Rect, buf: &mut Buffer, component: &TextComponent, clip: Clipping) {
    let content = visible_rows(
        component.content(),
        area.height,
        component.y_offset(),
        component.scroll_offset(),
        clip,
    );
    let content: Vec<ListItem<'_>> = content
        .iter()
        .map(|c| -> ListItem<'_> {
            ListItem::new(Line::from(c.iter().map(style_word).collect::<Vec<_>>()))
        })
        .collect();

    let list = List::new(content);
    list.render(area, buf);
}

fn render_code_block(area: Rect, buf: &mut Buffer, component: &TextComponent, clip: Clipping) {
    let viewport = area;
    let h_scroll = component.h_scroll();

    // Clip every row horizontally: start at the scroll offset and keep at most
    // `content_width` display columns. Without the width cap a long row is laid
    // out at its full length, which pushes text (and, via `max_width`, the
    // background) past the viewport into the side scrollbar. Mermaid blocks are
    // left at their natural width.
    let is_mermaid = component
        .meta_info()
        .first()
        .is_some_and(|w| w.content() == "mermaid");
    let content_width = if is_mermaid {
        usize::MAX
    } else {
        viewport.width.saturating_sub(1) as usize
    };
    // Clip vertically before slicing: a tall block should only pay for its visible rows.
    let visible = visible_rows(
        component.content(),
        viewport.height,
        component.y_offset(),
        component.scroll_offset(),
        clip,
    );
    let rows: Vec<Vec<Word>> = visible
        .iter()
        .map(|row| slice_words_from_row(row, h_scroll as usize, content_width))
        .collect();
    let mut content = rows
        .iter()
        .map(|c| Line::from(c.iter().map(style_word).collect::<Vec<_>>()))
        .collect::<Vec<_>>();

    let max_width = cmp::max(
        component
            .meta_info()
            .iter()
            .find_map(|f| match f.kind() {
                WordType::MetaInfo(MetaData::LineLength(len)) => Some(len),
                _ => None,
            })
            .unwrap_or(area.width)
            + 2,
        area.width,
    );

    // The sideways-scroll hint lives on the block's bottom row. When the block
    // is taller than the viewport that row (the bottom padding) is scrolled out
    // of view, so reserve the last visible row for the scrollbar rather than
    // drawing it across a line of code.
    let scrollbar_needed = max_width > viewport.width && viewport.height > 0;
    let bottom_padding_on_screen = matches!(clip, Clipping::None | Clipping::Upper);
    if scrollbar_needed && !bottom_padding_on_screen && !content.is_empty() {
        content.pop();
    }

    // A focused (selected) code block gets the link-selection highlight on the
    // whole block. Words keep their syntax colors because `Cell::set_style`
    // patches: the fg-only syntax spans never override the block background.
    let mut block_style = Style::default().bg(color_config().code_block_bg_color);
    if component.is_focused() {
        block_style = block_style.patch(selected_style());
    }
    let block = Block::default().style(block_style);

    // The background fills the viewport, not `max_width`. Laying it out at the
    // full content width would stretch it past the viewport and collide with
    // the vertical scrollbar drawn at `area.right()`.
    let area = Rect {
        width: viewport.width,
        ..area
    };

    block.render(area, buf);

    // Content is clipped to the viewport as well (one column of left padding).
    // Mermaid keeps the full buffer width.
    let area = if is_mermaid {
        Rect {
            x: area.x + 1,
            width: buf.area().width,
            ..area
        }
    } else {
        Rect {
            x: area.x + 1,
            width: viewport.width.saturating_sub(1),
            ..area
        }
    };

    let paragraph = Paragraph::new(content);

    paragraph.render(area, buf);

    if scrollbar_needed {
        let bg = block_style.bg.unwrap_or(Color::Reset);
        let scrollbar_area = Rect::new(
            viewport.x,
            viewport.y + viewport.height - 1,
            viewport.width,
            1,
        );
        let content_length = max_width as usize;
        let position = (h_scroll as usize).min(content_length.saturating_sub(1));
        let mut state = ScrollbarState::new(content_length)
            .viewport_content_length(viewport.width as usize)
            .position(position);
        let scrollbar_color = color_config().scrollbar_color;
        let scrollbar = Scrollbar::new(ScrollbarOrientation::HorizontalBottom)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("─"))
            .thumb_symbol("━")
            .track_style(
                Style::default()
                    .fg(scrollbar_color)
                    .add_modifier(Modifier::DIM)
                    .bg(bg),
            )
            .thumb_style(Style::default().fg(scrollbar_color).bg(bg));
        ratatui::widgets::StatefulWidget::render(scrollbar, scrollbar_area, buf, &mut state);
    }
}

/// The words of one code-block row starting at display column `offset` and
/// spanning at most `max_width` display columns. Words entirely before
/// `offset` are dropped; a word straddling either boundary is split. Capping
/// the width is what keeps a long row from being laid out past the viewport.
fn slice_words_from_row(row: &[Word], offset: usize, max_width: usize) -> Vec<Word> {
    if offset == 0 && max_width == usize::MAX {
        return row.to_vec();
    }
    let mut column = 0;
    let mut result = Vec::new();
    let mut visible = 0;
    for word in row {
        let width = word.content().width();
        if column + width <= offset {
            column += width;
            continue;
        }
        if visible >= max_width {
            break;
        }
        let remaining = max_width - visible;
        if column >= offset {
            // Word begins at or after the offset.
            if width <= remaining {
                result.push(word.clone());
                visible += width;
            } else {
                let head = take_display_columns(word.content(), remaining);
                if !head.is_empty() {
                    result.push(Word::new(head, word.kind()));
                }
                break;
            }
        } else {
            // Word straddles the offset: drop the leading columns.
            let tail = drop_display_columns(word.content(), offset - column);
            let tail_width = tail.width();
            if tail_width <= remaining {
                if !tail.is_empty() {
                    result.push(Word::new(tail, word.kind()));
                }
                visible += tail_width;
            } else {
                let head = take_display_columns(&tail, remaining);
                if !head.is_empty() {
                    result.push(Word::new(head, word.kind()));
                }
                break;
            }
        }
        column += width;
    }
    result
}

/// The substring after the first `n` display columns of `text`.
fn drop_display_columns(text: &str, n: usize) -> String {
    let mut width = 0;
    for (i, c) in text.char_indices() {
        width += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if width >= n {
            return text[i + c.len_utf8()..].to_string();
        }
    }
    String::new()
}

/// The substring covering the first `n` display columns of `text`.
fn take_display_columns(text: &str, n: usize) -> String {
    if n == 0 {
        return String::new();
    }
    let mut width = 0;
    for (i, c) in text.char_indices() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if width + cw > n {
            return text[..i].to_string();
        }
        width += cw;
    }
    text.to_string()
}

fn render_table(
    area: Rect,
    buf: &mut Buffer,
    component: &TextComponent,
    clip: Clipping,
    widths: Vec<u16>,
    heights: Vec<u16>,
) {
    let column_count = widths.len();

    if column_count == 0 {
        Paragraph::new(Line::from("Malformed table").fg(Color::Red)).render(area, buf);
        return;
    }

    let top = component
        .scroll_offset()
        .saturating_sub(component.y_offset());

    // The separator row is kept as meta info (one word per column); its `:`
    // markers carry the column alignments.
    let alignments: Vec<TableAlignment> = component
        .meta_info()
        .iter()
        .filter(|w| w.kind() == WordType::MetaInfo(MetaData::ColumnsCount))
        .map(|w| TableAlignment::from_separator(w.content()))
        .collect();

    let mut lines = build_table_lines(component.content(), &widths, &heights, &alignments);

    let lines = match clip {
        Clipping::Both => {
            lines.drain(0..top as usize);
            lines.drain(area.height as usize..);
            lines
        }
        Clipping::Upper => {
            let offset = lines.len().saturating_sub(area.height as usize);
            lines.drain(0..offset);
            lines
        }
        Clipping::Lower => {
            lines.drain(area.height as usize..);
            lines
        }
        Clipping::None => lines,
    };

    Paragraph::new(lines).render(area, buf);
}

fn render_horizontal_separator(area: Rect, buf: &mut Buffer) {
    let paragraph = Paragraph::new(Line::from(vec![Span::raw(
        "\u{2014}".repeat(GENERAL_CONFIG.width.into()),
    )]));

    paragraph.render(area, buf);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critic_markup_in_a_heading_keeps_annotation_styling() {
        let passive = Word::new("Result".to_string(), WordType::CriticHighlight);
        assert_eq!(
            style_heading(&passive, 2).style,
            style_word_content(&passive, passive.content()).style
        );

        let mut selected = passive;
        selected.set_kind(WordType::Selected);
        assert_eq!(
            style_heading(&selected, 2).style,
            style_word_content(&selected, selected.content()).style
        );
    }

    #[test]
    fn marks_without_colors_fall_back_to_reversed_video() {
        assert_eq!(
            marked_style(Color::Reset, Color::Reset),
            Style::default().add_modifier(Modifier::REVERSED)
        );
        assert_eq!(
            marked_style(Color::Black, Color::Reset),
            Style::default().fg(Color::Black).bg(Color::Reset)
        );
    }

    #[test]
    fn bar_style_replaces_only_the_rendered_hash_prefix() {
        let content = vec![Span::raw("## "), Span::raw("Example")];
        let line = heading_line(content.clone(), 2, HeadingStyle::Bars);
        assert_eq!(line.spans[0].content, "▎ ");
        assert_eq!(line.spans[1].content, "Example");

        let legacy = heading_line(content, 2, HeadingStyle::Hashes);
        assert_eq!(legacy.spans[0].content, "## ");
    }

    #[test]
    fn a_focused_code_block_renders_with_the_selection_background() {
        let colors = color_config();
        let area = Rect::new(0, 0, 20, 2);

        let block = |focused: bool| {
            let mut component = TextComponent::new_formatted(
                TextNode::CodeBlock,
                vec![vec![Word::new(
                    "fn main() {}".to_string(),
                    WordType::CodeBlock(Color::Reset),
                )]],
            );
            if focused {
                component.visually_select_code_block();
            }
            component
        };

        // Unfocused: the whole block uses the regular code background, on the
        // text row and on the padding row below it.
        let mut unfocused = Buffer::empty(area);
        render_code_block(area, &mut unfocused, &block(false), Clipping::None);
        assert_eq!(unfocused[(0, 0)].bg, colors.code_block_bg_color);
        assert_eq!(unfocused[(5, 1)].bg, colors.code_block_bg_color);

        // Focused: the whole block uses the link-selection background.
        let mut focused = Buffer::empty(area);
        render_code_block(area, &mut focused, &block(true), Clipping::None);
        assert_eq!(focused[(0, 0)].bg, colors.link_selected_bg_color);
        assert_eq!(focused[(5, 1)].bg, colors.link_selected_bg_color);
        // The word keeps its own foreground on the highlighted background.
        assert_eq!(focused[(1, 0)].fg, Color::Reset);
    }

    #[test]
    fn slicing_drops_words_before_the_offset_and_splits_a_straddling_word() {
        let row = vec![
            Word::new("aaaa".to_string(), WordType::CodeBlock(Color::Reset)),
            Word::new("bbbb".to_string(), WordType::CodeBlock(Color::Reset)),
        ];

        // No offset keeps the whole row.
        assert_eq!(slice_words_from_row(&row, 0, usize::MAX), row);

        // An offset inside the first word splits it: the head is dropped.
        let sliced = slice_words_from_row(&row, 2, usize::MAX);
        assert_eq!(sliced.len(), 2);
        assert_eq!(sliced[0].content(), "aa");
        assert_eq!(sliced[1].content(), "bbbb");

        // An offset exactly on a word boundary drops whole words.
        let sliced = slice_words_from_row(&row, 4, usize::MAX);
        assert_eq!(sliced.len(), 1);
        assert_eq!(sliced[0].content(), "bbbb");

        // An offset past the end yields nothing.
        assert!(slice_words_from_row(&row, 100, usize::MAX).is_empty());
    }

    #[test]
    fn slicing_caps_a_row_to_the_requested_width() {
        let row = vec![
            Word::new("aaaa".to_string(), WordType::CodeBlock(Color::Reset)),
            Word::new("bbbb".to_string(), WordType::CodeBlock(Color::Reset)),
        ];

        // A cap inside the second word keeps its head and drops the tail.
        let sliced = slice_words_from_row(&row, 0, 5);
        let content: String = sliced.iter().map(|w| w.content()).collect();
        assert_eq!(content, "aaaab");

        // A cap that lands mid-word splits it.
        let sliced = slice_words_from_row(&row, 2, 3);
        let content: String = sliced.iter().map(|w| w.content()).collect();
        assert_eq!(content, "aab");

        // A zero cap yields nothing.
        assert!(slice_words_from_row(&row, 0, 0).is_empty());
    }

    #[test]
    fn taking_columns_counts_wide_characters_as_two() {
        assert_eq!(take_display_columns("abcdef", 2), "ab");
        assert_eq!(take_display_columns("abcdef", 6), "abcdef");
        assert_eq!(take_display_columns("abcdef", 99), "abcdef");
        assert_eq!(take_display_columns("abcdef", 0), "");
        // A wide glyph is two columns, so a cap of three keeps it plus one more.
        assert_eq!(take_display_columns("あbcd", 3), "あb");
    }

    #[test]
    fn dropping_columns_counts_wide_characters_as_two() {
        assert_eq!(drop_display_columns("abcdef", 2), "cdef");
        assert_eq!(drop_display_columns("abcdef", 6), "");
        assert_eq!(drop_display_columns("abcdef", 99), "");
        // A wide glyph occupies two columns, so dropping two removes it whole.
        assert_eq!(drop_display_columns("あbc", 2), "bc");
    }

    #[test]
    fn a_scrolled_code_block_renders_from_the_scroll_offset() {
        let area = Rect::new(0, 0, 10, 2);
        let mut component = TextComponent::new_formatted(
            TextNode::CodeBlock,
            vec![vec![Word::new(
                "abcdefgh".to_string(),
                WordType::CodeBlock(Color::Reset),
            )]],
        );
        component.set_h_scroll(4);

        let mut buf = Buffer::empty(area);
        render_code_block(area, &mut buf, &component, Clipping::None);

        // The block keeps its one-column left padding, and the row is sliced
        // from column 4, so "efgh" lands right after the padding.
        assert_eq!(buf[(0, 0)].symbol(), " ", "left padding");
        assert_eq!(buf[(1, 0)].symbol(), "e");
        assert_eq!(buf[(2, 0)].symbol(), "f");
        assert_eq!(buf[(3, 0)].symbol(), "g");
        assert_eq!(buf[(4, 0)].symbol(), "h");
    }

    #[test]
    fn a_block_wider_than_the_viewport_shows_a_horizontal_scrollbar() {
        // LineLength 20 makes the block 22 columns wide, well past the 6-column
        // viewport, so the sideways-scroll hint must appear.
        let area = Rect::new(0, 0, 6, 2);
        let component = TextComponent::new_formatted_with_meta(
            TextNode::CodeBlock,
            vec![vec![Word::new(
                "x".repeat(20),
                WordType::CodeBlock(Color::Reset),
            )]],
            vec![Word::new(
                String::new(),
                WordType::MetaInfo(MetaData::LineLength(20)),
            )],
        );

        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        render_code_block(area, &mut buf, &component, Clipping::None);

        let bottom_row_has_scrollbar =
            (0..area.width).any(|x| matches!(buf[(x, area.height - 1)].symbol(), "━" | "─"));
        assert!(
            bottom_row_has_scrollbar,
            "wide block should show a scrollbar"
        );

        // A block whose LineLength fits the viewport (4 + 2 <= 6) has no
        // scrollbar. Without the meta the renderer would fall back to
        // `area.width + 2`, so the meta is what makes it "fit".
        let narrow = TextComponent::new_formatted_with_meta(
            TextNode::CodeBlock,
            vec![vec![Word::new(
                "ab".to_string(),
                WordType::CodeBlock(Color::Reset),
            )]],
            vec![Word::new(
                String::new(),
                WordType::MetaInfo(MetaData::LineLength(4)),
            )],
        );
        let mut narrow_buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        render_code_block(area, &mut narrow_buf, &narrow, Clipping::None);
        let narrow_has_scrollbar =
            (0..area.width).any(|x| matches!(narrow_buf[(x, area.height - 1)].symbol(), "━" | "─"));
        assert!(
            !narrow_has_scrollbar,
            "a fitting block should not show a scrollbar"
        );
    }

    fn code_block_from(md: &str, parse_width: u16) -> TextComponent {
        use crate::parser::parse_markdown;
        let mut markdown = parse_markdown(None, md, parse_width);
        markdown.set_scroll(0);
        markdown
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::CodeBlock)
            .expect("code block")
            .clone()
    }

    fn has_scrollbar(buf: &Buffer, area: Rect, row: u16) -> bool {
        (0..area.width).any(|x| matches!(buf[(x, row)].symbol(), "━" | "─"))
    }

    #[test]
    fn horizontal_scrollbar_sits_on_the_bottom_padding_of_a_short_block() {
        let wide = "x".repeat(40);
        let comp = code_block_from(&format!("```rust\n{wide}\n```\n"), 20);
        let area = Rect::new(0, 0, 20, comp.height() as u16);

        let mut buf = Buffer::empty(area);
        render_code_block(area, &mut buf, &comp, Clipping::None);

        // The scrollbar lands on the block's bottom-padding row, leaving the
        // code row above it untouched.
        assert!(has_scrollbar(&buf, area, area.height - 1));
        assert!(!has_scrollbar(&buf, area, area.height - 2));
    }

    #[test]
    fn horizontal_scrollbar_reserves_a_row_instead_of_overwriting_code_on_tall_blocks() {
        // A block far taller than the viewport: its bottom-padding row is
        // scrolled out of view, so the scrollbar must reserve the last visible
        // row rather than be drawn across a line of code.
        let many_lines: String = (1..=10)
            .map(|i| format!("let value_{i} = compute_a_long_expression({i});\n"))
            .collect();
        let comp = code_block_from(&format!("```rust\n{many_lines}```\n"), 20);
        let area = Rect::new(0, 0, 20, 5);

        let mut buf = Buffer::empty(area);
        render_code_block(area, &mut buf, &comp, Clipping::Lower);

        // The bottom row carries the scrollbar...
        assert!(has_scrollbar(&buf, area, area.height - 1));
        // ...and the row above it is code, not scrollbar.
        assert!(!has_scrollbar(&buf, area, area.height - 2));
    }

    #[test]
    fn a_wide_code_block_is_clipped_to_the_viewport() {
        // LineLength 50 makes the block 52 columns wide, far past the
        // 10-column viewport. Neither the background nor the text may extend
        // past the viewport, or they run into the vertical scrollbar drawn at
        // `area.right()`.
        let area = Rect::new(0, 0, 10, 2);
        let component = TextComponent::new_formatted_with_meta(
            TextNode::CodeBlock,
            vec![vec![Word::new(
                "x".repeat(50),
                WordType::CodeBlock(Color::Reset),
            )]],
            vec![Word::new(
                String::new(),
                WordType::MetaInfo(MetaData::LineLength(50)),
            )],
        );
        // Buffer wider than the viewport so an overrun would be visible.
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
        render_code_block(area, &mut buf, &component, Clipping::None);

        let bg = color_config().code_block_bg_color;
        // The background fills the viewport...
        assert_eq!(buf[(0, 0)].bg, bg, "first viewport column");
        assert_eq!(buf[(9, 0)].bg, bg, "last viewport column");
        // ...and stops at the edge instead of running into the side scrollbar.
        assert_eq!(buf[(10, 0)].bg, Color::Reset, "past the viewport");

        // The text is clipped to the viewport too: nine columns after the
        // one-column left padding, and nothing beyond.
        assert_eq!(buf[(9, 0)].symbol(), "x", "last visible text column");
        assert_ne!(buf[(10, 0)].symbol(), "x", "text past the viewport");
    }

    fn row_text(row: &[Vec<Word>], widths: &[u16], alignments: &[TableAlignment]) -> String {
        let lines = build_table_row_lines(row, widths, alignments, 1, None);
        assert_eq!(lines.len(), 1);
        lines[0]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn table_cells_are_padded_by_column_alignment() {
        let widths = [8, 8, 8];
        let alignments = [
            TableAlignment::Left,
            TableAlignment::Center,
            TableAlignment::Right,
        ];
        let row = vec![
            vec![Word::new("a".to_string(), WordType::Normal)],
            vec![Word::new("b".to_string(), WordType::Normal)],
            vec![Word::new("c".to_string(), WordType::Normal)],
        ];

        // Each cell is 8 wide plus one padding column on each side; the extra
        // padding lands on the right, split around the content, or on the left.
        assert_eq!(
            row_text(&row, &widths, &alignments),
            "│ a        │    b     │        c │"
        );
    }

    #[test]
    fn a_missing_alignment_defaults_to_left() {
        let widths = [4];
        let row = vec![vec![Word::new("a".to_string(), WordType::Normal)]];

        assert_eq!(row_text(&row, &widths, &[]), "│ a    │");
        assert_eq!(row_text(&row, &widths, &[TableAlignment::Left]), "│ a    │");
    }

    #[test]
    fn an_empty_cell_stays_blank_for_every_alignment() {
        let widths = [4];
        let row: Vec<Vec<Word>> = vec![Vec::new()];

        for alignment in [
            TableAlignment::Left,
            TableAlignment::Center,
            TableAlignment::Right,
        ] {
            assert_eq!(
                row_text(&row, &widths, &[alignment]),
                "│      │",
                "{alignment:?} should pad an empty cell"
            );
        }
    }
}
