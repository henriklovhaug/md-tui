use std::{collections::VecDeque, path::Path, sync::mpsc::Sender};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use itertools::Itertools;
use strsim::damerau_levenshtein;

use crate::{
    nodes::word::{Word, WordType},
    pages::file_explorer::{FileTree, MdFile},
    util::general::GENERAL_CONFIG,
};

/// Gitignore matcher backed by the `ignore` crate, giving real gitignore glob
/// semantics (anchoring, `**`, character classes, negation) instead of the old
/// fuzzy substring match.
struct GitignoreMatcher {
    builder: GitignoreBuilder,
    gitignore: Gitignore,
    enabled: bool,
}

impl GitignoreMatcher {
    fn new(root: &Path, enabled: bool) -> Self {
        let mut builder = GitignoreBuilder::new(root);
        let mut gitignore = Gitignore::empty();
        if enabled {
            let _ = builder.add(root.join(".gitignore"));
            gitignore = Self::build(&builder);
        }
        Self {
            builder,
            gitignore,
            enabled,
        }
    }

    fn build(builder: &GitignoreBuilder) -> Gitignore {
        builder.build().unwrap_or_else(|_| Gitignore::empty())
    }

    /// Fold a nested `.gitignore` discovered during traversal into the matcher.
    fn add_file(&mut self, path: &Path) {
        if !self.enabled {
            return;
        }
        let _ = self.builder.add(path);
        self.gitignore = Self::build(&self.builder);
    }

    /// Whether `path` (as a file or directory) is ignored by the rules.
    fn is_ignore(&self, path: &Path, is_dir: bool) -> bool {
        self.enabled && self.gitignore.matched(path, is_dir).is_ignore()
    }
}

/// Walk the tree rooted at `root`, calling `visit` for every markdown file
/// found. `visit` returns `false` to stop the walk early. Gitignored files and
/// directories are skipped (when `enabled`), and symlink cycles are avoided.
fn walk_markdown_files(root: &Path, enabled: bool, mut visit: impl FnMut(&Path) -> bool) {
    let mut matcher = GitignoreMatcher::new(root, enabled);
    let mut stack = VecDeque::new();
    // Guards against symlink cycles.
    let mut visited = std::collections::HashSet::new();

    let root = root.to_path_buf();
    if let Ok(canonical) = root.canonicalize() {
        visited.insert(canonical);
    }
    stack.push_back(root);

    while let Some(dir) = stack.pop_front() {
        let entries = if let Ok(entries) = std::fs::read_dir(&dir) {
            entries
                .into_iter()
                .sorted_unstable_by(|a, b| {
                    let a = if let Ok(a) = a {
                        a
                    } else {
                        return std::cmp::Ordering::Equal;
                    };
                    let b = if let Ok(b) = b {
                        b
                    } else {
                        return std::cmp::Ordering::Equal;
                    };
                    a.path().cmp(&b.path())
                })
                .collect::<Vec<_>>()
        } else {
            continue;
        };

        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            if path.is_dir() {
                // Skip directories the gitignore rules exclude, and only descend
                // into each directory once (cycle safety).
                if matcher.is_ignore(&path, true) {
                    continue;
                }
                if let Ok(canonical) = path.canonicalize()
                    && visited.insert(canonical)
                {
                    stack.push_back(path);
                }
            } else if path.extension().unwrap_or_default() == "md" {
                if matcher.is_ignore(&path, false) {
                    continue;
                }
                if !visit(&path) {
                    return;
                }
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == ".gitignore")
            {
                matcher.add_file(&path);
            }
        }
    }
}

pub fn find_md_files_channel(tx: Sender<Option<MdFile>>) {
    walk_markdown_files(Path::new("."), GENERAL_CONFIG.gitignore, |path| {
        let Some(path_str) = path.to_str() else {
            return true;
        };
        let path_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("UNKNOWN");
        // If the receiver is gone (the app shut down) stop scanning instead of
        // panicking the worker thread.
        tx.send(Some(MdFile::new(
            path_str.to_string(),
            path_name.to_string(),
        )))
        .is_ok()
    });

    let _ = tx.send(None);
}

