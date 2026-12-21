use std::{
    cmp, env,
    error::Error,
    fs::read_to_string,
    io::{self, IsTerminal, Read},
    panic,
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use md_tui::links::{HyperlinkBackend, LinkTerminal, SharedLinkRegions, shared_link_regions};
use md_tui::nodes::root::{Component, ComponentRoot, heading_at_offset};
use md_tui::nodes::textcomponent::TextNode;
use md_tui::pages::file_explorer::{FileTree, MdFile};
use md_tui::pages::markdown_renderer::render_text_component;
use md_tui::parser::parse_markdown;
use md_tui::resume::ResumeCache;
use md_tui::search::find_md_files_channel;
use md_tui::util::keys::KEY_CONFIG;
use md_tui::util::{self, App, Boxes, Mode, destruct_terminal, general::GENERAL_CONFIG};
use md_tui::{
    boxes::help_box::MARKDOWN_HELP_ROWS,
    event_handler::{KeyBoardAction, handle_keyboard_input, keep_placement},
    util::colors::color_config,
};

use crossterm::{
    cursor,
    event::{self, Event},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

use md_tui::util::themes::{ThemeChooser, ThemeMode};
use notify::{Config, PollWatcher, Watcher};
use ratatui::{
    Frame, Terminal,
    backend::CrosstermBackend,
    layout::Rect,
    style::{Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Clear, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState},
};
use ratatui_image::sliced::{SignedPosition, SlicedImage};

const EMPTY_FILE: &str = "";

fn main() -> Result<(), Box<dyn Error>> {
    // Set up panic handler. If not set up, the terminal will be left in a broken state if a panic
    // occurs
    panic::set_hook(Box::new(|panic_info| {
        destruct_terminal();
        better_panic::Settings::auto().create_panic_handler()(panic_info);
    }));

    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--help" || a == "-h") {
        print!("{}", help_text());
        std::process::exit(0);
    }
    if args
        .get(1)
        .is_some_and(|a| a == "--version" || a == "-V" || a == "-v")
    {
        println!("mdt {}", env!("CARGO_PKG_VERSION"));
        std::process::exit(0);
    }

    let link_regions = shared_link_regions();

    enable_raw_mode()?;
    let mut terminal = match setup_terminal(Rc::clone(&link_regions)) {
        Ok(terminal) => terminal,
        Err(err) => {
            // Undo the raw mode and alternate screen before giving up.
            let _ = restore_terminal();
            return Err(err.into());
        }
    };

    // create app and run it
    let tick_rate = Duration::from_millis(100);
    let app = App::default();
    let res = run_app(&mut terminal, app, tick_rate, link_regions);

    // Restore unconditionally: a failure in one step must not skip the other.
    let restore_err = restore_terminal();

    if let Err(err) = res {
        println!("{err:?}");
    }

    if let Some(err) = restore_err {
        return Err(err.into());
    }

    Ok(())
}

fn setup_terminal(link_regions: SharedLinkRegions) -> io::Result<LinkTerminal> {
    execute!(io::stdout(), EnterAlternateScreen)?;
    Terminal::new(HyperlinkBackend::new(
        CrosstermBackend::new(io::stdout()),
        link_regions,
    ))
}

/// Disables raw mode and leaves the alternate screen, running both steps even
/// if one fails; returns the first error, if any.
fn restore_terminal() -> Option<io::Error> {
    let mut err = None;
    if let Err(e) = disable_raw_mode() {
        err = Some(e);
    }
    if let Err(e) = execute!(io::stdout(), LeaveAlternateScreen) {
        err.get_or_insert(e);
    }
    err
}

fn help_text() -> String {
    format!(
        "\
mdt {version} — a terminal markdown viewer

Usage:
    mdt [FILE]           View a markdown file
    mdt                  Browse markdown files from the current directory
    cat FILE.md | mdt    View markdown piped from stdin

Options:
    -h, --help           Print this help
    -V, --version        Print version

Keys:
    j/k or ↓/↑           Scroll down/up            d/u or →/←   Page down/up
    p/P                  Half page down/up         g/G          Top/bottom of file
    <n>G                 Go to source line <n>     f or /       Search
    n/N                  Next/previous result      s/S          Select a link
    c                    Select annotation         D            Select <details>
    x/X                  Select code               K            Hover link target
    y                    Copy selection            <Enter>      Open/select/toggle
    Esc                  Back to normal mode       e            Edit in $EDITOR
    t                    File tree                 b            Back to previous file
    o                    Sort file tree            H            Heading navigator
    T                    Theme chooser             ?            Toggle help
    q                    Quit

Keys are configurable in ~/.config/mdt/config.toml.
Documentation: https://github.com/henriklovhaug/md-tui
",
        version = env!("CARGO_PKG_VERSION")
    )
}

fn run_app(
    terminal: &mut LinkTerminal,
    mut app: App,
    tick_rate: Duration,
    link_regions: SharedLinkRegions,
) -> io::Result<()> {
    let (f_tx, f_rx) = mpsc::channel::<Option<MdFile>>();

    thread::spawn(move || find_md_files_channel(f_tx.clone()));

    let mut last_tick = Instant::now();
    let mut last_position_save = Instant::now();
    let resume_cache = ResumeCache::new(
        GENERAL_CONFIG.remember_position,
        GENERAL_CONFIG.position_cache_ttl_minutes,
    );

    let (tx, rx) = mpsc::channel();

    let mut watcher = PollWatcher::new(
        tx,
        Config::default().with_poll_interval(Duration::from_secs(1)),
    )
    .unwrap();

    app.set_width(terminal.size()?.width.saturating_sub(1));
    let mut markdown = parse_markdown(None, EMPTY_FILE, app.width().saturating_sub(2));

    let potential_input = io::stdin();
    let mut stdin_buf = String::new();

    let args: Vec<String> = std::env::args().collect();
    if let Some(arg) = args.get(1) {
        if let Ok(file) = read_to_string(arg) {
            let path = std::path::Path::new(arg);
            let _ = watcher.watch(path, notify::RecursiveMode::NonRecursive);
            markdown = parse_markdown(Some(arg), &file, app.width().saturating_sub(2));
            app.mode = Mode::View;
        } else {
            app.message_box
                .set_message(format!("Could not open file {arg}"));
            app.boxes = Boxes::Error;
        }
    } else if !potential_input.is_terminal() {
        let _ = potential_input.lock().read_to_string(&mut stdin_buf);
        markdown = parse_markdown(None, &stdin_buf, app.width().saturating_sub(2));
        app.mode = Mode::View;
    }

    restore_position(&resume_cache, &markdown, &mut app, terminal.size()?.height);

    let mut file_tree = FileTree::default();
    let browse_dir = env::current_dir()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "(unknown directory)".to_string());
    let mut resize_anchor = None;
    let mut reflow_cache = md_tui::parser::ReflowCache::default();
    let mut pressed_a_key = false;

    loop {
        let height = terminal.size()?.height;

        for event in rx.try_iter() {
            if event.is_err() {
                continue;
            }
            let event = event.unwrap();

            if let notify::EventKind::Modify(_) = event.kind {
                // Watches are never removed, so a Modify event can arrive for any file
                // ever opened; only reload when it targets the file being viewed.
                if event_targets_file(&event.paths, markdown.file_name())
                    && let Some(name) = markdown.file_name().map(str::to_owned)
                    && let Ok(file) = read_to_string(&name)
                {
                    markdown = parse_markdown(Some(&name), &file, app.width().saturating_sub(2));
                    // Clear stale selections; the reloaded document has none.
                    app.selected = false;
                    app.details_selected = false;
                    app.annotation_selected = false;
                    app.code_selected = false;
                    // The reloaded layout may shift rows, so reset the
                    // sideways-scroll target keyed to a `y_offset`.
                    app.horizontal_scroll = 0;
                    app.horizontal_scroll_target = None;
                    app.vertical_scroll = cmp::min(
                        app.vertical_scroll,
                        markdown.height().saturating_sub(height / 2),
                    );
                    keep_placement(&mut app, &markdown, height);
                }

                break;
            }
        }
        if app.set_width(terminal.size()?.width.saturating_sub(1)) && app.mode == Mode::View {
            let text = if let Some(path) = markdown.file_name() {
                if let Ok(file) = read_to_string(path) {
                    file
                } else {
                    app.message_box
                        .set_message(format!("Could not open file {path:?}"));
                    app.boxes = Boxes::Error;
                    app.mode = Mode::FileTree;
                    continue;
                }
            } else {
                stdin_buf.clone()
            };
            reflow_markdown(
                &mut markdown,
                &text,
                app.width().saturating_sub(2),
                &mut app.vertical_scroll,
                height,
                &mut resize_anchor,
                &mut reflow_cache,
            );
            // The reflowed document has different components: clear selection
            // state so later keys can't act on a replaced one.
            app.selected = false;
            app.details_selected = false;
            app.annotation_selected = false;
            app.code_selected = false;
            app.horizontal_scroll = 0;
            app.horizontal_scroll_target = None;
            keep_placement(&mut app, &markdown, height);
        }

        markdown.set_scroll(app.vertical_scroll);
        app.help_box.set_mode(app.mode);

        let draw_frame = |f: &mut Frame| {
            // The regions belong to this frame; the backend reads them while
            // writing the diff.
            link_regions.borrow_mut().clear();
            match app.mode {
                Mode::View => {
                    render_markdown(f, &app, &mut markdown, &link_regions);
                }
                Mode::FileTree => {
                    if !file_tree.loaded() {
                        while let Ok(e) = f_rx.try_recv() {
                            match e {
                                Some(file) => {
                                    file_tree.add_file(file);
                                }
                                None => {
                                    file_tree = file_tree.clone().finish();
                                    break;
                                }
                            }
                        }
                    }
                    render_file_tree(
                        f,
                        &app,
                        file_tree.clone(),
                        &browse_dir,
                        GENERAL_CONFIG.file_tree_directory_header,
                    );
                }
            }
            if app.boxes == Boxes::Search {
                let (search_height, search_width) = app.search_box.dimensions();
                let search_area = Rect {
                    x: app.search_box.x(),
                    y: app.search_box.y(),
                    width: search_width,
                    height: search_height,
                };
                // Clear the search rows plus one row above and below, so
                // document text does not bleed through around the prompt.
                let cleared = Rect {
                    x: 0,
                    y: search_area.y.saturating_sub(1),
                    width: f.area().width,
                    height: cmp::min(
                        search_area.height + 2,
                        f.area()
                            .height
                            .saturating_sub(search_area.y.saturating_sub(1)),
                    ),
                };
                f.render_widget(Clear, cleared);
                f.render_widget(app.search_box.clone(), search_area);
            } else if app.boxes == Boxes::Error {
                let (error_height, error_width) = app.message_box.dimensions();
                let error_area = Rect {
                    x: app.width() / 2 - error_width / 2,
                    y: height / 2,
                    width: error_width,
                    height: error_height,
                };

                if app.width() > error_width {
                    f.render_widget(Clear, error_area);
                    f.render_widget(app.message_box.clone(), error_area);
                }
            } else if app.boxes == Boxes::LinkPreview {
                let (link_height, link_width) = app.link_box.dimensions();
                let link_area = centered_rect(f.area(), link_width, link_height);

                f.render_widget(Clear, link_area);
                f.render_widget(app.link_box.clone(), link_area);
            }
            if app.theme.open {
                render_theme_chooser(f, &app.theme, GENERAL_CONFIG.help_menu);
            }
            if app.headings_open {
                render_heading_popup(f, &app, &markdown, GENERAL_CONFIG.help_menu);
            }
        };
        // A key pressed with more input already queued, like an editor's `<line>G` and `k`s,
        // shows only the end state. Resizes and other events still draw at once.
        // Not Duration::ZERO: with crossterm's use-dev-tty, a zero poll never sees buffered keys.
        if !(pressed_a_key && event::poll(Duration::from_millis(1))?) {
            terminal.draw(draw_frame)?;
        }
        pressed_a_key = false;

        let timeout = tick_rate
            .checked_sub(last_tick.elapsed())
            .unwrap_or_else(|| Duration::from_secs(0));

        if event::poll(timeout)?
            && let Event::Key(key) = event::read()?
        {
            if key.kind != event::KeyEventKind::Press {
                continue;
            }
            pressed_a_key = true;
            let previous_view = app.mode == Mode::View;
            let previous_document = markdown.file_name().map(str::to_owned);
            let previous_source_line =
                markdown.source_line_at_scroll(app.vertical_scroll, app.position_height(height));
            match handle_keyboard_input(
                key.code,
                &mut app,
                &mut markdown,
                &mut file_tree,
                height,
                &mut watcher,
            ) {
                KeyBoardAction::Exit => {
                    if previous_view && let Some(path) = previous_document.as_deref() {
                        let _ = resume_cache.save(path, previous_source_line);
                    }
                    return Ok(());
                }
                KeyBoardAction::Continue => {
                    let document_changed = app.mode == Mode::View
                        && (!previous_view || markdown.file_name() != previous_document.as_deref());
                    if document_changed {
                        if previous_view && let Some(path) = previous_document.as_deref() {
                            let _ = resume_cache.save(path, previous_source_line);
                        }
                        restore_position(&resume_cache, &markdown, &mut app, height);
                    }
                }
                KeyBoardAction::Edit => {
                    if let Some(path) = markdown.file_name() {
                        let _ = resume_cache.save(path, previous_source_line);
                    }
                    // Read before the key: `e` ends a placement and its lead rows.
                    terminal.draw(|f| {
                        // This frame is not the document; stale link regions
                        // must not wrap its diff.
                        link_regions.borrow_mut().clear();
                        open_editor(f, &mut app, markdown.file_name(), previous_source_line);
                    })?;
                }
                KeyBoardAction::ThemeChanged => {
                    let text = markdown
                        .file_name()
                        .and_then(|path| read_to_string(path).ok())
                        .unwrap_or_else(|| stdin_buf.clone());
                    let name = markdown.file_name().map(str::to_owned);
                    if app.mode == Mode::View {
                        markdown =
                            parse_markdown(name.as_deref(), &text, app.width().saturating_sub(2));
                        keep_placement(&mut app, &markdown, height);
                        app.selected = false;
                        app.details_selected = false;
                        app.annotation_selected = false;
                        app.code_selected = false;
                    }
                }
            }
        }
        if last_tick.elapsed() >= tick_rate {
            last_tick = Instant::now();
        }
        if last_position_save.elapsed() >= Duration::from_secs(5) {
            if app.mode == Mode::View
                && let Some(path) = markdown.file_name()
            {
                let source_line = markdown
                    .source_line_at_scroll(app.vertical_scroll, app.position_height(height));
                let _ = resume_cache.save(path, source_line);
            }
            last_position_save = Instant::now();
        }
    }
}

