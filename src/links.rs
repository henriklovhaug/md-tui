use std::{
    cell::RefCell,
    io::{self, Write},
    rc::Rc,
};

use ratatui::{
    Terminal,
    backend::{Backend, ClearType, CrosstermBackend, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};

/// A clickable rectangle on screen: buffer row `y`, columns `x_start..=x_end`
/// inclusive, opening `url`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRegion {
    pub y: u16,
    pub x_start: u16,
    pub x_end: u16,
    pub url: String,
}

/// The clickable regions of the frame being rendered. The renderer fills it
/// while drawing; [`HyperlinkBackend`] reads it while writing the frame's
/// diff, so the two never overlap.
#[derive(Debug, Default)]
pub struct LinkRegions {
    regions: Vec<LinkRegion>,
}

impl LinkRegions {
    pub fn clear(&mut self) {
        self.regions.clear();
    }

    pub fn push(&mut self, region: LinkRegion) {
        self.regions.push(region);
    }

    /// The URL of the link covering `(x, y)`, if any.
    #[must_use]
    pub fn url_at(&self, x: u16, y: u16) -> Option<&str> {
        self.regions
            .iter()
            .find(|region| region.y == y && x >= region.x_start && x <= region.x_end)
            .map(|region| region.url.as_str())
    }
}

/// Shared handle to the frame's link regions: the draw callback fills it, the
/// backend consumes it. Single-threaded, hence `Rc`.
pub type SharedLinkRegions = Rc<RefCell<LinkRegions>>;

#[must_use]
pub fn shared_link_regions() -> SharedLinkRegions {
    Rc::new(RefCell::new(LinkRegions::default()))
}

/// The application's terminal: crossterm output wrapped for OSC-8 hyperlinks.
pub type LinkTerminal = Terminal<HyperlinkBackend<std::io::Stdout>>;

/// OSC-8 opens a hyperlink with the given URI and closes it with the empty
/// form; both end with the string terminator.
const OSC8_OPEN: &str = "\x1b]8;;";
const OSC8_ST: &str = "\x1b\\";
const OSC8_CLOSE: &str = "\x1b]8;;\x1b\\";

/// Schemes a terminal handler can open; everything else stays keyboard-only.
const CLICKABLE_SCHEMES: &[&str] = &["http", "https", "mailto", "ftp", "ftps"];

/// True when `url` can be embedded in an OSC-8 sequence: an absolute URI with
/// an allowlisted scheme whose characters cannot end the sequence early.
/// Schemeless targets stay keyboard-only; the system opener handles them.
#[must_use]
pub fn is_clickable_url(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
        return false;
    }
    CLICKABLE_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str())
        && !url.chars().any(|c| c.is_control())
}

/// Wraps [`CrosstermBackend`] and encloses every run of cells that belongs to
/// a link in OSC-8 escape sequences, making link text clickable in terminals
/// that support them. Terminals that don't ignore the sequence.
///
/// Only cells present in a frame's diff are rewritten, so a link keeps its
/// URL across frames unless one of its cells changes.
pub struct HyperlinkBackend<W: Write> {
    inner: CrosstermBackend<W>,
    regions: SharedLinkRegions,
}

impl<W: Write> HyperlinkBackend<W> {
    pub fn new(inner: CrosstermBackend<W>, regions: SharedLinkRegions) -> Self {
        Self { inner, regions }
    }
}

/// A run of adjacent diff cells sharing a link (or sharing no link). The
/// URL borrows from the frame's regions, the cells from the diff.
type DiffRun<'r, 'a> = (Option<&'r str>, Vec<(u16, u16, &'a Cell)>);

