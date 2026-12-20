use std::{path::Path, sync::mpsc::Sender};

use ignore::WalkBuilder;
use itertools::Itertools;
use regex::Regex;
use strsim::damerau_levenshtein;

use crate::{
    nodes::word::{Word, WordType},
    pages::file_explorer::{FileTree, MdFile},
    util::general::GENERAL_CONFIG,
};

/// Walk the tree rooted at `root`, calling `visit` for every markdown file
/// found. `visit` returns `false` to stop the walk early. Gitignored files and
/// directories are skipped (when `enabled`), with nested `.gitignore` files
/// applying only to their own subtree; symlink loops are skipped. `depth`
/// limits how many directory levels below `root` the walk lists; `None`
/// removes the limit.
fn walk_markdown_files(
    root: &Path,
    enabled: bool,
    depth: Option<usize>,
    mut visit: impl FnMut(&Path) -> bool,
) {
    let walk = WalkBuilder::new(root)
        .git_ignore(enabled)
        .git_global(false)
        .git_exclude(false)
        .ignore(false)
        .require_git(false)
        .parents(false)
        .hidden(false)
        .follow_links(true)
        .max_depth(depth)
        .sort_by_file_path(|a, b| a.cmp(b))
        .build();

    for entry in walk {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
            || entry.path().extension().unwrap_or_default() != "md"
        {
            continue;
        }
        if !visit(entry.path()) {
            return;
        }
    }
}

/// `scan_depth = 0` lifts the depth limit entirely.
fn scan_depth() -> Option<usize> {
    match GENERAL_CONFIG.scan_depth {
        0 => None,
        depth => Some(depth),
    }
}

pub fn find_md_files_channel(tx: Sender<Option<MdFile>>) {
    walk_markdown_files(
        Path::new("."),
        GENERAL_CONFIG.gitignore,
        scan_depth(),
        |path| {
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
        },
    );

    let _ = tx.send(None);
}

#[must_use]
pub fn find_md_files() -> FileTree {
    let mut tree = FileTree::new();
    walk_markdown_files(
        Path::new("."),
        GENERAL_CONFIG.gitignore,
        scan_depth(),
        |path| {
            let Some(path_str) = path.to_str() else {
                return true;
            };
            let path_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("UNKNOWN");
            tree.add_file(MdFile::new(path_str.to_string(), path_name.to_string()));
            true
        },
    );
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

pub fn find_and_mark<'a>(
    query: &str,
    text: &'a mut Vec<&'a mut Word>,
    regex_mode: bool,
) -> Result<(), String> {
    let matches = if regex_mode {
        matching_words_regex(query, text.iter().map(|word| word.content()))
            .map_err(|err| err.to_string())?
    } else {
        matching_words(query, text.iter().map(|word| word.content()))
    };
    text.iter_mut()
        .zip(matches)
        .filter(|(_, is_match)| *is_match)
        .for_each(|(word, _)| word.set_kind(WordType::Selected));
    Ok(())
}