fn render_heading_popup(f: &mut Frame, app: &App, markdown: &ComponentRoot, show_help: bool) {
    let headings = markdown.headings();
    if headings.is_empty() {
        return;
    }
    let screen = f.area();
    // Borders and the current section, plus the key hints when help is enabled.
    let chrome: u16 = if show_help { 4 } else { 3 };
    let width = screen.width.saturating_sub(2).min(88);
    let rows = u16::try_from(headings.len()).unwrap_or(u16::MAX);
    let height = screen
        .height
        .saturating_sub(2)
        .min(22)
        .min(rows.saturating_add(chrome));
    if width < 24 || height <= chrome {
        return;
    }
    let area = Rect::new(
        (screen.width - width) / 2,
        (screen.height - height) / 2,
        width,
        height,
    );
    let visible = usize::from(height - chrome);
    let selected = app.heading_index.min(headings.len() - 1);
    let first = selected
        .saturating_sub(visible / 2)
        .min(headings.len().saturating_sub(visible));
    let current = heading_at_offset(&headings, app.vertical_scroll);
    let current_title = current.map_or("Before first heading", |index| {
        headings[index].title.as_str()
    });
    let mut lines = vec![Line::from(format!(
        " Viewing: {current_title}  ({}/{})",
        current.map_or(0, |index| index + 1),
        headings.len()
    ))];
    for (index, heading) in headings.iter().enumerate().skip(first).take(visible) {
        let cursor = if index == selected { '>' } else { ' ' };
        let location = if Some(index) == current { '*' } else { ' ' };
        let indent = "  ".repeat(usize::from(heading.level.saturating_sub(1)));
        let line = Line::from(format!(" {cursor}{location} {indent}{}", heading.title));
        lines.push(if index == selected {
            line.reversed()
        } else {
            line
        });
    }
    if show_help {
        lines.push(Line::from(format!(
            " {}/{}  {}/{}: move  Enter: jump  Esc/q: close  *: current",
            selected + 1,
            headings.len(),
            KEY_CONFIG.down,
            KEY_CONFIG.up
        )));
    }
    let panel = Paragraph::new(Text::from(lines))
        .block(Block::default().title(" Headings ").borders(Borders::ALL))
        .style(
            Style::default()
                .fg(color_config().help_fg_color)
                .bg(color_config().help_bg_color),
        );
    f.render_widget(Clear, area);
    f.render_widget(panel, area);
}

