# Version 0.13.2

- Fix HTML tags without attributes like `<br>` and `<kbd>` losing their brackets
  and turning into links; only URLs and email addresses in angle brackets are
  links now (@Claniel)
- Read every table line as its own row, so tables without outer pipes, with
  short rows, or with an unmatched `$` or `[` in a cell no longer show as plain
  text or "Malformed table" (@Claniel)

# Version 0.13.1

- Fix lists with `*` bullets merging items into one row instead of splitting
  them
- Fix inline code at the end of a paragraph not being found when copying

# Version 0.13.0

- Render LaTeX math as Unicode
- Support reference links
- Support regex search, toggled with Tab in the search box
- Make external links clickable with OSC 8 in supporting terminals
- Support bold and italic link text
- Support column alignment in tables with `:` markers in separator rows
- Support large font for top level headings
- Add a `--help` flag
- Limit how deep the file scan walks, capped at 5 levels by default and
  configurable with `scan_depth` or `MDT_SCAN_DEPTH`
- Keep the top row in place when the terminal width changes (@ancri)
- Fix document text not being cleared around the search bar
- Fix code selection not exiting after copy and table scroll position
- Fix too wide mermaid diagrams not being clipped
- Fix inline code selection in tables
- Reduce binary size by trimming image dependencies
- Speed up rendering by reusing the parse tree on resize and skipping inline
  rule lookups for plain characters

# Version 0.12.0

- Add clipboard copying for code blocks and inline code
- Add sideways scrolling for wide code blocks with `h`/`l` (**BREAKING**
  half-page scrolling moved to `P`/`p`)
- Add goto line with a vim count, mapping source lines to the exact rendered row
  so wrapped paragraphs, lists, tables and code land correctly
  (@ColinTenaguillo)
- Add a document heading navigator (@ancri)
- Add a color option for list markers (@ancri)
- Add an option to show modified time and size in the file tree (@ancri)
- Add an option to quit with Escape (@ancri)
- Allow absolute paths in the document header (@ancri)
- Sort the file tree by name (@ancri)
- Render checkboxes in nested and mixed lists (@korken89)
- Allow multispace as a linebreak so double spaces no longer start a new
  paragraph
- Make URL detection more eager
- Fix `MDT_` environment variables being ignored for some keys like
  `MDT_HELP_MENU` and `MDT_H2_FG_COLOR` (@ColinTenaguillo)
- Fix spelling of `strikethrough_color` in theme files
- Fix panic when a selected link is deleted
- Fix closed help hiding files in the file tree (@ancri)
- Match heading link anchors case-insensitively like GitHub does
- Keep reading position when the terminal width changes (@ancri)
- Keep annotation highlights visible without highlight colors (@ancri)
- Respect gitignore when searching, and fix assorted minor parser and search
  bugs
- Speed up parsing, rendering, and search with a precomputed line index, render
  by reference, and allocation-free search matching

# Version 0.11.2

- Fix spacing issue in longer italic/bold sentences that goes over multiple
  lines

# Version 0.11.1

- Update dependencies to fix CA certificate CVE

# Version 0.11.0

- Add CriticMarkup annotation rendering and navigation (@ancri)
- Fix parser for `[text](url)` types links allowing `[` in the url part
- Add theme chooser (@ancri)
- Add `shell` to bash syntax highlighting
- Add browsing directory header to file tree (@ancri)
- Fix adjacent tables parsing (@ancri)
- Fix width calculation for ordered list (@ancri)
- Add scrollbar to document (@ancri)
- Add persistent document header (@ancri)
- Add alternate styling for headings (@ancri)
- Fix half-page key descriptions in README (@ancri)
- Fix incorrect configuration documentation in README
- Change from scaling to clipping for images (@ancri)
- Fix mouse tracking remaining enabled after editing a file
- Add persistent reading position (@ancri)
- Fix emphasis from capturing too much (@ancri)
- Fix substring search (@ancri)
- Add open editor at current position in the document (@ancri)
- Improve parser for tables (@ancri)

# Version 0.10.4

