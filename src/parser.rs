use std::{
    collections::HashMap,
    ops::Range,
    sync::atomic::{AtomicU32, Ordering},
};

use image::ImageReader;
use itertools::Itertools;
use pest::{
    Parser,
    iterators::{Pair, Pairs},
};
use pest_derive::Parser;
use ratatui::style::Color;

use crate::nodes::{
    image::ImageComponent,
    root::{Component, ComponentRoot},
    textcomponent::{BULLET, TASK_DONE, TASK_OPEN, TextComponent, TextNode},
    word::{MetaData, Word, WordType},
};

/// Process-wide monotonic counter for assigning unique IDs to `<details>`
/// blocks. Each parsed details summary gets a fresh ID so it can be addressed
/// by the runtime fold-toggle and selector independently of its position in
/// the document.
static DETAILS_ID_COUNTER: AtomicU32 = AtomicU32::new(0);

fn next_details_id() -> u32 {
    DETAILS_ID_COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Prepend `id` to the owning-details chain of every text component in
/// `components`. Used after parsing a `<details>` body so that nested
/// children (which may already carry inner IDs) correctly record the
/// outer-to-inner containment order.
fn tag_owning_details(components: &mut [Component], id: u32) {
    for c in components.iter_mut() {
        if let Component::TextComponent(tc) = c {
            tc.prepend_owning_details_id(id);
        }
    }
}

#[derive(Parser)]
#[grammar = "md.pest"]
pub struct MdParser;

pub fn parse_markdown(name: Option<&str>, content: &str, width: u16) -> ComponentRoot {
    match parse_tree(content) {
        Some(root) => root_to_components(name, root, content, width),
        None => ComponentRoot::new(name.map(str::to_string), Vec::new()),
    }
}

/// The width-independent half of parsing: grammar evaluation plus the
/// `ParseNode` tree. Re-wrapping at a new width can reuse this tree instead
/// of re-running the grammar.
fn parse_tree(content: &str) -> Option<ParseRoot> {
    let root: Pairs<'_, Rule> = MdParser::parse(Rule::txt, content).ok()?;
    let root_pair = root.into_iter().next().unwrap();
    let mut defs = LinkDefs::default();
    collect_link_defs(&root_pair, &mut defs);
    let lines = LineIndex::new(content);
    let children = parse_text(root_pair, &lines, &defs)
        .children_owned()
        .into_iter()
        .dedup_by(|x, y| {
            x.kind() == MdParseEnum::BlockSeparator && y.kind == MdParseEnum::BlockSeparator
        })
        .collect::<Vec<_>>();
    Some(ParseRoot::new(None, drop_separators_around_defs(children)))
}

/// Normalized label -> destination; the first definition of a label wins.
type LinkDefs = HashMap<String, String>;

/// Definitions may precede or follow their references, so collect them first.
fn collect_link_defs(pair: &Pair<'_, Rule>, defs: &mut LinkDefs) {
    if pair.as_rule() == Rule::link_def {
        let mut label = None;
        let mut target = None;
        for child in pair.clone().into_inner() {
            match child.as_rule() {
                Rule::link_def_label if label.is_none() => label = Some(child.as_str()),
                Rule::link_def_target if target.is_none() => target = Some(child.as_str()),
                _ => {}
            }
        }
        if let (Some(label), Some(target)) = (label, target) {
            let key = normalize_link_label(label);
            if !key.is_empty() {
                defs.entry(key)
                    .or_insert_with(|| strip_angle_brackets(target.trim()).to_owned());
            }
        }
        return;
    }
    for child in pair.clone().into_inner() {
        collect_link_defs(&child, defs);
    }
}

/// GFM normalization: case fold, trim, collapse internal whitespace.
fn normalize_link_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn strip_angle_brackets(dest: &str) -> &str {
    if dest.len() >= 2 && dest.starts_with('<') && dest.ends_with('>') {
        &dest[1..dest.len() - 1]
    } else {
        dest
    }
}

/// A separator beside a definition would render as a stray blank line.
fn drop_separators_around_defs(children: Vec<ParseNode>) -> Vec<ParseNode> {
    let mut kept = Vec::with_capacity(children.len());
    let mut iter = children.into_iter().peekable();
    while let Some(node) = iter.next() {
        let beside_def = node.kind() == MdParseEnum::BlockSeparator
            && (kept
                .last()
                .is_some_and(|n: &ParseNode| n.kind() == MdParseEnum::LinkDef)
                || iter
                    .peek()
                    .is_some_and(|n| n.kind() == MdParseEnum::LinkDef));
        if !beside_def {
            kept.push(node);
        }
    }
    kept
}

/// The width-dependent half: layout and post-processing.
fn root_to_components(
    name: Option<&str>,
    root: ParseRoot,
    content: &str,
    width: u16,
) -> ComponentRoot {
    let parse_root = ParseRoot::new(name.map(str::to_string), root.children_owned());
    let mut root = node_to_component(parse_root, width).add_missing_components();
    root.transform(width);
    root.recompute_visibility();
    root.map_rows_to_source(content);
    root
}

/// One-entry cache of the width-independent tree for the re-wrap path.
#[derive(Default)]
pub struct ReflowCache(Option<(String, ParseRoot)>);

/// Parse `content` at `width`, reusing the cached tree when the content has
/// not changed since the last call. Window resizes hit this path repeatedly
/// with unchanged content, where the grammar is the dominant cost.
pub fn reflow_document(
    name: Option<&str>,
    content: &str,
    width: u16,
    cache: &mut ReflowCache,
) -> ComponentRoot {
    if let Some((cached, tree)) = cache.0.as_ref()
        && cached == content
    {
        return root_to_components(name, tree.clone(), content, width);
    }
    let root = match parse_tree(content) {
        Some(root) => {
            cache.0 = Some((content.to_string(), root.clone()));
            root
        }
        None => return ComponentRoot::new(name.map(str::to_string), Vec::new()),
    };
    root_to_components(name, root, content, width)
}

/// Byte offsets where each line starts. pest's `line_col()` rescans the whole
/// document prefix per call; asking it per node made tree building quadratic.
/// Only `\n` starts a line: a lone `\r` does not, matching `line_col`.
struct LineIndex {
    first_line: usize,
    starts: Vec<usize>,
}

impl LineIndex {
    fn new(content: &str) -> Self {
        let mut starts = Vec::with_capacity(content.len() / 64 + 1);
        starts.push(0);
        for (i, b) in content.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self {
            first_line: 1,
            starts,
        }
    }

    /// The index of a single line that was cut out of the document.
    fn of_line(line: usize) -> Self {
        Self {
            first_line: line,
            starts: vec![0],
        }
    }

    /// The 1-based line number containing byte `offset`.
    fn line_of(&self, offset: usize) -> usize {
        self.first_line - 1 + self.starts.partition_point(|&start| start <= offset)
    }
}

fn parse_text(pair: Pair<'_, Rule>, lines: &LineIndex, defs: &LinkDefs) -> ParseNode {
    let first_line = lines.line_of(pair.as_span().start())
        + pair
            .as_str()
            .lines()
            .take_while(|line| line.trim().is_empty())
            .count();
    let source_lines = first_line..first_line + pair.as_str().trim().lines().count().max(1);
    let mut content = if pair.as_rule() == Rule::latex {
        convert_latex(pair.as_str())
    } else if pair.as_rule() == Rule::code_line {
        pair.as_str().replace('\t', "    ")
    } else if pair.as_rule() == Rule::hard_break {
        String::new()
    } else if matches!(
        pair.as_rule(),
        Rule::indented_code_line | Rule::indented_code_newline
    ) {
        pair.as_str().replace('\n', " ")
    } else if pair.as_rule() == Rule::link_data {
        strip_angle_brackets(pair.as_str())
            .replace("\\(", "(")
            .replace("\\)", ")")
    } else {
        inline_content(pair.as_str())
    };
    // \r has no semantic use and would garble terminal output. `replace` would
    // allocate and copy per node even though most text carries no \r.
    if content.contains('\r') {
        content.retain(|c| c != '\r');
    }
    let mut component = ParseNode::new_at_lines(pair.as_rule().into(), content, source_lines);
    if pair.as_rule() == Rule::link && is_html_tag(pair.as_str()) {
        component.set_kind(MdParseEnum::Word);
        return component;
    }
    let ref_label = match pair.as_rule() {
        Rule::link => ref_link_label(pair.as_str()),
        _ => None,
    };
    // A latex node carries the whole formula, converted as a unit so multi-word
    // expressions stay intact; its latex_word chunks would split it apart.
    // A link_def only feeds the definition map.
    if pair.as_rule() != Rule::latex && pair.as_rule() != Rule::link_def {
        let children = if pair.as_rule() == Rule::table {
            parse_table(pair, lines, defs)
        } else {
            parse_node_children(pair.into_inner(), lines, defs)
        };
        component.add_children(children);
        if let Some(label) = ref_label {
            resolve_ref_link(&mut component, &label, defs);
        }
    }
    component
}

/// The grammar matches any `<word>` as a link, but only `<scheme:...>` and
/// `<user@host>` are. The rest is HTML such as `<br>` and stays literal text.
fn is_html_tag(raw: &str) -> bool {
    let trimmed = raw.trim_start_matches(['\n', ' ', '\t']);
    let Some(target) = trimmed.strip_prefix('<') else {
        return false;
    };
    let is_url = target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let is_email = target.split_once('@').is_some_and(|(user, host)| {
        !user.is_empty() && host.starts_with(|c: char| c.is_ascii_alphanumeric())
    });
    !is_url && !is_email
}

/// The label a reference link resolves by; `None` for non-reference links.
fn ref_link_label(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start_matches(['\n', ' ', '\t']);
    if !trimmed.starts_with('[') || trimmed.starts_with("[[") {
        return None;
    }
    let inner = trimmed[1..].strip_suffix(']')?;
    // The text can hold an image with brackets of its own, the label cannot.
    let (text, label) = inner.rsplit_once("][").unwrap_or((inner, ""));
    // The collapsed `[text][]` resolves by the text itself.
    Some(if label.is_empty() { text } else { label }.to_owned())
}

/// Resolved refs gain a link-data child; unresolved ones become literal text.
fn resolve_ref_link(node: &mut ParseNode, label: &str, defs: &LinkDefs) {
    match defs.get(&normalize_link_label(label)) {
        Some(url) => node
            .children
            .push(ParseNode::new(MdParseEnum::LinkData, url.clone())),
        None => {
            node.set_kind(MdParseEnum::Word);
            node.children.clear();
        }
    }
}

/// Render a matched `$...$`/`$$...$$` formula as Unicode text. The raw span
/// still carries the delimiters and any whitespace that separated the formula
/// from the preceding word; that leading whitespace is preserved so the
/// rendered formula keeps its spacing in the surrounding text.
fn convert_latex(raw: &str) -> String {
    let leading_space = raw.starts_with([' ', '\t']);
    let inner = raw
        .trim()
        .trim_start_matches('$')
        .trim_end_matches('$')
        .trim();
    if exceeds_math_nesting(inner) {
        return raw.to_string();
    }
    let converted = latex_to_unicode::latex_to_unicode(inner);
    if leading_space && !converted.is_empty() {
        format!(" {converted}")
    } else {
        converted
    }
}

/// The conversion parser recurses per nested group or environment, so a
/// malicious formula can overflow the stack. Genuine formulas nest shallowly;
/// beyond this depth the formula is left as literal text instead.
const MAX_MATH_NESTING: usize = 64;

fn exceeds_math_nesting(formula: &str) -> bool {
    let mut depth = 0usize;
    let mut chars = formula.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                depth += 1;
                if depth > MAX_MATH_NESTING {
                    return true;
                }
            }
            '}' => depth = depth.saturating_sub(1),
            '\\' => {
                let word: String = chars
                    .clone()
                    .take_while(|c| c.is_alphabetic())
                    .take(5)
                    .collect();
                match word.as_str() {
                    "begin" => {
                        depth += 1;
                        if depth > MAX_MATH_NESTING {
                            return true;
                        }
                    }
                    "end" => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    false
}

fn parse_node_children(
    pair: Pairs<'_, Rule>,
    lines: &LineIndex,
    defs: &LinkDefs,
) -> Vec<ParseNode> {
    let mut children = Vec::new();
    for inner_pair in pair {
        children.push(parse_text(inner_pair, lines, defs));
    }
    children
}

/// The cells of a table, with as many in every row as there are columns: a
/// short row gets empty cells and the surplus of a long one is dropped.
fn parse_table(table: Pair<'_, Rule>, lines: &LineIndex, defs: &LinkDefs) -> Vec<ParseNode> {
    let (separators, rows): (Vec<_>, Vec<_>) = table
        .into_inner()
        .partition(|pair| pair.as_rule() == Rule::table_separator);
    let column_count = separators.len();
    let mut children = Vec::new();
    for (i, row) in rows.into_iter().enumerate() {
        let line = LineIndex::of_line(lines.line_of(row.as_span().start()));
        let mut cells = parse_table_row(row.as_str().trim(), column_count, &line, defs);
        if i == 0 && cells.len() != column_count {
            // Without separators the table counts as malformed.
            return cells;
        }
        cells.resize_with(column_count, || {
            ParseNode::new(MdParseEnum::TableCell, String::new())
        });
        children.extend(cells);
    }
    children.extend(
        separators
            .into_iter()
            .map(|pair| parse_text(pair, lines, defs)),
    );
    children
}

fn parse_table_row(
    row: &str,
    column_count: usize,
    lines: &LineIndex,
    defs: &LinkDefs,
) -> Vec<ParseNode> {
    let parse = |rule, text| {
        MdParser::parse(rule, text)
            .map(|pairs| parse_node_children(pairs, lines, defs))
            .unwrap_or_default()
    };
    // A `|` inside code or math is part of the cell, as long as the row then
    // has the right number of cells. Otherwise every unescaped `|` ends one.
    let cells = parse(Rule::table_row, row);
    if cells.len() == column_count {
        return cells;
    }
    split_at_pipes(row)
        .into_iter()
        .flat_map(|cell| parse(Rule::table_cell, cell))
        .collect()
}

fn split_at_pipes(row: &str) -> Vec<&str> {
    let row = row.strip_prefix('|').unwrap_or(row);
    let mut cells = Vec::new();
    let mut start = 0;
    for (i, _) in row.match_indices('|') {
        if !row[..i].ends_with('\\') {
            cells.push(&row[start..i]);
            start = i + 1;
        }
    }
    if start < row.len() {
        cells.push(&row[start..]);
    }
    cells
}

/// Whitespace around a newline marks the break, not content: a trailing run
/// before the newline collapses, and the break itself becomes one space.
fn inline_content(raw: &str) -> String {
    let mut content = String::with_capacity(raw.len());
    let mut after_break = false;
    for c in raw.chars() {
        match c {
            '\n' => {
                while content.ends_with([' ', '\t', '\r']) {
                    content.pop();
                }
                content.push(' ');
                after_break = true;
            }
            ' ' | '\t' if after_break => {}
            _ => {
                after_break = false;
                content.push(c);
            }
        }
    }
    content
}

fn node_to_component(root: ParseRoot, width: u16) -> ComponentRoot {
    let mut children = Vec::new();
    let name = root.file_name().clone();
    for component in root.children_owned() {
        children.extend(parse_components(component, width, name.as_deref()));
    }

    ComponentRoot::new(name, children)
}

fn parse_components(parse_node: ParseNode, width: u16, doc: Option<&str>) -> Vec<Component> {
    if parse_node.kind() == MdParseEnum::Details {
        return parse_details(parse_node, width, doc);
    }
    // A link reference definition renders nothing.
    if parse_node.kind() == MdParseEnum::LinkDef {
        return Vec::new();
    }
    let source_lines = parse_node.source_lines();
    let mut component = parse_component(parse_node, width, doc);
    if let Component::TextComponent(text) = &mut component {
        text.set_source_lines(source_lines);
    }
    vec![component]
}

fn parse_details(parse_node: ParseNode, width: u16, doc: Option<&str>) -> Vec<Component> {
    let mut summary_lines = parse_node.source_lines().start..parse_node.source_lines().start + 1;
    let mut header_text = String::from("Details");
    let mut body_components: Vec<Component> = Vec::new();
    let mut open_attr_present = false;

    for child in parse_node.children_owned() {
        match child.kind() {
            MdParseEnum::DetailsOpenAttr => {
                open_attr_present = true;
            }
            MdParseEnum::DetailsSummary => {
                summary_lines = child.source_lines();
                let text: String = get_leaf_nodes(child)
                    .into_iter()
                    .map(|n| n.content().to_string())
                    .collect::<Vec<_>>()
                    .join("");
                let trimmed = text.trim().to_string();
                if !trimmed.is_empty() {
                    header_text = trimmed;
                }
            }
            MdParseEnum::DetailsBody => {
                for body_child in child.children_owned() {
                    body_components.extend(parse_components(body_child, width, doc));
                }
            }
            _ => {
                body_components.extend(parse_components(child, width, doc));
            }
        }
    }

    let id = next_details_id();
    tag_owning_details(&mut body_components, id);

    let body_len = body_components.len();
    let folded = !open_attr_present;

    let mut out = Vec::with_capacity(1 + body_len);
    let mut summary = TextComponent::new(
        TextNode::DetailsSummary {
            id,
            folded,
            body_len,
        },
        vec![Word::new(header_text, WordType::Normal)],
    );
    summary.set_source_lines(summary_lines);
    out.push(Component::TextComponent(summary));
    out.extend(body_components);
    out
}

fn is_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Resolve relative image paths against the document's directory, like links.
fn resolve_image_path(doc: Option<&str>, path: &str) -> String {
    if std::path::Path::new(path).is_absolute() {
        return path.to_string();
    }
    match doc.and_then(|file| std::path::Path::new(file).parent()) {
        Some(dir) => dir.join(path).to_string_lossy().into_owned(),
        None => path.to_string(),
    }
}

fn is_critic_content(kind: MdParseEnum) -> bool {
    matches!(
        kind,
        MdParseEnum::CriticHighlight
            | MdParseEnum::CriticCodeHighlight
            | MdParseEnum::CriticComment
    )
}

fn parse_component(parse_node: ParseNode, width: u16, doc: Option<&str>) -> Component {
    match parse_node.kind() {
        MdParseEnum::Image => {
            let leaf_nodes = get_leaf_nodes(parse_node);
            let mut alt_text = String::new();
            let mut image = None;
            for node in leaf_nodes {
                if node.kind() == MdParseEnum::AltText {
                    node.content().clone_into(&mut alt_text);
                } else if is_url(node.content()) {
                    #[cfg(feature = "network")]
                    {
                        let mut buf = Vec::new();
                        image = ureq::get(node.content()).call().ok().and_then(|b| {
                            let noe = b.into_body().read_to_vec();
                            noe.ok().and_then(|b| {
                                buf = b;
                                image::load_from_memory(&buf).ok()
                            })
                        });
                    }
                    #[cfg(not(feature = "network"))]
                    {
                        image = None;
                    }
                } else {
                    let resolved = resolve_image_path(doc, node.content());
                    image = ImageReader::open(&resolved)
                        .ok()
                        .and_then(|r| r.decode().ok());
                }
            }

            if let Some(img) = image.as_ref() {
                let comp = ImageComponent::new(img.to_owned(), width, alt_text.clone());
                Component::Image(comp)
            } else {
                let word = [
                    Word::new("Image".to_string(), WordType::Normal),
                    Word::new(" ".to_owned(), WordType::Normal),
                    Word::new("not".to_owned(), WordType::Normal),
                    Word::new(" ".to_owned(), WordType::Normal),
                    Word::new("found".to_owned(), WordType::Normal),
                    Word::new("/".to_owned(), WordType::Normal),
                    Word::new("fetched".to_owned(), WordType::Normal),
                    Word::new(" ".to_owned(), WordType::Normal),
                    Word::new(format!("[{alt_text}]"), WordType::Normal),
                ];

                let comp = TextComponent::new(TextNode::Paragraph, word.into());
                Component::TextComponent(comp)
            }
        }

        MdParseEnum::Quote => {
            let leaf_nodes = get_leaf_nodes(parse_node);
            let mut words = Vec::new();
            for node in leaf_nodes {
                let word_type = WordType::from(node.kind());
                let mut content = node.content().to_owned();

                if matches!(node.kind(), MdParseEnum::WikiLink | MdParseEnum::InlineLink) {
                    let comp = Word::new(content.clone(), WordType::LinkData);
                    words.push(comp);
                }
                if content.starts_with(' ') && !is_critic_content(node.kind()) {
                    content.remove(0);
                    let comp = Word::new(" ".to_owned(), word_type);
                    words.push(comp);
                }
                words.push(Word::new(content, word_type).at_line(node.source_lines().start));
            }
            if let Some(w) = words.first_mut() {
                w.set_content(w.content().trim_start().to_owned());
            }
            Component::TextComponent(TextComponent::new(TextNode::Quote, words))
        }

        MdParseEnum::Heading => {
            let indent = parse_node
                .content()
                .chars()
                .take_while(|c| *c == '#')
                .count();
            let leaf_nodes = get_leaf_nodes(parse_node);
            let mut words = Vec::new();

            words.push(Word::new(
                String::new(),
                WordType::MetaInfo(MetaData::HeadingLevel(indent as u8)),
            ));

            if indent > 1 {
                words.push(Word::new(
                    format!("{} ", "#".repeat(indent)),
                    WordType::Normal,
                ));
            }

            for node in leaf_nodes {
                let word_type = WordType::from(node.kind());
                let mut content = node
                    .content()
                    .to_owned()
                    .chars()
                    .dedup_by(|x, y| *x == ' ' && *y == ' ')
                    .collect::<String>();

                if matches!(node.kind(), MdParseEnum::WikiLink | MdParseEnum::InlineLink) {
                    let comp = Word::new(content.clone(), WordType::LinkData);
                    words.push(comp);
                }

                if content.starts_with(' ') && !is_critic_content(node.kind()) {
                    content.remove(0);
                    let comp = Word::new(" ".to_owned(), word_type);
                    words.push(comp);
                }
                words.push(Word::new(content, word_type).at_line(node.source_lines().start));
            }

            if let Some(w) = words
                .iter_mut()
                .filter(|f| f.kind() == WordType::Normal)
                .nth(1)
                && indent > 1
            {
                w.set_content(w.content().trim_start().to_owned());
            }

            Component::TextComponent(TextComponent::new(TextNode::Heading, words))
        }

        MdParseEnum::Paragraph => {
            let leaf_nodes = get_leaf_nodes(parse_node);
            let mut words = Vec::new();
            for node in leaf_nodes {
                let word_type = WordType::from(node.kind());
                let mut content = node.content().to_owned();

                if matches!(node.kind(), MdParseEnum::WikiLink | MdParseEnum::InlineLink) {
                    let comp = Word::new(content.clone(), WordType::LinkData);
                    words.push(comp);
                }

                if content.starts_with(' ') && !is_critic_content(node.kind()) {
                    content.remove(0);
                    let comp = Word::new(" ".to_owned(), word_type);
                    words.push(comp);
                }
                words.push(Word::new(content, word_type).at_line(node.source_lines().start));
            }
            if let Some(w) = words.first_mut() {
                w.set_content(w.content().trim_start().to_owned());
            }
            Component::TextComponent(TextComponent::new(TextNode::Paragraph, words))
        }

        MdParseEnum::CodeBlock => {
            let leaf_nodes = get_leaf_nodes(parse_node);
            let mut words = Vec::new();

            let mut space_indented = false;

            for node in leaf_nodes {
                if node.kind() == MdParseEnum::CodeBlockStrSpaceIndented {
                    space_indented = true;
                }
                let word_type = WordType::from(node.kind());
                let content = node.content().to_owned();
                words.push(vec![Word::new(content, word_type)]);
            }

            if space_indented {
                words.push(vec![Word::new(
                    " ".to_owned(),
                    WordType::CodeBlock(Color::Reset),
                )]);
            }

            Component::TextComponent(TextComponent::new_formatted(TextNode::CodeBlock, words))
        }

        MdParseEnum::ListContainer => {
            let mut words = Vec::new();
            for child in parse_node.children_owned() {
                let kind = child.kind();
                let leaf_nodes = get_leaf_nodes(child);
                let mut inner_words = Vec::new();
                let mut unordered_marker = BULLET;
                for node in leaf_nodes {
                    match node.kind() {
                        MdParseEnum::TaskOpen => {
                            unordered_marker = TASK_OPEN;
                            continue;
                        }
                        MdParseEnum::TaskClosed => {
                            unordered_marker = TASK_DONE;
                            continue;
                        }
                        _ => (),
                    }
                    let word_type = WordType::from(node.kind());

                    let mut content = match node.kind() {
                        MdParseEnum::Indent => node.content().to_owned(),
                        _ => node
                            .content()
                            .chars()
                            .dedup_by(|x, y| *x == ' ' && *y == ' ')
                            .collect(),
                    };

                    if matches!(node.kind(), MdParseEnum::WikiLink | MdParseEnum::InlineLink) {
                        let comp = Word::new(content.clone(), WordType::LinkData);
                        inner_words.push(comp);
                    }
                    if content.starts_with(' ')
                        && node.kind() != MdParseEnum::Indent
                        && !is_critic_content(node.kind())
                    {
                        content.remove(0);
                        let comp = Word::new(" ".to_owned(), word_type);
                        inner_words.push(comp);
                    }

                    inner_words
                        .push(Word::new(content, word_type).at_line(node.source_lines().start));
                }
                if kind == MdParseEnum::UnorderedList {
                    inner_words.push(Word::new(
                        "X".to_owned(),
                        WordType::MetaInfo(MetaData::UList),
                    ));
                    let list_symbol = Word::new(unordered_marker.to_owned(), WordType::ListMarker);
                    inner_words.insert(1, list_symbol);
                } else if kind == MdParseEnum::OrderedList {
                    inner_words.push(Word::new(
                        "X".to_owned(),
                        WordType::MetaInfo(MetaData::OList),
                    ));
                }
                words.push(inner_words);
            }
            Component::TextComponent(TextComponent::new_formatted(TextNode::List, words))
        }

        MdParseEnum::Table => {
            let mut words = Vec::new();
            let mut meta_info = Vec::new();
            for cell in parse_node.children_owned() {
                if cell.kind() == MdParseEnum::TableSeparator {
                    meta_info.push(Word::new(
                        cell.content().to_owned(),
                        WordType::MetaInfo(MetaData::ColumnsCount),
                    ));
                    continue;
                }
                let mut inner_words = Vec::new();

                if cell.children().is_empty() {
                    words.push(inner_words);
                    continue;
                }

                for word in get_leaf_nodes(cell) {
                    let word_type = WordType::from(word.kind());
                    let mut content = word.content().replace("\\|", "|");

                    if matches!(word.kind(), MdParseEnum::WikiLink | MdParseEnum::InlineLink) {
                        let comp = Word::new(content.clone(), WordType::LinkData);
                        inner_words.push(comp);
                    }

                    if content.starts_with(' ') && !is_critic_content(word.kind()) {
                        content.remove(0);
                        let comp = Word::new(" ".to_owned(), word_type);
                        inner_words.push(comp);
                    }

                    inner_words
                        .push(Word::new(content, word_type).at_line(word.source_lines().start));
                }
                words.push(inner_words);
            }
            Component::TextComponent(TextComponent::new_formatted_with_meta(
                TextNode::Table(vec![], vec![]),
                words,
                meta_info,
            ))
        }

        MdParseEnum::BlockSeparator => {
            Component::TextComponent(TextComponent::new(TextNode::LineBreak, Vec::new()))
        }
        MdParseEnum::HorizontalSeparator => Component::TextComponent(TextComponent::new(
            TextNode::HorizontalSeparator,
            Vec::new(),
        )),
        MdParseEnum::Footnote => {
            let mut words = Vec::new();
            let foot_ref = parse_node.children().first().unwrap().to_owned();
            words.push(Word::new(foot_ref.content, WordType::FootnoteData));
            let _rest = parse_node
                .children_owned()
                .into_iter()
                .skip(1)
                .map(|e| e.content)
                .collect::<String>();
            words.push(Word::new(_rest, WordType::Footnote));
            Component::TextComponent(TextComponent::new(TextNode::Footnote, words))
        }
        _ => unreachable!("Not a block-level kind: {:?}", parse_node.kind()),
    }
}

fn emphasis_word_kind(container: MdParseEnum) -> Option<MdParseEnum> {
    match container {
        MdParseEnum::ItalicStr => Some(MdParseEnum::Italic),
        MdParseEnum::BoldStr => Some(MdParseEnum::Bold),
        MdParseEnum::BoldItalicStr => Some(MdParseEnum::BoldItalic),
        MdParseEnum::StrikethroughStr => Some(MdParseEnum::Strikethrough),
        MdParseEnum::CodeStr => Some(MdParseEnum::Code),
        _ => None,
    }
}

/// Emphasis wrapping a link (or a link wrapping emphasis): the word carries
/// both marks so styling and link selection see one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Emphasis {
    Bold,
    Italic,
    BoldItalic,
}

impl Emphasis {
    fn of_container(kind: MdParseEnum) -> Option<Self> {
        match kind {
            MdParseEnum::BoldStr => Some(Self::Bold),
            MdParseEnum::ItalicStr => Some(Self::Italic),
            MdParseEnum::BoldItalicStr => Some(Self::BoldItalic),
            _ => None,
        }
    }

    fn link_kind(self) -> MdParseEnum {
        match self {
            Self::Bold => MdParseEnum::BoldLink,
            Self::Italic => MdParseEnum::ItalicLink,
            Self::BoldItalic => MdParseEnum::BoldItalicLink,
        }
    }
}

fn get_leaf_nodes(node: ParseNode) -> Vec<ParseNode> {
    get_leaf_nodes_ctx(node, false, None)
}

fn get_leaf_nodes_ctx(
    node: ParseNode,
    in_link: bool,
    emphasis: Option<Emphasis>,
) -> Vec<ParseNode> {
    let mut leaf_nodes = Vec::new();

    // Insert separator information between links. Only the link container
    // gets one: separators inside link text would split its word group.
    if node.kind() == MdParseEnum::Link && !in_link {
        let comp = if node.content().starts_with(' ') {
            ParseNode::new(MdParseEnum::Word, " ".to_owned())
        } else {
            ParseNode::new(MdParseEnum::Word, String::new())
        };
        leaf_nodes.push(comp);
    }

    // Preserve the boundary between adjacent CriticMarkup annotations.
    if node.kind() == MdParseEnum::CriticMarkup {
        leaf_nodes.push(ParseNode::new(MdParseEnum::Word, String::new()));
    }

    if matches!(
        node.kind(),
        MdParseEnum::CodeStr
            | MdParseEnum::ItalicStr
            | MdParseEnum::BoldStr
            | MdParseEnum::BoldItalicStr
            | MdParseEnum::StrikethroughStr
    ) && node.content().starts_with(' ')
    {
        let comp = ParseNode::new(MdParseEnum::Word, " ".to_owned());
        leaf_nodes.push(comp);
    }

    if node.children().is_empty() {
        // Formatting containers (italic/bold/code/strikethrough) with no named
        // children arise when the grammar matches only silent content — e.g.
        // bare newlines between asterisks in CRLF documents.  Nothing to
        // render; skip so WordType::from is never called on a container type.
        if !matches!(
            node.kind(),
            MdParseEnum::ItalicStr
                | MdParseEnum::BoldStr
                | MdParseEnum::BoldItalicStr
                | MdParseEnum::StrikethroughStr
                | MdParseEnum::CodeStr
        ) {
            let mut node = node;
            if let Some(emphasis) = emphasis.filter(|_| node.kind() == MdParseEnum::Link) {
                node.set_kind(emphasis.link_kind());
            }
            if in_link {
                node.set_kind(match node.kind() {
                    MdParseEnum::Bold => MdParseEnum::BoldLink,
                    MdParseEnum::Italic => MdParseEnum::ItalicLink,
                    MdParseEnum::BoldItalic => MdParseEnum::BoldItalicLink,
                    kind => kind,
                });
            }
            leaf_nodes.push(node);
        }
    } else {
        let emphasis_word = emphasis_word_kind(node.kind());
        let mut prev_emphasis_word = false;
        let child_in_link = in_link || node.kind() == MdParseEnum::Link;
        let node_emphasis = Emphasis::of_container(node.kind()).or(emphasis);
        for child in node.children_owned() {
            let is_emphasis_word = emphasis_word.is_some_and(|word| child.kind() == word);
            if prev_emphasis_word && is_emphasis_word && !child.content().starts_with(' ') {
                // Soft line breaks inside emphasis produce separate word nodes
                // without the whitespace that `parse_text` injects elsewhere.
                leaf_nodes.push(ParseNode::new(MdParseEnum::Word, " ".to_owned()));
            }
            let child_emphasis = Emphasis::of_container(child.kind()).or(node_emphasis);
            leaf_nodes.append(&mut get_leaf_nodes_ctx(
                child,
                child_in_link,
                child_emphasis,
            ));
            prev_emphasis_word = is_emphasis_word;
        }
    }
    leaf_nodes
}

pub fn print_from_root(root: &ComponentRoot) {
    for child in root.components() {
        print_component(child, 0);
    }
}

fn print_component(component: &TextComponent, _depth: usize) {
    println!(
        "Component: {:?}, height: {}, y_offset: {}",
        component.kind(),
        component.height(),
        component.y_offset()
    );
    component.meta_info().iter().for_each(|w| {
        println!("Meta: {}, kind: {:?}", w.content(), w.kind());
    });
    component.content().iter().for_each(|w| {
        w.iter().for_each(|w| {
            println!("Content:{}, kind: {:?}", w.content(), w.kind());
        });
    });
}

#[derive(Debug, Clone)]
pub struct ParseRoot {
    file_name: Option<String>,
    children: Vec<ParseNode>,
}

impl ParseRoot {
    #[must_use]
    pub fn new(file_name: Option<String>, children: Vec<ParseNode>) -> Self {
        Self {
            file_name,
            children,
        }
    }

    #[must_use]
    pub fn children(&self) -> &Vec<ParseNode> {
        &self.children
    }

    #[must_use]
    pub fn children_owned(self) -> Vec<ParseNode> {
        self.children
    }

    #[must_use]
    pub fn file_name(&self) -> Option<String> {
        self.file_name.clone()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseNode {
    kind: MdParseEnum,
    content: String,
    children: Vec<ParseNode>,
    source_lines: Range<usize>,
}

impl ParseNode {
    #[must_use]
    pub fn new(kind: MdParseEnum, content: String) -> Self {
        Self::new_at_lines(kind, content, 0..0)
    }

    #[must_use]
    pub fn new_at_lines(kind: MdParseEnum, content: String, source_lines: Range<usize>) -> Self {
        Self {
            kind,
            content,
            children: Vec::new(),
            source_lines,
        }
    }

    #[must_use]
    pub fn kind(&self) -> MdParseEnum {
        self.kind
    }

    pub fn set_kind(&mut self, kind: MdParseEnum) {
        self.kind = kind;
    }

    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    #[must_use]
    pub fn source_lines(&self) -> Range<usize> {
        self.source_lines.clone()
    }

    pub fn add_children(&mut self, children: Vec<ParseNode>) {
        self.children.extend(children);
    }

    #[must_use]
    pub fn children(&self) -> &Vec<ParseNode> {
        &self.children
    }

    #[must_use]
    pub fn children_owned(self) -> Vec<ParseNode> {
        self.children
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdParseEnum {
    AltText,
    BlockSeparator,
    Bold,
    BoldItalic,
    BoldItalicLink,
    BoldItalicStr,
    BoldLink,
    BoldStr,
    Caution,
    Code,
    CodeBlock,
    CodeBlockStr,
    CodeBlockStrSpaceIndented,
    CodeStr,
    CriticComment,
    CriticCodeHighlight,
    CriticHighlight,
    CriticMarkup,
    CriticPrefix,
    Details,
    DetailsBody,
    DetailsOpenAttr,
    DetailsSummary,
    Digit,
    FootnoteRef,
    Footnote,
    HardBreak,
    Heading,
    HorizontalSeparator,
    Image,
    Imortant,
    Indent,
    InlineLink,
    Italic,
    ItalicLink,
    ItalicStr,
    Latex,
    Link,
    LinkData,
    LinkDef,
    ListContainer,
    Note,
    OrderedList,
    PLanguage,
    Paragraph,
    Quote,
    Sentence,
    Strikethrough,
    StrikethroughStr,
    Table,
    TableCell,
    TableSeparator,
    TaskClosed,
    TaskOpen,
    Tip,
    UnorderedList,
    Warning,
    WikiLink,
    Word,
}

impl From<Rule> for MdParseEnum {
    fn from(value: Rule) -> Self {
        match value {
            Rule::word | Rule::h_word | Rule::latex_word | Rule::t_word => Self::Word,
            Rule::indent => Self::Indent,
            Rule::italic_word_var_1 | Rule::italic_word_var_2 => Self::Italic,
            Rule::italic_var_1 | Rule::italic_var_2 => Self::ItalicStr,
            Rule::bold_word => Self::Bold,
            Rule::bold => Self::BoldStr,
            Rule::bold_italic_word => Self::BoldItalic,
            Rule::bold_italic => Self::BoldItalicStr,
            Rule::strikethrough_word => Self::Strikethrough,
            Rule::strikethrough => Self::StrikethroughStr,
            Rule::code_word => Self::Code,
            Rule::code => Self::CodeStr,
            Rule::critic_comment => Self::CriticComment,
            Rule::critic_code_highlight => Self::CriticCodeHighlight,
            Rule::critic_highlight => Self::CriticHighlight,
            Rule::critic_markup => Self::CriticMarkup,
            Rule::critic_prefix => Self::CriticPrefix,
            Rule::programming_language => Self::PLanguage,
            Rule::link_word
            | Rule::link_line
            | Rule::link
            | Rule::wiki_link_word
            | Rule::link_star => Self::Link,
            Rule::wiki_link_alone => Self::WikiLink,
            Rule::inline_link | Rule::inline_link_wrapper => Self::InlineLink,
            Rule::o_list_counter | Rule::digit => Self::Digit,
            Rule::task_open => Self::TaskOpen,
            Rule::task_complete => Self::TaskClosed,
            Rule::code_line => Self::CodeBlockStr,
            Rule::indented_code_line | Rule::indented_code_newline => {
                Self::CodeBlockStrSpaceIndented
            }
            Rule::sentence | Rule::t_sentence | Rule::footnote_sentence => Self::Sentence,
            Rule::hard_break => Self::HardBreak,
            Rule::table_cell | Rule::table_line => Self::TableCell,
            Rule::table_separator => Self::TableSeparator,
            Rule::u_list => Self::UnorderedList,
            Rule::o_list => Self::OrderedList,
            Rule::h1 | Rule::h2 | Rule::h3 | Rule::h4 | Rule::h5 | Rule::h6 | Rule::heading => {
                Self::Heading
            }
            Rule::list_container => Self::ListContainer,
            Rule::paragraph => Self::Paragraph,
            Rule::code_block | Rule::indented_code_block => Self::CodeBlock,
            Rule::table => Self::Table,
            Rule::quote => Self::Quote,
            Rule::block_sep => Self::BlockSeparator,
            Rule::horizontal_sep => Self::HorizontalSeparator,
            Rule::link_data | Rule::wiki_link_data => Self::LinkData,
            Rule::link_def => Self::LinkDef,
            Rule::details => Self::Details,
            Rule::details_body => Self::DetailsBody,
            Rule::details_open_attr => Self::DetailsOpenAttr,
            Rule::summary | Rule::summary_text => Self::DetailsSummary,
            Rule::warning => Self::Warning,
            Rule::note => Self::Note,
            Rule::tip => Self::Tip,
            Rule::important => Self::Imortant,
            Rule::caution => Self::Caution,
            Rule::p_char
            | Rule::t_char
            | Rule::link_presentation_char
            | Rule::link_data_char
            | Rule::wiki_link_char
            | Rule::normal
            | Rule::t_normal
            | Rule::comment
            | Rule::txt
            | Rule::task_marker
            | Rule::quote_prefix
            | Rule::code_block_prefix
            | Rule::table_prefix
            | Rule::emphasis_newline
            | Rule::list_prefix
            | Rule::forbidden_sentence_prefix => Self::Paragraph,
            Rule::latex => Self::Latex,
            Rule::image => Self::Image,
            Rule::alt_word | Rule::alt_text => Self::AltText,
            Rule::footnote_ref => Self::FootnoteRef,
            Rule::footnote => Self::Footnote,
            Rule::heading_prefix
            | Rule::syntax_start
            | Rule::t_syntax_start
            | Rule::alt_char
            | Rule::b_char
            | Rule::c_char
            | Rule::c_line_char
            | Rule::comment_char
            | Rule::i_char_var_1
            | Rule::i_char_var_2
            | Rule::latex_char
            | Rule::quote_marking
            | Rule::inline_link_char
            | Rule::s_char
            | Rule::WHITESPACE_S
            | Rule::wiki_link
            | Rule::link_emphasis
            | Rule::ref_link_line
            | Rule::link_text
            | Rule::link_label
            | Rule::link_image
            | Rule::link_image_url
            | Rule::h_link
            | Rule::link_def_label
            | Rule::link_def_target
            | Rule::link_title
            | Rule::link_target
            | Rule::link_space
            | Rule::link_data_parens
            | Rule::wiki_presentation_char
            | Rule::footnote_ref_container
            | Rule::table_row
            | Rule::table_separators
            | Rule::table_head
            | Rule::other_block
            | Rule::details_open_tag
            | Rule::details_close_tag
            | Rule::summary_open_tag
            | Rule::summary_close_tag => {
                unreachable!("Structural rule {value:?} reached the parse tree")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::textcomponent::TextNode;

    #[test]
    fn source_lines_track_their_document_position() {
        // Line numbers drive the editor jump and resume position.
        let markdown = parse_markdown(None, "para one\n\npara two\n\npara three\n", 80);
        let ranges: Vec<_> = markdown
            .components()
            .iter()
            .map(|c| c.source_lines())
            .collect();
        assert_eq!(ranges, [1..2, 2..3, 3..4, 4..5, 5..6, 0..0]);

        let markdown = parse_markdown(None, "\n\npara one\n", 80);
        let ranges: Vec<_> = markdown
            .components()
            .iter()
            .map(|c| c.source_lines())
            .collect();
        assert_eq!(ranges, [2..3, 3..4, 0..0]);

        let markdown = parse_markdown(None, "para one\r\n\r\npara two\r\n", 80);
        let ranges: Vec<_> = markdown
            .components()
            .iter()
            .map(|c| c.source_lines())
            .collect();
        assert_eq!(ranges, [1..2, 2..3, 3..4, 0..0]);

        let markdown = parse_markdown(None, "# Head\n\nbody\n\n- a\n- b\n", 80);
        let ranges: Vec<_> = markdown
            .components()
            .iter()
            .map(|c| c.source_lines())
            .collect();
        assert_eq!(ranges, [1..2, 2..3, 3..4, 4..5, 5..7, 0..0]);
    }

    #[test]
    fn crlf_words_carry_no_carriage_returns() {
        // A stray \r garbles terminal output and skews layout math.
        let markdown = parse_markdown(None, "foo\r\nbar\r\n\r\n# Headér\r\n", 60);
        for word in markdown.words() {
            assert!(
                !word.content().contains('\r'),
                "word {:?} kept a carriage return",
                word.content()
            );
        }
    }

    #[test]
    fn latex_renders_as_unicode() {
        // Inline math becomes readable Unicode and carries its own word type.
        let markdown = parse_markdown(None, "Energy is $E = mc^2$.\n", 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("E = mc²"), "got: {text:?}");
        assert!(
            markdown.words().iter().any(|w| w.kind() == WordType::LaTeX),
            "no LaTeX-typed word in {text:?}"
        );
    }

    #[test]
    fn latex_keeps_spacing_with_surrounding_text() {
        // A formula must not fuse with the words around it.
        let markdown = parse_markdown(None, "Inline $x^2$ math\n", 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("Inline x² math"), "got: {text:?}");
    }

    #[test]
    fn display_latex_renders_as_unicode() {
        let single = parse_markdown(None, "$$\\sum_{i=1}^n i$$\n", 80);
        let text: String = single.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("∑"), "single-line display: {text:?}");

        // The block form with a newline right after the opening delimiters.
        let block = parse_markdown(None, "$$\n\\int_0^1 x^2 dx\n$$\n", 80);
        let text: String = block.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("∫"), "multi-line display: {text:?}");
    }

    #[test]
    fn latex_converts_inside_tables_and_quotes() {
        let table = parse_markdown(
            None,
            "| Sym | Value |\n| :--- | :--- |\n| pi | $\\pi$ |\n",
            80,
        );
        let text: String = table.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("π"), "table math: {text:?}");

        let quote = parse_markdown(None, "> Note: $x^2$ holds.\n", 80);
        let text: String = quote.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("x²"), "quote math: {text:?}");
    }

    #[test]
    fn latex_leaves_code_and_currency_alone() {
        // Code spans, code blocks, and currency keep their literal `$`.
        let inline = parse_markdown(None, "Use `$x^2$` here.\n", 80);
        let text: String = inline.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("$x^2$"), "inline code converted: {text:?}");

        let block = parse_markdown(None, "```\n$x^2$\n```\n", 80);
        let text: String = block.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("$x^2$"), "code block converted: {text:?}");

        let currency = parse_markdown(None, "It costs $5 today.\n", 80);
        let text: String = currency.words().iter().map(|w| w.content()).collect();
        assert!(text.contains("$5"), "currency converted: {text:?}");
    }

    #[test]
    fn latex_handles_malformed_formulas_without_panicking() {
        // The grammar guarantees a non-empty formula, but braces and commands
        // can be unbalanced or unknown; rendering must degrade, never panic.
        for doc in [
            "$x$\n",
            "$\\frac{a}$\n",
            "$\\sqrt{}$\n",
            "$\\sqrt[$\n",
            "$\\hat{\\sqrt{a}$\n",
            "$\\text{unclosed$\n",
            "$\\left($\n",
            "$\\begin{cases} x$\n",
        ] {
            let markdown = parse_markdown(None, doc, 80);
            let _text: String = markdown.words().iter().map(|w| w.content()).collect();
        }
    }

    #[test]
    fn latex_leaves_pathologically_nested_formulas_literal() {
        // The conversion parser recurses per nested group or environment, so
        // deep input would overflow the stack. It must degrade to literal text
        // instead; a crash here would abort the whole test process.
        let braces = "$".to_string() + &"{".repeat(10_000) + "$\n";
        let markdown = parse_markdown(None, &braces, 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(text.contains('{'), "deep braces were converted: {text:?}");

        let begins = "$".to_string() + &r"\begin{pmatrix}".repeat(2_000) + "$\n";
        let markdown = parse_markdown(None, &begins, 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(
            text.contains("begin"),
            "deep environments were converted: {text:?}"
        );
    }

    #[test]
    fn latex_still_converts_realistically_nested_formulas() {
        // Ten levels of nesting is far beyond genuine formulas but must convert.
        let mut deep = String::from("x");
        for _ in 0..10 {
            deep = format!("\\frac{{{deep}}}{{2}}");
        }
        let doc = format!("${deep}$\n");
        let markdown = parse_markdown(None, &doc, 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(
            text.contains('/'),
            "nested fractions not converted: {text:?}"
        );
        assert!(!text.contains("\\frac"), "raw command leaked: {text:?}");
    }

    fn link_urls(markdown: &ComponentRoot) -> Vec<&str> {
        markdown
            .components()
            .iter()
            .flat_map(|c| c.meta_info())
            .filter(|w| w.kind() == WordType::LinkData)
            .map(|w| w.content())
            .collect()
    }

    #[test]
    fn reference_links_resolve_in_all_three_forms() {
        let doc = "Full [text][label], collapsed [label][] and shortcut [label].\n\n\
                   [label]: https://example.com\n";
        let markdown = parse_markdown(None, doc, 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(
            text.contains("Full text, collapsed label and shortcut label."),
            "got: {text:?}"
        );
        assert_eq!(markdown.num_links(), 3);
        let urls = link_urls(&markdown);
        assert_eq!(urls, ["https://example.com"; 3], "got: {urls:?}");
    }

    #[test]
    fn reference_labels_match_case_insensitively_and_normalize_whitespace() {
        let doc = "[FOO][BaR] and [foo bar]\n\n\
                   [bar]: https://example.com\n[foo   BAR]: https://other.example\n";
        let markdown = parse_markdown(None, doc, 80);
        assert_eq!(
            link_urls(&markdown),
            ["https://example.com", "https://other.example"]
        );
    }

    #[test]
    fn the_first_reference_definition_wins() {
        let markdown = parse_markdown(None, "[x][foo]\n\n[foo]: /url1\n[foo]: /url2\n", 80);
        assert_eq!(link_urls(&markdown), ["/url1"]);
    }

    #[test]
    fn reference_definitions_accept_titles_and_angle_destinations() {
        let markdown = parse_markdown(None, "[t]: <https://example.com> \"title\"\n\n[t]\n", 80);
        assert_eq!(link_urls(&markdown), ["https://example.com"]);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(!text.contains("title"), "title leaked into text: {text:?}");
    }

    #[test]
    fn inline_links_take_precedence_over_reference_definitions() {
        let doc = "[foo](https://inline.example) and [foo]\n\n[foo]: https://ref.example\n";
        let markdown = parse_markdown(None, doc, 80);
        assert_eq!(
            link_urls(&markdown),
            ["https://inline.example", "https://ref.example"]
        );
    }

    #[test]
    fn undefined_reference_links_render_as_literal_text() {
        let markdown = parse_markdown(None, "see [foo] and [bar][baz] here\n", 80);
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(
            text.contains("[foo]") && text.contains("[bar][baz]"),
            "got: {text:?}"
        );
        assert_eq!(markdown.num_links(), 0);
    }

    #[test]
    fn link_definitions_render_nothing() {
        let markdown = parse_markdown(
            None,
            "before\n\n[label]: https://example.com\n\nafter\n",
            80,
        );
        let text: String = markdown.words().iter().map(|w| w.content()).collect();
        assert!(
            !text.contains("label") && !text.contains("example.com"),
            "got: {text:?}"
        );
        assert!(
            text.contains("before") && text.contains("after"),
            "got: {text:?}"
        );
    }

    #[test]
    fn reference_links_work_in_headings() {
        let markdown = parse_markdown(
            None,
            "# Title [foo] end\n\n[foo]: https://example.com\n",
            80,
        );
        let components = markdown.components();
        let heading = components
            .iter()
            .find(|c| matches!(c.kind(), TextNode::Heading))
            .expect("a heading");
        assert_eq!(heading.content_as_lines().join(""), "Title foo end");
        assert_eq!(link_urls(&markdown), ["https://example.com"]);
    }

    #[test]
    fn footnote_definitions_are_not_link_definitions() {
        let markdown = parse_markdown(None, "text[^a]\n\n[^a]: the note\n", 80);
        assert!(
            markdown
                .components()
                .iter()
                .any(|c| matches!(c.kind(), TextNode::Footnote)),
            "footnote was consumed as a link definition"
        );
    }

    #[test]
    fn image_paths_resolve_relative_to_the_document() {
        // Images resolve like links: against the document's directory.
        let dir = std::env::temp_dir().join(format!("mdt-image-{}", std::process::id()));
        let notes = dir.join("notes");
        std::fs::create_dir_all(&notes).expect("create notes dir");
        image::DynamicImage::new_rgba8(2, 2)
            .save_with_format(notes.join("img.png"), image::ImageFormat::Png)
            .expect("write png");
        std::fs::write(notes.join("doc.md"), "![alt](img.png)\n").expect("write doc");

        let doc = notes.join("doc.md");
        let markdown = parse_markdown(
            Some(doc.to_str().expect("utf-8 path")),
            "![alt](img.png)\n",
            60,
        );
        let found = markdown
            .children()
            .iter()
            .any(|c| matches!(c, Component::Image(_)));

        let _ = std::fs::remove_dir_all(&dir);
        assert!(found, "an image next to the document was not found");
    }

    #[test]
    fn highlighted_code_blocks_keep_their_last_line() {
        // Regression: multi-byte endings dropped the final line.
        let md = "```yaml\nkey: first line\n  second line é\n```\n";
        let markdown = parse_markdown(None, md, 60);
        let code = markdown
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::CodeBlock)
            .expect("code block");
        let rendered = code.content_as_lines().join("\n");
        assert!(
            rendered.contains("second line é"),
            "the last line of the code block was dropped: {rendered:?}"
        );
    }

    #[test]
    fn lists_with_decreasing_indentation_do_not_panic() {
        // Regression: decreasing indents emptied the counter stack.
        let md = "    1. deep\n  2. mid\n3. shallow\n";
        let markdown = parse_markdown(None, md, 60);
        assert!(
            markdown
                .components()
                .iter()
                .any(|component| component.kind() == TextNode::List),
            "the list should survive parsing"
        );
    }

    fn component_kinds(md: &str) -> Vec<TextNode> {
        parse_markdown(None, md, 80)
            .components()
            .iter()
            .map(|c| c.kind())
            .collect()
    }

    #[test]
    fn double_space_breaks_the_line_within_a_list_item() {
        // Two trailing spaces are a hard line break: the continuation line
        // belongs to the same bullet, on its own row. A bare newline is a soft
        // break and joins into the bullet with a space.
        let md =
            "- I did this  \n  => This is the outcome\n- I did that\n  => That is the outcome\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let kinds = component_kinds(md);
        assert!(
            kinds
                .iter()
                .all(|k| matches!(k, TextNode::List | TextNode::LineBreak)),
            "no paragraph may appear between the list items, got {kinds:?}"
        );
        let items: Vec<_> = comps
            .iter()
            .filter(|c| c.kind() == TextNode::List)
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].content_as_lines(),
            [
                "• I did this",
                "  => This is the outcome",
                "• I did that => That is the outcome",
            ],
            "the hard break splits the first bullet, the soft break joins the second"
        );
    }

    #[test]
    fn star_bulleted_items_split_into_their_own_rows() {
        // Regression issue #321: `*` was missing from the list prefix, so the next
        // item's marker leaked into the previous item as literal text.
        let md = "* item a\n* item b\n- item c\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let items: Vec<_> = comps
            .iter()
            .filter(|c| c.kind() == TextNode::List)
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].content_as_lines(),
            ["• item a", "• item b", "• item c"]
        );
    }

    #[test]
    fn a_star_list_after_a_paragraph_starts_its_own_list() {
        // Regression #321: without the prefix, the list lines joined the
        // paragraph above instead of starting a list.
        let md = "text\n* item a\n* item b\n";
        let kinds = component_kinds(md);
        assert_eq!(
            kinds,
            [
                TextNode::Paragraph,
                TextNode::LineBreak,
                TextNode::List,
                TextNode::LineBreak
            ]
        );
        let root = parse_markdown(None, md, 80);
        let list = root
            .components()
            .into_iter()
            .find(|c| c.kind() == TextNode::List)
            .expect("list");
        assert_eq!(list.content_as_lines(), ["• item a", "• item b"]);
    }

    #[test]
    fn double_space_breaks_the_line_in_a_paragraph() {
        let md = "first line  \nsecond line\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let paragraphs: Vec<_> = comps
            .iter()
            .filter(|c| c.kind() == TextNode::Paragraph)
            .collect();
        assert_eq!(
            paragraphs.len(),
            1,
            "a hard break must not split the paragraph"
        );
        assert_eq!(
            paragraphs[0].content_as_lines(),
            ["first line", "second line"]
        );
    }

    #[test]
    fn a_single_trailing_space_joins_as_a_soft_break() {
        // One trailing space is not a hard break: the lines join into one
        // paragraph with a single space, as GitHub renders them.
        let md = "first line \nsecond line\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let paragraphs: Vec<_> = comps
            .iter()
            .filter(|c| c.kind() == TextNode::Paragraph)
            .collect();
        assert_eq!(
            paragraphs.len(),
            1,
            "a trailing space must not split the paragraph"
        );
        assert_eq!(paragraphs[0].content_as_lines(), ["first line second line"]);
    }

    #[test]
    fn a_trailing_hard_break_adds_no_blank_row() {
        let md = "- item  \n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let items: Vec<_> = comps
            .iter()
            .filter(|c| c.kind() == TextNode::List)
            .collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].content_as_lines(), ["• item"]);
        assert_eq!(items[0].height(), 1);
    }

    #[test]
    fn renders_critic_markup_without_delimiters_and_keeps_comment() {
        let mut root = parse_markdown(
            None,
            "Before {==text under review==}{>>Explain the concern.<<} after.\n",
            80,
        );
        let component = root
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph");
        let rendered = component.content_as_lines().join("\n");

        assert_eq!(rendered, "Before text under review after.");
        assert!(!rendered.contains("{=="));
        assert_eq!(root.num_annotations(), 1);

        root.select_annotation(0).expect("select annotation");
        let (quote, comment) = root.selected_annotation().expect("selected annotation");
        assert_eq!(quote, "text under review");
        assert_eq!(comment, "Explain the concern.");
    }

    #[test]
    fn supports_multiline_critic_markup() {
        let mut root = parse_markdown(
            None,
            "{==A highlighted passage\nthat spans lines==}{>>One comment.<<}\n",
            80,
        );

        assert_eq!(root.num_annotations(), 1);
        root.select_annotation(0).expect("select annotation");
        let (quote, comment) = root.selected_annotation().expect("selected annotation");
        assert_eq!(quote, "A highlighted passage that spans lines");
        assert_eq!(comment, "One comment.");
    }

    #[test]
    fn critic_markup_inside_code_is_literal() {
        let root = parse_markdown(
            None,
            "`{==inline==}{>>comment<<}`\n\n```text\n{==block==}{>>comment<<}\n```\n",
            80,
        );

        assert_eq!(root.num_annotations(), 0);
        let rendered = root
            .components()
            .into_iter()
            .flat_map(TextComponent::content_as_lines)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("{==inline==}{>>comment<<}"));
        assert!(rendered.contains("{==block==}{>>comment<<}"));
    }

    #[test]
    fn selects_adjacent_critic_markup_annotations_independently() {
        let mut root = parse_markdown(None, "{==first==}{>>one<<}{==second==}{>>two<<}\n", 80);

        assert_eq!(root.num_annotations(), 2);
        root.select_annotation(1).expect("select second annotation");
        let (quote, comment) = root.selected_annotation().expect("selected annotation");
        assert_eq!(quote, "second");
        assert_eq!(comment, "two");
    }

    fn selected_words(root: &ComponentRoot) -> Vec<String> {
        root.components()
            .iter()
            .flat_map(|component| component.content().iter().flatten())
            .filter(|word| word.kind() == WordType::Selected)
            .map(|word| word.content().to_owned())
            .collect()
    }

    #[test]
    fn wrapped_critic_markup_is_selected_as_one_annotation() {
        let mut root = parse_markdown(
            None,
            "{==A highlighted passage that spans lines==}{>>one<<} {==second==}{>>two<<}\n",
            21,
        );

        assert_eq!(root.num_annotations(), 2);
        assert_eq!(root.annotation_index_and_height().len(), 2);
        root.select_annotation(0).expect("select first annotation");
        assert_eq!(selected_words(&root).len(), 2);
        root.select_annotation(1).expect("select second annotation");
        assert_eq!(selected_words(&root), ["second"]);
    }

    #[test]
    fn critic_markup_preserves_leading_whitespace_inside_delimiters() {
        let mut root = parse_markdown(None, "{==  first==}{>>  one<<} {==second==}{>>two<<}\n", 80);

        assert_eq!(root.num_annotations(), 2);
        assert_eq!(root.annotation_index_and_height().len(), 2);
        root.select_annotation(0).expect("select first annotation");
        assert_eq!(selected_words(&root), ["  first"]);
        let (quote, comment) = root.selected_annotation().expect("selected annotation");
        assert_eq!(quote, "  first");
        assert_eq!(comment, "  one");

        root.select_annotation(1).expect("select second annotation");
        assert_eq!(selected_words(&root), ["second"]);
    }

    #[test]
    fn annotation_at_heading_start_keeps_following_space() {
        let root = parse_markdown(None, "## {==Result==}{>>comment<<} rest\n", 80);
        let heading = root
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::Heading)
            .expect("heading");
        let rendered = heading.content_as_lines().join("\n");

        assert!(rendered.contains("Result rest"), "rendered: {rendered:?}");
        assert_eq!(root.num_annotations(), 1);
    }

    #[test]
    fn critic_markup_selected_inside_inline_code_is_recognized() {
        let mut root = parse_markdown(
            None,
            "The `{==coefficient`==}{>>Interpret this term.<<} is absorbed.\n",
            80,
        );

        assert_eq!(root.num_annotations(), 1);
        root.select_annotation(0).expect("select annotation");
        let (quote, comment) = root.selected_annotation().expect("selected annotation");
        assert_eq!(quote, "coefficient");
        assert_eq!(comment, "Interpret this term.");
        let rendered = root
            .components()
            .into_iter()
            .flat_map(TextComponent::content_as_lines)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("The coefficient is absorbed."));
        assert!(!rendered.contains("{=="));
    }

    #[test]
    fn multiline_bold_preserves_word_spacing() {
        let root = parse_markdown(None, "Before **one two\nthree four** after.\n", 80);
        let component = root
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph");
        let rendered = component.content_as_lines().join("\n");
        assert_eq!(rendered, "Before one two three four after.");
    }

    #[test]
    fn multiline_italic_preserves_word_spacing() {
        let root = parse_markdown(None, "Before *one two\nthree four* after.\n", 80);
        let component = root
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph");
        let rendered = component.content_as_lines().join("\n");
        assert_eq!(rendered, "Before one two three four after.");
    }

    fn paragraph_words(md: &str) -> Vec<(String, WordType)> {
        let root = parse_markdown(None, md, 80);
        root.components()
            .iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph")
            .content()
            .iter()
            .flatten()
            .filter(|word| !word.content().is_empty())
            .map(|word| (word.content().to_owned(), word.kind()))
            .collect()
    }

    fn assert_link_selectable(md: &str, expected_words: &[&str]) {
        let mut root = parse_markdown(None, md, 80);
        assert_eq!(root.num_links(), 1, "one link in {md:?}");
        root.select(0).expect("select link");
        assert_eq!(root.selected(), "https://example.com");
        assert_eq!(selected_words(&root), expected_words);
        root.deselect();
        assert!(
            root.words()
                .iter()
                .any(|word| WordType::is_link_kind(word.kind())),
            "deselect must restore the link kinds in {md:?}"
        );
    }

    #[test]
    fn bold_containing_a_link_makes_the_link_text_bold() {
        let words = paragraph_words("Before **bold [link](https://example.com)** after.\n");
        assert!(words.contains(&("bold".to_owned(), WordType::Bold)));
        assert!(words.contains(&("link".to_owned(), WordType::BoldLink)));
    }

    #[test]
    fn a_link_containing_bold_keeps_the_bold_text_part_of_the_link() {
        let words = paragraph_words("Before [link **with bold**](https://example.com) after.\n");
        assert!(
            words
                .iter()
                .any(|(content, kind)| content.trim() == "link" && *kind == WordType::Link)
        );
        assert!(
            words
                .iter()
                .any(|(content, kind)| content.trim() == "bold" && *kind == WordType::BoldLink)
        );
    }

    #[test]
    fn italic_containing_a_link_makes_the_link_text_italic() {
        let words = paragraph_words("Before *italic [link](https://example.com)* after.\n");
        assert!(words.contains(&("italic".to_owned(), WordType::Italic)));
        assert!(words.contains(&("link".to_owned(), WordType::ItalicLink)));
    }

    #[test]
    fn a_link_containing_italic_keeps_the_italic_text_part_of_the_link() {
        let words = paragraph_words("[link *with italic*](https://example.com)\n");
        assert!(
            words
                .iter()
                .any(|(content, kind)| content.trim() == "link" && *kind == WordType::Link)
        );
        assert!(
            words
                .iter()
                .any(|(content, kind)| content.trim() == "italic" && *kind == WordType::ItalicLink)
        );
    }

    #[test]
    fn bold_italic_links_work_in_both_directions() {
        let words = paragraph_words("***bold italic [link](https://example.com)***\n");
        assert!(words.contains(&("link".to_owned(), WordType::BoldItalicLink)));

        let words = paragraph_words("[***bold italic***](https://example.com)\n");
        assert!(
            words
                .iter()
                .all(|(_, kind)| matches!(kind, WordType::BoldItalicLink))
        );
    }

    #[test]
    fn a_bold_link_selects_as_one_link() {
        assert_link_selectable(
            "Before **bold [link](https://example.com)** after.\n",
            &["link"],
        );
    }

    #[test]
    fn a_link_with_bold_selects_as_one_link() {
        assert_link_selectable(
            "[link **with bold**](https://example.com)\n",
            &["link ", "with", " ", "bold"],
        );
    }

    #[test]
    fn links_keep_their_order_around_bold_links() {
        let md = "**a [one](https://example.com)** b [two](https://example.com)\n";
        let mut root = parse_markdown(None, md, 80);
        assert_eq!(root.num_links(), 2);
        root.select(0).expect("select first");
        assert_eq!(root.selected(), "https://example.com");
        root.select(1).expect("select second");
        assert_eq!(root.selected(), "https://example.com");
    }

    #[test]
    fn bold_and_italic_links_render_without_the_markup() {
        let root = parse_markdown(
            None,
            "Before **bold [link](https://example.com)** after.\n",
            80,
        );
        let component = root
            .components()
            .into_iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph");
        assert_eq!(
            component.content_as_lines().join("\n"),
            "Before bold link after."
        );
    }

    #[test]
    fn a_lone_asterisk_in_link_text_stays_one_link() {
        // Regression: `*` no longer matches `link_word`, so the fallback has
        // to keep the text in a single selectable link.
        assert_link_selectable("[a * b](https://example.com)\n", &["a ", "*", " ", "b"]);
    }

    #[test]
    fn a_linked_image_shows_its_alt_text_as_the_link() {
        for (md, text) in [
            (
                "[![CI status](https://ci.example/badge.svg)](https://example.com)\n",
                "CI status",
            ),
            (
                "[![CI (main)](ci%20(main).svg \"CI\")](https://example.com)\n",
                "CI (main)",
            ),
            (
                "[![a](a.svg) ![b](b.svg) both](https://example.com)\n",
                "a b both",
            ),
            (
                "[![CI status](badge.svg)][ci]\n\n[ci]: https://example.com\n",
                "CI status",
            ),
            (
                "[![CI status][badge]][ci]\n\n[badge]: badge.svg\n[ci]: https://example.com\n",
                "CI status",
            ),
            (
                "[![badge]][ci]\n\n[badge]: badge.svg\n[ci]: https://example.com\n",
                "badge",
            ),
            (
                "# Name [![CI status](badge.svg)](https://example.com)\n",
                "Name CI status",
            ),
            (
                "- [![CI status](badge.svg)](https://example.com)\n",
                "CI status",
            ),
            (
                "| CI |\n| --- |\n| [![CI status](badge.svg)](https://example.com) |\n",
                "CI status",
            ),
        ] {
            let root = parse_markdown(None, md, 80);
            let shown: String = root
                .words()
                .iter()
                .filter(|w| w.is_renderable())
                .map(|w| w.content())
                .collect();
            assert!(shown.ends_with(text), "{md:?} rendered as {shown:?}");
            assert!(!shown.contains(['!', '[', ']']), "{md:?} as {shown:?}");
            assert_eq!(link_urls(&root), ["https://example.com"], "{md:?}");
        }
    }

    #[test]
    fn a_link_address_may_have_a_title_spaces_and_parentheses() {
        for (target, url) in [
            ("https://a.example \"The title\"", "https://a.example"),
            ("https://a.example 'The title'", "https://a.example"),
            ("https://a.example (The title)", "https://a.example"),
            (" https://a.example ", "https://a.example"),
            ("\nhttps://a.example\n\"The title\"", "https://a.example"),
            ("<https://a.example> \"The title\"", "https://a.example"),
            ("<my notes.md>", "my notes.md"),
            (
                "https://a.example/Tk_(software)",
                "https://a.example/Tk_(software)",
            ),
            ("a(b(c)d)e.md \"(f)\"", "a(b(c)d)e.md"),
            (
                r"https://a.example/Tk_\(software\)",
                "https://a.example/Tk_(software)",
            ),
        ] {
            for (before, after) in [
                ("See ", " now.\n"),
                ("## See ", " now\n"),
                ("- See ", " now\n"),
                ("> See ", " now\n"),
                ("**See ", " now**\n"),
                ("| A |\n| --- |\n| See ", " now |\n"),
            ] {
                if target.contains('\n') && before != "See " {
                    continue;
                }
                let md = format!("{before}[the page]({target}){after}");
                let root = parse_markdown(None, &md, 80);
                let shown: String = root
                    .words()
                    .iter()
                    .filter(|w| w.is_renderable())
                    .map(|w| w.content())
                    .collect();
                assert!(shown.contains("See the page now"), "{md:?} as {shown:?}");
                assert_eq!(link_urls(&root), [url], "{md:?}");
            }
        }
    }

    #[test]
    fn a_linked_image_with_titles_opens_the_address_of_the_link() {
        let root = parse_markdown(
            None,
            "[![CI](ci.svg \"Status\")](https://a.example \"Runs\")\n",
            80,
        );
        assert_eq!(link_urls(&root), ["https://a.example"]);
    }

    #[test]
    fn an_image_may_have_a_title() {
        let root = parse_markdown(None, "![A cat](missing_(1).png \"Title\")\n", 80);
        let shown: String = root.words().iter().map(|w| w.content()).collect();
        assert_eq!(shown, "Image not found/fetched [A cat]");
    }

    #[test]
    fn text_in_parentheses_that_is_no_address_stays_text() {
        for md in ["[a](two words)\n", "[a](b \"c)\n", "[a](b(c)\n"] {
            assert!(
                link_urls(&parse_markdown(None, md, 80)).is_empty(),
                "{md:?}"
            );
        }
        let nested = parse_markdown(None, "[a]([b](https://b.example))\n", 80);
        assert_eq!(link_urls(&nested), ["https://b.example"]);
    }

    #[test]
    fn a_hard_break_separates_two_links() {
        let md = "[![one](1.svg)](https://one.example)  \n\
                  [two](https://two.example)  \n\
                  or [three](https://three.example)\n";
        let mut root = parse_markdown(None, md, 80);
        for (i, text) in ["one", "two", "three"].iter().enumerate() {
            root.select(i).expect("select link");
            assert_eq!(root.selected(), format!("https://{text}.example"));
            assert_eq!(selected_words(&root), [*text]);
            root.deselect();
        }
    }

    #[test]
    fn html_tags_are_literal_text_and_not_links() {
        for md in [
            "Press <kbd>Esc</kbd> to leave<br>the search.\n",
            "- Press <kbd>Esc</kbd> to leave\n",
            "> Press <kbd>Esc</kbd> to leave\n",
            "### Press <kbd>Esc</kbd> to leave\n",
            "| Key |\n| --- |\n| Press <kbd>Esc</kbd> to leave |\n",
        ] {
            let root = parse_markdown(None, md, 80);
            let text: String = root
                .words()
                .iter()
                .filter(|w| w.is_renderable())
                .map(|w| w.content())
                .collect();
            assert!(
                text.contains("Press <kbd>Esc</kbd> to leave"),
                "{md:?} rendered as {text:?}"
            );
            assert_eq!(root.num_links(), 0, "no link in {md:?}");
        }
    }

    #[test]
    fn urls_and_emails_in_angle_brackets_are_links() {
        let md = "See <https://example.com/a?b=c> or <me@example.com>,<br>not <b>this</b>.\n";
        assert_eq!(
            link_urls(&parse_markdown(None, md, 80)),
            ["https://example.com/a?b=c", "me@example.com"]
        );
    }

    #[test]
    fn brackets_that_do_not_form_a_link_stay_inside_bold() {
        let words = paragraph_words("**bold [not a link] text**\n");
        assert!(
            words
                .iter()
                .all(|(_, kind)| matches!(kind, WordType::Bold | WordType::Normal))
        );
        let root = parse_markdown(None, "**bold [not a link] text**\n", 80);
        assert_eq!(root.num_links(), 0);
    }

    #[test]
    fn italic_with_trailing_space_followed_by_italic_crlf() {
        // italic_var_2 can match " *\r\n\r\n*" (space + asterisk + blank line +
        // asterisk) with only silent NEWLINE iterations in the body, producing an
        // ItalicStr node with no named children.  That must not panic.
        let md = "*Section A*\r\n\r\n*Item with trailing space *\r\n\r\n*Section B*\r\n";
        let kinds = component_kinds(md);
        assert!(!kinds.is_empty());
    }

    #[test]
    fn components_record_their_source_lines() {
        let mut markdown = parse_markdown(
            None,
            "# Heading\n\nFirst paragraph.\n\n| key | value |\n|---|---|\n| a | 1 |\n",
            80,
        );
        let components = markdown.components();

        let heading = components
            .iter()
            .find(|component| component.kind() == TextNode::Heading)
            .expect("heading");
        let paragraph = components
            .iter()
            .find(|component| component.kind() == TextNode::Paragraph)
            .expect("paragraph");
        let table = components
            .iter()
            .find(|component| matches!(component.kind(), TextNode::Table(_, _)))
            .expect("table");

        assert_eq!(heading.source_lines().start, 1);
        assert_eq!(paragraph.source_lines().start, 3);
        assert_eq!(table.source_lines().start, 5);

        drop(components);
        markdown.set_scroll(0);
        let table_offset = markdown
            .components()
            .iter()
            .find(|component| matches!(component.kind(), TextNode::Table(_, _)))
            .expect("table")
            .y_offset();
        // Line 5 is the header row, drawn under the table's top border.
        assert_eq!(markdown.source_line_at_scroll(table_offset + 1, 0), 5);
        assert_eq!(markdown.scroll_for_source_line(5, 0), table_offset + 1);
    }

    const LAYOUT_SAMPLE: &str = "# Title

