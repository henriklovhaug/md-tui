use std::{cmp, fs::read_to_string};

use crossterm::event::KeyCode;
use notify::{PollWatcher, Watcher};

use crate::{
    nodes::{
        root::{ComponentRoot, heading_at_offset},
        textcomponent::{TextComponent, TextNode},
        word::{MetaData, WordType},
    },
    pages::file_explorer::FileTree,
    parser::parse_markdown,
    util::{
        App, Boxes, Jump, LinkType, Mode, Placement,
        general::GENERAL_CONFIG,
        keys::{Action, KEY_CONFIG, key_to_action},
    },
};

pub enum KeyBoardAction {
    Continue,
    Edit,
    ThemeChanged,
    Exit,
}

pub fn handle_keyboard_input(
    key: KeyCode,
    app: &mut App,
    markdown: &mut ComponentRoot,
    file_tree: &mut FileTree,
    height: u16,
    watcher: &mut PollWatcher,
) -> KeyBoardAction {
    if app.theme.open {
        return if app.theme.key(key) {
            KeyBoardAction::ThemeChanged
        } else {
            KeyBoardAction::Continue
        };
    }
    if app.headings_open {
        handle_heading_popup(key, app, markdown, height);
        return KeyBoardAction::Continue;
    }
    if goes_to_counted_line(key, app, markdown, height) {
        return KeyBoardAction::Continue;
    }
    if key == KeyCode::Char('q') && app.boxes == Boxes::None && !app.annotation_selected {
        return KeyBoardAction::Exit;
    }
    if key == KeyCode::Esc && app.boxes == Boxes::None {
        if app.help_box.expanded() {
            app.help_box.close();
            return KeyBoardAction::Continue;
        }
        if GENERAL_CONFIG.escape_quits && nothing_to_escape(app, markdown, file_tree) {
            return KeyBoardAction::Exit;
        }
    }
    match app.mode {
        Mode::FileTree => keyboard_mode_file_tree(key, app, markdown, file_tree, height, watcher),
        Mode::View => keyboard_mode_view(key, app, markdown, height, watcher),
    }
}

fn nothing_to_escape(app: &App, markdown: &ComponentRoot, file_tree: &FileTree) -> bool {
    match app.mode {
        Mode::FileTree => file_tree.files().len() == file_tree.all_files().len(),
        Mode::View => {
            !app.selected
                && !app.details_selected
                && !app.annotation_selected
                && !app.code_selected
                && app.horizontal_scroll_target.is_none()
                && markdown.search_results_heights().is_empty()
        }
    }
}

pub fn keyboard_mode_file_tree(
    key: KeyCode,
    app: &mut App,
    markdown: &mut ComponentRoot,
    file_tree: &mut FileTree,
    height: u16,
    watcher: &mut PollWatcher,
) -> KeyBoardAction {
    let header_height = u16::from(GENERAL_CONFIG.file_tree_directory_header);
    let height = height.saturating_sub(header_height);
    match app.boxes {
        Boxes::Error => match key {
            KeyCode::Enter | KeyCode::Esc => {
                app.boxes = Boxes::None;
            }
            _ => {}
        },
        Boxes::Search => match key {
            KeyCode::Esc => {
                app.search_box.clear();
                file_tree.search(None);
                app.boxes = Boxes::None;
            }
            KeyCode::Enter => {
                let query = app.search_box.consume();
                file_tree.search(Some(&query));
                app.boxes = Boxes::None;
            }

            KeyCode::Char(c) => {
                app.search_box.insert(c);
                file_tree.search(app.search_box.content());
                let file_height = file_tree.height(height);
                app.search_box
                    .set_position(10, file_height as u16 + 2 + header_height);
            }

            KeyCode::Backspace => {
                if app.search_box.content().is_none() {
                    app.boxes = Boxes::None;
                }
                app.search_box.delete();
                file_tree.search(app.search_box.content());
                let file_height = file_tree.height(height);
                app.search_box
                    .set_position(10, file_height as u16 + 2 + header_height);
            }
            _ => {}
        },
        Boxes::None => match key_to_action(key) {
            Action::Theme => {
                app.theme.open = true;
                app.help_box.close();
            }
            Action::Down => {
                file_tree.next(height);
            }

            Action::Up => {
                file_tree.previous(height);
            }

            Action::PageDown => {
                file_tree.next_page(height);
            }

            Action::PageUp => {
                file_tree.previous_page(height);
            }

            Action::ToTop => {
                file_tree.first();
            }

            Action::ToBottom => {
                file_tree.last(height);
            }

            Action::Enter => {
                let file = if let Some(file) = file_tree.selected() {
                    file
                } else {
                    app.message_box.set_message("No file selected".to_string());
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                };
                let text = if let Ok(file) = read_to_string(file.path_str()) {
                    app.reset();
                    file
                } else {
                    app.message_box
                        .set_message(format!("Could not open file {}", file.path_str()));
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                };

                *markdown =
                    parse_markdown(Some(file.path_str()), &text, app.width().saturating_sub(2));
                let _ = watcher.watch(file.path(), notify::RecursiveMode::NonRecursive);
                app.mode = Mode::View;
                app.select_index = 0;
            }
            Action::Search => {
                let file_height = file_tree.height(height);
                app.search_box
                    .set_position(10, file_height as u16 + 2 + header_height);
                app.search_box.set_width(20);
                app.boxes = Boxes::Search;
                app.help_box.close();
            }

            Action::Back => match app.history.pop() {
                Jump::File(e) => {
                    let text = if let Ok(file) = read_to_string(&e) {
                        app.vertical_scroll = 0;
                        file
                    } else {
                        app.message_box
                            .set_message(format!("Could not open file {e}"));
                        app.boxes = Boxes::Error;
                        return KeyBoardAction::Continue;
                    };
                    *markdown = parse_markdown(Some(&e), &text, app.width().saturating_sub(2));
                    let path = std::path::Path::new(&e);
                    let _ = watcher.watch(path, notify::RecursiveMode::NonRecursive);
                    app.reset();
                    app.mode = Mode::View;
                }
                Jump::FileTree => {
                    markdown.clear();
                    app.mode = Mode::FileTree;
                }
            },
            Action::Help if GENERAL_CONFIG.help_menu => {
                app.help_box.toggle();
            }
            Action::Help => {}

            Action::Escape => {
                file_tree.unselect();
                file_tree.search(None);
            }

            Action::Sort => {
                file_tree.sort_name();
            }
            _ => {}
        },
        Boxes::LinkPreview => {
            close_link_preview(key, app);
        }
    }

    KeyBoardAction::Continue
}