fn render_theme_chooser(f: &mut Frame, chooser: &ThemeChooser, show_help: bool) {
    let screen = f.area();
    let names = chooser.names();
    let show_help = show_help && screen.width >= 54;
    let width = screen
        .width
        .saturating_sub(2)
        .min(if show_help { 76 } else { 38 });
    let height = screen
        .height
        .saturating_sub(2)
        .min(18)
        .min(names.len() as u16 + 8);
    if width < 24 || height < 8 {
        return;
    }
    let area = Rect::new(
        (screen.width - width) / 2,
        (screen.height - height) / 2,
        width,
        height,
    );
    let colors = color_config();
    let panel_style = Style::default()
        .fg(colors.help_fg_color)
        .bg(colors.help_bg_color);
    let panel = Block::default()
        .title(" Themes ")
        .borders(Borders::ALL)
        .style(panel_style);
    let inner = panel.inner(area);
    let visible = usize::from(inner.height.saturating_sub(4)).max(1);
    let start = chooser.selected.saturating_sub(visible - 1);
    let mut theme_lines = vec![
        Line::from(format!(" Active: {}", chooser.active)),
        Line::from(""),
    ];
    for (index, name) in names.iter().enumerate().skip(start).take(visible) {
        let marker = if index == chooser.selected { ">" } else { " " };
        let active = if name == &chooser.active { " *" } else { "" };
        let line = Line::from(format!(" {marker} {name}{active}"));
        theme_lines.push(if index == chooser.selected {
            line.reversed()
        } else {
            line
        });
    }
    if !chooser.status.is_empty() {
        theme_lines.push(Line::from(Span::styled(
            format!(" {}", chooser.status),
            Style::default().fg(colors.help_title_color),
        )));
    }

    f.render_widget(Clear, area);
    f.render_widget(panel, area);
    if show_help {
        let gap = 2;
        let left_width = inner.width.saturating_sub(gap) / 2;
        let left = Rect::new(inner.x, inner.y, left_width, inner.height);
        let right = Rect::new(
            inner.x + left_width + gap,
            inner.y,
            inner.width.saturating_sub(left_width + gap),
            inner.height,
        );
        f.render_widget(
            Paragraph::new(Text::from(theme_lines)).style(panel_style),
            left,
        );
        f.render_widget(
            Paragraph::new(Text::from(theme_help_lines(chooser))).style(panel_style),
            right,
        );
    } else {
        append_theme_prompt(&mut theme_lines, chooser);
        f.render_widget(
            Paragraph::new(Text::from(theme_lines)).style(panel_style),
            inner,
        );
    }
}