#[must_use]
pub fn find_md_files() -> FileTree {
    let mut tree = FileTree::new();
    walk_markdown_files(Path::new("."), GENERAL_CONFIG.gitignore, |path| {
        let Some(path_str) = path.to_str() else {
            return true;
        };
        let path_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("UNKNOWN");
        tree.add_file(MdFile::new(path_str.to_string(), path_name.to_string()));
        true
    });
    tree.sort_name();
    tree
}

#[must_use]
pub fn find_files(files: &[MdFile], query: &str) -> Vec<MdFile> {
    if query.is_empty() {
        return files.to_vec();
    }

    // Check if any char in the query is uppercase, making the search case sensitive
    let case_sensitive = query.chars().any(char::is_uppercase);

    files
        .iter()
        .filter(|file| {
            let file_path = if case_sensitive {
                file.path.clone()
            } else {
                file.path.to_lowercase()
            };

            char_windows(&file_path, query.chars().count())
                .any(|window| damerau_levenshtein(window, query) == 0)
        })
        .cloned()
        .collect()
}

#[must_use]
pub fn find_with_backoff(query: &str, text: &str) -> Vec<usize> {
    let precision = 0;
    let mut result = find(query, text, precision);
    if result.is_empty() {
        let precision = 1;
        result = find(query, text, precision);
    }
    result
}

#[must_use]
pub fn find(query: &str, text: &str, precision: usize) -> Vec<usize> {
    let mut result = Vec::new();

    let case_sensitive = query.chars().any(char::is_uppercase);

    char_windows(text, query.chars().count())
        .enumerate()
        .for_each(|(i, window)| {
            let window = if case_sensitive {
                window.to_owned()
            } else {
                window.to_lowercase()
            };
            let score = damerau_levenshtein(query, &window);
            if score <= precision {
                result.push(i);
            }
        });

    result
}

/// Returns line numbers that match the query with the given precision.
#[must_use]
pub fn line_match(query: &str, text: Vec<&str>, precision: usize) -> Vec<usize> {
    text.iter()
        .enumerate()
        .filter_map(|(i, line)| {
            if find(query, line, precision).is_empty() {
                None
            } else {
                Some(i)
            }
        })
        .collect()
}

#[must_use]
pub fn line_match_and_index(
    query: &str,
    lines: Vec<&str>,
    precision: usize,
) -> Vec<(usize, usize)> {
    lines
        .iter()
        .enumerate()
        .flat_map(|(i, line)| {
            find(query, line, precision)
                .into_iter()
                .map(move |j| (i, j))
        })
        .collect()
}

#[must_use]
pub fn find_with_ref<'a>(query: &str, text: Vec<&'a Word>) -> Vec<&'a Word> {
    let matches = matching_words(query, text.iter().map(|word| word.content()));
    text.into_iter()
        .zip(matches)
        .filter_map(|(word, is_match)| is_match.then_some(word))
        .collect()
}

pub fn find_and_mark<'a>(query: &str, text: &'a mut Vec<&'a mut Word>) {
    let matches = matching_words(query, text.iter().map(|word| word.content()));
    text.iter_mut()
        .zip(matches)
        .filter(|(_, is_match)| *is_match)
        .for_each(|(word, _)| word.set_kind(WordType::Selected));
}

fn matching_words<'a>(query: &str, text: impl IntoIterator<Item = &'a str>) -> Vec<bool> {
    let case_sensitive = query.chars().any(char::is_uppercase);
    let normalize = |c: char| {
        if case_sensitive {
            c.to_string()
        } else {
            c.to_lowercase().collect()
        }
    };
    let query: Vec<char> = if case_sensitive {
        query.to_owned()
    } else {
        query.to_lowercase()
    }
    .chars()
    .collect();
    let mut chars = Vec::new();
    let mut char_words = Vec::new();
    let text: Vec<&str> = text.into_iter().collect();

    for (word_index, word) in text.iter().enumerate() {
        for c in word.chars() {
            for normalized in normalize(c).chars() {
                chars.push(normalized);
                char_words.push(word_index);
            }
        }
    }

    let mut matches = vec![false; text.len()];
    if query.is_empty() {
        return matches;
    }

    for (start, _) in chars
        .windows(query.len())
        .enumerate()
        .filter(|(_, window)| *window == query)
    {
        for &word_index in &char_words[start..start + query.len()] {
            matches[word_index] = true;
        }
    }
    matches
}