fn keyboard_mode_view(
    key: KeyCode,
    app: &mut App,
    markdown: &mut ComponentRoot,
    height: u16,
    watcher: &mut PollWatcher,
) -> KeyBoardAction {
    // In code-select mode the arrows scroll the focused block sideways instead
    // of paging vertically; every other mode keeps the default paging.
    if app.boxes == Boxes::None
        && app.code_selected
        && matches!(key, KeyCode::Left | KeyCode::Right)
    {
        if let Ok(block) = markdown.selected_code_block() {
            scroll_code_block_horizontal(key, app, block);
        }
        return KeyBoardAction::Continue;
    }

    // `h`/`l` scroll a prominent, wide code block sideways in the global view
    // and are consumed everywhere else; half-page scrolling lives on `P`/`p`.
    if app.boxes == Boxes::None
        && !app.selected
        && !app.details_selected
        && !app.annotation_selected
        && !app.code_selected
    {
        let is_scroll_left = key == KeyCode::Char('h');
        let is_scroll_right = key == KeyCode::Char('l');
        if is_scroll_left || is_scroll_right {
            if let Some(block) = markdown.horizontal_scroll_target(app.vertical_scroll, height)
                && code_block_is_wider_than_viewport(block, app.width())
            {
                // Switching to a different block restarts it at its left edge.
                if app.horizontal_scroll_target != Some(block.y_offset()) {
                    app.horizontal_scroll = 0;
                }
                app.horizontal_scroll_target = Some(block.y_offset());
                let direction = if is_scroll_right {
                    KeyCode::Right
                } else {
                    KeyCode::Left
                };
                scroll_code_block_horizontal(direction, app, block);
            } else {
                app.horizontal_scroll_target = None;
            }
            return KeyBoardAction::Continue;
        }
    }
    match app.boxes {
        Boxes::Error => match key {
            KeyCode::Enter | KeyCode::Esc => {
                app.boxes = Boxes::None;
            }
            _ => {}
        },
        Boxes::Search => match key {
            KeyCode::Esc => {
                app.search_box.clear();
                app.boxes = Boxes::None;
            }
            KeyCode::Enter => {
                let query = app.search_box.content_str();

                markdown.deselect();
                // `deselect` clears the focused component; drop the stale
                // flags so later keys don't act on a selection that is gone.
                app.selected = false;
                app.details_selected = false;
                app.annotation_selected = false;
                app.code_selected = false;

                if let Err(error) = markdown.find_and_mark(query, app.search_box.is_regex()) {
                    app.message_box
                        .set_message(format!("Invalid regex\n {error}"));
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                let heights = markdown.search_results_heights();

                if heights.is_empty() {
                    app.message_box
                        .set_message(format!("No results found for\n {query}"));
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                let next = heights
                    .iter()
                    .find(|row| **row >= (app.vertical_scroll as usize + height as usize / 2));

                if let Some(index) = next {
                    app.vertical_scroll = cmp::min(
                        (*index as u16).saturating_sub(height / 2),
                        markdown.height().saturating_sub(height / 2),
                    );
                }

                app.boxes = Boxes::None;
            }
            KeyCode::Char(c) => {
                app.search_box.insert(c);
            }
            KeyCode::Backspace => {
                app.search_box.delete();
            }
            KeyCode::Tab => {
                app.search_box.toggle_regex();
            }
            _ => {}
        },
        Boxes::None => match view_action(key, app.annotation_selected) {
            Action::Theme => {
                app.theme.open = true;
                app.help_box.close();
            }
            Action::Down => {
                if app.selected {
                    let num_links = markdown.num_links();
                    if num_links == 0 {
                        // Stale selection on a linkless document; drop it instead of underflowing.
                        app.selected = false;
                        markdown.deselect();
                    } else {
                        app.select_index = cmp::min(app.select_index + 1, num_links - 1);
                        app.vertical_scroll = if let Ok(scroll) = markdown.select(app.select_index)
                        {
                            scroll.saturating_sub(height / 3)
                        } else {
                            app.vertical_scroll
                        };
                    }
                } else if app.details_selected {
                    let max_idx = markdown.num_details().saturating_sub(1);
                    app.details_select_index = cmp::min(app.details_select_index + 1, max_idx);
                    app.vertical_scroll =
                        if let Ok(scroll) = markdown.select_details(app.details_select_index) {
                            app.details_selected = true;
                            scroll.saturating_sub(height / 3)
                        } else {
                            app.vertical_scroll
                        };
                } else if app.annotation_selected {
                    let max_idx = markdown.num_annotations().saturating_sub(1);
                    app.annotation_select_index =
                        cmp::min(app.annotation_select_index + 1, max_idx);
                    app.vertical_scroll = if let Ok(scroll) =
                        markdown.select_annotation(app.annotation_select_index)
                    {
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                } else if app.code_selected {
                    let max_idx = markdown
                        .num_code_items(app.code_select_includes_inline)
                        .saturating_sub(1);
                    app.code_select_index = cmp::min(app.code_select_index + 1, max_idx);
                    app.vertical_scroll = if let Ok(scroll) = markdown
                        .select_code_item(app.code_select_index, app.code_select_includes_inline)
                    {
                        app.horizontal_scroll = 0;
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                } else {
                    app.vertical_scroll = cmp::min(
                        app.vertical_scroll + 1,
                        markdown.height().saturating_sub(height / 2),
                    );
                }
            }
            Action::Up => {
                if app.selected {
                    app.select_index = app.select_index.saturating_sub(1);
                    app.vertical_scroll = if let Ok(scroll) = markdown.select(app.select_index) {
                        app.selected = true;
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                } else if app.details_selected {
                    app.details_select_index = app.details_select_index.saturating_sub(1);
                    app.vertical_scroll =
                        if let Ok(scroll) = markdown.select_details(app.details_select_index) {
                            app.details_selected = true;
                            scroll.saturating_sub(height / 3)
                        } else {
                            app.vertical_scroll
                        };
                } else if app.annotation_selected {
                    app.annotation_select_index = app.annotation_select_index.saturating_sub(1);
                    app.vertical_scroll = if let Ok(scroll) =
                        markdown.select_annotation(app.annotation_select_index)
                    {
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                } else if app.code_selected {
                    app.code_select_index = app.code_select_index.saturating_sub(1);
                    app.vertical_scroll = if let Ok(scroll) = markdown
                        .select_code_item(app.code_select_index, app.code_select_includes_inline)
                    {
                        app.horizontal_scroll = 0;
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                } else {
                    app.vertical_scroll = app.vertical_scroll.saturating_sub(1);
                }
            }
            Action::ToTop => {
                app.vertical_scroll = 0;
            }
            Action::ToBottom => {
                app.vertical_scroll = markdown.height().saturating_sub(height / 2);
            }

            Action::HalfPageDown => {
                app.vertical_scroll += height / 2;
                app.vertical_scroll = cmp::min(
                    app.vertical_scroll,
                    markdown.height().saturating_sub(height / 2),
                );
            }
            Action::HalfPageUp => {
                app.vertical_scroll = app.vertical_scroll.saturating_sub(height / 2);
            }

            Action::PageDown => {
                app.vertical_scroll = cmp::min(
                    app.vertical_scroll + height,
                    markdown.height().saturating_sub(height / 2),
                );
            }

            Action::PageUp => {
                app.vertical_scroll = app.vertical_scroll.saturating_sub(height);
            }

            Action::Hover => {
                if app.selected || app.annotation_selected {
                    show_selected_target(app, markdown);
                } else {
                    app.message_box
                        .set_message("No link, footnote, or comment selected".to_string());
                    app.boxes = Boxes::Error;
                }
            }

            Action::Copy => {
                copy_selected_to_clipboard(app, markdown, height);
            }

            // Find the link closest to the middle, searching both ways
            Action::SelectLinkAlt => {
                let links = markdown.link_index_and_height();
                if links.is_empty() {
                    app.message_box.set_message("No links found".to_string());
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                let next = links
                    .iter()
                    .min_by_key(|(_, row)| (*row).abs_diff(app.vertical_scroll + height / 3));

                if let Some((index, _)) = next {
                    app.vertical_scroll = if let Ok(scroll) = markdown.select(*index) {
                        app.select_index = *index;
                        scroll.saturating_sub(height / 3)
                    } else {
                        app.vertical_scroll
                    };
                    app.selected = true;
                    app.details_selected = false;
                    app.annotation_selected = false;
                    app.code_selected = false;
                    markdown.deselect_details();
                } else {
                    // Something weird must have happened at this point
                    markdown.deselect();
                }
            }

            // Find the link closest to the to the top, searching downwards
            Action::SelectLink => {
                let mut links = markdown.link_index_and_height();
                if links.is_empty() {
                    app.message_box.set_message("No links found".to_string());
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                let mut index = usize::MAX;
                while let Some(top) = links.pop() {
                    if top.1 >= app.vertical_scroll || index == usize::MAX {
                        index = top.0;
                    } else {
                        break;
                    }
                }

                app.select_index = index;
                app.selected = true;
                app.details_selected = false;
                app.annotation_selected = false;
                app.code_selected = false;
                markdown.deselect_details();
                app.vertical_scroll = if let Ok(scroll) = markdown.select(app.select_index) {
                    scroll.saturating_sub(height / 3)
                } else {
                    app.vertical_scroll
                };
            }

            // Cycle to the details summary nearest (and at-or-below) the
            // current scroll position. Mirrors `SelectLink` but for
            // `<details>` blocks. Mutually exclusive with link selection.
            Action::SelectDetails => {
                let details = markdown.details_index_and_height();
                if details.is_empty() {
                    app.message_box
                        .set_message("No details blocks found".to_string());
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                // Clear any other selection mode — they are mutually
                // exclusive.
                app.selected = false;
                app.annotation_selected = false;
                app.code_selected = false;
                markdown.deselect();

                let next_idx = if app.details_selected {
                    // Already in details mode — advance to the next.
                    cmp::min(app.details_select_index + 1, details.len() - 1)
                } else {
                    // Pick the first summary at or below the current
                    // scroll position, else the last one above.
                    details
                        .iter()
                        .find(|(_, y)| *y >= app.vertical_scroll)
                        .map(|(i, _)| *i)
                        .unwrap_or(details.last().map(|(i, _)| *i).unwrap_or(0))
                };

                app.details_select_index = next_idx;
                app.details_selected = true;
                app.vertical_scroll = if let Ok(scroll) = markdown.select_details(next_idx) {
                    scroll.saturating_sub(height / 3)
                } else {
                    app.vertical_scroll
                };
            }

            Action::SelectAnnotation => {
                let annotations = markdown.annotation_index_and_height();
                if annotations.is_empty() {
                    app.message_box
                        .set_message("No CriticMarkup annotations found".to_string());
                    app.boxes = Boxes::Error;
                    return KeyBoardAction::Continue;
                }

                app.selected = false;
                app.details_selected = false;
                app.code_selected = false;
                markdown.deselect();
                markdown.deselect_details();

                let next_idx = if app.annotation_selected {
                    cmp::min(app.annotation_select_index + 1, annotations.len() - 1)
                } else {
                    annotations
                        .iter()
                        .find(|(_, y)| *y >= app.vertical_scroll)
                        .map(|(index, _)| *index)
                        .unwrap_or_else(|| annotations.last().map_or(0, |(index, _)| *index))
                };

                app.annotation_select_index = next_idx;
                app.annotation_selected = true;
                app.vertical_scroll = if let Ok(scroll) = markdown.select_annotation(next_idx) {
                    scroll.saturating_sub(height / 3)
                } else {
                    app.vertical_scroll
                };
            }

            // Cycle code items nearest (and at-or-below) the current scroll
            // position. Mirrors `SelectDetails` but for code. Selection modes
            // are mutually exclusive.
            Action::SelectCode => {
                cycle_code_selection(app, markdown, height, true);
            }

            Action::SelectCodeBlocks => {
                cycle_code_selection(app, markdown, height, false);
            }

            Action::Headings => {
                let headings = markdown.headings();
                if headings.is_empty() {
                    app.message_box.set_message("No headings found".to_string());
                    app.boxes = Boxes::Error;
                } else {
                    app.heading_index =
                        heading_at_offset(&headings, app.vertical_scroll).unwrap_or(0);
                    app.headings_open = true;
                    app.help_box.close();
                }
            }

            Action::Search => {
                app.search_box.clear();
                app.search_box.set_position(2, height.saturating_sub(3));
                app.search_box
                    .set_width(GENERAL_CONFIG.width.saturating_sub(3));
                app.boxes = Boxes::Search;
                app.help_box.close();
            }

            Action::ToFileTree => {
                app.mode = Mode::FileTree;
                if let Some(file) = markdown.file_name() {
                    app.history.push(Jump::File(file.to_string()));
                }
                app.reset();
            }

            Action::SearchNext => {
                if app.annotation_selected {
                    let max_idx = markdown.num_annotations().saturating_sub(1);
                    app.annotation_select_index =
                        cmp::min(app.annotation_select_index + 1, max_idx);
                    if let Ok(scroll) = markdown.select_annotation(app.annotation_select_index) {
                        app.vertical_scroll = scroll.saturating_sub(height / 3);
                    }
                    return KeyBoardAction::Continue;
                }

                let heights = markdown.search_results_heights();

                let next = heights
                    .iter()
                    .find(|row| **row > (app.vertical_scroll as usize + height as usize / 2));

                if let Some(index) = next {
                    app.vertical_scroll = cmp::min(
                        (*index as u16).saturating_sub(height / 2),
                        markdown.height().saturating_sub(height / 2),
                    );
                }
            }

            Action::SearchPrevious => {
                if app.annotation_selected {
                    app.annotation_select_index = app.annotation_select_index.saturating_sub(1);
                    if let Ok(scroll) = markdown.select_annotation(app.annotation_select_index) {
                        app.vertical_scroll = scroll.saturating_sub(height / 3);
                    }
                    return KeyBoardAction::Continue;
                }

                let heights = markdown.search_results_heights();

                let next = heights
                    .iter()
                    .rev()
                    .find(|row| **row < (app.vertical_scroll as usize + height as usize / 2));

                if let Some(index) = next {
                    app.vertical_scroll = cmp::min(
                        (*index as u16).saturating_sub(height / 2),
                        markdown.height().saturating_sub(height / 2),
                    );
                }
            }

            Action::Edit => return KeyBoardAction::Edit,

            Action::Escape => {
                app.selected = false;
                markdown.deselect();
                app.details_selected = false;
                markdown.deselect_details();
                app.annotation_selected = false;
                app.code_selected = false;
                app.horizontal_scroll = 0;
                app.horizontal_scroll_target = None;
            }

            Action::Enter => {
                if app.annotation_selected {
                    show_selected_target(app, markdown);
                    return KeyBoardAction::Continue;
                }

                // A focused `<details>` summary toggles its fold state
                // and stays in selection mode so the user can chain
                // multiple toggles without re-pressing `D`.
                if app.details_selected {
                    if markdown.toggle_selected_details().is_ok() {
                        // Folding shrinks the document; clamp so the view can't
                        // land past the end.
                        app.vertical_scroll = cmp::min(
                            app.vertical_scroll,
                            markdown.height().saturating_sub(height / 2),
                        );
                        markdown.set_scroll(app.vertical_scroll);
                    }
                    return KeyBoardAction::Continue;
                }

                // A focused code block copies on <Enter>, the same as `y`
                // outside the selection mode.
                if app.code_selected {
                    copy_selected_to_clipboard(app, markdown, height);
                    return KeyBoardAction::Continue;
                }

                if !app.selected {
                    return KeyBoardAction::Continue;
                }
                let link = markdown.selected();
                let prev_type = markdown.selected_underlying_type();

                if prev_type == WordType::FootnoteInline {
                    show_selected_target(app, markdown);
                    return KeyBoardAction::Continue;
                }

                match LinkType::from(link) {
                    LinkType::Internal(heading) => {
                        app.vertical_scroll = if let Ok(index) = markdown.heading_offset(heading) {
                            cmp::min(index, markdown.height().saturating_sub(height / 2))
                        } else {
                            app.message_box
                                .set_message(format!("Could not find heading {heading}"));
                            app.boxes = Boxes::Error;
                            // `deselect` drops the focused link; the flag goes with it.
                            markdown.deselect();
                            app.selected = false;
                            return KeyBoardAction::Continue;
                        };
                    }
                    LinkType::External(url) => {
                        let _ = open::that(url);
                    }
                    LinkType::MarkdownFile(url) => {
                        let (path_part, heading) = match url.split_once('#') {
                            Some((path, heading)) => (path, Some(heading.to_lowercase())),
                            None => (url, None),
                        };

                        let path_part = if path_part.ends_with(".md") {
                            path_part.to_string()
                        } else {
                            format!("{path_part}.md")
                        };

                        // Resolve relative to the document's directory, not the process CWD.
                        let current_file = markdown.file_name().map(str::to_owned);
                        let url = resolve_markdown_link(current_file.as_deref(), &path_part);

                        let text = if let Ok(file) = read_to_string(&url) {
                            app.vertical_scroll = 0;
                            file
                        } else {
                            app.message_box
                                .set_message(format!("Could not open file {url}"));
                            app.boxes = Boxes::Error;
                            return KeyBoardAction::Continue;
                        };

                        if let Some(file_name) = markdown.file_name() {
                            app.history.push(Jump::File(file_name.to_string()));
                        }

                        let path = std::path::Path::new(&url);
                        let _ = watcher.watch(path, notify::RecursiveMode::NonRecursive);
                        *markdown =
                            parse_markdown(Some(&url), &text, app.width().saturating_sub(2));
                        let index = if let Some(heading) = heading {
                            if let Ok(index) = markdown.heading_offset(&format!("#{heading}")) {
                                cmp::min(index, markdown.height().saturating_sub(height / 2))
                            } else {
                                app.message_box
                                    .set_message(format!("Could not find heading {heading}"));
                                app.boxes = Boxes::Error;
                                0
                            }
                        } else {
                            0
                        };

                        app.reset();
                        app.vertical_scroll = index;
                    }
                }
                markdown.deselect();
                app.selected = false;
            }

            Action::Back => match app.history.pop() {
                Jump::File(e) => {
                    let text = if let Ok(file) = read_to_string(&e) {
                        app.vertical_scroll = 0;
                        file
                    } else {
                        app.message_box
                            .set_message(format!("Could not open file {e}"));
                        app.boxes = Boxes::Error;
                        return KeyBoardAction::Continue;
                    };
                    *markdown = parse_markdown(Some(&e), &text, app.width().saturating_sub(2));
                    let path = std::path::Path::new(&e);
                    let _ = watcher.watch(path, notify::RecursiveMode::NonRecursive);
                    app.reset();
                    app.mode = Mode::View;
                }
                Jump::FileTree => {
                    markdown.clear();
                    app.mode = Mode::FileTree;
                }
            },

            Action::Help if GENERAL_CONFIG.help_menu => {
                app.help_box.toggle();
            }
            _ => {}
        },
        Boxes::LinkPreview => close_link_preview(key, app),
    }
    KeyBoardAction::Continue
}

/// Cycle the code selection: `x` covers code blocks and inline `code` spans,
/// `X` code blocks only. Re-pressing the same key advances to the next item;
/// switching keys restarts from the item nearest the current scroll position.
/// Selection modes are mutually exclusive.
fn cycle_code_selection(
    app: &mut App,
    markdown: &mut ComponentRoot,
    height: u16,
    include_inline: bool,
) {
    // Clear any other selection mode first; this also restores marked inline
    // spans so the item list below is stable.
    app.selected = false;
    app.details_selected = false;
    app.annotation_selected = false;
    markdown.deselect();
    markdown.deselect_details();

    let items = markdown.code_item_index_and_height(include_inline);
    if items.is_empty() {
        app.message_box.set_message(if include_inline {
            "No code found".to_string()
        } else {
            "No code blocks found".to_string()
        });
        app.boxes = Boxes::Error;
        return;
    }

    let same_mode = app.code_selected && app.code_select_includes_inline == include_inline;
    let next_idx = if same_mode {
        cmp::min(app.code_select_index + 1, items.len() - 1)
    } else {
        // Pick the first item at or below the current scroll position, else
        // the last one above.
        items
            .iter()
            .find(|(_, y)| *y >= app.vertical_scroll)
            .map(|(i, _)| *i)
            .unwrap_or(items.last().map(|(i, _)| *i).unwrap_or(0))
    };

    app.code_select_index = next_idx;
    app.code_selected = true;
    app.code_select_includes_inline = include_inline;
    // A newly selected item restarts at its left edge.
    app.horizontal_scroll = 0;
    app.vertical_scroll = if let Ok(scroll) = markdown.select_code_item(next_idx, include_inline) {
        scroll.saturating_sub(height / 3)
    } else {
        app.vertical_scroll
    };
}

fn handle_heading_popup(key: KeyCode, app: &mut App, markdown: &mut ComponentRoot, height: u16) {
    let headings = markdown.headings();
    if headings.is_empty() {
        app.headings_open = false;
        return;
    }
    app.heading_index = app.heading_index.min(headings.len() - 1);
    if matches!(key, KeyCode::Char('q') | KeyCode::Esc) || key == KeyCode::Char(KEY_CONFIG.headings)
    {
        app.headings_open = false;
        return;
    }
    match key_to_action(key) {
        Action::Up => app.heading_index = app.heading_index.saturating_sub(1),
        Action::Down => app.heading_index = (app.heading_index + 1).min(headings.len() - 1),
        Action::PageUp | Action::HalfPageUp => {
            app.heading_index = app.heading_index.saturating_sub(heading_page_size(height));
        }
        Action::PageDown | Action::HalfPageDown => {
            app.heading_index =
                (app.heading_index + heading_page_size(height)).min(headings.len() - 1);
        }
        Action::ToTop => app.heading_index = 0,
        Action::ToBottom => app.heading_index = headings.len() - 1,
        Action::Enter => {
            app.vertical_scroll = headings[app.heading_index]
                .offset
                .min(markdown.height().saturating_sub(height / 2));
            app.headings_open = false;
            app.selected = false;
            app.details_selected = false;
            app.annotation_selected = false;
            app.code_selected = false;
            markdown.deselect();
            markdown.deselect_details();
        }
        _ => {}
    }
}

fn heading_page_size(screen_height: u16) -> usize {
    usize::from(screen_height.saturating_sub(6).clamp(1, 18))
}

/// Vim's count: digits build up a source line number and bottom then goes to it, so `42G` puts
/// line 42 on the top row. Each `k` right after lowers it a row, past the document's top if
/// need be, so an editor can line it up with its cursor. Any other key drops the count and the
/// placement. Returns whether the key was used up.
fn goes_to_counted_line(
    key: KeyCode,
    app: &mut App,
    markdown: &ComponentRoot,
    height: u16,
) -> bool {
    let count = app.count.take();
    let placement = app.placement.take();
    if app.mode != Mode::View || app.boxes != Boxes::None {
        return false;
    }
    let action = view_action(key, app.annotation_selected);
    if let (Action::None, KeyCode::Char(c)) = (&action, key)
        && let Some(digit) = c.to_digit(10)
    {
        app.count = Some(
            count
                .unwrap_or(0)
                .saturating_mul(10)
                .saturating_add(digit as usize),
        );
        return true;
    }
    if let (Action::ToBottom, Some(line)) = (&action, count) {
        app.placement = Some(Placement {
            line,
            screen_row: 0,
            lead: 0,
        });
        keep_placement(app, markdown, height);
        return true;
    }
    let selecting = app.selected || app.details_selected || app.annotation_selected;
    if let (Action::Up, Some(mut placed), false) = (&action, placement, selecting) {
        let rows = GENERAL_CONFIG.document_height(height, markdown.file_name().is_some());
        placed.screen_row = (placed.screen_row + 1).min(rows.saturating_sub(1));
        app.placement = Some(placed);
        keep_placement(app, markdown, height);
        return true;
    }
    false
}

/// Shows the placed source line on its screen row, with blank lead rows above a line near the
/// document's top, within the scroll limit of the other moves. Called again on every new parse.
pub fn keep_placement(app: &mut App, markdown: &ComponentRoot, height: u16) {
    if let Some(placed) = app.placement.as_mut() {
        let doc_row = markdown.scroll_for_source_line(placed.line, 0);
        placed.lead = placed.screen_row.saturating_sub(doc_row);
        app.vertical_scroll = doc_row
            .saturating_sub(placed.screen_row)
            .min(markdown.height().saturating_sub(height / 2));
    }
}

fn view_action(key: KeyCode, annotation_selected: bool) -> Action {
    if key == KeyCode::Char('q') && annotation_selected {
        Action::Escape
    } else {
        key_to_action(key)
    }
}

fn close_link_preview(key: KeyCode, app: &mut App) {
    if matches!(key, KeyCode::Esc | KeyCode::Char('q')) {
        app.boxes = Boxes::None;
    }
}

/// Resolve a markdown link against the current document's directory
fn resolve_markdown_link(current_file: Option<&str>, url: &str) -> String {
    if std::path::Path::new(url).is_absolute() {
        return url.to_string();
    }
    match current_file.and_then(|file| std::path::Path::new(file).parent()) {
        Some(dir) => dir.join(url).to_string_lossy().into_owned(),
        None => url.to_string(),
    }
}

fn selected_target_message(
    markdown: &ComponentRoot,
    annotation_selected: bool,
) -> Result<String, String> {
    if annotation_selected {
        return markdown.selected_annotation().map(|(quote, comment)| {
            format!("CriticMarkup comment on \u{201c}{quote}\u{201d}:\n\n{comment}")
        });
    }

    let target = markdown.selected();
    if markdown.selected_underlying_type() == WordType::FootnoteInline {
        return Ok(format!("Footnote: {}", markdown.find_footnote(target)));
    }

    Ok(match LinkType::from(target) {
        LinkType::Internal(value) => format!("Internal link: {value}"),
        LinkType::External(value) => format!("External link: {value}"),
        LinkType::MarkdownFile(value) => format!("Markdown file: {value}"),
    })
}

fn show_selected_target(app: &mut App, markdown: &ComponentRoot) {
    match selected_target_message(markdown, app.annotation_selected) {
        Ok(message) => {
            app.link_box.set_message(message);
            app.boxes = Boxes::LinkPreview;
        }
        Err(message) => {
            app.message_box.set_message(message);
            app.boxes = Boxes::Error;
        }
    }
}

/// The text the Copy action would place on the clipboard.
///
/// Priority: the selected annotation's comment, then the selected
/// link/footnote target, then the selected code block, then the code at the
/// current scroll position (a code block under the viewport, or an inline
/// `code` span on the line at the viewport midpoint), and finally the prose
/// on the source line at the viewport midpoint. Returns an error when there
/// is nothing to copy. Split out from the clipboard write so it can be
/// tested without a system clipboard.
fn selected_text_to_copy(
    app: &App,
    markdown: &ComponentRoot,
    height: u16,
) -> Result<String, String> {
    let text = if app.annotation_selected {
        markdown
            .selected_annotation()
            .map(|(_quote, comment)| comment.to_string())
    } else if app.selected {
        Ok(markdown.selected().to_string())
    } else if app.code_selected {
        markdown
            .selected_code_block()
            .map(code_block_text)
            .or_else(|_| {
                markdown
                    .selected_inline_code()
                    .ok_or("No code selected".to_string())
            })
    } else {
        code_text_to_copy(markdown, app.vertical_scroll, height)
            .or_else(|| text_at_cursor(markdown, app.vertical_scroll, height))
            .ok_or_else(|| "Nothing to copy at the cursor".to_string())
    };

    // Copying an empty target would place an empty string on the clipboard.
    text.and_then(|text| {
        if text.is_empty() {
            Err("Nothing to copy at the cursor".to_string())
        } else {
            Ok(text)
        }
    })
}

/// The code text at the current scroll position, if any.
///
/// A code block under the viewport wins; otherwise an inline `code` span on the
/// line at the viewport midpoint is used. A block taller than the screen is
/// found from its visible part via [`ComponentRoot::code_block_under`].
fn code_text_to_copy(markdown: &ComponentRoot, scroll: u16, height: u16) -> Option<String> {
    let midpoint = scroll.saturating_add(height / 2);
    if let Some((component, row)) = markdown.component_at_row(midpoint) {
        if component.kind() == TextNode::CodeBlock {
            return Some(code_block_text(component));
        }
        if let Some(text) = inline_code_in_row(component, row) {
            return Some(text);
        }
    }
    markdown
        .code_block_under(scroll, height)
        .map(code_block_text)
}

/// Columns moved per Left/Right (or `h`/`l`) press while a code block is being
/// scrolled sideways.
const HORIZONTAL_SCROLL_STEP: u16 = 4;

/// Scroll `component` sideways by [`HORIZONTAL_SCROLL_STEP`] columns, clamped
/// so it never scrolls past its right edge.
fn scroll_code_block_horizontal(key: KeyCode, app: &mut App, component: &TextComponent) {
    let content_width = code_block_content_width(component);

    // Mirror the renderer's document area width so the clamp matches what is
    // actually drawn.
    let viewport = app.width().saturating_sub(3);
    let max_scroll = content_width.saturating_sub(viewport);

    app.horizontal_scroll = match key {
        KeyCode::Right => app
            .horizontal_scroll
            .saturating_add(HORIZONTAL_SCROLL_STEP)
            .min(max_scroll),
        _ => app.horizontal_scroll.saturating_sub(HORIZONTAL_SCROLL_STEP),
    };
}

/// The content width the renderer computes for a code block: its longest line
/// plus the two padding columns. Without a LineLength meta the block fits the
/// viewport, so the width is 0 and there is nothing to scroll.
fn code_block_content_width(component: &TextComponent) -> u16 {
    component
        .meta_info()
        .iter()
        .find_map(|f| match f.kind() {
            WordType::MetaInfo(MetaData::LineLength(len)) => Some(len),
            _ => None,
        })
        .map_or(0, |len| len + 2)
}

/// Whether a code block is wider than the document viewport, so there is
/// something to scroll sideways. Mirrors the renderer's document area width.
fn code_block_is_wider_than_viewport(block: &TextComponent, app_width: u16) -> bool {
    let viewport = app_width.saturating_sub(3);
    code_block_content_width(block) > viewport
}

/// Reconstruct the source text of a code block from its rendered rows.
///
/// Highlighted blocks store one clean row per line; unhighlighted blocks (no
/// recognised language) keep the newlines inside the row words. Both shapes are
/// normalised to newline-separated lines, and the empty rows the fence syntax
/// leaves at the top and bottom are dropped.
fn code_block_text(component: &TextComponent) -> String {
    let rows: Vec<String> = component
        .content()
        .iter()
        .map(|row| row.iter().map(|word| word.content()).collect())
        .collect();

    // Unhighlighted rows carry their own '\n'; joining those with '\n' again
    // would double every line break.
    let joined = if rows.iter().any(|row| row.contains('\n')) {
        rows.join("")
    } else {
        rows.join("\n")
    };

    let mut lines: Vec<&str> = joined.split('\n').collect();
    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// The inline `code` spans on one rendered row, or `None` when the row has
/// none. Spans are joined with spaces; words that already carry their own
/// whitespace (multi-word spans) are concatenated as-is.
fn inline_code_in_row(component: &TextComponent, row: usize) -> Option<String> {
    let line = component.content().get(row)?;
    let mut text = String::new();
    for word in line.iter().filter(|word| word.kind() == WordType::Code) {
        let content = word.content();
        if !text.is_empty()
            && !text.ends_with(char::is_whitespace)
            && !content.starts_with(char::is_whitespace)
        {
            text.push(' ');
        }
        text.push_str(content);
    }
    if text.is_empty() { None } else { Some(text) }
}

/// The prose at the current scroll position: the source line the viewport
/// midpoint rests on. Words carry their source line, so a sentence wrapped
/// over several rows is copied whole.
fn text_at_cursor(markdown: &ComponentRoot, scroll: u16, height: u16) -> Option<String> {
    let mut row = scroll
        .saturating_add(height / 2)
        .min(markdown.height().saturating_sub(1));
    // A document shorter than the viewport leaves the midpoint past its end,
    // and trailing line breaks carry no text; take the nearest row with prose.
    loop {
        if let Some((component, row_in_component)) = markdown.component_at_row(row)
            && let Some(text) = prose_at_row(component, row_in_component)
        {
            return Some(text);
        }
        if row == 0 {
            return None;
        }
        row -= 1;
    }
}

/// The prose of the source line that `row` of `component` starts with: every
/// word on that line, including the parts word wrapping pushed onto later
/// rows. `None` when the row holds no prose.
fn prose_at_row(component: &TextComponent, row: usize) -> Option<String> {
    let target = component.source_line_at_row(row as u16);

    let mut text = String::new();
    let mut current_line = 0;
    let mut previous_row: Option<usize> = None;
    'collect: for (row_index, words) in component.content().iter().enumerate() {
        for word in words {
            // Words mdt inserts (markers, separators) have no source line and
            // belong to the line of the word before them.
            let source = if word.source_line() > 0 {
                word.source_line()
            } else {
                current_line
            };
            if source < target {
                current_line = source;
                continue;
            }
            if source > target {
                break 'collect;
            }
            // Word wrapping trims the space at a row break; restore it unless
            // the line already ends with whitespace or a hyphen split.
            if previous_row.is_some_and(|r| r != row_index)
                && !text.ends_with(char::is_whitespace)
                && !text.ends_with('-')
                && !word.content().starts_with(char::is_whitespace)
            {
                text.push(' ');
            }
            text.push_str(word.content());
            current_line = source;
            previous_row = Some(row_index);
        }
    }
    if text.trim().is_empty() {
        None
    } else {
        Some(text.trim_end().to_owned())
    }
}

/// Longest copied text the confirmation popup echoes in full. The popup is a
/// fixed-width box whose height is estimated from the message length, so a
/// larger message would grow far taller than the screen and be clipped; beyond
/// this limit only a summary is shown.
const COPY_ECHO_LIMIT: usize = 150;

/// The confirmation message shown after a successful copy.
///
/// Short copies — a link, an annotation comment, an inline `code` span — are
/// echoed in full. Larger copies, typically whole code blocks, would not fit in
/// the popup, so they are summarised by line count instead.
fn copy_confirmation(text: &str) -> String {
    if text.len() <= COPY_ECHO_LIMIT {
        return format!("Copied to clipboard:\n\n{text}");
    }
    let lines = text.lines().count();
    if lines >= 2 {
        format!("Copied {lines} lines to clipboard")
    } else {
        format!("Copied {} characters to clipboard", text.chars().count())
    }
}

/// Copy the currently selected link / footnote / annotation — or the code at
/// the cursor — to the clipboard.
///
/// Reports the outcome (or the reason there is nothing to copy) through the
/// message box, matching how the rest of the app surfaces feedback.
fn copy_selected_to_clipboard(app: &mut App, markdown: &mut ComponentRoot, height: u16) {
    match selected_text_to_copy(app, markdown, height)
        .and_then(|text| crate::util::copy_to_clipboard(&text).map(|()| text))
    {
        Ok(text) => {
            exit_code_selection(app, markdown);
            app.message_box.set_message(copy_confirmation(&text));
            app.boxes = Boxes::Error;
        }
        Err(message) => {
            app.message_box.set_message(message);
            app.boxes = Boxes::Error;
        }
    }
}

/// Leave code-selection mode, clearing the block's highlight. A no-op in any
/// other mode.
fn exit_code_selection(app: &mut App, markdown: &mut ComponentRoot) {
    if app.code_selected {
        app.code_selected = false;
        markdown.deselect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::file_explorer::MdFile;

    fn parsed(markdown: &str) -> ComponentRoot {
        parse_markdown(None, markdown, 80)
    }

    /// Types `keys`, with `⎋` standing for Escape and `⏎` for Enter.
    fn press(keys: &str, app: &mut App, markdown: &mut ComponentRoot, height: u16) {
        let mut watcher = PollWatcher::new(|_| {}, notify::Config::default()).unwrap();
        let mut tree = FileTree::default();
        for c in keys.chars() {
            let key = match c {
                '⎋' => KeyCode::Esc,
                '⏎' => KeyCode::Enter,
                _ => KeyCode::Char(c),
            };
            handle_keyboard_input(key, app, markdown, &mut tree, height, &mut watcher);
        }
    }

    fn hundred_paragraphs() -> ComponentRoot {
        let text = (1..=100)
            .map(|n| format!("Paragraph {n}."))
            .collect::<Vec<_>>()
            .join("\n\n");
        parsed(&text)
    }

    /// The source line shown on `row` of the viewport.
    fn line_on_row(markdown: &mut ComponentRoot, app: &App, row: u16) -> usize {
        markdown.set_scroll(app.vertical_scroll);
        markdown.source_line_at_scroll(app.vertical_scroll + row, 0)
    }

    #[test]
    fn a_count_before_bottom_puts_that_source_line_on_the_top_row() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press("41G", &mut app, &mut markdown, height);
        assert_eq!(line_on_row(&mut markdown, &app, 0), 41);

        press("3G", &mut app, &mut markdown, height);
        assert_eq!(line_on_row(&mut markdown, &app, 0), 3);
    }

    #[test]
    fn down_after_a_counted_bottom_near_the_end_never_scrolls_up() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press("199G", &mut app, &mut markdown, height);
        let placed = app.vertical_scroll;
        press("j", &mut app, &mut markdown, height);
        assert!(
            app.vertical_scroll >= placed,
            "{placed} -> {}",
            app.vertical_scroll
        );
    }

    #[test]
    fn a_new_parse_keeps_the_placed_line_on_its_row() {
        let height = 20;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;
        press("41Gkkk", &mut app, &mut markdown, height);

        // The file is saved with four source lines added above that mdt draws on one row.
        let text = (1..=100)
            .map(|n| format!("Paragraph {n}."))
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut markdown = parsed(&format!("An\nintro\nin\nfour.\n\n{text}"));
        keep_placement(&mut app, &markdown, height);
        assert_eq!(line_on_row(&mut markdown, &app, 3), 41);

        // Near the top, the blank rows above the document follow the new layout too.
        press("3Gkkkkk", &mut app, &mut markdown, height);
        assert_eq!(app.lead(), 5);
        let markdown = parsed(&format!("One.\n\nTwo.\n\n{text}"));
        keep_placement(&mut app, &markdown, height);
        assert_eq!((app.vertical_scroll, app.lead()), (0, 3));
    }

    #[test]
    fn up_after_a_counted_bottom_lowers_the_line_to_the_editor_row() {
        let height = 20;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press("41Gkkk", &mut app, &mut markdown, height);
        assert_eq!(line_on_row(&mut markdown, &app, 3), 41);

        // Near the top, blank rows above the document lower it the rest of the way.
        press("3Gkkkkk", &mut app, &mut markdown, height);
        assert_eq!((app.vertical_scroll, app.lead()), (0, 3));

        // Any other key ends the placement and its blank rows.
        press("j", &mut app, &mut markdown, height);
        assert_eq!(app.lead(), 0);
    }

    #[test]
    fn up_never_lowers_a_placed_line_below_the_last_row() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press(
            &format!("3G{}", "k".repeat(40)),
            &mut app,
            &mut markdown,
            height,
        );
        let last_row = GENERAL_CONFIG.document_height(height, false) - 1;
        assert_eq!(app.lead() + 2 - app.vertical_scroll, last_row);
    }

    #[test]
    fn up_still_moves_a_link_selection_after_a_counted_bottom() {
        let height = 10;
        let mut markdown = parsed("[one](a)\n\n[two](b)\n\n[three](c)\n");
        let mut app = App::default();
        app.mode = Mode::View;

        press("sjj5Gk", &mut app, &mut markdown, height);
        assert_eq!(app.select_index, 1);
    }

    #[test]
    fn leaving_the_view_drops_a_pending_count_and_placement() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press("3Gk4", &mut app, &mut markdown, height);
        app.boxes = Boxes::Error;
        press("x", &mut app, &mut markdown, height);
        assert_eq!((app.count, app.lead()), (None, 0));
    }

    #[test]
    fn bottom_without_a_count_still_goes_to_the_end() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let bottom = markdown.height().saturating_sub(height / 2);
        let mut app = App::default();
        app.mode = Mode::View;

        press("G", &mut app, &mut markdown, height);
        assert_eq!(app.vertical_scroll, bottom);

        press("41jG", &mut app, &mut markdown, height);
        assert_eq!(app.vertical_scroll, bottom);

        press("?41⎋G", &mut app, &mut markdown, height);
        assert_eq!(app.vertical_scroll, bottom);

        // Digits typed into the search box are the query, not a count.
        press("g/777⏎⏎G", &mut app, &mut markdown, height);
        assert_eq!(app.vertical_scroll, bottom);
    }

    #[test]
    fn a_count_too_long_for_a_line_number_goes_to_the_end() {
        let height = 10;
        let mut markdown = hundred_paragraphs();
        let mut app = App::default();
        app.mode = Mode::View;

        press(
            &format!("{}G", "9".repeat(30)),
            &mut app,
            &mut markdown,
            height,
        );
        let end = app.vertical_scroll;
        press("G", &mut app, &mut markdown, height);
        assert_eq!(end, app.vertical_scroll);
    }

    #[test]
    fn q_maps_to_escape_only_in_annotation_mode() {
        assert!(matches!(
            view_action(KeyCode::Char('q'), true),
            Action::Escape
        ));
        assert!(matches!(
            view_action(KeyCode::Char('q'), false),
            Action::None
        ));
    }

    #[test]
    fn escape_has_something_to_do_while_a_document_is_selected_or_searched() {
        let mut markdown = parsed("# Title\n\nA searchable word.");
        let tree = FileTree::default();
        let mut app = App::default();
        app.mode = Mode::View;
        assert!(nothing_to_escape(&app, &markdown, &tree));

        app.selected = true;
        assert!(!nothing_to_escape(&app, &markdown, &tree));
        app.selected = false;
        app.details_selected = true;
        assert!(!nothing_to_escape(&app, &markdown, &tree));
        app.details_selected = false;
        app.annotation_selected = true;
        assert!(!nothing_to_escape(&app, &markdown, &tree));
        app.annotation_selected = false;

        markdown.find_and_mark("searchable", false).unwrap();
        assert!(!nothing_to_escape(&app, &markdown, &tree));
        markdown.deselect();
        assert!(nothing_to_escape(&app, &markdown, &tree));
    }

    #[test]
    fn escape_clears_a_file_tree_search_before_it_quits() {
        let markdown = parsed("");
        let mut tree = FileTree::default();
        tree.add_file(MdFile::new("./one.md".to_string(), "one.md".to_string()));
        tree.add_file(MdFile::new("./two.md".to_string(), "two.md".to_string()));
        let mut app = App::default();
        app.mode = Mode::FileTree;
        assert!(nothing_to_escape(&app, &markdown, &tree));

        tree.search(Some("one"));
        assert!(!nothing_to_escape(&app, &markdown, &tree));
        tree.search(None);
        assert!(nothing_to_escape(&app, &markdown, &tree));
    }

    #[test]
    fn preview_closes_with_escape_or_q_and_keeps_annotation_mode_active() {
        for key in [KeyCode::Esc, KeyCode::Char('q')] {
            let mut app = App::default();
            app.boxes = Boxes::LinkPreview;
            app.annotation_selected = true;
            close_link_preview(key, &mut app);
            assert_eq!(app.boxes, Boxes::None);
            assert!(app.annotation_selected);
        }

        let mut app = App::default();
        app.boxes = Boxes::LinkPreview;
        close_link_preview(KeyCode::Enter, &mut app);
        assert_eq!(app.boxes, Boxes::LinkPreview);
    }

    #[test]
    fn target_preview_identifies_criticmarkup_comments() {
        let mut markdown = parsed("{==result==}{>>check this<<}");
        markdown.select_annotation(0).expect("select annotation");

        assert_eq!(
            selected_target_message(&markdown, true).expect("annotation preview"),
            "CriticMarkup comment on \u{201c}result\u{201d}:\n\ncheck this"
        );
    }

    #[test]
    fn target_preview_identifies_footnotes() {
        let mut markdown = parsed("Reference[^one]\n\n[^one]: Supporting text");
        markdown.select(0).expect("select footnote");

        assert_eq!(
            selected_target_message(&markdown, false).expect("footnote preview"),
            "Footnote: Supporting text"
        );
    }

    #[test]
    fn heading_popup_can_move_jump_and_close_without_quitting() {
        let mut markdown = parse_markdown(
            None,
            "# First\n\nParagraph one.\n\n## Second\n\nParagraph two.\n\n### Third\n",
            40,
        );
        let mut app = App::default();
        app.headings_open = true;
        handle_heading_popup(KeyCode::Down, &mut app, &mut markdown, 8);
        assert_eq!(app.heading_index, 1);
        let target = markdown.headings()[1]
            .offset
            .min(markdown.height().saturating_sub(4));
        handle_heading_popup(KeyCode::Enter, &mut app, &mut markdown, 8);
        assert_eq!(app.vertical_scroll, target);
        assert!(!app.headings_open);

        app.headings_open = true;
        app.vertical_scroll = 1;
        handle_heading_popup(KeyCode::Char('q'), &mut app, &mut markdown, 8);
        assert!(!app.headings_open);
        assert_eq!(app.vertical_scroll, 1);
    }

    #[test]
    fn resolve_markdown_link_uses_the_document_directory() {
        assert_eq!(
            resolve_markdown_link(Some("/home/user/notes/readme.md"), "other.md"),
            "/home/user/notes/other.md"
        );
        assert_eq!(
            resolve_markdown_link(Some("notes/readme.md"), "other.md"),
            "notes/other.md"
        );
        assert_eq!(
            resolve_markdown_link(Some("readme.md"), "other.md"),
            "other.md"
        );
        assert_eq!(
            resolve_markdown_link(Some("/home/user/notes/readme.md"), "/etc/target.md"),
            "/etc/target.md"
        );
        // No open file (stdin): leave the target as-is.
        assert_eq!(resolve_markdown_link(None, "other.md"), "other.md");
    }

    #[test]
    fn down_with_a_stale_selection_on_a_linkless_document_does_not_panic() {
        // Watcher reloaded a document with no links while a selection was active.
        let mut markdown = parse_markdown(None, "no links here\n", 80);
        let mut app = App::default();
        app.mode = Mode::View;
        app.selected = true;
        app.select_index = 0;

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut watcher =
            notify::PollWatcher::new(tx, notify::Config::default()).expect("poll watcher");

        handle_keyboard_input(
            KeyCode::Down,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert!(!app.selected);
    }

    #[test]
    fn copy_key_triggers_the_copy_action() {
        // Use the configured key so the test tracks the real binding.
        let copy = KEY_CONFIG.copy;
        assert!(matches!(key_to_action(KeyCode::Char(copy)), Action::Copy));
    }

    #[test]
    fn copy_text_is_the_selected_link_target() {
        let mut markdown = parsed("See [the docs](https://example.com/docs) for more.");
        markdown.select(0).expect("select link");
        let mut app = App::default();
        app.selected = true;

        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "https://example.com/docs"
        );
    }

    #[test]
    fn copy_text_is_the_selected_annotation_comment() {
        let mut markdown = parsed("{==result==}{>>check this<<}");
        markdown.select_annotation(0).expect("select annotation");
        let mut app = App::default();
        app.annotation_selected = true;

        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "check this"
        );
    }

    #[test]
    fn copy_text_falls_back_to_the_prose_at_the_cursor() {
        let markdown = parsed("Just text, no links or annotations.");
        let app = App::default();
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "Just text, no links or annotations."
        );
    }

    #[test]
    fn copy_text_errors_on_an_empty_document() {
        let markdown = parsed("");
        let app = App::default();
        assert!(selected_text_to_copy(&app, &markdown, 20).is_err());
    }

    #[test]
    fn a_sentence_wrapped_over_several_rows_is_copied_whole() {
        // A narrow pane wraps the sentence over two rows; the words keep
        // their source line, so the whole line is copied, not the visible row.
        let markdown = parse_markdown(None, "this inline thing should be copyable", 20);
        let app = App::default();
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "this inline thing should be copyable"
        );
    }

    #[test]
    fn copying_an_empty_code_block_reports_nothing_to_copy() {
        // An empty fence leaves no rows, so the reconstructed text is empty.
        // Copying it must not place an empty string on the clipboard with a
        // confusing "Copied to clipboard:" confirmation.
        let markdown = parsed("```\n```\n");
        let app = App::default();
        assert!(
            selected_text_to_copy(&app, &markdown, 20).is_err(),
            "an empty code block has nothing to copy"
        );
    }

    #[test]
    fn copying_an_empty_selected_code_block_reports_nothing_to_copy() {
        let mut markdown = parsed("```\n```\n");
        markdown
            .select_code_item(0, false)
            .expect("the empty code block is selectable");
        let mut app = App::default();
        app.code_selected = true;
        assert!(selected_text_to_copy(&app, &markdown, 20).is_err());
    }

    // --- copying code -------------------------------------------------------

    fn first_code_block(markdown: &str) -> TextComponent {
        parsed(markdown)
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::CodeBlock)
            .cloned()
            .expect("a code block")
    }

    #[test]
    fn code_block_text_reconstructs_a_highlighted_block() {
        // A fenced block with a recognised language: rows are clean, the empty
        // rows the fence leaves top and bottom are dropped.
        let block = first_code_block("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        assert_eq!(
            code_block_text(&block),
            "fn main() {\n    println!(\"hi\");\n}"
        );
    }

    #[test]
    fn code_block_text_reconstructs_a_block_without_a_language() {
        // Unhighlighted blocks keep the newlines inside the row words; they must
        // not be doubled.
        let block = first_code_block("```\nlet x = 1;\nlet y = 2;\n```\n");
        assert_eq!(code_block_text(&block), "let x = 1;\nlet y = 2;");
    }

    #[test]
    fn code_block_text_keeps_a_blank_line_inside_the_block() {
        // Only the fence-artifact rows at the very top and bottom are dropped; a
        // genuinely blank line in the middle is preserved.
        let block = first_code_block("```rust\nfn a() {\n\n    let x = 1;\n}\n```\n");
        assert_eq!(code_block_text(&block), "fn a() {\n\n    let x = 1;\n}");
    }

    #[test]
    fn copy_code_block_under_the_viewport() {
        let markdown = parsed("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        let app = App::default();
        assert_eq!(
            code_text_to_copy(&markdown, app.vertical_scroll, 20).expect("code text"),
            "fn main() {\n    println!(\"hi\");\n}"
        );
    }

    #[test]
    fn copy_a_code_block_taller_than_the_screen() {
        // Only part of the block is visible, but the whole block is copied.
        let code: String = (0..30).map(|i| format!("line{i};\n")).collect();
        let markdown = parsed(&format!("```rust\n{code}```\n"));
        let expected: String = (0..30)
            .map(|i| format!("line{i};"))
            .collect::<Vec<_>>()
            .join("\n");
        // Midpoint (5 + 20/2 = 15) lands inside the 32-row block.
        assert_eq!(
            code_text_to_copy(&markdown, 5, 20).expect("code text"),
            expected
        );
    }

    #[test]
    fn copy_inline_code_at_the_viewport_midpoint() {
        // The inline-code paragraph is the component at row 2; a viewport of
        // height 4 scrolled to 0 puts its midpoint exactly there.
        let markdown = parsed("Intro line.\n\nUse `std::io` for input.\n");
        assert_eq!(
            code_text_to_copy(&markdown, 0, 4).expect("code text"),
            "std::io"
        );
    }

    #[test]
    fn a_span_wrapped_over_several_rows_is_fully_selected_and_copied() {
        // Width 12 wraps the span over three rows and trims the space word at
        // the first row break; the selection must mark every row of the span
        // and the copy must restore the trimmed space.
        let mut markdown = parse_markdown(None, "Use `one two three four five six` here.", 12);
        markdown.set_scroll(0);
        markdown.select_code_item(0, true).expect("select span");

        let para = markdown
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::Paragraph)
            .expect("paragraph");
        assert!(
            para.content()
                .iter()
                .flatten()
                .all(|word| word.kind() != WordType::Code),
            "every word of the span should be marked"
        );

        let mut app = App::default();
        app.code_selected = true;
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "one two three four five six"
        );
    }

    #[test]
    fn a_trailing_inline_code_span_is_a_code_item() {
        // Regression: a span at the end of its paragraph had no following
        // word to flush it, so code navigation reported "No code found".
        let md = "# Title\n\n`dummy-code`\n";
        let markdown = parsed(md);
        assert_eq!(markdown.num_code_items(true), 1);

        let mut markdown = parsed(md);
        markdown.select_code_item(0, true).expect("select span");
        let mut app = App::default();
        app.code_selected = true;
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "dummy-code"
        );
    }

    #[test]
    fn inline_code_in_row_collects_every_span() {
        let root = parsed("Use `std::io` and `std::fmt` here.");
        let para = root
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::Paragraph)
            .expect("a paragraph");
        assert_eq!(
            inline_code_in_row(para, 0).as_deref(),
            Some("std::io std::fmt")
        );
    }

    #[test]
    fn inline_code_in_row_keeps_a_multi_word_span_intact() {
        let root = parsed("Use `foo bar` and `baz` here.");
        let para = root
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::Paragraph)
            .expect("a paragraph");
        // A multi-word span keeps its internal spacing; separate spans are
        // joined with a single space.
        assert_eq!(inline_code_in_row(para, 0).as_deref(), Some("foo bar baz"));
    }

    #[test]
    fn inline_code_still_wins_over_the_prose_fallback() {
        // A viewport of height 4 puts the midpoint on the inline-code
        // paragraph; the code span is copied, not the surrounding prose.
        let markdown = parsed("Intro line.\n\nUse `std::io` for input.\n");
        let app = App::default();
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 4).expect("copy text"),
            "std::io"
        );
    }

    #[test]
    fn a_selected_link_takes_priority_over_code() {
        let mut markdown =
            parsed("See [the docs](https://example.com/docs).\n\n```rust\nfn main() {}\n```\n");
        markdown.select(0).expect("select link");
        let mut app = App::default();
        app.selected = true;
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "https://example.com/docs"
        );
    }

    // --- code block selection mode ------------------------------------------

    #[test]
    fn select_code_key_triggers_the_select_code_action() {
        // Use the configured key so the test tracks the real binding.
        let select_code = KEY_CONFIG.select_code;
        assert!(matches!(
            key_to_action(KeyCode::Char(select_code)),
            Action::SelectCode
        ));
    }

    #[test]
    fn num_code_items_counts_each_visible_block() {
        let markdown = parsed("```rust\nfn a() {}\n```\n\ntext\n\n```rust\nfn b() {}\n```\n");
        assert_eq!(markdown.num_code_items(false), 2);
    }

    #[test]
    fn select_code_block_focuses_the_requested_block() {
        let mut markdown = parsed("```rust\nfn a() {}\n```\n\ntext\n\n```rust\nfn b() {}\n```\n");
        // `y_offset` is only assigned during layout (the render loop calls
        // `set_scroll`), so lay the document out before reading offsets.
        markdown.set_scroll(0);
        let first = markdown
            .select_code_item(0, false)
            .expect("select first block");
        let second = markdown
            .select_code_item(1, false)
            .expect("select second block");

        // Blocks are cycled in document order, so the second sits below the first.
        assert!(second > first, "second block should be below the first");

        // Selecting the second block clears the focus on the first: exactly one
        // component is focused, and it is the second block.
        let focused: Vec<_> = markdown
            .components()
            .into_iter()
            .filter(|c| c.is_focused())
            .collect();
        assert_eq!(focused.len(), 1, "exactly one component should be focused");
        assert_eq!(code_block_text(focused[0]), "fn b() {}");
    }

    #[test]
    fn copy_text_is_the_selected_code_block() {
        let mut markdown = parsed("```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n");
        markdown
            .select_code_item(0, false)
            .expect("select code block");
        let mut app = App::default();
        app.code_selected = true;
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "fn main() {\n    println!(\"hi\");\n}"
        );
    }

    #[test]
    fn select_code_key_enters_code_selection_mode() {
        let mut markdown = parsed("```rust\nfn a() {}\n```\n");
        let mut app = App::default();
        app.mode = Mode::View;

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut watcher =
            notify::PollWatcher::new(tx, notify::Config::default()).expect("poll watcher");

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_code),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert!(app.code_selected, "should enter code selection mode");
        assert_eq!(app.code_select_index, 0);
        let focused: Vec<_> = markdown
            .components()
            .into_iter()
            .filter(|c| c.is_focused())
            .collect();
        assert_eq!(focused.len(), 1);
        assert_eq!(focused[0].kind(), TextNode::CodeBlock);
    }

    #[test]
    fn entering_code_mode_clears_a_link_selection() {
        let mut markdown =
            parsed("See [the docs](https://example.com/docs).\n\n```rust\nfn main() {}\n```\n");
        let mut app = App::default();
        app.mode = Mode::View;

        let (tx, _rx) = std::sync::mpsc::channel();
        let mut watcher =
            notify::PollWatcher::new(tx, notify::Config::default()).expect("poll watcher");

        // Enter link selection mode first.
        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_link),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.selected, "link mode should be active");

        // The selection modes are mutually exclusive: entering code mode drops
        // the link selection.
        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_code),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert!(!app.selected, "link selection should be cleared");
        assert!(app.code_selected, "code mode should be active");
    }

    // --- inline code selection -----------------------------------------------

    #[test]
    fn code_items_list_blocks_and_spans_in_document_order() {
        let mut markdown =
            parsed("Intro `one` text.\n\n```rust\nfn a() {}\n```\n\nMore `two` words.\n");
        markdown.set_scroll(0);
        assert_eq!(markdown.code_item_index_and_height(true).len(), 3);
        assert_eq!(markdown.code_item_index_and_height(false).len(), 1);
    }

    #[test]
    fn select_code_covers_inline_spans_and_blocks_in_document_order() {
        let mut markdown =
            parsed("Intro `one` text.\n\n```rust\nfn a() {}\n```\n\nMore `two two` words.\n");
        markdown.set_scroll(0);
        let mut app = App::default();
        app.mode = Mode::View;
        let x = KEY_CONFIG.select_code.to_string();

        press(&x, &mut app, &mut markdown, 20);
        assert!(app.code_selected);
        assert!(app.code_select_includes_inline);
        assert_eq!(app.code_select_index, 0);
        assert_eq!(markdown.selected_inline_code().as_deref(), Some("one"));

        press(&x, &mut app, &mut markdown, 20);
        assert_eq!(app.code_select_index, 1);
        assert!(markdown.selected_code_block().is_ok());
        assert_eq!(markdown.selected_inline_code(), None);

        press(&x, &mut app, &mut markdown, 20);
        assert_eq!(app.code_select_index, 2);
        assert_eq!(markdown.selected_inline_code().as_deref(), Some("two two"));
    }

    #[test]
    fn select_code_blocks_skips_inline_spans() {
        let mut markdown = parsed("Intro `one` text.\n\n```rust\nfn a() {}\n```\n");
        markdown.set_scroll(0);
        let mut app = App::default();
        app.mode = Mode::View;
        let blocks = KEY_CONFIG.select_code_blocks.to_string();

        press(&blocks, &mut app, &mut markdown, 20);
        assert!(!app.code_select_includes_inline);
        assert_eq!(app.code_select_index, 0);
        assert!(markdown.selected_code_block().is_ok());
        assert_eq!(markdown.selected_inline_code(), None);

        // There is nothing past the only block; the selection stays put.
        press(&blocks, &mut app, &mut markdown, 20);
        assert_eq!(app.code_select_index, 0);
    }

    #[test]
    fn switching_code_keys_restarts_at_the_nearest_item() {
        let mut markdown = parsed("```rust\nfn a() {}\n```\n\nMore `two` words.\n");
        markdown.set_scroll(0);
        let mut app = App::default();
        app.mode = Mode::View;
        let x = KEY_CONFIG.select_code.to_string();
        let blocks = KEY_CONFIG.select_code_blocks.to_string();

        // Scroll past the block so the inline span is the nearest item.
        app.vertical_scroll = markdown.code_item_index_and_height(true)[0].1 + 1;

        press(&x, &mut app, &mut markdown, 20);
        assert!(app.code_select_includes_inline);
        assert_eq!(app.code_select_index, 1);
        assert_eq!(markdown.selected_inline_code().as_deref(), Some("two"));

        // Switching to the blocks-only key restarts at the nearest block.
        press(&blocks, &mut app, &mut markdown, 20);
        assert!(!app.code_select_includes_inline);
        assert_eq!(app.code_select_index, 0);
        assert!(markdown.selected_code_block().is_ok());
        assert_eq!(markdown.selected_inline_code(), None);
    }

    #[test]
    fn down_advances_the_inline_code_selection() {
        let mut markdown = parsed("Intro `one` text.\n\n```rust\nfn a() {}\n```\n");
        markdown.set_scroll(0);
        let mut app = App::default();
        app.mode = Mode::View;
        let x = KEY_CONFIG.select_code.to_string();

        press(&x, &mut app, &mut markdown, 20);
        assert_eq!(app.code_select_index, 0);

        press(&KEY_CONFIG.down.to_string(), &mut app, &mut markdown, 20);
        assert_eq!(app.code_select_index, 1);
        assert!(markdown.selected_code_block().is_ok());
    }

    #[test]
    fn copy_text_is_the_selected_inline_span() {
        let mut markdown = parsed("Use `foo bar baz` now.\n");
        markdown.set_scroll(0);
        markdown.select_code_item(0, true).expect("select span");
        let mut app = App::default();
        app.code_selected = true;
        assert_eq!(
            selected_text_to_copy(&app, &markdown, 20).expect("copy text"),
            "foo bar baz"
        );
    }

    #[test]
    fn escape_clears_the_inline_span_selection() {
        let mut markdown = parsed("Intro `one` text.\n");
        markdown.set_scroll(0);
        let mut app = App::default();
        app.mode = Mode::View;
        let x = KEY_CONFIG.select_code.to_string();

        press(&x, &mut app, &mut markdown, 20);
        assert_eq!(markdown.selected_inline_code().as_deref(), Some("one"));

        press("⎋", &mut app, &mut markdown, 20);
        assert!(!app.code_selected);
        assert_eq!(markdown.selected_inline_code(), None);
        // The span's words are restored to their code kind.
        let para = markdown
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::Paragraph)
            .expect("paragraph");
        assert!(
            para.content()
                .iter()
                .flatten()
                .any(|word| word.kind() == WordType::Code)
        );
    }

    // --- horizontal scrolling -----------------------------------------------

    /// A document with one code block whose single line is wider than any
    /// plausible viewport, with that block already selected.
    fn wide_selected_code_block() -> (ComponentRoot, App) {
        let long_line = "x".repeat(100);
        let mut markdown = parsed(&format!("```rust\n{long_line}\n```\n"));
        markdown
            .select_code_item(0, false)
            .expect("select code block");
        let mut app = App::default();
        app.code_selected = true;
        app.set_width(50);
        (markdown, app)
    }

    /// The content width the renderer would compute for the selected block.
    fn selected_block_content_width(markdown: &ComponentRoot) -> u16 {
        markdown
            .selected_code_block()
            .expect("selected block")
            .meta_info()
            .iter()
            .find_map(|f| match f.kind() {
                WordType::MetaInfo(MetaData::LineLength(len)) => Some(len),
                _ => None,
            })
            .map_or(0, |len| len + 2)
    }

    #[test]
    fn scroll_code_block_horizontal_advances_and_clamps() {
        let (markdown, mut app) = wide_selected_code_block();
        let block = markdown.selected_code_block().expect("selected block");

        let max_scroll =
            selected_block_content_width(&markdown).saturating_sub(app.width().saturating_sub(3));
        assert!(
            max_scroll > HORIZONTAL_SCROLL_STEP,
            "the test block must be wider than the viewport"
        );

        scroll_code_block_horizontal(KeyCode::Right, &mut app, block);
        assert_eq!(app.horizontal_scroll, HORIZONTAL_SCROLL_STEP);

        // Scrolling far past the right edge clamps instead of running away.
        for _ in 0..200 {
            scroll_code_block_horizontal(KeyCode::Right, &mut app, block);
        }
        assert_eq!(app.horizontal_scroll, max_scroll);

        scroll_code_block_horizontal(KeyCode::Left, &mut app, block);
        assert_eq!(app.horizontal_scroll, max_scroll - HORIZONTAL_SCROLL_STEP);

        // Left from the left edge stays put.
        app.horizontal_scroll = 0;
        scroll_code_block_horizontal(KeyCode::Left, &mut app, block);
        assert_eq!(app.horizontal_scroll, 0);
    }

    #[test]
    fn arrow_keys_scroll_the_block_in_code_mode_instead_of_paging() {
        let long_line = "x".repeat(100);
        let mut markdown = parsed(&format!("```rust\n{long_line}\n```\n"));
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        let mut watcher = test_watcher();

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_code),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.code_selected);

        let scroll_before = app.vertical_scroll;
        handle_keyboard_input(
            KeyCode::Right,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert_eq!(app.horizontal_scroll, HORIZONTAL_SCROLL_STEP);
        assert_eq!(
            app.vertical_scroll, scroll_before,
            "arrows must not page vertically while a block is selected"
        );
    }

    #[test]
    fn a_selected_inline_span_is_not_counted_as_a_link() {
        let mut markdown = parsed("Intro `one` text.\n\nSee [the docs](https://example.com).\n");
        markdown.set_scroll(0);
        markdown.select_code_item(0, true).expect("select span");
        assert_eq!(markdown.link_index_and_height().len(), 1);
    }

    #[test]
    fn arrow_keys_still_page_vertically_outside_code_mode() {
        // A tall document so a page down actually moves the viewport.
        let text: String = (0..30).map(|i| format!("line {i}\n\n")).collect();
        let mut markdown = parsed(&text);
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        let scroll_before = app.vertical_scroll;
        handle_keyboard_input(
            KeyCode::Right,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert_eq!(
            app.horizontal_scroll, 0,
            "no sideways scroll outside code mode"
        );
        assert!(
            app.vertical_scroll > scroll_before,
            "Right should still page down outside code mode"
        );
    }

    #[test]
    fn leaving_code_mode_resets_the_horizontal_scroll() {
        let long_line = "x".repeat(100);
        let mut markdown = parsed(&format!("```rust\n{long_line}\n```\n"));
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        let mut watcher = test_watcher();

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_code),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        handle_keyboard_input(
            KeyCode::Right,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.horizontal_scroll > 0);

        // Escape exits code mode and rewinds the block.
        handle_keyboard_input(
            KeyCode::Esc,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(!app.code_selected);
        assert_eq!(app.horizontal_scroll, 0);
    }

    // --- global sideways scrolling via h/l -----------------------------------

    /// A tall, wide code block that fills the viewport: prominent (majority of
    /// the screen) and wider than the viewport, so `h`/`l` should scroll it in
    /// the global view.
    fn prominent_wide_code_block() -> (ComponentRoot, App) {
        let long_line = "x".repeat(100);
        let code: String = (0..30).map(|i| format!("line{i} {long_line}\n")).collect();
        let mut markdown = parsed(&format!("```rust\n{code}```\n"));
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        // The prominence check reads `y_offset`, which is only assigned during
        // layout, so lay the document out before sending keys.
        markdown.set_scroll(app.vertical_scroll);
        (markdown, app)
    }

    #[test]
    fn h_and_l_scroll_a_prominent_wide_code_block_in_the_global_view() {
        let (mut markdown, mut app) = prominent_wide_code_block();
        let mut watcher = test_watcher();

        // `l` scrolls the block right.
        handle_keyboard_input(
            KeyCode::Char('l'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert_eq!(
            app.horizontal_scroll, HORIZONTAL_SCROLL_STEP,
            "'l' should scroll the prominent block sideways"
        );
        assert!(
            app.horizontal_scroll_target.is_some(),
            "the scrolled block becomes the global target"
        );
        assert_eq!(
            app.vertical_scroll, 0,
            "'l' must not page vertically while scrolling a block"
        );

        // `h` scrolls it back to the left edge.
        handle_keyboard_input(
            KeyCode::Char('h'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert_eq!(app.horizontal_scroll, 0, "'h' should rewind the block");
    }

    #[test]
    fn h_and_l_do_nothing_when_there_is_no_code_block() {
        let text: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
        let mut markdown = parsed(&text);
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        markdown.set_scroll(app.vertical_scroll);
        let mut watcher = test_watcher();

        let scroll_before = app.vertical_scroll;
        handle_keyboard_input(
            KeyCode::Char('l'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert_eq!(
            app.horizontal_scroll, 0,
            "no sideways scroll without a code block"
        );
        assert_eq!(
            app.vertical_scroll, scroll_before,
            "'l' must not page vertically; half-page scrolling lives on 'p'"
        );
    }

    #[test]
    fn h_and_l_do_nothing_when_the_prominent_code_block_is_not_wide() {
        // A tall block (prominent) whose lines fit the viewport: there is nothing
        // to scroll sideways, so `l` stays a no-op instead of paging.
        let code: String = (0..30).map(|i| format!("line{i};\n")).collect();
        let mut markdown = parsed(&format!("```rust\n{code}```\n"));
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(80);
        markdown.set_scroll(app.vertical_scroll);
        let mut watcher = test_watcher();

        let scroll_before = app.vertical_scroll;
        handle_keyboard_input(
            KeyCode::Char('l'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert_eq!(
            app.horizontal_scroll, 0,
            "a narrow block has nothing to scroll sideways"
        );
        assert_eq!(
            app.vertical_scroll, scroll_before,
            "'l' must not page vertically over a narrow block"
        );
    }

    #[test]
    fn escape_clears_the_global_horizontal_scroll_target() {
        let long_line = "x".repeat(100);
        let code: String = (0..30).map(|i| format!("line{i} {long_line}\n")).collect();
        let mut markdown = parsed(&format!("intro line\n\n```rust\n{code}```\n"));
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        markdown.set_scroll(app.vertical_scroll);
        let mut watcher = test_watcher();

        handle_keyboard_input(
            KeyCode::Char('l'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.horizontal_scroll_target.is_some());
        assert!(app.horizontal_scroll > 0);

        // The active target keeps Escape from quitting the app, so it reaches
        // the clear-everything path that drops the target. This keeps the test
        // independent of the `escape_quits` config.
        handle_keyboard_input(
            KeyCode::Esc,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.horizontal_scroll_target.is_none());
        assert_eq!(app.horizontal_scroll, 0);
    }

    #[test]
    fn half_page_moved_off_h_and_l() {
        // A tall document so paging actually moves the viewport.
        let text: String = (0..40).map(|i| format!("line {i}\n\n")).collect();
        let mut markdown = parsed(&text);
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(50);
        markdown.set_scroll(app.vertical_scroll);
        let mut watcher = test_watcher();

        // Over plain text, `h`/`l` do not page.
        handle_keyboard_input(
            KeyCode::Char('l'),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert_eq!(app.vertical_scroll, 0, "'l' must not half-page down");

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.half_page_down),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.vertical_scroll > 0, "half-page down should move");

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.half_page_up),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert_eq!(app.vertical_scroll, 0, "half-page up should rewind");
    }

    // --- copy confirmation --------------------------------------------------

    #[test]
    fn a_short_copy_is_echoed_in_full() {
        let text = "https://example.com/docs";
        assert_eq!(
            copy_confirmation(text),
            format!("Copied to clipboard:\n\n{text}")
        );
    }

    #[test]
    fn a_long_multiline_copy_is_summarized_by_line_count() {
        // A code block larger than the echo limit is not dumped into the popup;
        // only its line count is reported.
        let text = (0..40)
            .map(|i| format!("line{i};"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.len() > COPY_ECHO_LIMIT);
        assert_eq!(copy_confirmation(&text), "Copied 40 lines to clipboard");
    }

    #[test]
    fn a_long_single_line_copy_is_summarized_by_character_count() {
        let text = "x".repeat(COPY_ECHO_LIMIT + 10);
        assert_eq!(
            copy_confirmation(&text),
            format!("Copied {} characters to clipboard", text.chars().count())
        );
    }

    // --- stale selection state ----------------------------------------------

    /// A document with one of each selectable thing: link, annotation, code
    /// block and details summary.
    const MIXED_DOCUMENT: &str = concat!(
        "See [the docs](https://example.com).\n\n",
        "{==result==}{>>check this<<}.\n\n",
        "```rust\nfn main() {}\n```\n\n",
        "<details>\n<summary>More</summary>\n\nBody.\n\n</details>\n",
    );

    fn test_watcher() -> notify::PollWatcher {
        let (tx, _rx) = std::sync::mpsc::channel();
        notify::PollWatcher::new(tx, notify::Config::default()).expect("poll watcher")
    }

    #[test]
    fn copying_a_selected_code_block_leaves_selection_mode() {
        let mut markdown = parsed(MIXED_DOCUMENT);
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_code),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(app.code_selected, "code mode should be active");

        // The clipboard write itself is not exercised; the exit that follows a
        // successful copy is.
        exit_code_selection(&mut app, &mut markdown);

        assert!(!app.code_selected, "copy should leave code-selection mode");
        assert!(
            !markdown.components().iter().any(|comp| comp.is_focused()),
            "the highlighted block should be deselected"
        );
    }

    #[test]
    fn entering_other_selection_modes_clears_code_selection() {
        for select_key in [
            KEY_CONFIG.select_link,
            KEY_CONFIG.select_link_alt,
            KEY_CONFIG.select_details,
            KEY_CONFIG.select_annotation,
        ] {
            let mut markdown = parsed(MIXED_DOCUMENT);
            let mut app = App::default();
            app.mode = Mode::View;
            let mut watcher = test_watcher();

            // Enter code selection mode, then a different selection mode.
            handle_keyboard_input(
                KeyCode::Char(KEY_CONFIG.select_code),
                &mut app,
                &mut markdown,
                &mut FileTree::default(),
                20,
                &mut watcher,
            );
            assert!(app.code_selected, "code mode should be active");
            handle_keyboard_input(
                KeyCode::Char(select_key),
                &mut app,
                &mut markdown,
                &mut FileTree::default(),
                20,
                &mut watcher,
            );

            assert!(
                !app.code_selected,
                "{select_key} mode should clear the code selection"
            );
        }
    }

    #[test]
    fn searching_does_not_leave_a_stale_link_selection() {
        let mut markdown = parsed("See [the docs](https://example.com) for docs.");
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        // Select a link, then run a search from the search box.
        markdown.select(0).expect("select link");
        app.selected = true;
        app.boxes = Boxes::Search;
        for c in "docs".chars() {
            app.search_box.insert(c);
        }
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        // The search deselects the document, so the app flags must not go
        // stale.
        assert!(!app.selected, "search should clear the link selection");

        // Pressing Enter again must not act on the unfocused document.
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
    }

    #[test]
    fn a_failed_internal_link_does_not_leave_a_stale_selection() {
        let mut markdown = parsed("See [the docs](#nonexistent-heading).");
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        markdown.select(0).expect("select link");
        app.selected = true;

        // The heading does not exist: an error is shown and the document
        // selection is dropped.
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert_eq!(app.boxes, Boxes::Error);
        assert!(!app.selected, "the failed link should drop the selection");

        // Dismiss the error and press Enter again: nothing is selected, so
        // this must be a no-op rather than a panic on the unfocused document.
        handle_keyboard_input(
            KeyCode::Esc,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
    }

    #[test]
    fn selecting_a_link_after_a_search_does_not_panic() {
        // A document with a searchable word but no links at all.
        let mut markdown = parsed("This text mentions foo but has no links.\n");
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        // Search for "foo", which marks it as a highlight (WordType::Selected).
        app.boxes = Boxes::Search;
        for c in "foo".chars() {
            app.search_box.insert(c);
        }
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        // Press the select-link key. Before the fix the search highlight was
        // counted as a link, `select` failed, and `app.selected` was left set
        // with nothing focused — a stale selection.
        handle_keyboard_input(
            KeyCode::Char(KEY_CONFIG.select_link),
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
        assert!(
            !app.selected,
            "a search highlight is not a link, so no selection should be active"
        );

        // Press Enter. Before the fix this panicked on the unfocused document;
        // now it just dismisses the "No links found" error box.
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );
    }

    #[test]
    fn folding_details_clamps_the_scroll_position() {
        // A tall `<details open>` body so folding removes many rows: the
        // document must stay taller than the scroll offset before the fold,
        // otherwise the clamp is not exercised.
        let body: String = (0..20).map(|i| format!("body line {i}\n\n")).collect();
        let doc = format!(
            "<details open>\n<summary>More</summary>\n\n{body}</details>\n\nAfter the block.\n"
        );
        let mut markdown = parsed(&doc);
        let mut app = App::default();
        app.mode = Mode::View;
        let mut watcher = test_watcher();

        markdown.select_details(0).expect("select details");
        app.details_selected = true;
        // Scroll near the bottom of the *unfolded* document.
        app.vertical_scroll = markdown.height().saturating_sub(10);

        // Folding removes the body, so the document shrinks; the scroll
        // position must be clamped to the new bounds, or the view lands past
        // the end and renders nothing.
        let height_before = markdown.height();
        handle_keyboard_input(
            KeyCode::Enter,
            &mut app,
            &mut markdown,
            &mut FileTree::default(),
            20,
            &mut watcher,
        );

        assert!(
            markdown.height() < height_before,
            "folding should shrink the document"
        );
        let max_scroll = markdown.height().saturating_sub(20 / 2);
        assert!(
            app.vertical_scroll <= max_scroll,
            "scroll {} exceeds the folded document's max {max_scroll}",
            app.vertical_scroll
        );
    }
}
