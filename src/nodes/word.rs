use ratatui::style::Color;

use crate::parser::MdParseEnum;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaData {
    UList,
    OList,
    PLanguage,
    Other,
    ColumnsCount,
    Important,
    Note,
    Tip,
    Warning,
    Caution,
    LineLength(u16),
    HeadingLevel(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordType {
    Bold,
    BoldItalic,
    BoldItalicLink,
    BoldLink,
    Code,
    CodeBlock(Color),
    CriticComment,
    CriticHighlight,
    Footnote,
    FootnoteData,
    FootnoteInline,
    HardBreak,
    Italic,
    ItalicLink,
    LaTeX,
    Link,
    LinkData,
    ListMarker,
    MetaInfo(MetaData),
    Normal,
    Selected,
    Strikethrough,
    White,
}

impl WordType {
    /// Kinds that render as link text and take part in link selection.
    #[must_use]
    pub fn is_link_kind(kind: Self) -> bool {
        matches!(
            kind,
            WordType::Link
                | WordType::FootnoteInline
                | WordType::BoldLink
                | WordType::ItalicLink
                | WordType::BoldItalicLink
        )
    }
}

impl From<MdParseEnum> for WordType {
    fn from(value: MdParseEnum) -> Self {
        match value {
            MdParseEnum::PLanguage
            | MdParseEnum::BlockSeparator
            | MdParseEnum::TaskOpen
            | MdParseEnum::TaskClosed
            | MdParseEnum::Indent
            | MdParseEnum::HorizontalSeparator => WordType::MetaInfo(MetaData::Other),
            MdParseEnum::FootnoteRef => WordType::FootnoteInline,
            MdParseEnum::Code => WordType::Code,
            MdParseEnum::CriticComment => WordType::CriticComment,
            MdParseEnum::CriticHighlight | MdParseEnum::CriticCodeHighlight => {
                WordType::CriticHighlight
            }
            MdParseEnum::Bold => WordType::Bold,
            MdParseEnum::Italic => WordType::Italic,
            MdParseEnum::Strikethrough => WordType::Strikethrough,
            MdParseEnum::Link | MdParseEnum::WikiLink | MdParseEnum::InlineLink => WordType::Link,
            MdParseEnum::BoldItalic => WordType::BoldItalic,
            MdParseEnum::BoldLink => WordType::BoldLink,
            MdParseEnum::ItalicLink => WordType::ItalicLink,
            MdParseEnum::Latex => WordType::LaTeX,
            MdParseEnum::BoldItalicLink => WordType::BoldItalicLink,
            MdParseEnum::Digit => WordType::ListMarker,
            MdParseEnum::HardBreak => WordType::HardBreak,
            MdParseEnum::Paragraph
            | MdParseEnum::AltText
            | MdParseEnum::Quote
            | MdParseEnum::Sentence
            | MdParseEnum::CriticPrefix
            | MdParseEnum::Word => WordType::Normal,
            MdParseEnum::LinkData => WordType::LinkData,
            MdParseEnum::Imortant => WordType::MetaInfo(MetaData::Important),
            MdParseEnum::Note => WordType::MetaInfo(MetaData::Note),
            MdParseEnum::Tip => WordType::MetaInfo(MetaData::Tip),
            MdParseEnum::Warning => WordType::MetaInfo(MetaData::Warning),
            MdParseEnum::Caution => WordType::MetaInfo(MetaData::Caution),
            MdParseEnum::Heading
            | MdParseEnum::BoldItalicStr
            | MdParseEnum::BoldStr
            | MdParseEnum::CodeBlock
            | MdParseEnum::CodeStr
            | MdParseEnum::CriticMarkup
            | MdParseEnum::Details
            | MdParseEnum::DetailsBody
            | MdParseEnum::DetailsOpenAttr
            | MdParseEnum::DetailsSummary
            | MdParseEnum::Image
            | MdParseEnum::ItalicStr
            | MdParseEnum::LinkDef
            | MdParseEnum::ListContainer
            | MdParseEnum::OrderedList
            | MdParseEnum::StrikethroughStr
            | MdParseEnum::Footnote
            | MdParseEnum::Table
            | MdParseEnum::TableCell
            | MdParseEnum::UnorderedList
            | MdParseEnum::TableSeparator => {
                unreachable!("Edit this or pest file to fix for value: {:?}", value)
            }
            MdParseEnum::CodeBlockStr | MdParseEnum::CodeBlockStrSpaceIndented => {
                WordType::CodeBlock(Color::Reset)
            } // MdParseEnum::FootnoteRef => todo!(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    content: String,
    word_type: WordType,
    previous_type: Option<WordType>,
    /// The markdown file line this word was parsed from; 0 for words mdt adds.
    source_line: usize,
}

impl Word {
    #[must_use]
    pub fn new(content: String, word_type: WordType) -> Self {
        Self {
            word_type,
            previous_type: None,
            content,
            source_line: 0,
        }
    }

    #[must_use]
    pub fn at_line(mut self, source_line: usize) -> Self {
        self.source_line = source_line;
        self
    }

    #[must_use]
    pub fn source_line(&self) -> usize {
        self.source_line
    }

    #[must_use]
    pub fn previous_type(&self) -> WordType {
        self.previous_type.unwrap_or(self.word_type)
    }

    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn content_mut(&mut self) -> &mut String {
        &mut self.content
    }

    pub fn set_content(&mut self, content: impl Into<String>) {
        self.content = content.into();
    }

    #[must_use]
    pub fn kind(&self) -> WordType {
        self.word_type
    }

    pub fn set_kind(&mut self, kind: WordType) {
        self.previous_type = Some(self.word_type);
        self.word_type = kind;
    }

    pub fn clear_kind(&mut self) {
        self.word_type = self.previous_type.unwrap_or(self.word_type);
        self.previous_type = None;
    }

    #[must_use]
    pub fn is_renderable(&self) -> bool {
        !matches!(
            self.kind(),
            WordType::MetaInfo(_)
                | WordType::LinkData
                | WordType::FootnoteData
                | WordType::CriticComment
        )
    }

    pub fn split_off(&mut self, at: usize) -> Word {
        Word {
            content: self.content.split_off(at),
            word_type: self.word_type,
            previous_type: self.previous_type,
            source_line: self.source_line,
        }
    }
}
