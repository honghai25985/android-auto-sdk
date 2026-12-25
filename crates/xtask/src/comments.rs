//! Finding tag-like text in comments.
//!
//! Responsibilities: list the comment lines of a Rust source, track fenced code
//! blocks, and recognise text that looks like a traceability tag.
//!
//! Does not own: deciding which lines are tags (see `scan`).
//!
//! Dependencies: `proc-macro2` (`span-locations`) to locate literals.
//!
//! Constraints: a comment is what is neither a token nor inside a literal, so
//! the source must be lexically valid Rust.

use std::ops::Range;

use proc_macro2::{LexError, TokenStream, TokenTree};

/// Words that introduce a tag, in lowercase.
const TAG_WORDS: [&str; 3] = ["satisfies", "verifies", "test case"];
/// Lowercase prefixes of requirement, design and test case IDs (PS-02).
const ID_PREFIXES: [&str; 9] = ["f", "i", "q", "t", "p", "ds", "ps", "tc", "pt"];

/// State of a Markdown fenced code block across consecutive lines.
#[derive(Default)]
pub(crate) struct Fence(Option<&'static str>);

impl Fence {
    /// Whether `line` opens, closes or is inside a fenced block.
    ///
    /// `line` must be free of comment decoration.
    pub(crate) fn hides(&mut self, line: &str) -> bool {
        let line = line.trim_start();
        let marker = ["```", "~~~"].into_iter().find(|m| line.starts_with(m));
        match (self.0, marker) {
            (None, None) => false,
            (None, Some(_)) => {
                self.0 = marker;
                true
            }
            (Some(open), _) => {
                // Only the marker that opened the block closes it.
                if marker == Some(open) {
                    self.0 = None;
                }
                true
            }
        }
    }
}

/// Lines of all comments with their 1-based line numbers, in source order.
///
/// Fails if `source` cannot be split into tokens.
pub(crate) fn comment_lines(source: &str) -> Result<Vec<(usize, &str)>, LexError> {
    // The lexer skips a byte order mark, which would shift every offset.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut literals = Vec::new();
    collect_literals(source.parse()?, source, &mut literals);
    literals.sort_by_key(|range| range.start);

    let mut literals = literals.into_iter().peekable();
    let (mut at, mut counted, mut line) = (0, 0, 1);
    let mut lines = Vec::new();
    while at < source.len() {
        // A literal can contain `//` or `/*`, so it is skipped as a whole.
        if let Some(literal) = literals.next_if(|range| range.start <= at) {
            at = at.max(literal.end);
            continue;
        }
        let Some(length) = comment_length(&source.as_bytes()[at..]) else {
            at += 1;
            continue;
        };
        line += source[counted..at].matches('\n').count();
        counted = at;
        lines.extend((line..).zip(source[at..at + length].lines()));
        at += length;
    }
    Ok(lines)
}

/// Byte ranges of the literals written in `source`.
fn collect_literals(tokens: TokenStream, source: &str, ranges: &mut Vec<Range<usize>>) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => collect_literals(group.stream(), source, ranges),
            TokenTree::Literal(literal) => {
                let range = literal.span().byte_range();
                // A doc comment also becomes a literal; it starts with `/`.
                if !source[range.clone()].starts_with('/') {
                    ranges.push(range);
                }
            }
            _ => {}
        }
    }
}

/// Length of the comment that starts at `bytes`, if one does.
///
/// Both ends are ASCII, so slicing the source by it keeps characters whole.
fn comment_length(bytes: &[u8]) -> Option<usize> {
    if bytes.starts_with(b"//") {
        return Some(
            bytes
                .iter()
                .position(|b| *b == b'\n')
                .unwrap_or(bytes.len()),
        );
    }
    if !bytes.starts_with(b"/*") {
        return None;
    }
    // Block comments nest in Rust.
    let (mut depth, mut at) = (0_usize, 0);
    while at < bytes.len() {
        if bytes[at..].starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if bytes[at..].starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return Some(at);
            }
        } else {
            at += 1;
        }
    }
    Some(at)
}

/// Whether `line` reads as more of the ID list on the line before it.
pub(crate) fn continues_list(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with(',') || starts_with_id(&line.to_ascii_lowercase())
}

/// Whether a tag word is directly followed by an ID, in any case.
pub(crate) fn mentions_tag(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    TAG_WORDS.iter().any(|word| {
        line.match_indices(word)
            .any(|(at, _)| starts_with_id(&line[at + word.len()..]))
    })
}

/// Whether lowercase `text` starts with an ID, after punctuation.
pub(crate) fn starts_with_id(text: &str) -> bool {
    let text = text.trim_start_matches([' ', '\t', ':', '=', '-', '`', '*', '(', '[']);
    text.split_once('-').is_some_and(|(prefix, number)| {
        ID_PREFIXES.contains(&prefix) && number.starts_with(|c: char| c.is_ascii_digit())
    })
}
