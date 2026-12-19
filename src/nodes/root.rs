use std::collections::HashSet;

use crate::search::{compare_heading, find_and_mark};

use super::{
    image::ImageComponent,
    textcomponent::{TextComponent, TextNode},
    word::{MetaData, Word, WordType},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentHeading {
    pub level: u8,
    pub title: String,
    pub offset: u16,
}

#[must_use]
pub fn heading_at_offset(headings: &[DocumentHeading], offset: u16) -> Option<usize> {
    headings
        .iter()
        .rposition(|heading| heading.offset <= offset)
}

/// Rows of slack required around the viewport midpoint for a code block to
/// count as "centered" rather than merely grazing the middle of the screen.
const H_SCROLL_CENTER_BUFFER: u16 = 2;

/// Whether a code block is prominent enough in the viewport `[scroll,
/// scroll + viewport_height)` that `h`/`l` should scroll it sideways: it either
/// takes up the majority of the screen, or it is centered in the viewport with a
/// buffer of rows above and below it.
fn code_block_is_prominent(block: &TextComponent, scroll: u16, viewport_height: u16) -> bool {
    let top = block.y_offset();
    let bottom = top.saturating_add(block.height());
    let overlap = bottom
        .min(scroll.saturating_add(viewport_height))
        .saturating_sub(top.max(scroll));

    let majority = overlap.saturating_mul(2) >= viewport_height;
    let midpoint = scroll.saturating_add(viewport_height / 2);
    let centered = midpoint >= top.saturating_add(H_SCROLL_CENTER_BUFFER)
        && midpoint.saturating_add(H_SCROLL_CENTER_BUFFER) <= bottom;

    majority || centered
}

pub struct ComponentRoot {
    file_name: Option<String>,
    components: Vec<Component>,
    is_focused: bool,
}

impl ComponentRoot {
    #[must_use]
    pub fn new(file_name: Option<String>, components: Vec<Component>) -> Self {
        Self {
            file_name,
            components,
            is_focused: false,
        }
    }

    #[must_use]
    pub fn children(&self) -> Vec<&Component> {
        self.components.iter().collect()
    }

    pub fn children_mut(&mut self) -> Vec<&mut Component> {
        self.components.iter_mut().collect()
    }

    #[must_use]
    pub fn components(&self) -> Vec<&TextComponent> {
        self.components
            .iter()
            .filter_map(|c| match c {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .collect()
    }

    pub fn components_mut(&mut self) -> Vec<&mut TextComponent> {
        self.components
            .iter_mut()
            .filter_map(|c| match c {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .collect()
    }

    #[must_use]
    pub fn file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    #[must_use]
    pub fn words(&self) -> Vec<&Word> {
        self.components
            .iter()
            .filter_map(|c| match c {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .flat_map(|c| c.content().iter().flatten())
            .collect()
    }

    pub fn find_and_mark(&mut self, search: &str) {
        let mut words = self
            .components
            .iter_mut()
            .filter_map(|c| match c {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .flat_map(|c| c.words_mut())
            .collect::<Vec<_>>();
        find_and_mark(search, &mut words);
    }

    #[must_use]
    pub fn search_results_heights(&self) -> Vec<usize> {
        self.components
            .iter()
            .filter_map(|c| match c {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .flat_map(|c| {
                let mut heights = c.selected_heights();
                heights.iter_mut().for_each(|h| *h += c.y_offset() as usize);
                heights
            })
            .collect()
    }

    pub fn clear(&mut self) {
        self.file_name = None;
        self.components.clear();
    }

    pub fn select(&mut self, index: usize) -> Result<u16, String> {
        self.deselect();
        self.is_focused = true;
        let mut count = 0;
        for comp in self.components.iter_mut().filter_map(|f| match f {
            Component::TextComponent(comp) => Some(comp),
            Component::Image(_) => None,
        }) {
            let link_inside_comp = index - count < comp.num_links();
            if link_inside_comp {
                comp.visually_select(index - count)?;
                return Ok(comp.y_offset());
            }
            count += comp.num_links();
        }
        Err(format!("Index out of bounds: {index} >= {count}"))
    }

    pub fn deselect(&mut self) {
        self.is_focused = false;
        for comp in self.components.iter_mut().filter_map(|f| match f {
            Component::TextComponent(comp) => Some(comp),
            Component::Image(_) => None,
        }) {
            comp.deselect();
        }
    }

    #[must_use]
    pub fn find_footnote(&self, search: &str) -> String {
        let footnote = self
            .components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(text_component) => {
                    if text_component.kind() == TextNode::Footnote {
                        Some(text_component)
                    } else {
                        None
                    }
                }
                Component::Image(_) => None,
            })
            .filter(|f| {
                if let Some(foot_ref) = f.meta_info().iter().next() {
                    foot_ref.content() == search
                } else {
                    false
                }
            })
            .flat_map(|f| f.content().iter().flatten())
            .filter(|f| f.kind() == WordType::Footnote)
            .map(Word::content)
            .collect::<String>();

        if footnote.is_empty() {
            String::from("Footnote not found")
        } else {
            footnote
        }
    }

    #[must_use]
    pub fn link_index_and_height(&self) -> Vec<(usize, u16)> {
        let mut indexes = Vec::new();
        let mut count = 0;
        self.components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .filter(|comp| !comp.is_hidden())
            .for_each(|comp| {
                let height = comp.y_offset();
                comp.content().iter().enumerate().for_each(|(index, row)| {
                    row.iter().for_each(|c| {
                        // Search highlights and selected annotations also use
                        // `WordType::Selected`; count one as a link only when it
                        // was a link before selection, or these indices drift
                        // from `num_links` and link selection breaks.
                        let is_link = match c.kind() {
                            WordType::Link | WordType::FootnoteInline => true,
                            WordType::Selected => matches!(
                                c.previous_type(),
                                WordType::Link | WordType::FootnoteInline
                            ),
                            _ => false,
                        };
                        if is_link {
                            indexes.push((count, height + index as u16));
                            count += 1;
                        }
                    });
                });
            });

        indexes
    }

    #[must_use]
    pub fn annotation_index_and_height(&self) -> Vec<(usize, u16)> {
        self.components
            .iter()
            .filter_map(|component| match component {
                Component::TextComponent(text) => Some(text),
                Component::Image(_) => None,
            })
            .flat_map(TextComponent::annotation_heights)
            .enumerate()
            .collect()
    }

    #[must_use]
    pub fn num_annotations(&self) -> usize {
        self.components()
            .iter()
            .map(|component| component.num_annotations())
            .sum()
    }

    pub fn select_annotation(&mut self, index: usize) -> Result<u16, String> {
        self.deselect();
        let mut count = 0;
        for component in self
            .components
            .iter_mut()
            .filter_map(|component| match component {
                Component::TextComponent(text) => Some(text),
                Component::Image(_) => None,
            })
        {
            let component_count = component.num_annotations();
            if index < count + component_count {
                component.visually_select_annotation(index - count)?;
                return Ok(component.y_offset());
            }
            count += component_count;
        }
        Err(format!(
            "Annotation index out of bounds: {index} >= {count}"
        ))
    }

    pub fn selected_annotation(&self) -> Result<(String, &str), String> {
        self.components()
            .into_iter()
            .find(|component| component.is_focused())
            .ok_or("no annotation selected")?
            .selected_annotation()
    }

    /// Sets the y offset of the components
    pub fn set_scroll(&mut self, scroll: u16) {
        let mut y_offset = 0;
        for component in &mut self.components {
            component.set_y_offset(y_offset);
            component.set_scroll_offset(scroll);
            y_offset = y_offset.saturating_add(component.height());
        }
    }

    /// Records the source lines of every rendered row; `source` is the parsed markdown.
    pub fn map_rows_to_source(&mut self, source: &str) {
        let line_count = source.lines().count();
        for text in self.components_mut() {
            text.map_rows_to_source(line_count);
        }
    }

    /// Return the source line shown at the viewport midpoint.
    #[must_use]
    pub fn source_line_at_scroll(&self, scroll: u16, viewport_height: u16) -> usize {
        let midpoint = scroll.saturating_add(viewport_height / 2);
        let mut last_source_line = 1;
        for (y_offset, text) in self.sourced_blocks() {
            if y_offset.saturating_add(text.height()) > midpoint {
                return text.source_line_at_row(midpoint.saturating_sub(y_offset));
            }
            last_source_line = text.source_lines().end - 1;
        }
        last_source_line
    }

    /// The code block with the largest vertical overlap with the viewport
    /// `[scroll, scroll + viewport_height)`, if any. Used by the Copy action so
    /// a block taller than the screen is still located from its visible part.
    #[must_use]
    pub fn code_block_under(&self, scroll: u16, viewport_height: u16) -> Option<&TextComponent> {
        let view_start = scroll;
        let view_end = scroll.saturating_add(viewport_height);
        let mut best: Option<&TextComponent> = None;
        let mut best_overlap = 0u16;
        let mut offset = 0u16;
        for component in &self.components {
            let height = component.height();
            if let Component::TextComponent(text) = component
                && height > 0
                && text.kind() == TextNode::CodeBlock
            {
                let overlap = offset
                    .saturating_add(height)
                    .min(view_end)
                    .saturating_sub(offset.max(view_start));
                if overlap > best_overlap {
                    best_overlap = overlap;
                    best = Some(text);
                }
            }
            offset = offset.saturating_add(height);
        }
        best
    }

    /// The code block `h`/`l` should scroll sideways in the global view: the
    /// one with the largest viewport overlap when it is prominent enough (see
    /// [`code_block_is_prominent`]), else `None`.
    #[must_use]
    pub fn horizontal_scroll_target(
        &self,
        scroll: u16,
        viewport_height: u16,
    ) -> Option<&TextComponent> {
        let block = self.code_block_under(scroll, viewport_height)?;
        if code_block_is_prominent(block, scroll, viewport_height) {
            Some(block)
        } else {
            None
        }
    }

    /// The text component rendered at document row `row`, together with the
    /// 0-based index of that row inside the component's content. Returns `None`
    /// for a row occupied by an image or beyond the document.
    #[must_use]
    pub fn component_at_row(&self, row: u16) -> Option<(&TextComponent, usize)> {
        let mut offset = 0u16;
        for component in &self.components {
            let height = component.height();
            if height == 0 {
                continue;
            }
            if row >= offset && row < offset.saturating_add(height) {
                return match component {
                    Component::TextComponent(text) => Some((text, (row - offset) as usize)),
                    Component::Image(_) => None,
                };
            }
            offset = offset.saturating_add(height);
        }
        None
    }

    /// Return a scroll offset that places the source line at the viewport midpoint.
    #[must_use]
    pub fn scroll_for_source_line(&self, source_line: usize, viewport_height: u16) -> u16 {
        let mut row: u16 = 0;
        for (y_offset, text) in self.sourced_blocks() {
            let lines = text.source_lines();
            if lines.start > source_line {
                break;
            }
            let row_in_block = if lines.contains(&source_line) {
                text.row_for_source_line(source_line)
            } else {
                text.height() - 1
            };
            row = y_offset.saturating_add(row_in_block);
        }

        row.saturating_sub(viewport_height / 2)
            .min(self.height().saturating_sub(viewport_height / 2))
    }

    /// Shown blocks parsed from the file, in document order, with the row each starts on as laid
    /// out now (not as last drawn, which a details toggle makes stale).
    fn sourced_blocks(&self) -> impl Iterator<Item = (u16, &TextComponent)> {
        self.components
            .iter()
            .scan(0_u16, |y_offset, component| {
                let top = *y_offset;
                *y_offset = y_offset.saturating_add(component.height());
                Some((top, component))
            })
            .filter_map(|(top, component)| match component {
                Component::TextComponent(text)
                    if text.height() > 0 && !text.source_lines().is_empty() =>
                {
                    Some((top, text))
                }
                _ => None,
            })
    }

    /// Return where document row `row` is, in terms that survive re-wrapping.
    #[must_use]
    pub fn position_of_row(&self, row: u16) -> Option<RowPosition> {
        let mut y_offset: u16 = 0;
        for (block, component) in self.components.iter().enumerate() {
            let height = component.height();
            if row < y_offset.saturating_add(height) {
                let row = row - y_offset;
                let chars = Self::row_starts(component).map(|starts| starts[usize::from(row)]);
                return Some(RowPosition {
                    block,
                    row,
                    height,
                    chars,
                });
            }
            y_offset = y_offset.saturating_add(height);
        }
        None
    }

    /// Return the document row at `position`, which may come from before a
    /// re-wrap. In text, that is the row holding the same characters; in
    /// tables and images, the row as far into the block.
    #[must_use]
    pub fn row_of_position(&self, position: RowPosition) -> Option<u16> {
        let component = self.components.get(position.block)?;
        let y_offset = self.components[..position.block]
            .iter()
            .fold(0u16, |y_offset, component| {
                y_offset.saturating_add(component.height())
            });
        let row = match (position.chars, Self::row_starts(component)) {
            // A row that still starts at the same character stays, blank lines in code included
            (Some(chars), Some(starts))
                if starts.get(usize::from(position.row)) == Some(&chars) =>
            {
                usize::from(position.row)
            }
            (Some(chars), Some(starts)) => starts
                .iter()
                .rposition(|&start| start <= chars)
                .unwrap_or(0),
            _ => {
                usize::from(position.row) * usize::from(component.height())
                    / usize::from(position.height.max(1))
            }
        };
        Some(y_offset.saturating_add(u16::try_from(row).unwrap_or(u16::MAX)))
    }

    /// Return the visible characters before each row of a text block, or
    /// `None` if its rows are not lines of text, as in tables.
    fn row_starts(component: &Component) -> Option<Vec<usize>> {
        let Component::TextComponent(text) = component else {
            return None;
        };
        // A table's content is its cells
        if matches!(text.kind(), TextNode::Table(..))
            || text.content().len() != usize::from(text.height())
        {
            return None;
        }
        let mut chars = 0;
        Some(
            text.content()
                .iter()
                .map(|line| {
                    let start = chars;
                    chars += line
                        .iter()
                        .flat_map(|word| word.content().chars())
                        .filter(|c| !c.is_whitespace())
                        .count();
                    start
                })
                .collect(),
        )
    }

    pub fn heading_offset(&self, heading: &str) -> Result<u16, String> {
        let mut y_offset = 0;
        for component in &self.components {
            match component {
                Component::TextComponent(comp) => {
                    if comp.kind() == TextNode::Heading
                        && compare_heading(&heading[1..], comp.content())
                    {
                        return Ok(y_offset);
                    }
                    y_offset = y_offset.saturating_add(comp.height());
                }
                Component::Image(e) => y_offset = y_offset.saturating_add(e.height()),
            }
        }
        Err(format!("Heading not found: {heading}"))
    }

    /// Visible headings in document order, with their rendered row offsets.
    #[must_use]
    pub fn headings(&self) -> Vec<DocumentHeading> {
        let mut headings = Vec::new();
        let mut offset = 0u16;
        for component in &self.components {
            match component {
                Component::TextComponent(text) => {
                    if !text.is_hidden() && text.kind() == TextNode::Heading {
                        let level = text
                            .meta_info()
                            .iter()
                            .find_map(|word| match word.kind() {
                                WordType::MetaInfo(MetaData::HeadingLevel(level)) => Some(level),
                                _ => None,
                            })
                            .unwrap_or(1);
                        let title = text.content_as_lines().join(" ");
                        let prefix = format!("{} ", "#".repeat(usize::from(level)));
                        let title = title.strip_prefix(&prefix).unwrap_or(&title).trim();
                        headings.push(DocumentHeading {
                            level,
                            title: title.to_owned(),
                            offset,
                        });
                    }
                    offset = offset.saturating_add(text.height());
                }
                Component::Image(image) => offset = offset.saturating_add(image.height()),
            }
        }
        headings
    }

    /// Return the content of the components, where each element a line
    #[must_use]
    pub fn content(&self) -> Vec<String> {
        self.components()
            .iter()
            .flat_map(|c| c.content_as_lines())
            .collect()
    }

    #[must_use]
    pub fn selected(&self) -> &str {
        let block = self
            .components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .find(|c| c.is_focused())
            .unwrap();
        block.highlight_link().unwrap()
    }

    #[must_use]
    pub fn selected_underlying_type(&self) -> WordType {
        let selected = self
            .components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .find(|c| c.is_focused())
            .unwrap()
            .content()
            .iter()
            .flatten()
            .filter(|c| c.kind() == WordType::Selected)
            .collect::<Vec<_>>();

        selected.first().unwrap().previous_type()
    }

    /// Transforms the content of the components to fit the given width
    pub fn transform(&mut self, width: u16) {
        for component in self.components_mut() {
            component.transform(width);
        }
    }

    /// Because of the parsing, every table has a missing newline at the end
    #[must_use]
    pub fn add_missing_components(self) -> Self {
        let mut components = Vec::new();
        let mut iter = self.components.into_iter().peekable();
        while let Some(component) = iter.next() {
            let kind = component.kind();
            let curr_ids: Vec<u32> = match &component {
                Component::TextComponent(tc) => tc.owning_details_ids().to_vec(),
                Component::Image(_) => Vec::new(),
            };
            components.push(component);
            if let Some(next) = iter.peek()
                && kind != TextNode::LineBreak
                && next.kind() != TextNode::LineBreak
            {
                let next_ids: Vec<u32> = match next {
                    Component::TextComponent(tc) => tc.owning_details_ids().to_vec(),
                    Component::Image(_) => Vec::new(),
                };
                // An inserted LineBreak inherits the longest common
                // outermost prefix of its two neighbors' owning-details
                // chains, so it is hidden iff both neighbors are inside
                // the same folded `<details>` body.
                let shared_ids: Vec<u32> = curr_ids
                    .iter()
                    .zip(next_ids.iter())
                    .take_while(|(a, b)| a == b)
                    .map(|(a, _)| *a)
                    .collect();
                let mut lb = TextComponent::new(TextNode::LineBreak, Vec::new());
                lb.set_owning_details_ids(shared_ids);
                components.push(Component::TextComponent(lb));
            }
        }
        Self {
            file_name: self.file_name,
            components,
            is_focused: self.is_focused,
        }
    }

    #[must_use]
    pub fn height(&self) -> u16 {
        self.components.iter().map(ComponentProps::height).sum()
    }

    #[must_use]
    pub fn num_links(&self) -> usize {
        self.components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .map(TextComponent::num_links)
            .sum()
    }

    /// Walk all components and set their `hidden` flag based on whether
    /// any of their `owning_details_ids` references a currently-folded
    /// `<details>` block. Must be called after parse and after every
    /// fold-toggle so that `height()`, `num_links()`, etc. return the
    /// post-fold values used by `set_scroll` and the renderer.
    pub fn recompute_visibility(&mut self) {
        let folded: HashSet<u32> = self
            .components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .filter_map(|tc| match tc.kind() {
                TextNode::DetailsSummary {
                    id, folded: true, ..
                } => Some(id),
                _ => None,
            })
            .collect();

        for c in self.components.iter_mut() {
            if let Component::TextComponent(tc) = c {
                let hidden = tc.owning_details_ids().iter().any(|id| folded.contains(id));
                tc.set_hidden(hidden);
            }
        }
    }

    /// Count of `<details>` summary headers that are currently *visible*
    /// (i.e. not hidden by an outer folded block). Used by the event
    /// handler to bound the cyclable selection index.
    #[must_use]
    pub fn num_details(&self) -> usize {
        self.components
            .iter()
            .filter_map(|f| match f {
                Component::TextComponent(comp) => Some(comp),
                Component::Image(_) => None,
            })
            .filter(|comp| {
                !comp.is_hidden() && matches!(comp.kind(), TextNode::DetailsSummary { .. })
            })
            .count()
    }

    /// Returns `(index, y_offset)` for each visible details summary, in
    /// document order. Parallels `link_index_and_height` — callers use it
    /// to pick the summary nearest the current scroll position.
    #[must_use]
    pub fn details_index_and_height(&self) -> Vec<(usize, u16)> {
        let mut out = Vec::new();
        let mut idx = 0usize;
        for c in &self.components {
            if let Component::TextComponent(comp) = c
                && !comp.is_hidden()
                && matches!(comp.kind(), TextNode::DetailsSummary { .. })
            {
                out.push((idx, comp.y_offset()));
                idx += 1;
            }
        }
        out
    }

    /// Visually mark the `index`-th visible details summary as focused,
    /// returning its `y_offset` so the caller can scroll it into view.
    /// Clears any prior details focus first.
    pub fn select_details(&mut self, index: usize) -> Result<u16, String> {
        self.deselect_details();
        let mut count = 0;
        for c in self.components.iter_mut() {
            if let Component::TextComponent(comp) = c
                && !comp.is_hidden()
                && matches!(comp.kind(), TextNode::DetailsSummary { .. })
            {
                if count == index {
                    comp.visually_select_summary();
                    return Ok(comp.y_offset());
                }
                count += 1;
            }
        }
        Err(format!("Details index out of bounds: {index} >= {count}"))
    }

    /// Clear focus from whichever details summary currently has it.
    pub fn deselect_details(&mut self) {
        for c in self.components.iter_mut() {
            if let Component::TextComponent(comp) = c
                && matches!(comp.kind(), TextNode::DetailsSummary { .. })
            {
                comp.deselect_summary();
            }
        }
    }

    /// Flip the `folded` flag on the currently-focused details summary
    /// and recompute visibility. Returns `Err` if no details summary is
    /// focused.
    pub fn toggle_selected_details(&mut self) -> Result<(), String> {
        let mut toggled = false;
        for c in self.components.iter_mut() {
            if let Component::TextComponent(comp) = c
                && comp.is_focused()
                && let TextNode::DetailsSummary { folded, .. } = comp.kind()
            {
                comp.set_details_folded(!folded);
                toggled = true;
                break;
            }
        }
        if !toggled {
            return Err("No details summary is focused".to_string());
        }
        self.recompute_visibility();
        Ok(())
    }

    /// Returns `(index, y_offset)` for each code item in document order: every
    /// visible code block, plus — when `include_inline` — every inline `code`
    /// span, positioned at the row it starts on. Callers use it to pick the
    /// item nearest the current scroll position.
    #[must_use]
    pub fn code_item_index_and_height(&self, include_inline: bool) -> Vec<(usize, u16)> {
        let mut out = Vec::new();
        let mut idx = 0usize;
        for c in &self.components {
            let Component::TextComponent(comp) = c else {
                continue;
            };
            if comp.is_hidden() {
                continue;
            }
            if matches!(comp.kind(), TextNode::CodeBlock) {
                out.push((idx, comp.y_offset()));
                idx += 1;
            } else if include_inline {
                for row in comp.inline_code_span_rows() {
                    out.push((idx, comp.y_offset() + row as u16));
                    idx += 1;
                }
            }
        }
        out
    }

    /// Count of cyclable code items; see [`ComponentRoot::code_item_index_and_height`].
    #[must_use]
    pub fn num_code_items(&self, include_inline: bool) -> usize {
        self.code_item_index_and_height(include_inline).len()
    }

    /// Visually mark the `index`-th code item — a code block, or an inline
    /// `code` span when `include_inline` — as selected, returning the `y_offset`
    /// to scroll to. Clears any prior selection first.
    pub fn select_code_item(&mut self, index: usize, include_inline: bool) -> Result<u16, String> {
        self.deselect();
        let mut count = 0;
        for c in self.components.iter_mut() {
            let Component::TextComponent(comp) = c else {
                continue;
            };
            if comp.is_hidden() {
                continue;
            }
            if matches!(comp.kind(), TextNode::CodeBlock) {
                if count == index {
                    comp.visually_select_code_block();
                    return Ok(comp.y_offset());
                }
                count += 1;
                continue;
            }
            if include_inline {
                let spans = comp.num_inline_code_spans();
                if index < count + spans {
                    let row = comp.visually_select_inline_code(index - count)?;
                    return Ok(comp.y_offset() + row);
                }
                count += spans;
            }
        }
        Err(format!("Code item index out of bounds: {index} >= {count}"))
    }

    /// The text of the inline `code` span that is currently selected, if any.
    #[must_use]
    pub fn selected_inline_code(&self) -> Option<String> {
        self.components()
            .into_iter()
            .filter(|c| !c.is_hidden())
            .find_map(TextComponent::selected_inline_code)
    }

    /// The code block that is currently focused, if any.
    pub fn selected_code_block(&self) -> Result<&TextComponent, String> {
        self.components()
            .into_iter()
            .find(|c| c.is_focused() && matches!(c.kind(), TextNode::CodeBlock))
            .ok_or_else(|| "No code block is selected".to_string())
    }
}

/// A document row as a block, the row within it, the block's height and, for
/// text, the visible characters before the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPosition {
    block: usize,
    row: u16,
    height: u16,
    chars: Option<usize>,
}

pub trait ComponentProps {
    fn height(&self) -> u16;
    fn set_y_offset(&mut self, y_offset: u16);
    fn set_scroll_offset(&mut self, scroll: u16);
    fn kind(&self) -> TextNode;
}

pub enum Component {
    TextComponent(TextComponent),
    Image(ImageComponent),
}

impl From<TextComponent> for Component {
    fn from(comp: TextComponent) -> Self {
        Component::TextComponent(comp)
    }
}

impl ComponentProps for Component {
    fn height(&self) -> u16 {
        match self {
            Component::TextComponent(comp) => comp.height(),
            Component::Image(comp) => comp.height(),
        }
    }

    fn set_y_offset(&mut self, y_offset: u16) {
        match self {
            Component::TextComponent(comp) => comp.set_y_offset(y_offset),
            Component::Image(comp) => comp.set_y_offset(y_offset),
        }
    }

    fn set_scroll_offset(&mut self, scroll: u16) {
        match self {
            Component::TextComponent(comp) => comp.set_scroll_offset(scroll),
            Component::Image(comp) => comp.set_scroll_offset(scroll),
        }
    }

    fn kind(&self) -> TextNode {
        match self {
            Component::TextComponent(comp) => comp.kind(),
            Component::Image(comp) => comp.kind(),
        }
    }
}

#[cfg(test)]
mod heading_tests {
    use super::*;
    use crate::parser::parse_markdown;

    #[test]
    fn headings_keep_levels_titles_and_rendered_offsets() {
        let markdown = parse_markdown(
            None,
            "Intro\n\n# First\n\nBody\n\n## Second `code`\n\nMore\n\n### Third\n",
            50,
        );
        let headings = markdown.headings();
        assert_eq!(headings.len(), 3);
        assert_eq!(
            (headings[0].level, headings[0].title.as_str()),
            (1, "First")
        );
        assert_eq!(
            (headings[1].level, headings[1].title.as_str()),
            (2, "Second code")
        );
        assert_eq!(
            (headings[2].level, headings[2].title.as_str()),
            (3, "Third")
        );
        assert!(headings[0].offset < headings[1].offset);
        assert!(headings[1].offset < headings[2].offset);
        assert_eq!(heading_at_offset(&headings, 0), None);
        assert_eq!(heading_at_offset(&headings, headings[1].offset), Some(1));
        assert_eq!(heading_at_offset(&headings, markdown.height()), Some(2));
    }

    #[test]
    fn hidden_headings_are_not_listed() {
        let mut markdown = parse_markdown(None, "# Visible\n\n## Hidden\n", 50);
        for component in markdown.children_mut() {
            if let Component::TextComponent(text) = component
                && text.kind() == TextNode::Heading
                && text.content_as_lines().join(" ").contains("Hidden")
            {
                text.set_hidden(true);
            }
        }
        assert_eq!(markdown.headings().len(), 1);
    }

    #[test]
    fn internal_heading_links_match_case_insensitively() {
        // GitHub anchors are case-insensitive.
        let markdown = parse_markdown(None, "## Some Heading\n\nBody.\n", 50);
        assert!(
            markdown.heading_offset("#Some-Heading").is_ok(),
            "an internal link differing only in case should find the heading"
        );
    }
}

#[cfg(test)]
mod horizontal_scroll_tests {
    use crate::parser::parse_markdown;

    /// A code block taller than the viewport covers all of it, so it takes up
    /// the majority of the screen and is a scroll target.
    #[test]
    fn a_code_block_taller_than_the_viewport_is_a_scroll_target() {
        let code: String = (0..30).map(|i| format!("line{i};\n")).collect();
        let mut markdown = parse_markdown(None, &format!("```rust\n{code}```\n"), 50);
        markdown.set_scroll(0);
        // A 20-row viewport is entirely covered by the 30+-row block.
        assert!(markdown.horizontal_scroll_target(0, 20).is_some());
    }

    /// A small block centered in the viewport — midpoint inside it with a buffer
    /// from its edges — is a scroll target even though it is not a majority.
    #[test]
    fn a_code_block_centered_in_the_viewport_is_a_scroll_target() {
        let text_above: String = (0..30).map(|i| format!("line {i}\n\n")).collect();
        let code: String = (0..6).map(|i| format!("let x{i} = {i};\n")).collect();
        let doc = format!("{text_above}```rust\n{code}```\n");
        let mut markdown = parse_markdown(None, &doc, 50);
        markdown.set_scroll(0);

        let viewport_height = 20u16;
        let block = markdown.code_block_under(0, 1000).expect("a code block");
        // Center the viewport on the block.
        let scroll = block
            .y_offset()
            .saturating_add(block.height() / 2)
            .saturating_sub(viewport_height / 2);

        assert!(
            markdown
                .horizontal_scroll_target(scroll, viewport_height)
                .is_some(),
            "a block centered in the viewport should be a scroll target"
        );
    }

    /// A block sitting only at the top of the viewport, with the midpoint far
    /// below it in the text, is not prominent enough to scroll.
    #[test]
    fn a_code_block_only_at_the_top_edge_is_not_a_scroll_target() {
        let below: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
        let doc = format!("```rust\nfn a() {{}}\n```\n\n{below}");
        let mut markdown = parse_markdown(None, &doc, 50);
        markdown.set_scroll(0);
        // The one-row block covers a small fraction of the 20-row viewport and
        // the midpoint lands in the text below it.
        assert!(markdown.horizontal_scroll_target(0, 20).is_none());
    }

    /// A document with no code block has no scroll target.
    #[test]
    fn a_document_without_code_blocks_has_no_scroll_target() {
        let mut markdown = parse_markdown(None, "just some text\n", 50);
        markdown.set_scroll(0);
        assert!(markdown.horizontal_scroll_target(0, 20).is_none());
    }
}