fn char_windows(src: &str, win_size: usize) -> impl Iterator<Item = &'_ str> {
    src.char_indices().filter_map(move |(from, _)| {
        if win_size == 0 {
            return None;
        }
        src[from..]
            .char_indices()
            .nth(win_size - 1)
            .map(|(to, c)| &src[from..from + to + c.len_utf8()])
    })
}

#[must_use]
pub fn compare_heading(link_header: &str, header: &[Vec<Word>]) -> bool {
    let header: String = header
        .iter()
        .flatten()
        .map(|word| word.content().to_lowercase())
        .join("-")
        .trim_start_matches('-')
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-')
        .dedup_by(|a, b| *a == '-' && *b == '-')
        .skip_while(|c| *c == '-')
        .collect();

    // GitHub anchors are case-insensitive.
    link_header.to_lowercase() == header
}

#[cfg(test)]
mod tests {

    use crate::{
        nodes::{
            root::{Component, ComponentRoot},
            textcomponent::{TextComponent, TextNode},
        },
        parser::parse_markdown,
    };

    use super::*;

    #[test]
    fn test_find() {
        let text = "Hello, world!";
        let query = "world";
        let precision = 0;
        let result = find(query, text, precision);
        assert_eq!(result, vec![7]);
    }

    #[test]
    fn test_find_with_backoff() {
        let text = "Hello, world!";
        let query = "world";
        let result = find_with_backoff(query, text);
        assert_eq!(result, vec![7]);
    }

    #[test]
    fn test_find_with_backoff_with_typo() {
        let text = "Hello, world!";
        let query = "wrold";
        let result = find_with_backoff(query, text);
        assert_eq!(result, vec![7]);
    }

    #[test]
    fn test_vec_find() {
        let text = vec!["Hello", "hello", "world", "World"];
        let query = "world";
        let precision = 0;
        let result = line_match(query, text, precision);
        assert_eq!(result, vec![2, 3]);
    }

    #[test]
    fn test_vec_find_less_precision() {
        let text = vec!["Hello", "hello", "world", "World"];
        let query = "world";
        let precision = 1;
        let result = line_match(query, text, precision);
        assert_eq!(result, vec![2, 3]);
    }

    #[test]
    fn test_vec_find_with_typo() {
        let text = vec!["Hello", "hello", "world", "World"];
        let query = "wrold";
        let precision = 2;
        let result = line_match(query, text, precision);
        assert_eq!(result, vec![2, 3]);
    }

    #[test]
    fn test_find_line_match_and_index() {
        let text = vec!["Hello", "hello", "world", "hello world"];
        let query = "world";
        let precision = 0;
        let result = line_match_and_index(query, text, precision);
        assert_eq!(result, vec![(2, 0), (3, 6)]);
    }

    #[test]
    fn test_find_line_match_and_index_with_typo() {
        let text = vec!["Hello", "hello", "world", "hello world"];
        let query = "wrold";
        let precision = 2;
        let result = line_match_and_index(query, text, precision);
        assert_eq!(result, vec![(2, 0), (3, 6)]);
    }

    #[test]
    fn test_find_line_match_and_index_with_leading_space() {
        let text = vec!["Hello", "hello", "world", " hello world"];
        let query = "world";
        let precision = 0;
        let result = line_match_and_index(query, text, precision);
        assert_eq!(result, vec![(2, 0), (3, 7)]);
    }