fn theme_help_lines(chooser: &ThemeChooser) -> Vec<Line<'static>> {
    let mut lines = match chooser.mode {
        ThemeMode::Browse => vec![
            Line::from("Keys"),
            Line::from("j/k or ↑/↓  select"),
            Line::from("Enter       apply"),
            Line::from("s           save current"),
            Line::from("x           delete saved"),
            Line::from("Esc/q       close"),
        ],
        ThemeMode::SaveName => vec![
            Line::from("Save theme"),
            Line::from("Enter       save"),
            Line::from("Esc         cancel"),
            Line::from("Backspace   delete"),
            Line::from(""),
            Line::from(format!("Name: {}_", chooser.input)),
        ],
        ThemeMode::ConfirmDelete => vec![
            Line::from("Delete selected theme?"),
            Line::from("y           confirm"),
            Line::from("Any key     cancel"),
        ],
    };
    lines.extend([
        Line::from(""),
        Line::from("Edit colors:"),
        Line::from("~/.config/mdt/config.toml"),
        Line::from("~/.config/mdt/themes/<name>.json"),
    ]);
    lines
}

fn append_theme_prompt(lines: &mut Vec<Line<'static>>, chooser: &ThemeChooser) {
    match chooser.mode {
        ThemeMode::Browse => {}
        ThemeMode::SaveName => {
            lines.push(Line::from(""));
            lines.push(Line::from(format!(" Name: {}_", chooser.input)));
        }
        ThemeMode::ConfirmDelete => {
            lines.push(Line::from(""));
            lines.push(Line::from(" Delete selected theme?"));
        }
    }
}

/// The row at the top of the view when a run of width changes began, and the
/// one the last change left there.
struct ResizeAnchor {
    document: Option<String>,
    top: md_tui::nodes::root::RowPosition,
    shown: md_tui::nodes::root::RowPosition,
}

/// Re-wrap the document and keep the row at the top of the view there. Each
/// change in a run maps from where the run began, so the view does not drift.
fn reflow_markdown(
    markdown: &mut ComponentRoot,
    text: &str,
    width: u16,
    scroll: &mut u16,
    viewport_height: u16,
    anchor: &mut Option<ResizeAnchor>,
    cache: &mut md_tui::parser::ReflowCache,
) {
    let document = markdown.file_name().map(str::to_owned);
    let shown = markdown.position_of_row(*scroll);
    // Scrolling, a reload or a fold above the view puts another row at the top and ends the run
    let top = match anchor.take() {
        Some(anchor) if anchor.document == document && Some(anchor.shown) == shown => {
            Some(anchor.top)
        }
        _ => shown,
    };
    let blocks = markdown.children().len();
    *markdown = md_tui::parser::reflow_document(document.as_deref(), text, width, cache);
    // The blocks only line up if the file did not change in between
    let row = top
        .filter(|_| markdown.children().len() == blocks)
        .and_then(|top| markdown.row_of_position(top));
    *scroll = row
        .unwrap_or(*scroll)
        .min(markdown.height().saturating_sub(viewport_height / 2));
    *anchor = row
        .and(top)
        .zip(markdown.position_of_row(*scroll))
        .map(|(top, shown)| ResizeAnchor {
            document,
            top,
            shown,
        });
}

fn restore_position(
    cache: &ResumeCache,
    markdown: &ComponentRoot,
    app: &mut App,
    viewport_height: u16,
) {
    if let Some(source_line) = markdown.file_name().and_then(|path| cache.load(path)) {
        app.vertical_scroll = markdown.scroll_for_source_line(source_line, viewport_height);
    }
}

fn render_file_tree(
    f: &mut Frame,
    app: &App,
    file_tree: FileTree,
    browse_dir: &str,
    show_header: bool,
) {
    let size = f.area();
    let x = match GENERAL_CONFIG.centering {
        util::general::Centering::Left => 2,
        util::general::Centering::Center => {
            cmp::max((size.width / 2).saturating_sub(GENERAL_CONFIG.width / 2), 2)
        }
        util::general::Centering::Right => {
            cmp::max(size.width.saturating_sub(GENERAL_CONFIG.width + 2), 2)
        }
    };
    let header_height = u16::from(show_header);
    let area = Rect {
        x,
        width: app.width().saturating_sub(3),
        y: header_height,
        height: size.height.saturating_sub(header_height),
    };
    if show_header {
        render_path_header(f, x, area.width, &format!("Directory: {browse_dir}"));
    }
    let page_count_row = area.y + file_tree.height(area.height) as u16 + 2;
    f.render_widget(file_tree, area);

    if GENERAL_CONFIG.help_menu {
        let area = if app.help_box.expanded() {
            Rect {
                x: x + 2,
                y: size.height.saturating_sub(14),
                height: cmp::min(11, size.height),
                width: app.width().saturating_sub(5),
            }
        } else {
            // Where a document has it, unless the page count is there.
            let y = size.height.saturating_sub(3);
            Rect {
                x: x + 2,
                y: if y == page_count_row { y + 1 } else { y },
                height: cmp::min(1, size.height),
                width: app.width().saturating_sub(5),
            }
        };
        f.render_widget(Clear, area);
        f.render_widget(app.help_box, area);
    }
}