- Fix parser for indented tables
- Fix panic when file is deleted when going back in history
- Fix panic on invalid TOML in configuration
- Allow custom colors for code blocks
- Fix panic when searching in a file containing a malformed table
- Reduce how eager list indentation overriding is
- Make help menu colors configurable

# Version 0.10.3

- Fix issue where normal text after a code string had spaces incorrectly
  removed.

# Version 0.10.2

- Add version as cli arg
- Support inline code block in header

# Version 0.10.1

- (#169) Add support for HTML `<details>`/`<summary>` blocks
- Fix autolink rule matching HTML closing tags like `</span>`
- (#221) Fix too aggressive deduplication

# Version 0.10.0

- (#76) Add mermaid support for code blocks

# Version 0.9.5

- Fix elixir tree sitter query
- Add syntax highlighting for diff/patch
- Use full terminal height for Markdown when help box is disabled
- Prettier tables with borders

# Version 0.9.4

- Add Unicode width crate to properly calculate character width
- Allow `_` inside italic using `*` symbol as wrapper

# Version 0.9.3

- (#200) Fix broken example

# Version 0.9.2

- (#162) Add support for footnote
- (#172) Fix panic bug for stupid small terminals
- Add option to remove help box
- Allow usage of full terminal width
- Fix LaTeX rule (now more strict)

# Version 0.9.1

- (#182) Fix wordsplitting on char boundaries when formatting text

# Version 0.9.0

- (#163) Fix word wrapping in paragraphs.
- (#164) Gracefully handle malformed tables.
- BREAKING: remove luau highlighting
- (#167) Add read from standard input
- (#164) Fix crash on improper table format
- (#174) Assume files without extensions are markdown files
- (#174) Support file#heading directly from other markdown files
- (#160) Support space indented code blocks
- (#173) Allow images to not need a dedicated newline above it

# Version 0.8.7

- Tables are finally balanced

# Version 0.8.6

- Make binary `mdt` again. Was wrongly removed in version 0.8.5.

# Version 0.8.5

- (#145) Allow `~~~` to be code blocks
- Allow using `md-tui` as a library

# Version 0.8.4

- (#137) Add yaml syntax highlighting.
- (#139) Fix codeblocks which includes `\r` characters.
- (#143) Add luau syntax highlighting.

# Version 0.8.3

- (#132) Allows the user to center the markdown. Config options are
  `left|center|right`
- (#135) Fix crash when quote block was left empty.

# Version 0.8.2

- Escape resets to original ordering in file tree.
- Fix crash in list if newline started with a number. It was parsed as index of
  a list even if it wasn't.
- Fix divide by zero error on tables.
- Allow codeblocks to start indented.
- Actually make use of default quote coloring.

# Version 0.8.1

- (#113) Small images does not get the maximum space of 20 font heights, but the
  space they occupy.
- (#127) `MDT` now loads files lazily. No more loading screen :).

# Version 0.8.0

- (#122) Fixes crash when codeblocks contained characters longer than one byte
  and the codeblock is supposed to be highlighted.
- Delay cloning text blocks until they are within viewport. Large improvement in
  debug mode.
- (#120) Fixes aligning of ordered list with indexes over 9.
- (#50) Add customizing keyboard inputs. (**BREAKING** Some default were
  changed)

# Version 0.7.4

- (#104) Files can now be opened in `$EDITOR` from `MDT`.
  - Tested with Neovim and Vim.
- (#110) Add a Nix flake.
- (#105 partially) More flexible table dash parsing.
- Add highlighting for css, html, php, typescript.
- (#105) Length is defined by longest cell in the column.
  - Cell wrapping is not implemented yet.
- Inline code can be written with triple ticks, but it checks if it's a
  codeblock first.

# Version 0.7.3

- Fix quote blocks word wrapping.
- Add the arrow keys as aliases for HJKL (#103, by @cmrschwarz)
- Add Scala syntax highlighting (#117, by @sierikov)
- (#106) `MDT` now allows text part of link to cross multiple lines.
- Allow arbitrary programming language in codeblock. Does not mean it will get
  highlighted.

# Version 0.7.2

- Images which was below viewport would crash the app when reaching it.
- Improve parsing for quotes. It allows them to be indented. As with indented
  paragraphs, this TUI does not respect indenting in for blocks other than
  lists.
- Tabs are now transformed to 4 spaces in codeblocks. May be reversed when
  proper rendering of tabs is configured.

# Version 0.7.1

- Changes default width to 100
- Add possibility to change config using environment variables
- Fix crash when terminal does not respond with font size

# Version 0.7.0

## Images!!

It now supports images!! Mostly thanks to the
[ratatui-image crate](https://crates.io/crates/ratatui-image). For terminals
with a nerd font and no image support it will fall back to Unicode half blocks.
This means `MD-TUI` is a poor fit for `TTY`s. (#15).

## Fixes

- Code block without specifying language now has leading empty line.

# Version 0.6.3

- Improve heading search.
- (#67) numbering of ordered list is now handled automatically.

# Version 0.6.2

## Fixes

- (#92) Fix page counter which had the total number of pages wrong sometimes.
- (#49) Headings are visually separate-able, and configurable.
- (#96) The scroll is not affected on file change. It also now detects file
  changes.

# Version 0.6.0

## NEW FEATURE

**SYNTAX HIGHLIGHTING!**

Currently adds support for (with more to come):

- Rust
- JavaScript
- Java
- Go
- Python
- Ocaml
- Json
- Bash/sh
- C/C++
- Lua

## Fixes

- Crash when number of markdown files where exactly at page limit at user tried
  to scroll to the last one using `j` or `k`.
- Improved resizing. Can still crash if the terminal changes too fast. (#69)
- Improve heading parsing.
- Paragraphs could clip the end and last to chars of words could be clipped.

# Version 0.5.2

## Fixes

- Fix parsing of word modifiers after last version broke them.

# Version 0.5.1

## Breaking change

- `s` key now tries to find the top link in view. It searches downward, but
  selects the last one link if it doesn't find any.

## Added key

- The `S` key does the same as `s` but searches from two thirds up and does the
  search both ways.

## Fixes

- Every block now has a newline between them regardless of users formatting.
- Fixed tasks which was parsed incorrectly.
- Changed how spaces are parsed in lists so search markings can become nicer.
- (#83) Search markings vastly improved. Both in performance and multiple word
  capturing. It is however slightly more strict. The search `something` will not
  match end of sentence like `something.` or `something,`.
- (#84) Changed parsing grammar to allow italic/bold/strike through words to
  wrap newline in quote blocks.
- Other minor changes to parsing.

# Version 0.5.0

## Fixes

- #64 Tables and code blocks destroyed search marking for every block type
  following.
- Gave code blocks a bit more space.
- #68 Improve link parsing. Root counts from where `mdt` was invoked.
- #72 If paragraphs started with italic modifier, it didn't work. Now fixed.
- Bold&italic had an issue of consuming its preceding whitespace.
- #78 Fixed wrong indentation of lists.

## New features

- #33 Able to jump the next or previous search result.
- #65 Quote markings supported.
- #75 Wiki links. `[[linkToSomething]]` or `[[URL|Some title]]` is supported.

# Version 0.4.2

## New features

- Added new option `gitignore` which, when set to true (default false), does not
  load files from `.gitignore`.
- When in link mode, you can press `h` to hover/see where the link goes (#35)

## New behavior

- It continues to find markdown files even if it meets a directory it's not
  allowed to read (#51)

## Fixes

- Support multi-line comments (#56)
- Paragraphs after table don't look weird anymore (#48)

# Version 0.4.1

## Fixes

- #52 Code no longer does an unnecessary division
- #53 Programming language in code block is now optional
- #55 No longer crashes when a block of something is higher than then terminal
  height and clips both the top and bottom

# Version 0.4.0

## New features

- Adds configuration for custom coloring and width (#4)
- Supports bold and italic at the same time (#47)

## Fixes

- Stricter italic checking (#45)
- Allowing escaping some characters (#28)
- Rewrote table parsing (slight regression. Noted in #48)
- Allows newlines in code blocks

# Version 0.3.2

## Fixes

- #39 does not panic at horizontal separators
- #36 More aggressive check for comments
- #40 Checks file endings on relative files