    #[test]
    fn test_word_by_ref() {
        let text = vec![
            Word::new("Hello".to_string(), WordType::Bold),
            Word::new("hello".to_string(), WordType::White),
            Word::new("world".to_string(), WordType::Normal),
            Word::new("World".to_string(), WordType::BoldItalic),
        ];

        let componet = Component::TextComponent(TextComponent::new(TextNode::Paragraph, text));
        let root = ComponentRoot::new(None, vec![componet]);
        let query = "world";
        let result = find_with_ref(query, root.words());
        assert_eq!(result.len(), 2);
    }
    #[test]
    fn test_word_by_ref_span_multiple_words() {
        let text = vec![
            Word::new("Hello".to_string(), WordType::Bold),
            Word::new("hello".to_string(), WordType::White),
            Word::new(" ".to_string(), WordType::White),
            Word::new("world".to_string(), WordType::Normal),
            Word::new("World".to_string(), WordType::BoldItalic),
        ];

        let componet = Component::TextComponent(TextComponent::new(TextNode::Paragraph, text));
        let root = ComponentRoot::new(None, vec![componet]);
        let query = "hello world";
        let result = find_with_ref(query, root.words());
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn test_word_by_ref_span_multiple_words_using_reference() {
        let text = vec![
            Word::new("Hello".to_string(), WordType::Bold),
            Word::new("hello".to_string(), WordType::White),
            Word::new(" ".to_string(), WordType::White),
            Word::new("world".to_string(), WordType::Normal),
            Word::new("World".to_string(), WordType::BoldItalic),
        ];

        let componet = Component::TextComponent(TextComponent::new(TextNode::Paragraph, text));
        let root = ComponentRoot::new(None, vec![componet]);
        let query = "hello world";
        let result = find_with_ref(query, root.words());

        assert_ne!(result[0], root.words()[0]);
        assert_eq!(result[0], root.words()[1]);
        assert_eq!(result[1], root.words()[2]);
        assert_eq!(result[2], root.words()[3]);
    }

    #[test]
    fn test_word_by_ref_matches_before_trailing_punctuation() {
        let text = vec![
            Word::new("OOS".to_string(), WordType::Bold),
            Word::new(" ".to_string(), WordType::White),
            Word::new("compliance.".to_string(), WordType::Bold),
        ];

        let component = Component::TextComponent(TextComponent::new(TextNode::Paragraph, text));
        let root = ComponentRoot::new(None, vec![component]);
        let result = find_with_ref("OOS compliance", root.words());

        assert_eq!(result, root.words());
    }

    #[test]
    fn test_word_by_ref_matches_punctuation_substring() {
        let text = vec![Word::new("g(b1)".to_string(), WordType::Normal)];
        let component = Component::TextComponent(TextComponent::new(TextNode::Paragraph, text));
        let root = ComponentRoot::new(None, vec![component]);
        let result = find_with_ref("g(", root.words());

        assert_eq!(result, root.words());
    }

    #[test]
    fn test_search_substrings_in_parsed_markdown() {
        let markdown = parse_markdown(None, "**OOS compliance.** The function g(b1).", 80);

        let phrase = find_with_ref("OOS compliance", markdown.words());
        assert_eq!(
            phrase.iter().map(|word| word.content()).join(""),
            "OOS compliance."
        );

        let punctuation = find_with_ref("g(", markdown.words());
        assert_eq!(
            punctuation.iter().map(|word| word.content()).join(""),
            "g(b1)."
        );
    }

    #[test]
    fn test_long_match() {
        let text = "`MD-TUI` is a TUI application for viewing markdown files directly in your
terminal. I created it because I wasn't happy with how alternatives handled
links in their applications. While the full markdown specification is not yet
supported, it will slowly get there. It's a good solution for quickly viewing
your markdown notes, or opening external links from someones README.
";

        let markdown = parse_markdown(None, text, 80);

        let result = find_with_ref("in", markdown.words());
        assert_eq!(result.len(), 8);

        let result = find_with_ref("markdown notes,", markdown.words());
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn test_alphanumeric() {
        let s = "#Hello, world!";
        let filtered = s
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '-')
            .collect::<String>();

        assert_eq!(filtered, "Helloworld");
    }

    #[test]
    fn test_search_tables_separated_by_one_blank_line() {
        let text = "| a | b |
|---|---|
| 1 | 2 |

| x | y | z |
|---|---|---|
| 3 | 4 | 5 |
";

        let mut markdown = parse_markdown(None, text, 80);

        markdown.find_and_mark("x");
        assert!(!markdown.search_results_heights().is_empty());
        let _ = markdown.content();
    }

    #[test]
    fn test_search_malformed_table_no_panic() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 | 3 |\n";
        let mut markdown = parse_markdown(None, text, 80);

        markdown.find_and_mark("3");
        assert_eq!(markdown.search_results_heights(), Vec::<usize>::new());
        let _ = markdown.content();
    }