fn render_path_header(f: &mut Frame, x: u16, width: u16, label: &str) {
    let header = Paragraph::new(Line::from(format!(" {label}"))).style(
        Style::default()
            .fg(color_config().help_fg_color)
            .bg(color_config().help_bg_color)
            .add_modifier(Modifier::DIM),
    );
    f.render_widget(header, Rect::new(x, 0, width, 1));
}

fn help_background_area(document_area: Rect, screen_height: u16, expanded: bool) -> Rect {
    // When expanded: one row above the keys for the annotation status, one below them.
    let height = if expanded { MARKDOWN_HELP_ROWS + 2 } else { 3 };
    Rect {
        y: screen_height.saturating_sub(height + 1),
        height: cmp::min(height, screen_height),
        x: document_area.x,
        width: document_area.width,
    }
}

/// A rectangle of `width`/`height` centered in `container`; saturates so an
/// oversized widget clamps to the container's origin instead of panicking.
fn centered_rect(container: Rect, width: u16, height: u16) -> Rect {
    Rect {
        x: container.x + (container.width / 2).saturating_sub(width / 2),
        y: container.y + (container.height / 2).saturating_sub(height / 2),
        width,
        height,
    }
}

/// True when a filesystem event includes the currently open file; watches are
/// never removed, so events arrive for every file ever opened.
fn event_targets_file(paths: &[std::path::PathBuf], open_file: Option<&str>) -> bool {
    let Some(open_file) = open_file else {
        return false;
    };
    paths
        .iter()
        .any(|path| path == std::path::Path::new(open_file))
}

fn render_markdown(
    f: &mut Frame,
    app: &App,
    markdown: &mut ComponentRoot,
    link_regions: &SharedLinkRegions,
) {
    let size = f.area();

    let x = match GENERAL_CONFIG.centering {
        util::general::Centering::Left => 2,
        util::general::Centering::Center => {
            let x = (size.width / 2).saturating_sub(GENERAL_CONFIG.width / 2);

            if x > 2 { x } else { 2 }
        }
        util::general::Centering::Right => {
            let x = size.width.saturating_sub(GENERAL_CONFIG.width + 2);
            if x > 2 { x } else { 2 }
        }
    };

    let header_height = u16::from(GENERAL_CONFIG.document_header && markdown.file_name().is_some());
    let area = Rect {
        width: cmp::min(app.width().saturating_sub(3), size.width.saturating_sub(1)),
        height: GENERAL_CONFIG.document_height(size.height, markdown.file_name().is_some()),
        x,
        y: header_height,
    };
    // A placed line near the document's top pushes the text, not the scrollbar, down.
    let lead = app.lead().min(area.height);
    let text_area = Rect {
        y: area.y + lead,
        height: area.height - lead,
        ..area
    };

    if let Some(file_name) = markdown
        .file_name()
        .filter(|_| GENERAL_CONFIG.document_header)
    {
        let header_path = document_header_path(file_name, GENERAL_CONFIG.document_header_full_path);
        render_path_header(f, x, area.width, &header_path);
    }

    // In a selection mode the sideways-scroll offset belongs to the focused
    // block; in the global view it belongs to the block `h`/`l` last targeted.
    let selection_active =
        app.selected || app.details_selected || app.annotation_selected || app.code_selected;

    let mut regions = link_regions.borrow_mut();
    for child in markdown.children_mut() {
        match child {
            Component::TextComponent(comp) => {
                // Only the block being scrolled sideways uses the horizontal
                // scroll offset; clear it on every other block so a stale offset
                // can't linger.
                if matches!(comp.kind_ref(), TextNode::CodeBlock) {
                    let scrolled = if selection_active {
                        comp.is_focused()
                    } else {
                        app.horizontal_scroll_target == Some(comp.y_offset())
                    };
                    comp.set_h_scroll(if scrolled { app.horizontal_scroll } else { 0 });
                }
                if comp.is_hidden() {
                    continue;
                }
                if comp.y_offset().saturating_sub(comp.scroll_offset()) >= text_area.height
                    || (comp.y_offset() + comp.height()).saturating_sub(comp.scroll_offset()) == 0
                {
                    continue;
                }

                render_text_component(comp, text_area, f.buffer_mut(), &mut regions);
            }
            Component::Image(img) => {
                if img.y_offset().saturating_sub(img.scroll_offset()) >= text_area.height
                    || (img.y_offset() + img.height()).saturating_sub(img.scroll_offset()) == 0
                {
                    continue;
                }

                let y = i32::from(img.y_offset()) - i32::from(img.scroll_offset());
                let y = y.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
                if let Some(image) = img.image() {
                    let position = SignedPosition::from((0, y));
                    f.render_widget(SlicedImage::new(image, position), text_area);
                }
            }
        }
    }

    if GENERAL_CONFIG.scrollbar && markdown.height() > area.height {
        // Draw beside the document viewport. Drawing at `area.right() - 1`
        // overwrites content that legitimately occupies its final column.
        let scrollbar_area = Rect::new(area.right(), area.y, 1, area.height);
        let scrollbar_color = color_config().scrollbar_color;
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("┃")
            .track_style(
                Style::default()
                    .fg(scrollbar_color)
                    .add_modifier(Modifier::DIM),
            )
            .thumb_style(Style::default().fg(scrollbar_color));
        let mut scrollbar_state = scrollbar_state(
            markdown.height(),
            size.height,
            area.height,
            app.vertical_scroll,
        );
        f.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
    }

    // Render a block at the bottom to show the current mode
    let block = Block::default().bg(color_config().help_bg_color);
    let area = help_background_area(area, size.height, app.help_box.expanded());

    if GENERAL_CONFIG.help_menu {
        f.render_widget(Clear, area);
        f.render_widget(block, area);
    }

    if app.annotation_selected && app.help_box.expanded() {
        let status_area = Rect::new(x, area.y, area.width, 1);
        let status = Paragraph::new(
            " ANNOTATION MODE  j/n/\u{2193} next  k/N/\u{2191} previous  Enter comment  Esc/q normal",
        )
        .style(
            Style::default()
                .fg(color_config().help_fg_color)
                .bg(color_config().help_bg_color),
        );
        f.render_widget(status, status_area);
    }

    let area = if app.help_box.expanded() {
        Rect {
            x: x + 2,
            y: size.height.saturating_sub(MARKDOWN_HELP_ROWS + 2),
            height: cmp::min(MARKDOWN_HELP_ROWS, size.height),
            width: app.width().saturating_sub(5),
        }
    } else {
        Rect {
            x: x + 2,
            y: size.height.saturating_sub(3),
            height: cmp::min(3, size.height),
            width: app.width().saturating_sub(5),
        }
    };

    if app.boxes != Boxes::Search && GENERAL_CONFIG.help_menu {
        f.render_widget(app.help_box, area);
    }
}