fn matching_words<'a>(query: &str, text: impl IntoIterator<Item = &'a str>) -> Vec<bool> {
    let case_sensitive = query.chars().any(char::is_uppercase);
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
            if case_sensitive {
                chars.push(c);
                char_words.push(word_index);
            } else {
                for lower in c.to_lowercase() {
                    chars.push(lower);
                    char_words.push(word_index);
                }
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

/// Like [`matching_words`], but the query is a regex over the concatenated
/// word stream, so matches may span word boundaries.
fn matching_words_regex<'a>(
    query: &str,
    text: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<bool>, regex::Error> {
    let words: Vec<&str> = text.into_iter().collect();
    let mut matches = vec![false; words.len()];
    if query.is_empty() {
        return Ok(matches);
    }

    let case_sensitive = query.chars().any(char::is_uppercase);
    let pattern = if case_sensitive {
        query.to_owned()
    } else {
        format!("(?i){query}")
    };
    let regex = Regex::new(&pattern)?;

    let mut stream = String::new();
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(words.len());
    for word in &words {
        let start = stream.len();
        if case_sensitive {
            stream.push_str(word);
        } else {
            stream.push_str(&word.to_lowercase());
        }
        spans.push((start, stream.len()));
    }

    for found in regex.find_iter(&stream) {
        // Zero-width matches have no content to attribute to words.
        if found.start() == found.end() {
            continue;
        }
        for (index, (start, end)) in spans.iter().enumerate() {
            if found.start() < *end && *start < found.end() {
                matches[index] = true;
            }
        }
    }
    Ok(matches)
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
    fn nested_gitignore_rules_stay_in_their_subtree() {
        // A nested `.gitignore` must not apply its rules to sibling subtrees.
        let dir = std::env::temp_dir().join(format!("mdt-gitignore-{}", std::process::id()));
        let aaa = dir.join("aaa");
        let zzz = dir.join("zzz");
        std::fs::create_dir_all(&aaa).expect("mkdir aaa");
        std::fs::create_dir_all(&zzz).expect("mkdir zzz");
        std::fs::write(aaa.join(".gitignore"), "*.md\n").expect("write aaa gitignore");
        std::fs::write(aaa.join("x.md"), "x").expect("write x");
        std::fs::write(zzz.join("y.md"), "y").expect("write y");

        let mut found = Vec::new();
        walk_markdown_files(&dir, true, None, |path| {
            found.push(path.file_name().unwrap().to_string_lossy().into_owned());
            true
        });
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(found, vec!["y.md".to_string()]);
    }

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

    fn selected_words(root: &ComponentRoot) -> Vec<String> {
        root.words()
            .iter()
            .filter(|word| word.kind() == WordType::Selected)
            .map(|word| word.content().to_string())
            .collect()
    }

    #[test]
    fn regex_search_marks_matching_words() {
        let mut markdown = parse_markdown(None, "foo123 bar baz\n", 80);
        markdown.find_and_mark("fo\\w+\\d", true).unwrap();
        assert_eq!(selected_words(&markdown), ["foo123"]);
    }

    #[test]
    fn regex_search_spans_word_boundaries() {
        let mut markdown = parse_markdown(None, "hello world\n", 80);
        markdown.find_and_mark("o\\sw", true).unwrap();
        assert_eq!(selected_words(&markdown), ["hello", " ", "world"]);
    }

    #[test]
    fn regex_search_respects_smart_case() {
        // Uppercase in the pattern means case-sensitive.
        let mut markdown = parse_markdown(None, "Hello hello\n", 80);
        markdown.find_and_mark("[H]ello", true).unwrap();
        assert_eq!(selected_words(&markdown), ["Hello"]);

        let mut markdown = parse_markdown(None, "Hello hello\n", 80);
        markdown.find_and_mark("hello", true).unwrap();
        assert_eq!(selected_words(&markdown), ["Hello", "hello"]);
    }

    #[test]
    fn zero_width_regex_marks_nothing() {
        let mut markdown = parse_markdown(None, "abc\n", 80);
        markdown.find_and_mark("x*", true).unwrap();
        assert!(selected_words(&markdown).is_empty());
    }

    #[test]
    fn invalid_regex_reports_an_error() {
        let mut markdown = parse_markdown(None, "text\n", 80);
        assert!(markdown.find_and_mark("[unclosed", true).is_err());
    }

    #[test]
    fn literal_search_keeps_metacharacters_literal() {
        let mut markdown = parse_markdown(None, "abc axc\n", 80);
        markdown.find_and_mark("a.c", false).unwrap();
        assert!(selected_words(&markdown).is_empty());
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

        markdown.find_and_mark("x", false).unwrap();
        assert!(!markdown.search_results_heights().is_empty());
        let _ = markdown.content();
    }

    #[test]
    fn test_search_malformed_table_no_panic() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 | 3 |\n";
        let mut markdown = parse_markdown(None, text, 80);

        markdown.find_and_mark("3", false).unwrap();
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
        walk_markdown_files(&root, true, None, |path| {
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

    // --- scan depth limit --------------------------------------------------

    /// Builds a temporary directory tree, walks it with the given depth limit,
    /// and returns the sorted relative paths of the markdown files found.
    fn collect_markdown_files_with_depth(files: &[&str], depth: Option<usize>) -> Vec<String> {
        let root = unique_temp_dir("depth");
        for file in files {
            let path = root.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, "content").expect("write file");
        }

        let mut found = Vec::new();
        walk_markdown_files(&root, false, depth, |path| {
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
    fn scan_depth_limits_how_deep_the_walk_goes() {
        let files = [
            "top.md",
            "a/one.md",
            "a/b/two.md",
            "a/b/c/three.md",
            "a/b/c/d/four.md",
        ];
        // Depth 2 covers the root and one level of subdirectories.
        assert_eq!(
            collect_markdown_files_with_depth(&files, Some(2)),
            vec!["a/one.md", "top.md"]
        );
        assert_eq!(
            collect_markdown_files_with_depth(&files, Some(5)),
            vec![
                "a/b/c/d/four.md",
                "a/b/c/three.md",
                "a/b/two.md",
                "a/one.md",
                "top.md",
            ]
        );
        // None removes the limit.
        assert_eq!(collect_markdown_files_with_depth(&files, None).len(), 5);
    }

    #[cfg(unix)]
    #[test]
    fn scan_depth_bounds_cross_linked_symlinks() {
        // The #277 shape: every package links to every other through
        // node_modules, so an unlimited walk revisits the same trees
        // combinatorially through the mesh.
        let root = unique_temp_dir("crosslink");
        for package in 0..4 {
            let dir = root.join(format!("p{package}"));
            std::fs::create_dir_all(dir.join("node_modules")).expect("mkdir package");
            std::fs::write(dir.join("doc.md"), "# Test").expect("write doc");
        }
        for package in 0..4 {
            for other in 0..4 {
                if package != other {
                    std::os::unix::fs::symlink(
                        format!("../../p{other}"),
                        root.join(format!("p{package}/node_modules/p{other}")),
                    )
                    .expect("symlink package");
                }
            }
        }

        let mut found = 0;
        walk_markdown_files(&root, false, Some(3), |_| {
            found += 1;
            true
        });
        let _ = std::fs::remove_dir_all(&root);

        // One hop through node_modules is the most the depth allows; without
        // the limit every chain through the mesh is walked.
        assert!(found < 50, "{found} markdown files through the mesh");
    }
}