    #[test]
    fn test_sort_name_orders_by_file_name() {
        let mut tree = FileTree::new();
        for (path, name) in [
            ("./zebra.md", "zebra.md"),
            ("./Mango.md", "Mango.md"),
            ("./notes/alpha.md", "alpha.md"),
            ("./b/same.md", "same.md"),
            ("./a/same.md", "same.md"),
            ("./apple.md", "apple.md"),
        ] {
            tree.add_file(MdFile::new(path.to_string(), name.to_string()));
        }

        // A second press keeps the order.
        for _ in 0..2 {
            tree.sort_name();
            let paths = tree
                .files()
                .iter()
                .map(|file| file.path_str())
                .collect::<Vec<_>>();
            assert_eq!(
                paths,
                [
                    "./notes/alpha.md",
                    "./apple.md",
                    "./Mango.md",
                    "./a/same.md",
                    "./b/same.md",
                    "./zebra.md",
                ]
            );
        }
    }

    // --- gitignore glob matching ------------------------------------------

    fn unique_temp_dir(label: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("mdt-glob-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    /// Builds a temporary directory tree, walks it with gitignore enabled, and
    /// returns the sorted relative paths of the markdown files found.
    fn collect_markdown_files(files: &[&str], gitignore: &str) -> Vec<String> {
        let root = unique_temp_dir("tree");
        std::fs::write(root.join(".gitignore"), gitignore).expect("write .gitignore");
        for file in files {
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, "content").expect("write file");
        }

        let mut found = Vec::new();
        walk_markdown_files(&root, true, |path| {
            if let Ok(rel) = path.strip_prefix(&root) {
                found.push(rel.to_string_lossy().into_owned());
            }
            true
        });

        let _ = std::fs::remove_dir_all(&root);
        found.sort();
        found
    }

    #[test]
    fn gitignore_skips_ignored_files_and_directories() {
        let found = collect_markdown_files(
            &[
                "keep.md",
                "secret.md",
                "root.md",
                "sub/inside.md",
                "build/output.md",
                "temp.md",
                "template.md",
                "temp/inside.md",
            ],
            "secret.md\nbuild/\ntemp\n",
        );
        assert_eq!(
            found,
            vec![
                "keep.md",
                "root.md",
                "sub/inside.md",
                "temp.md",
                "template.md",
            ]
        );
    }

    #[test]
    fn gitignore_pattern_matches_exact_name_not_substring() {
        // The old fuzzy matcher treated the pattern "temp" as a substring and
        // wrongly ignored "temp.md" and "template.md". A real gitignore only
        // matches something named exactly "temp".
        let found = collect_markdown_files(&["temp.md", "template.md", "other.md"], "temp\n");
        assert_eq!(found, vec!["other.md", "temp.md", "template.md"]);
    }

    #[test]
    fn gitignore_glob_wildcards_match_at_any_depth() {
        // "**/secret.md" must match secret.md at the root, one level down, and
        // two levels down — git's "match at any depth" behavior.
        let found = collect_markdown_files(
            &[
                "secret.md",
                "sub/secret.md",
                "sub/deep/secret.md",
                "keep.md",
            ],
            "**/secret.md\n",
        );
        assert_eq!(found, vec!["keep.md"]);
    }

    #[test]
    fn gitignore_negation_re_includes_a_file() {
        let found = collect_markdown_files(&["keep.md", "other.md"], "*.md\n!keep.md\n");
        assert_eq!(found, vec!["keep.md"]);
    }
}