fn document_header_path(file_name: &str, full_path: bool) -> String {
    if !full_path {
        return file_name.to_owned();
    }
    std::path::absolute(file_name)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| file_name.to_owned())
}

fn scrollbar_state(
    document_height: u16,
    terminal_height: u16,
    viewport_height: u16,
    position: u16,
) -> ScrollbarState {
    let max_scroll = document_height.saturating_sub(terminal_height / 2);
    ScrollbarState::new(usize::from(max_scroll) + 1)
        .position(usize::from(position.min(max_scroll)))
        .viewport_content_length(viewport_height.into())
}

fn open_editor(f: &mut Frame, app: &mut App, file_name: Option<&str>, source_line: usize) {
    let editor = if let Ok(editor) = env::var("EDITOR") {
        editor
    } else {
        app.message_box
            .set_message("No editor found. Please set the EDITOR environment variable".to_owned());
        app.boxes = Boxes::Error;
        return;
    };

    let file_name = if let Some(file_name) = file_name {
        file_name
    } else {
        app.message_box
            .set_message("No file found to open in editor".to_owned());
        app.boxes = Boxes::Error;
        return;
    };

    // EDITOR may carry arguments (e.g. "code -w").
    let mut parts = editor.split_whitespace();
    let Some(program) = parts.next() else {
        app.message_box
            .set_message("EDITOR is set but empty".to_owned());
        app.boxes = Boxes::Error;
        return;
    };

    disable_raw_mode().unwrap();
    execute!(io::stdout(), LeaveAlternateScreen).unwrap();
    execute!(io::stdout(), cursor::Show).unwrap();

    // Report spawn failures via the error box instead of panicking.
    match std::process::Command::new(program)
        .args(parts)
        .arg(format!("+{source_line}"))
        .arg(file_name)
        .spawn()
    {
        Ok(mut child) => {
            let _ = child.wait();
        }
        Err(err) => {
            app.message_box
                .set_message(format!("Failed to open editor: {err}"));
            app.boxes = Boxes::Error;
        }
    }

    enable_raw_mode().expect("Failed to enable raw mode");
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen).unwrap();

    if app.boxes != Boxes::Error {
        app.boxes = Boxes::None;
    }
    f.render_widget(Clear, f.area());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyCode;
    use ratatui::{Terminal, backend::TestBackend, widgets::Widget};

    fn buffer_rows(terminal: &Terminal<TestBackend>) -> Vec<String> {
        let area = terminal.backend().buffer().area;
        (0..area.height)
            .map(|row| {
                (0..area.width)
                    .map(|column| terminal.backend().buffer()[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    /// Types `keys` in the document view and returns the view and its drawn rows.
    fn view_after(text: &str, keys: &str, height: u16) -> (App, ComponentRoot, Vec<String>) {
        let mut markdown = parse_markdown(None, text, 58);
        let mut app = App::default();
        app.mode = Mode::View;
        app.set_width(60);
        let mut tree = FileTree::default();
        let mut watcher = PollWatcher::new(|_| {}, Config::default()).unwrap();
        for c in keys.chars() {
            md_tui::event_handler::handle_keyboard_input(
                KeyCode::Char(c),
                &mut app,
                &mut markdown,
                &mut tree,
                height,
                &mut watcher,
            );
        }
        markdown.set_scroll(app.vertical_scroll);
        let mut terminal = Terminal::new(TestBackend::new(60, height)).expect("test terminal");
        let link_regions = md_tui::links::shared_link_regions();
        terminal
            .draw(|frame| render_markdown(frame, &app, &mut markdown, &link_regions))
            .expect("draw document");
        let rows = buffer_rows(&terminal);
        (app, markdown, rows)
    }

    #[test]
    fn up_never_pushes_a_placed_line_out_of_the_document_area() {
        let text = "# Title\n\nOne\ntwo\nthree\n\nFour\n\nFive\n\nSix\n\nSeven\n";
        let (_, _, rows) = view_after(text, &format!("7G{}", "k".repeat(30)), 12);
        assert!(rows.iter().any(|row| row.contains("Four")), "{rows:#?}");
    }

    #[test]
    fn up_after_a_counted_bottom_lowers_the_line_past_the_top_of_the_document() {
        let text = "# Title\n\nOne\ntwo\nthree\n\nFour\n\nFive\n\nSix\n\nSeven\n";
        let (app, markdown, rows) = view_after(text, "7Gkkkkkk", 12);
        let row_of_four = rows.iter().position(|row| row.contains("Four"));
        assert_eq!(row_of_four, Some(6), "{rows:#?}");

        // The line in the screen's middle row is the one saved and opened in the editor.
        let middle = markdown.source_line_at_scroll(app.vertical_scroll, app.position_height(12));
        assert_eq!(middle, 7);
    }

    #[test]
    fn single_heading_popup_shows_current_location_and_selection() {
        let markdown = parse_markdown(None, "# Only heading\n\nBody.\n", 50);
        let mut app = App::default();
        app.headings_open = true;
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).expect("test terminal");
        terminal
            .draw(|frame| render_heading_popup(frame, &app, &markdown, true))
            .expect("draw heading popup");
        let buffer = terminal.backend().buffer();
        let output = (0..12)
            .map(|row| {
                (0..60)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(output.contains("Headings"), "{output}");
        assert!(output.contains("Viewing: Only heading"), "{output}");
        assert!(output.contains(">* Only heading"), "{output}");
        assert!(output.contains("Enter: jump"), "{output}");
    }

    #[test]
    fn heading_popup_key_hints_follow_the_help_menu_setting() {
        let markdown = parse_markdown(None, "# Only heading\n\nBody.\n", 50);
        let mut app = App::default();
        app.headings_open = true;
        let mut terminal = Terminal::new(TestBackend::new(60, 12)).expect("test terminal");
        terminal
            .draw(|frame| render_heading_popup(frame, &app, &markdown, false))
            .expect("draw heading popup");
        let output = buffer_rows(&terminal).join("\n");
        assert!(output.contains("Viewing: Only heading"), "{output}");
        assert!(output.contains(">* Only heading"), "{output}");
        assert!(!output.contains("Enter: jump"), "{output}");
    }

    #[test]
    fn theme_help_uses_the_right_side_when_enabled() {
        let chooser = ThemeChooser::default();
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).expect("test terminal");
        terminal
            .draw(|frame| render_theme_chooser(frame, &chooser, true))
            .expect("draw theme chooser");
        let rows = buffer_rows(&terminal);
        let theme_x = rows
            .iter()
            .find_map(|row| row.find("Match terminal"))
            .expect("theme name");
        let help_x = rows
            .iter()
            .find_map(|row| row.find("j/k or"))
            .expect("key help");
        assert!(help_x > theme_x, "{rows:?}");
    }

    #[test]
    fn theme_help_is_removed_when_help_menu_is_disabled() {
        let chooser = ThemeChooser::default();
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).expect("test terminal");
        terminal
            .draw(|frame| render_theme_chooser(frame, &chooser, false))
            .expect("draw theme chooser");
        let output = buffer_rows(&terminal).join("\n");
        assert!(output.contains("Match terminal"), "{output}");
        assert!(!output.contains("j/k or"), "{output}");
        assert!(!output.contains("Edit colors:"), "{output}");
    }

    #[test]
    fn document_header_can_show_relative_or_absolute_path() {
        let relative = "notes/example.md";
        assert_eq!(document_header_path(relative, false), relative);
        let full = document_header_path(relative, true);
        assert!(std::path::Path::new(&full).is_absolute());
        assert!(full.ends_with("/notes/example.md"), "{full}");

        let absolute = "/tmp/example.md";
        assert_eq!(document_header_path(absolute, true), absolute);
    }

    #[test]
    fn file_tree_directory_header_does_not_cover_first_file() {
        let mut tree = FileTree::new();
        tree.add_file(MdFile::new("./one.md".to_string(), "one.md".to_string()));
        let mut app = App::default();
        app.set_width(59);
        let mut terminal = Terminal::new(TestBackend::new(60, 30)).expect("test terminal");
        terminal
            .draw(|frame| render_file_tree(frame, &app, tree, "/project", true))
            .expect("draw file tree");
        let buffer = terminal.backend().buffer();
        let rows = (0..30)
            .map(|row| {
                (0..60)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>();
        assert!(rows[0].contains("Directory: /project"), "{rows:?}");
        assert!(
            rows.iter().skip(1).any(|row| row.contains("one.md")),
            "{rows:?}"
        );
    }

    #[test]
    fn file_tree_directory_header_can_be_disabled() {
        let mut tree = FileTree::new();
        tree.add_file(MdFile::new("./one.md".to_string(), "one.md".to_string()));
        let mut app = App::default();
        app.set_width(59);
        let mut terminal = Terminal::new(TestBackend::new(60, 30)).expect("test terminal");
        terminal
            .draw(|frame| render_file_tree(frame, &app, tree, "/project", false))
            .expect("draw file tree");
        let buffer = terminal.backend().buffer();
        let first_row = (0..60)
            .map(|column| buffer[(column, 0)].symbol())
            .collect::<String>();
        assert!(!first_row.contains("Directory:"), "{first_row}");
    }

    #[test]
    fn closed_file_tree_help_leaves_the_files_and_page_count_visible() {
        // 26 and 27 rows put the page count on the row the closed help would take.
        for (height, show_header) in [
            (24, false),
            (26, false),
            (27, true),
            (40, false),
            (60, true),
        ] {
            let mut tree = FileTree::new();
            for index in 0..60 {
                let name = format!("f{index:02}.md");
                tree.add_file(MdFile::new(format!("./{name}"), name));
            }
            let tree_height = height - u16::from(show_header);
            let files_on_page = tree.height(tree_height) / 3;
            let mut app = App::default();
            app.set_width(59);
            let mut terminal = Terminal::new(TestBackend::new(60, height)).expect("test terminal");
            terminal
                .draw(|frame| render_file_tree(frame, &app, tree, "/project", show_header))
                .expect("draw file tree");

            let output = buffer_rows(&terminal).join("\n");
            for index in 0..files_on_page {
                assert!(output.contains(&format!("./f{index:02}.md")), "{output}");
            }
            assert!(output.contains("1/"), "{output}");
            // The collapsed help hint is only drawn when the help menu is enabled.
            if GENERAL_CONFIG.help_menu {
                assert!(output.contains("? - Help"), "{output}");
            }
        }
    }

    #[test]
    fn help_background_clears_the_last_document_column() {
        let screen = Rect::new(0, 0, 8, 6);
        let document = Rect::new(2, 0, 5, 6);

        for (expanded, row) in [(true, 1), (false, 3)] {
            let mut buffer = ratatui::buffer::Buffer::empty(screen);
            buffer[(6, row)].set_symbol("Z");
            buffer[(7, row)].set_symbol("│");

            Clear.render(
                help_background_area(document, screen.height, expanded),
                &mut buffer,
            );

            assert_eq!(buffer[(6, row)].symbol(), " ");
            assert_eq!(buffer[(7, row)].symbol(), "│");
        }
    }

    #[test]
    fn centered_rect_centers_within_its_container() {
        let screen = Rect::new(0, 0, 100, 30);
        let area = centered_rect(screen, 50, 10);
        assert_eq!(area, Rect::new(25, 10, 50, 10));

        let offset = Rect::new(10, 5, 100, 30);
        assert_eq!(centered_rect(offset, 20, 4), Rect::new(50, 18, 20, 4));
    }

    #[test]
    fn centered_rect_does_not_panic_when_widget_is_larger_than_container() {
        let screen = Rect::new(0, 0, 10, 5);
        // Oversized widget clamps to the container's origin.
        let area = centered_rect(screen, 100, 100);
        assert_eq!(area.x, 0);
        assert_eq!(area.y, 0);
    }

    #[test]
    fn event_targets_file_matches_only_the_open_file() {
        use std::path::PathBuf;

        let paths = vec![PathBuf::from("docs/readme.md")];
        assert!(event_targets_file(&paths, Some("docs/readme.md")));
        assert!(!event_targets_file(&paths, Some("docs/other.md")));
        assert!(!event_targets_file(&paths, None));
        assert!(!event_targets_file(&[], Some("docs/readme.md")));
    }

    #[test]
    fn scrollbar_does_not_overwrite_the_document_last_column() {
        let buffer_area = Rect::new(0, 0, 6, 2);
        let document_area = Rect::new(0, 0, 5, 2);
        let scrollbar_area = Rect::new(document_area.right(), 0, 1, 2);
        let mut buffer = ratatui::buffer::Buffer::empty(buffer_area);

        Paragraph::new("ABCDE").render(document_area, &mut buffer);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("┃");
        let mut state = scrollbar_state(20, 4, 2, 0);
        ratatui::widgets::StatefulWidget::render(
            scrollbar,
            scrollbar_area,
            &mut buffer,
            &mut state,
        );

        assert_eq!(buffer[(4, 0)].symbol(), "E");
        assert!(matches!(buffer[(5, 0)].symbol(), "│" | "┃"));
    }

    #[test]
    fn scrollbar_reaches_its_final_position_at_document_end() {
        let area = Rect::new(0, 0, 1, 10);
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .begin_symbol(None)
            .end_symbol(None)
            .track_symbol(Some("│"))
            .thumb_symbol("┃");
        let mut state = scrollbar_state(200, 40, 35, 180);

        ratatui::widgets::StatefulWidget::render(scrollbar, area, &mut buffer, &mut state);

        assert_eq!(buffer[(0, 9)].symbol(), "┃");
    }
    #[test]
    fn resizing_at_the_top_stays_at_the_top() {
        let text =
            "A deliberately long paragraph that wraps differently in narrow and wide panes.\n\n"
                .repeat(40);
        let mut markdown = parse_markdown(Some("example.md"), &text, 78);
        let mut scroll = 0;

        reflow_markdown(
            &mut markdown,
            &text,
            38,
            &mut scroll,
            20,
            &mut None,
            &mut md_tui::parser::ReflowCache::default(),
        );

        assert_eq!(scroll, 0);
    }

    /// A code block with a blank line, then sections of numbered words, so a
    /// row shows where its text comes from.
    fn numbered_sections() -> String {
        let sections = (0..4)
            .map(|section| {
                let words = (0..60).map(|word| format!("s{section}w{word:02}"));
                let words = words.collect::<Vec<_>>().join(" ");
                format!("## Section {section}\n\n{words}\n\n")
            })
            .collect::<String>();
        format!("```\nfirst\n\nsecond\n```\n\n{sections}")
    }

    fn row_with(markdown: &ComponentRoot, text: &str) -> u16 {
        let lines = markdown.content();
        let row = lines.iter().position(|line| line.contains(text));
        u16::try_from(row.unwrap()).unwrap()
    }

    #[test]
    fn resizing_keeps_the_row_at_the_top() {
        let text = numbered_sections();
        // A heading at the top, as after following a link, a row inside a
        // paragraph that re-wraps, and a blank line in a code block
        for (top, below, same_line) in [
            ("Section 2", 0, true),
            ("s1w40", 0, false),
            ("first", 1, true),
        ] {
            for (width, new_width) in [(78, 38), (38, 78)] {
                let mut markdown = parse_markdown(Some("example.md"), &text, width);
                let mut scroll = row_with(&markdown, top) + below;
                let shown = markdown.content()[usize::from(scroll)].clone();

                reflow_markdown(
                    &mut markdown,
                    &text,
                    new_width,
                    &mut scroll,
                    20,
                    &mut None,
                    &mut md_tui::parser::ReflowCache::default(),
                );

                let line = &markdown.content()[usize::from(scroll)];
                if same_line {
                    assert_eq!(line, &shown);
                } else {
                    let first_word = shown.split_whitespace().next().unwrap();
                    assert!(line.contains(first_word), "{first_word} not in {line:?}");
                }
            }
        }
    }

    #[test]
    fn resizing_back_returns_to_the_same_row() {
        let text = numbered_sections();
        let mut markdown = parse_markdown(Some("example.md"), &text, 78);
        let start = row_with(&markdown, "s1w30");
        let mut scroll = start;
        let mut anchor = None;
        let mut cache = md_tui::parser::ReflowCache::default();

        // One column at a time, as when dragging a pane border
        for width in (58..78).rev().chain(59..=78) {
            reflow_markdown(
                &mut markdown,
                &text,
                width,
                &mut scroll,
                20,
                &mut anchor,
                &mut cache,
            );
        }

        assert_eq!(scroll, start);
    }

    #[test]
    fn resizing_after_a_reload_keeps_the_row_now_at_the_top() {
        let text = numbered_sections();
        let mut markdown = parse_markdown(Some("example.md"), &text, 78);
        let mut scroll = row_with(&markdown, "s1w50");
        let mut anchor = None;
        let mut cache = md_tui::parser::ReflowCache::default();
        reflow_markdown(
            &mut markdown,
            &text,
            58,
            &mut scroll,
            20,
            &mut anchor,
            &mut cache,
        );

        // Text added above the view moves other text to the same scroll
        let text = format!("Added\n\nAdded\n\n{text}");
        markdown = parse_markdown(Some("example.md"), &text, 58);
        let shown = markdown.content()[usize::from(scroll)].clone();
        let first_word = shown.split_whitespace().next().unwrap();
        reflow_markdown(
            &mut markdown,
            &text,
            48,
            &mut scroll,
            20,
            &mut anchor,
            &mut cache,
        );

        let line = &markdown.content()[usize::from(scroll)];
        assert!(line.contains(first_word), "{first_word} not in {line:?}");
    }
}
