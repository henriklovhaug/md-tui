use std::{cmp, fs::read_to_string};

use crossterm::event::KeyCode;
use notify::{PollWatcher, Watcher};

use crate::{
    nodes::{
        root::{ComponentRoot, heading_at_offset},
        word::WordType,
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

                markdown.find_and_mark(query);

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

                // Clear any link selection first — the two modes are
                // mutually exclusive.
                app.selected = false;
                app.annotation_selected = false;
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
                        markdown.set_scroll(app.vertical_scroll);
                    }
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
                            markdown.deselect();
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

        markdown.find_and_mark("searchable");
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
}