First paragraph line one
continues on line two
and line three.

```rust
fn a() {}
fn b() {}
fn c() {}
```

| A | B |
|---|---|
| 1 | 2 |
| 3 | 4 |

- apple
- banana
- cherry

Last.
";

    /// The row the document shows `text` on, rendered as `mdt` draws it with no scroll.
    fn row_showing(markdown: &mut ComponentRoot, text: &str) -> u16 {
        use ratatui::{buffer::Buffer, layout::Rect};

        use crate::links::LinkRegions;
        use crate::pages::markdown_renderer::render_text_component;
        markdown.set_scroll(0);
        let area = Rect::new(0, 0, 80, markdown.height());
        let mut buffer = Buffer::empty(area);
        let mut links = LinkRegions::default();
        for component in markdown.components() {
            render_text_component(component, area, &mut buffer, &mut links);
        }
        (0..area.height)
            .find(|&row| {
                (0..area.width)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
                    .contains(text)
            })
            .unwrap_or_else(|| panic!("{text:?} is not on screen"))
    }

    #[test]
    fn every_line_of_a_code_block_table_or_list_maps_to_the_row_that_shows_it() {
        let mut markdown = parse_markdown(None, LAYOUT_SAMPLE, 80);
        assert_lines_on_their_rows(
            &mut markdown,
            &[
                (8, "fn a"),
                (9, "fn b"),
                (10, "fn c"),
                (13, "A"),
                (15, "1"),
                (16, "3"),
                (18, "apple"),
                (19, "banana"),
                (20, "cherry"),
                (22, "Last."),
            ],
        );
    }

    /// Checks that each `(source line, text)` maps to the row showing `text`, and back.
    fn assert_lines_on_their_rows(markdown: &mut ComponentRoot, expected: &[(usize, &str)]) {
        for &(source_line, text) in expected {
            let row = row_showing(markdown, text);
            assert_eq!(
                markdown.scroll_for_source_line(source_line, 0),
                row,
                "line {source_line} ({text})"
            );
            assert_eq!(
                markdown.source_line_at_scroll(row, 0),
                source_line,
                "row {row} ({text})"
            );
        }
    }

    #[test]
    fn each_line_of_a_rewrapped_paragraph_maps_to_the_row_where_it_starts() {
        let mut markdown = parse_markdown(None, LAYOUT_SAMPLE, 30);
        assert_lines_on_their_rows(&mut markdown, &[(3, "First"), (4, "continues")]);
    }

    #[test]
    fn each_line_of_a_wrapped_paragraph_maps_to_the_row_where_it_starts() {
        let mut markdown = parse_markdown(None, "aaaa bbbb cccc dddd\neeee ffff\ngggg\n", 12);
        assert_lines_on_their_rows(&mut markdown, &[(1, "aaaa"), (2, "eeee"), (3, "gggg")]);
    }

    #[test]
    fn the_lines_after_an_empty_quote_line_keep_their_rows() {
        let mut markdown =
            parse_markdown(None, "> alphaaaaaaa\n>\n> betaaaaaaaa\n> gammaaaaaaa\n", 14);
        assert_lines_on_their_rows(&mut markdown, &[(1, "alpha"), (3, "beta"), (4, "gamma")]);
    }

    #[test]
    fn a_table_on_the_first_line_maps_its_header_to_the_header_row() {
        let mut markdown = parse_markdown(None, "| Head | B |\n|---|---|\n| 1 | 2 |\n", 80);
        assert_lines_on_their_rows(&mut markdown, &[(1, "Head"), (3, "1")]);
    }

    #[test]
    fn each_line_of_an_indented_code_block_maps_to_its_row() {
        let mut markdown = parse_markdown(None, "Intro\n\n    c1\n    c2\n    c3\n\nEnd\n", 80);
        assert_lines_on_their_rows(
            &mut markdown,
            &[(3, "c1"), (4, "c2"), (5, "c3"), (7, "End")],
        );
    }

    #[test]
    fn a_line_that_starts_mid_row_maps_to_that_row() {
        let mut markdown = parse_markdown(None, "aaaa bbbb\ncccc dddd eeee ffff\n", 15);
        let row = row_showing(&mut markdown, "bbbb cccc");
        assert_eq!(markdown.scroll_for_source_line(2, 0), row);
    }

    #[test]
    fn a_wrapped_list_item_does_not_shift_the_items_around_it() {
        let mut markdown = parse_markdown(
            None,
            "- apple\n- a very long banana item that wraps a lot here\n- cherry\n",
            20,
        );
        assert_lines_on_their_rows(
            &mut markdown,
            &[(1, "apple"), (2, "a very long"), (3, "cherry")],
        );
    }

    #[test]
    fn a_footnote_definition_takes_no_row_and_does_not_break_the_mapping() {
        for text in [
            "Para\n\n[^1]: a\n[^2]: b\n\nAfter\n",
            "# H\n[^1]: the note\nAfter\n",
            "```\ncode\n```\n[^1]: note\n",
        ] {
            let mut markdown = parse_markdown(None, text, 80);
            markdown.set_scroll(0);
            let file_lines = 1..=text.lines().count();
            for scroll in 0..=markdown.height() {
                assert!(file_lines.contains(&markdown.source_line_at_scroll(scroll, 0)));
            }
        }
    }

    #[test]
    fn the_bottom_of_the_document_maps_to_a_line_of_the_file() {
        let text = "Para one\n\nPara two\n\n\n\nPara three\n";
        let mut markdown = parse_markdown(None, text, 80);
        markdown.set_scroll(0);
        let bottom = markdown.height().saturating_sub(1);
        assert!(markdown.source_line_at_scroll(bottom, 0) <= text.lines().count());
    }

    #[test]
    fn opening_a_details_block_moves_the_lines_after_it_at_once() {
        let mut markdown = parse_markdown(
            None,
            "<details>\n<summary>Sum</summary>\n\nBody one\n\nBody two\n</details>\n\nAfter\n",
            80,
        );
        markdown.select_details(0).unwrap();
        markdown.toggle_selected_details().unwrap();
        let row = markdown.scroll_for_source_line(9, 0);
        assert_eq!(row, row_showing(&mut markdown, "After"));
    }

    #[test]
    fn a_details_summary_maps_to_its_summary_line() {
        let mut markdown = parse_markdown(
            None,
            "<details>\n<summary>Sum</summary>\n\nBody\n</details>\n",
            80,
        );
        assert_lines_on_their_rows(&mut markdown, &[(2, "Sum")]);
    }

    #[test]
    fn unmatched_asterisk_does_not_consume_following_table() {
        let md = "### Metric (t = mean/sd*sqrt(n))\n\n\
                  | group | score |\n\
                  |---|---|\n\
                  | alpha | 1.2 |\n\n\
                  **Result:** retained.\n";
        let markdown = parse_markdown(None, md, 80);
        let components = markdown.components();
        let kinds: Vec<_> = components
            .iter()
            .map(|component| component.kind())
            .collect();

        let heading_text: String = components
            .iter()
            .find(|component| component.kind() == TextNode::Heading)
            .expect("heading")
            .content()
            .iter()
            .flatten()
            .map(|word| word.content())
            .collect();

        assert!(
            heading_text.contains("mean/sd*sqrt(n))"),
            "the unmatched asterisk must remain literal in the heading: {heading_text:?}"
        );

        assert!(
            kinds
                .iter()
                .any(|kind| matches!(kind, TextNode::Table(_, _))),
            "an unmatched inline asterisk must not absorb a later table: {kinds:?}"
        );
        assert!(
            kinds.iter().any(|kind| matches!(kind, TextNode::Paragraph)),
            "content after the table must remain a separate paragraph: {kinds:?}"
        );
    }

    fn has_details_summary(kinds: &[TextNode]) -> bool {
        kinds
            .iter()
            .any(|k| matches!(k, TextNode::DetailsSummary { .. }))
    }

    #[test]
    fn parses_details_with_summary() {
        let md = "<details>\n<summary>Title</summary>\n\nBody paragraph.\n\n</details>\n";
        let kinds = component_kinds(md);
        assert!(
            has_details_summary(&kinds),
            "expected DetailsSummary header, got {kinds:?}"
        );
        assert!(
            kinds.iter().any(|k| matches!(k, TextNode::Paragraph)),
            "expected body paragraph, got {kinds:?}"
        );
    }

    #[test]
    fn parses_details_open_attribute_starts_unfolded() {
        // `<details open>` honors HTML semantics: initial state expanded.
        let md = "<details open>\n<summary>S</summary>\n\nbody\n\n</details>\n";
        let kinds = component_kinds(md);
        let folded = kinds.iter().find_map(|k| match k {
            TextNode::DetailsSummary { folded, .. } => Some(*folded),
            _ => None,
        });
        assert_eq!(
            folded,
            Some(false),
            "<details open> should start unfolded, got {kinds:?}"
        );
    }

    #[test]
    fn parses_details_without_open_starts_folded() {
        // Plain `<details>` (no `open` attribute) starts collapsed.
        let md = "<details>\n<summary>S</summary>\n\nbody\n\n</details>\n";
        let kinds = component_kinds(md);
        let folded = kinds.iter().find_map(|k| match k {
            TextNode::DetailsSummary { folded, .. } => Some(*folded),
            _ => None,
        });
        assert_eq!(
            folded,
            Some(true),
            "<details> without `open` should start folded, got {kinds:?}"
        );
    }

    #[test]
    fn parses_details_without_summary() {
        let md = "<details>\n\nplain body\n\n</details>\n";
        let kinds = component_kinds(md);
        assert!(has_details_summary(&kinds));
    }

    #[test]
    fn parses_uppercase_details() {
        let md = "<DETAILS>\n<SUMMARY>Caps</SUMMARY>\n\nbody\n\n</DETAILS>\n";
        let kinds = component_kinds(md);
        assert!(
            has_details_summary(&kinds),
            "case-insensitive matching failed, got {kinds:?}"
        );
    }

    #[test]
    fn malformed_details_does_not_panic() {
        let md = "<details>\n<summary>S</summary>\n\nbody never closes\n";
        let _ = parse_markdown(None, md, 80);
    }

    #[test]
    fn nested_details_produces_two_summary_headers() {
        let md = "<details>\n<summary>Outer</summary>\n\n<details>\n<summary>Inner</summary>\n\ninner body\n\n</details>\n\n</details>\n";
        let kinds = component_kinds(md);
        let summary_count = kinds
            .iter()
            .filter(|k| matches!(k, TextNode::DetailsSummary { .. }))
            .count();
        assert_eq!(summary_count, 2, "expected 2 DetailsSummary, got {kinds:?}");
    }

    #[test]
    fn html_close_tag_not_autolink() {
        let md = "</details>";
        let kinds = component_kinds(md);
        assert!(
            kinds
                .iter()
                .all(|k| !matches!(k, TextNode::DetailsSummary { .. })),
            "stray close tag shouldn't produce DetailsSummary"
        );
    }

    #[test]
    fn issue_169_example_parses() {
        // The exact example from issue #169 — two <details> blocks with tables.
        let md = "# Dependencies\n\n\
            <details>\n<summary>Explicit dependencies</summary>\n\n\
            |Dependency|Before|After|\n|-|-|-|\n|bpy|0.10.1|2.10.1|\n\n\
            </details>\n\n\
            <details open>\n<summary>Implicit dependencies</summary>\n\n\
            |Dependency|Before|After|\n|-|-|-|\n|python|0.10.0|0.10.1|\n\n\
            </details>\n";
        let kinds = component_kinds(md);
        let summary_count = kinds
            .iter()
            .filter(|k| matches!(k, TextNode::DetailsSummary { .. }))
            .count();
        assert_eq!(
            summary_count, 2,
            "expected 2 summary headers, got {kinds:?}"
        );
        let table_count = kinds
            .iter()
            .filter(|k| matches!(k, TextNode::Table(_, _)))
            .count();
        assert_eq!(
            table_count, 2,
            "expected 2 tables inside details, got {kinds:?}"
        );
    }

    #[test]
    fn table_body_cell_with_single_dash_is_not_a_separator() {
        let md = "| Item | Quantity |\n|-|-|\n| Apples | 4 |\n| Oranges | - |\n";
        let root = parse_markdown(None, md, 80);
        let tables: Vec<_> = root
            .components()
            .into_iter()
            .filter(|component| matches!(component.kind(), TextNode::Table(_, _)))
            .collect();

        assert_eq!(tables.len(), 1);
        assert_eq!(
            tables[0].content_as_lines(),
            ["Item Quantity", "Apples 4", "Oranges -"]
        );
    }

    #[test]
    fn blank_line_separates_adjacent_tables() {
        let md = "| Item | Qty |\n| --- | --- |\n| Apples | 4 |\n\n| Code | Score |\n| --- | --- |\n| X | 9 |\n";
        let root = parse_markdown(None, md, 80);
        let tables: Vec<_> = root
            .components()
            .into_iter()
            .filter(|component| matches!(component.kind(), TextNode::Table(_, _)))
            .collect();

        assert_eq!(tables.len(), 2, "one blank line must end the first table");
        assert_eq!(tables[0].content_as_lines(), ["Item Qty", "Apples 4"]);
        assert_eq!(tables[1].content_as_lines(), ["Code Score", "X 9"]);
    }

    /// The cells of every table in `md`, row by row, joined with ` / `.
    fn table_rows(md: &str) -> Vec<Vec<String>> {
        parse_markdown(None, md, 80)
            .components()
            .iter()
            .filter_map(|component| match component.kind() {
                TextNode::Table(widths, _) => Some((widths.len().max(1), component.content())),
                _ => None,
            })
            .map(|(columns, cells)| {
                cells
                    .chunks(columns)
                    .map(|row| {
                        row.iter()
                            .map(|cell| cell.iter().map(Word::content).join(""))
                    })
                    .map(|mut row| row.join(" / "))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn a_table_needs_no_outer_pipes() {
        let rows = [["Key / Action", "q / Quit", "j / Down"]];
        assert_eq!(
            table_rows("Key | Action\n--- | ---\nq | Quit\nj | Down\n"),
            rows
        );
        assert_eq!(
            table_rows("| Key | Action\n|---|---\n| q | Quit\n| j | Down\n"),
            rows
        );
        assert_eq!(
            table_rows("Some text\nKey | Action\n:-- | --:\nq | Quit\nj | Down\n\nMore"),
            rows
        );
    }

    #[test]
    fn spaces_after_the_last_pipe_do_not_break_a_table() {
        assert_eq!(
            table_rows("| Key | Action |  \n|---|---|  \n| q | Quit |  \r\n| j | Down |\t\n"),
            [["Key / Action", "q / Quit", "j / Down"]]
        );
    }

    #[test]
    fn every_table_row_gets_as_many_cells_as_there_are_columns() {
        assert_eq!(
            table_rows("| A | B |\n|---|---|\n| 1 |\n| 2 | 3 | 4 |\n|  | 5 |\n"),
            [["A / B", "1 / ", "2 / 3", " / 5"]]
        );
    }

    #[test]
    fn an_unmatched_marker_stays_in_its_table_cell() {
        assert_eq!(
            table_rows(
                "| Plan | Price |\n|---|---|\n| [Free | $0 |\n| Team] | $9 |\n| `a | b` |\n"
            ),
            [["Plan / Price", "[Free / $0", "Team] / $9", "`a / b`"]]
        );
    }

    #[test]
    fn pipes_inside_a_table_cell() {
        assert_eq!(
            table_rows("| Type | Use |\n|---|---|\n| `a \\| b` | c \\| d |\n| `a|b` | e |\n"),
            [["Type / Use", "a | b / c | d", "a|b / e"]]
        );
    }

    #[test]
    fn text_with_a_pipe_is_not_a_table() {
        for md in [
            "a | b\nc | d\n",
            "a | b\n---\n",
            "- a | b\n--- | ---\n",
            "    a | b\n    --- | ---\n",
        ] {
            assert!(table_rows(md).is_empty(), "{md:?}");
        }
    }

    #[test]
    fn separator_colons_align_rendered_table_columns() {
        use ratatui::{buffer::Buffer, layout::Rect};

        use crate::pages::markdown_renderer::render_text_component;

        let md = "| Name | Qty | Price |\n| :--- | :---: | ---: |\n| Apple | 4 | 1 |\n";
        let mut markdown = parse_markdown(None, md, 40);
        markdown.set_scroll(0);

        let area = Rect::new(0, 0, 40, markdown.height());
        let mut buffer = Buffer::empty(area);
        let mut links = crate::links::LinkRegions::default();
        for component in markdown.components() {
            render_text_component(component, area, &mut buffer, &mut links);
        }

        let rows: Vec<String> = (0..area.height)
            .map(|row| {
                (0..area.width)
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();

        // Column widths follow the longest cell; the `:` markers place the
        // padding left, around, or right of each cell's content.
        assert!(
            rows.contains(&"│ Name  │ Qty │ Price │".to_string()),
            "header row not found in {rows:?}"
        );
        assert!(
            rows.contains(&"│ Apple │  4  │     1 │".to_string()),
            "body row not found in {rows:?}"
        );
    }

    #[test]
    fn plain_paragraph_unaffected() {
        let md = "Just a paragraph.\n";
        let kinds = component_kinds(md);
        assert!(!has_details_summary(&kinds));
    }

    #[test]
    fn ordered_list_continues_after_unindented_text() {
        let root = parse_markdown(None, "1. first\nunindented continuation\n2. second\n", 80);
        let lines: Vec<String> = root
            .components()
            .into_iter()
            .filter(|component| component.kind() == TextNode::List)
            .flat_map(TextComponent::content_as_lines)
            .collect();

        assert_eq!(lines, ["1. first unindented continuation", "2. second"]);
    }

    #[test]
    fn ordered_list_continuations_fit_after_marker_alignment() {
        for item_count in [10, 100] {
            let md = (1..=item_count)
                .map(|n| format!("{n}. {}", "alpha beta gamma moon ".repeat(3)))
                .collect::<Vec<_>>()
                .join("\n");
            let render_width = 24;
            let root = parse_markdown(None, &md, render_width + 1);
            let lines: Vec<String> = root
                .components()
                .into_iter()
                .filter(|component| component.kind() == TextNode::List)
                .flat_map(TextComponent::content_as_lines)
                .collect();

            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!("{item_count}. ")))
            );
            assert!(
                lines
                    .iter()
                    .all(|line| line.chars().count() <= usize::from(render_width)),
                "ordered-list line exceeds render width: {lines:?}"
            );
            assert_eq!(
                lines
                    .iter()
                    .map(|line| line.matches("moon").count())
                    .sum::<usize>(),
                item_count * 3
            );
        }
    }

    #[test]
    fn ordered_list_wraps_once_across_counter_boundaries() {
        for (start, item_count) in [(1, 9), (8, 5), (97, 5)] {
            for render_width in [18, 24, 36] {
                let md = (start..start + item_count)
                    .map(|number| format!("{number}. {}", "alpha beta moon ".repeat(2)))
                    .collect::<Vec<_>>()
                    .join("\n");
                let root = parse_markdown(None, &md, render_width + 1);
                let lines: Vec<String> = root
                    .components()
                    .into_iter()
                    .filter(|component| component.kind() == TextNode::List)
                    .flat_map(TextComponent::content_as_lines)
                    .collect();

                assert!(
                    lines
                        .iter()
                        .any(|line| line.starts_with(&format!("{start}. ")))
                );
                assert!(
                    lines
                        .iter()
                        .any(|line| { line.starts_with(&format!("{}. ", start + item_count - 1)) })
                );
                assert!(
                    lines
                        .iter()
                        .all(|line| line.chars().count() <= render_width as usize),
                    "list line exceeds width {render_width}: {lines:?}"
                );
                assert_eq!(
                    lines
                        .iter()
                        .map(|line| line.matches("moon").count())
                        .sum::<usize>(),
                    item_count as usize * 2
                );
            }
        }
    }

    #[test]
    fn nested_ordered_lists_keep_their_text_with_aligned_markers() {
        let md = (1..=10)
            .map(|number| {
                format!(
                    "{number}. outer alpha beta moon alpha beta moon\n  1. inner alpha beta moon alpha beta moon"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let render_width = 28;
        let root = parse_markdown(None, &md, render_width + 1);
        let lines: Vec<String> = root
            .components()
            .into_iter()
            .filter(|component| component.kind() == TextNode::List)
            .flat_map(TextComponent::content_as_lines)
            .collect();
        assert!(lines.iter().any(|line| line.starts_with("10. ")));
        assert!(
            lines
                .iter()
                .any(|line| line.trim_start().starts_with("1. inner"))
        );
        assert!(
            lines
                .iter()
                .all(|line| line.chars().count() <= render_width as usize),
            "nested list line exceeds width: {lines:?}"
        );
        assert_eq!(
            lines
                .iter()
                .map(|line| line.matches("moon").count())
                .sum::<usize>(),
            40
        );
    }

    // Max width + as lines helper.
    fn list_lines(md: &str, width: u16) -> Vec<String> {
        parse_markdown(None, md, width)
            .components()
            .into_iter()
            .filter(|component| component.kind() == TextNode::List)
            .flat_map(TextComponent::content_as_lines)
            .collect()
    }

    #[test]
    fn task_items_render_checkboxes_at_any_depth() {
        let md = "- plain\n  - [x] nested done\n  - [ ] nested open\n    - [X] deeper\n- [ ] after plain\n";
        assert_eq!(
            list_lines(md, 80),
            [
                "• plain",
                "  ✅ nested done",
                "  ❌ nested open",
                "    ✅ deeper",
                "❌ after plain",
            ]
        );
    }

    #[test]
    fn task_and_plain_items_share_one_list() {
        let md = "- [ ] task\n  - child\n- plain\n";
        let kinds = component_kinds(md);
        assert_eq!(
            kinds.iter().filter(|kind| **kind == TextNode::List).count(),
            1
        );
        assert_eq!(list_lines(md, 80), ["❌ task", "  • child", "• plain"]);
    }

    #[test]
    fn wrapped_task_item_aligns_continuation_with_text() {
        let md = "- [ ] alpha beta gamma delta\n  - [x] alpha beta gamma delta\n";
        let lines: Vec<_> = list_lines(md, 17)
            .iter()
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert_eq!(
            lines,
            [
                "❌ alpha beta",
                "   gamma delta",
                "  ✅ alpha beta",
                "     gamma delta",
            ]
        );
    }

    #[test]
    fn nested_details_tags_inner_components_with_both_ids() {
        let md = "<details>\n<summary>Outer</summary>\n\n<details>\n<summary>Inner</summary>\n\ninner body\n\n</details>\n\n</details>\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        // Find the inner summary's owning chain — it should have exactly
        // one id (the outer's). The inner body should have two (outer,
        // inner — outermost-first ordering).
        let summaries: Vec<&[u32]> = comps
            .iter()
            .filter(|c| matches!(c.kind(), TextNode::DetailsSummary { .. }))
            .map(|c| c.owning_details_ids())
            .collect();
        assert_eq!(summaries.len(), 2, "expected 2 summaries");
        // First (outer) summary has no owning details. Second (inner)
        // summary has one: the outer.
        assert_eq!(summaries[0].len(), 0, "outer summary has no owners");
        assert_eq!(
            summaries[1].len(),
            1,
            "inner summary belongs to one outer details body"
        );

        // The inner body paragraph belongs to both outer + inner.
        let inner_para = comps
            .iter()
            .find(|c| matches!(c.kind(), TextNode::Paragraph) && c.owning_details_ids().len() == 2)
            .expect("inner body paragraph with two owning details ids");
        assert_eq!(
            inner_para.owning_details_ids().len(),
            2,
            "inner body paragraph belongs to outer and inner"
        );
    }

    #[test]
    fn default_collapsed_hides_body_components() {
        // A plain (collapsed-by-default) <details> hides its body
        // components, so they contribute zero height to the layout.
        let md = "<details>\n<summary>S</summary>\n\nhidden body\n\n</details>\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let body_para = comps
            .iter()
            .find(|c| matches!(c.kind(), TextNode::Paragraph))
            .expect("expected body paragraph component");
        assert!(body_para.is_hidden(), "collapsed body should be hidden");
        assert_eq!(
            body_para.height(),
            0,
            "hidden component height must be 0 so set_scroll positions correctly"
        );
    }

    #[test]
    fn open_attribute_keeps_body_visible() {
        let md = "<details open>\n<summary>S</summary>\n\nvisible body\n\n</details>\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let body_para = comps
            .iter()
            .find(|c| matches!(c.kind(), TextNode::Paragraph))
            .expect("expected body paragraph component");
        assert!(!body_para.is_hidden(), "open body should be visible");
    }

    #[test]
    fn toggle_fold_hides_and_reveals_body() {
        let md = "<details open>\n<summary>S</summary>\n\nbody text\n\n</details>\n";
        let mut root = parse_markdown(None, md, 80);
        let initial_height = root.height();
        // Select the only details summary, then toggle it folded.
        root.select_details(0).expect("select_details");
        root.toggle_selected_details().expect("toggle");
        let folded_height = root.height();
        assert!(
            folded_height < initial_height,
            "folding should reduce total height ({folded_height} < {initial_height})"
        );
        // Toggle again to re-expand.
        root.toggle_selected_details().expect("untoggle");
        let unfolded_height = root.height();
        assert_eq!(
            unfolded_height, initial_height,
            "unfolding restores original height"
        );
    }

    #[test]
    fn outer_fold_hides_inner_summary() {
        let md = "<details open>\n<summary>Outer</summary>\n\n<details open>\n<summary>Inner</summary>\n\ninner body\n\n</details>\n\n</details>\n";
        let mut root = parse_markdown(None, md, 80);
        // Fold the outer details — the inner summary header AND its body
        // should both become hidden.
        root.select_details(0).expect("select outer");
        root.toggle_selected_details().expect("fold outer");

        let mut inner_summary_hidden = false;
        let mut inner_body_hidden = false;
        for c in root.components() {
            if matches!(c.kind(), TextNode::DetailsSummary { .. })
                && c.owning_details_ids().len() == 1
                && c.is_hidden()
            {
                inner_summary_hidden = true;
            }
            if matches!(c.kind(), TextNode::Paragraph)
                && c.owning_details_ids().len() == 2
                && c.is_hidden()
            {
                inner_body_hidden = true;
            }
        }
        assert!(
            inner_summary_hidden,
            "inner summary should be hidden when outer is folded"
        );
        assert!(
            inner_body_hidden,
            "inner body should be hidden when outer is folded"
        );

        // num_details reports only currently-visible summaries — the
        // inner one disappears from the selector cycle while outer is
        // folded.
        assert_eq!(
            root.num_details(),
            1,
            "only the outer summary is visible when outer is folded"
        );
    }

    #[test]
    fn linebreak_inherits_shared_owning_ids() {
        // The block-separator-inserted LineBreaks should inherit the
        // owning-details chain that is shared between their neighbors,
        // so a LineBreak between two body components is hidden together
        // with them when the surrounding details folds.
        let md = "<details>\n<summary>S</summary>\n\nfirst body\n\nsecond body\n\n</details>\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let interior_linebreak = comps.iter().find(|c| {
            matches!(c.kind(), TextNode::LineBreak) && !c.owning_details_ids().is_empty()
        });
        assert!(
            interior_linebreak.is_some(),
            "expected a LineBreak inside the details body to inherit its owners"
        );
        let lb = interior_linebreak.unwrap();
        assert!(
            lb.is_hidden(),
            "LineBreak inside a folded details body should be hidden"
        );
    }

    #[test]
    fn inline_code_in_heading_parses_as_single_heading() {
        // Backtick code spans inside headings must not be split into a separate
        // Paragraph component — the whole line should be one Heading node.
        let md = "## Title — `Code in title`\n";
        let kinds = component_kinds(md);
        let heading_count = kinds.iter().filter(|k| **k == TextNode::Heading).count();
        let paragraph_count = kinds.iter().filter(|k| **k == TextNode::Paragraph).count();
        assert_eq!(
            heading_count, 1,
            "expected exactly one Heading, got {kinds:?}"
        );
        assert_eq!(
            paragraph_count, 0,
            "inline code must not spill into a Paragraph, got {kinds:?}"
        );
    }

    #[test]
    fn inline_code_in_heading_contains_code_word() {
        let md = "## Service — `MyService`\n";
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        let heading = comps
            .iter()
            .find(|c| c.kind() == TextNode::Heading)
            .expect("no Heading found");
        let has_code_word = heading
            .content()
            .iter()
            .flatten()
            .any(|w| w.kind() == WordType::Code);
        assert!(
            has_code_word,
            "heading content should contain a Code word, got {:?}",
            heading.content()
        );
    }

    #[test]
    fn inline_code_on_line_after_heading_stays_separate() {
        // A heading must not swallow a following line that begins with an inline
        // code span: `code`'s leading optional NEWLINE must not leak across the
        // heading boundary.
        let md = "# Heading\n`foo` bar\n";
        let kinds = component_kinds(md);
        let heading_count = kinds.iter().filter(|k| **k == TextNode::Heading).count();
        let paragraph_count = kinds.iter().filter(|k| **k == TextNode::Paragraph).count();
        assert_eq!(
            heading_count, 1,
            "expected exactly one Heading, got {kinds:?}"
        );
        assert_eq!(
            paragraph_count, 1,
            "code line after heading must be its own Paragraph, got {kinds:?}"
        );
    }
    fn heading_text(md: &str) -> String {
        let root = parse_markdown(None, md, 80);
        let comps = root.components();
        comps
            .iter()
            .find(|c| c.kind() == TextNode::Heading)
            .expect("no Heading found")
            .content()
            .iter()
            .flatten()
            .filter(|w| !matches!(w.kind(), WordType::MetaInfo(_)))
            .map(|w| w.content())
            .collect()
    }

    #[test]
    fn inline_code_in_heading_keeps_surrounding_spaces() {
        // A code span in a heading must keep the separating space to following
        // text instead of gluing onto it.
        assert_eq!(heading_text("## Title `Code` more\n"), "## Title Code more");
        // Leading code span keeps the space to following text.
        assert_eq!(heading_text("# `Lead` rest\n"), "Lead rest");
        // Multiple code spans all stay spaced.
        assert_eq!(heading_text("## a `b` c `d` e\n"), "## a b c d e");
        // Code-only heading is unaffected.
        assert_eq!(heading_text("# `OnlyCode`\n"), "OnlyCode");
        // No source space between code and text stays glued.
        assert_eq!(heading_text("## word `code`tight\n"), "## word codetight");
    }

    #[test]
    fn heading_plain_text_unchanged() {
        assert_eq!(heading_text("# Plain heading\n"), "Plain heading");
        assert_eq!(
            heading_text("##    Many   spaces   here\n"),
            "## Many spaces here"
        );
    }

    fn root_signature(root: &ComponentRoot) -> u64 {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        for component in root.components() {
            match component.kind() {
                // The details ID comes from a process-wide counter, so it
                // differs between any two parses of the same document.
                TextNode::DetailsSummary {
                    folded, body_len, ..
                } => {
                    format!("{folded}:{body_len}").hash(&mut hasher);
                }
                kind => format!("{kind:?}").hash(&mut hasher),
            }
            component.height().hash(&mut hasher);
            for line in component.content_as_lines() {
                line.hash(&mut hasher);
            }
            for word in component.meta_info() {
                format!("{:?}", word.kind()).hash(&mut hasher);
                word.content().hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    #[test]
    fn reflow_cache_matches_a_fresh_parse() {
        // The cached tree must produce the same components as parsing from
        // scratch at every width — cold, warm, or mid-drag — and must not
        // serve a stale tree after the content changes.
        let long = "The quick brown fox jumps over the lazy dog while some \
**bold** and *italic* and `code` text appears here to be wrapped. ";
        let documents: Vec<(&str, String)> = vec![
            ("empty", String::new()),
            (
                "inline",
                format!(
                    "Mix: {long}\n\nCritic {{==marked==}} and {{>>added<<}} and $E = mc^2$ \
with footnote[^a].\n\n[^a]: The note text.\n"
                ),
            ),
            (
                "headings",
                (0..20)
                    .map(|i| format!("## Heading number {i}\n\n{long}\n\n"))
                    .collect(),
            ),
            (
                "lists",
                format!(
                    "1. ordered item {long}\n- bullet item {long}\n  - nested item {long}\n\
                     - [ ] open task\n  [x] done task\n"
                ),
            ),
            (
                "table",
                format!(
                    "| Column one | Column two | Column three |\n| :--- | :---: | ---: |\n{}",
                    (0..30)
                        .map(|i| format!("| Value {i} with words | Another {i} longer | {i} |\n"))
                        .collect::<String>()
                ),
            ),
            (
                "code",
                format!(
                    "```rust\n{}\n```\n\n    indented code\n    more indented\n",
                    (0..30)
                        .map(|i| format!("fn function_{i}(x: i32) -> i32 {{ x + {i} }}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
            ),
            (
                "details",
                format!(
                    "<details>\n<summary>Summary {long}</summary>\n\n{long}\n\n</details>\n\n\
                     After the details.\n"
                ),
            ),
            (
                "quotes",
                format!(
                    "> {long}\n>\n> A second paragraph inside the quote.\n\n> Quoted list:\n\
                     > - one\n> - two\n"
                ),
            ),
        ];
        for (name, content) in &documents {
            if !content.is_empty() {
                assert!(
                    !parse_markdown(None, content, 80).components().is_empty(),
                    "{name} did not parse into any component"
                );
            }
            let mut cache = ReflowCache::default();
            for width in [80u16, 33, 120, 40, 200, 80] {
                let root = reflow_document(None, content, width, &mut cache);
                assert_eq!(
                    root_signature(&root),
                    root_signature(&parse_markdown(None, content, width)),
                    "reflow differs from a fresh parse in {name} at width {width}"
                );
            }
            let changed = format!("{content}\n\nTrailing paragraph after an edit.\n");
            let root = reflow_document(None, &changed, 80, &mut cache);
            assert_eq!(
                root_signature(&root),
                root_signature(&parse_markdown(None, &changed, 80)),
                "stale cache served changed content in {name}"
            );
        }
    }
}