impl<W: Write> Backend for HyperlinkBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let regions = self.regions.borrow();

        // Split the diff into runs of adjacent cells sharing a link (or
        // sharing no link); each run is written as one unit so its OSC-8
        // sequence wraps exactly the cells it belongs to.
        let mut runs: Vec<DiffRun<'_, 'a>> = Vec::new();
        for (x, y, cell) in content {
            let url = regions.url_at(x, y);
            let contiguous = runs.last().is_some_and(|(last_url, cells)| {
                *last_url == url
                    && cells
                        .last()
                        .is_some_and(|&(px, py, _)| px + 1 == x && py == y)
            });
            if contiguous {
                runs.last_mut().unwrap().1.push((x, y, cell));
            } else {
                runs.push((url, vec![(x, y, cell)]));
            }
        }

        for (url, cells) in &runs {
            if let Some(url) = url {
                self.inner.write_all(OSC8_OPEN.as_bytes())?;
                self.inner.write_all(url.as_bytes())?;
                self.inner.write_all(OSC8_ST.as_bytes())?;
            }
            self.inner.draw(cells.iter().copied())?;
            if url.is_some() {
                self.inner.write_all(OSC8_CLOSE.as_bytes())?;
            }
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.inner.hide_cursor()
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.inner.set_cursor_position(position)
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.inner.append_lines(n)
    }

    fn size(&self) -> io::Result<Size> {
        self.inner.size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        // Both `Backend` and `Write` offer `flush`; the backend's delegates
        // to the writer.
        Backend::flush(&mut self.inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct RecordingWriter(Rc<RefCell<Vec<u8>>>);

    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn backend_with(
        regions: SharedLinkRegions,
    ) -> (HyperlinkBackend<RecordingWriter>, Rc<RefCell<Vec<u8>>>) {
        let sink = Rc::new(RefCell::new(Vec::new()));
        let backend = HyperlinkBackend::new(
            CrosstermBackend::new(RecordingWriter(Rc::clone(&sink))),
            regions,
        );
        (backend, sink)
    }

    fn cells(symbols: &[&'static str]) -> Vec<(u16, u16, Cell)> {
        symbols
            .iter()
            .enumerate()
            .map(|(x, symbol)| (x as u16, 0, Cell::new(symbol)))
            .collect()
    }

    /// Drops CSI and OSC escape sequences, leaving only the characters the
    /// backend actually rendered. Cursor and style escapes carry digits, so a
    /// cell cannot be found by searching for its bare symbol.
    fn visible(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(i) = rest.find('\x1b') {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let bytes = rest.as_bytes();
            match bytes.get(1) {
                // CSI: parameter/intermediate bytes, then one final byte.
                Some(b'[') => {
                    let mut end = 2;
                    while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                        end += 1;
                    }
                    rest = &rest[(end + 1).min(rest.len())..];
                }
                // OSC: terminated by BEL or by ST (`\x1b\`).
                Some(b']') => {
                    let mut end = 2;
                    while end < bytes.len() && bytes[end] != 0x07 && bytes[end] != 0x1b {
                        end += 1;
                    }
                    if end < bytes.len() && bytes[end] == 0x1b {
                        end += 1;
                        if end < bytes.len() && bytes[end] == b'\\' {
                            end += 1;
                        }
                    } else if end < bytes.len() {
                        end += 1;
                    }
                    rest = &rest[end.min(rest.len())..];
                }
                // Any other escape: drop the ESC and rescan.
                _ => {
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }

    #[test]
    fn clickable_urls_need_a_scheme_and_no_control_characters() {
        assert!(is_clickable_url("https://example.com"));
        assert!(is_clickable_url("http://example.com/a?b=c#d"));
        assert!(is_clickable_url("mailto:someone@example.com"));

        // Schemeless targets, anchors and relative files stay keyboard-only.
        assert!(!is_clickable_url("example.com"));
        assert!(!is_clickable_url("#heading"));
        assert!(!is_clickable_url("other.md"));
        assert!(!is_clickable_url(""));

        // Control characters could end the OSC-8 sequence early.
        assert!(!is_clickable_url("https://example.com\x07"));
        assert!(!is_clickable_url("https://exa\x1bmple.com"));
    }

    #[test]
    fn only_allowlisted_schemes_are_clickable() {
        assert!(is_clickable_url("ftp://example.com/file"));
        // Schemes are case-insensitive (RFC 3986).
        assert!(is_clickable_url("HTTPS://example.com"));

        // Unsafe or exotic schemes stay keyboard-only; the keyboard path
        // treats them as file links, so OSC-8 must not open a wider surface.
        assert!(!is_clickable_url("git+ssh://git@example.com/repo"));
        assert!(!is_clickable_url("javascript:alert(1)"));
        assert!(!is_clickable_url("data:text/html;base64,PHNjcmlwdD4="));
        assert!(!is_clickable_url("vbscript:msgbox(1)"));
        assert!(!is_clickable_url("file:///etc/passwd"));
    }

    #[test]
    fn url_at_finds_a_region_by_inclusive_columns() {
        let mut regions = LinkRegions::default();
        regions.push(LinkRegion {
            y: 1,
            x_start: 2,
            x_end: 5,
            url: "https://example.com".to_string(),
        });

        assert_eq!(regions.url_at(2, 1), Some("https://example.com"));
        assert_eq!(regions.url_at(5, 1), Some("https://example.com"));
        assert_eq!(regions.url_at(1, 1), None);
        assert_eq!(regions.url_at(6, 1), None);
        assert_eq!(regions.url_at(3, 0), None);
    }

    #[test]
    fn a_frame_without_links_writes_no_osc8() {
        let (mut backend, sink) = backend_with(shared_link_regions());
        let cells = cells(&["a", "b"]);
        backend
            .draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))
            .unwrap();
        backend.flush().unwrap();

        let output = String::from_utf8_lossy(&sink.borrow()).into_owned();
        assert!(!output.contains("\x1b]8;"));
        assert!(output.contains('a'));
    }

    #[test]
    fn link_runs_are_wrapped_in_osc8_sequences() {
        let regions = shared_link_regions();
        regions.borrow_mut().push(LinkRegion {
            y: 0,
            x_start: 1,
            x_end: 2,
            url: "https://example.com".to_string(),
        });
        let (mut backend, sink) = backend_with(regions);

        // Digits as symbols: they cannot collide with letters in the URL.
        let cells = cells(&["1", "2", "3"]);
        backend
            .draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))
            .unwrap();
        backend.flush().unwrap();

        let output = String::from_utf8_lossy(&sink.borrow()).into_owned();
        let open_seq = "\x1b]8;;https://example.com\x1b\\";
        let open = output.find(open_seq).unwrap();
        let close = output.rfind(OSC8_CLOSE).unwrap();

        // The sequence wraps exactly the link cells: `1` before the run,
        // `2`/`3` inside it. Printable content is compared so the digits that
        // cursor and style escapes carry cannot be mistaken for cell symbols.
        assert_eq!(visible(&output[..open]), "1");
        assert_eq!(visible(&output[open + open_seq.len()..close]), "23");
    }

    #[test]
    fn separate_link_runs_get_their_own_sequences() {
        let regions = shared_link_regions();
        {
            let mut regions = regions.borrow_mut();
            regions.push(LinkRegion {
                y: 0,
                x_start: 0,
                x_end: 0,
                url: "https://one.example".to_string(),
            });
            regions.push(LinkRegion {
                y: 0,
                x_start: 2,
                x_end: 2,
                url: "https://two.example".to_string(),
            });
        }
        let (mut backend, sink) = backend_with(regions);

        let cells = cells(&["1", "2", "3"]);
        backend
            .draw(cells.iter().map(|(x, y, c)| (*x, *y, c)))
            .unwrap();
        backend.flush().unwrap();

        let output = String::from_utf8_lossy(&sink.borrow()).into_owned();
        assert!(output.contains("\x1b]8;;https://one.example\x1b\\"));
        assert!(output.contains("\x1b]8;;https://two.example\x1b\\"));
        // One close per link run; the non-link cell between them gets none.
        assert_eq!(output.matches(OSC8_CLOSE).count(), 2);
    }
}
