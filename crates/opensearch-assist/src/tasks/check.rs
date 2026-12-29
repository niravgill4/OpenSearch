//! Reads a model's reply: removes citations to pages that do not exist, and marks sentences
//! that the cited page does not bear out. "Bears out" is a weak test, shared words, which
//! catches a wrong or made-up citation but not a twisted one.

use std::collections::HashSet;

use super::{ComparisonTable, Row, Source};
use crate::text;

const MAX_REPLY: usize = 64 * 1024;
const MAX_SENTENCES: usize = 400;
const MAX_ROWS: usize = 60;
/// Source text read when looking for shared words.
const MAX_SOURCE: usize = 400_000;

/// How a sentence stands against the page it cites.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// A cited page uses some of the same words. This does not prove the sentence true.
    Supported,
    /// No cited page shares a word of any weight with it.
    NotInSource,
    /// No page is cited.
    Uncited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedSentence {
    pub text: String,
    /// Page numbers from 1, only ones that exist.
    pub citations: Vec<usize>,
    pub support: Support,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckedAnswer {
    pub sentences: Vec<CheckedSentence>,
    /// Citations dropped because there is no such page.
    pub removed_citations: usize,
}

impl CheckedAnswer {
    /// The answer with its remaining citations.
    pub fn text(&self) -> String {
        self.sentences
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A reply made safe to show as plain text: no hidden reasoning, control characters or
/// runaway length.
pub fn tidy_reply(reply: &str) -> String {
    let mut rest = text::truncate(reply, 4 * MAX_REPLY);
    let mut kept = String::new();
    // Some models put their reasoning in <think> tags.
    while let Some(start) = rest.find("<think>") {
        kept.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => rest = "",
        }
    }
    // Or only close them, having been started inside the reasoning.
    let rest = rest
        .rsplit_once("</think>")
        .map_or(rest, |(_, after)| after);
    kept.push_str(rest);
    text::clean(&kept, MAX_REPLY).trim().to_string()
}

struct Cited {
    /// The sentence with only real citations, each as `[n]`.
    text: String,
    /// The sentence without citations.
    bare: String,
    citations: Vec<usize>,
    removed: usize,
}

/// Page numbers in the text of a bracket such as `1`, `1, 3` or `2-4`.
fn numbers(inside: &str) -> Option<Vec<usize>> {
    if inside.len() > 40 || !inside.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut out = Vec::new();
    for part in inside.split([',', ';']) {
        let part = part.trim();
        match part.split_once(['-', '–']) {
            Some((from, to)) => {
                let from: usize = from.trim().parse().ok()?;
                let to: usize = to.trim().parse().ok()?;
                if to < from || to - from > 20 {
                    return None;
                }
                out.extend(from..=to);
            }
            None => {
                for n in part.split_whitespace() {
                    out.push(n.parse().ok()?);
                }
            }
        }
    }
    Some(out)
}

fn read_citations(sentence: &str, pages: usize) -> Cited {
    let mut out = Cited {
        text: String::new(),
        bare: String::new(),
        citations: Vec::new(),
        removed: 0,
    };
    let mut rest = sentence;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let found = after
            .find(']')
            .and_then(|close| numbers(&after[..close]).map(|n| (n, close)));
        let Some((found, close)) = found else {
            out.text.push_str(&rest[..=open]);
            out.bare.push_str(&rest[..=open]);
            rest = after;
            continue;
        };
        out.text.push_str(&rest[..open]);
        out.bare.push_str(&rest[..open]);
        for n in found {
            if n >= 1 && n <= pages {
                out.text.push_str(&format!("[{n}]"));
                if !out.citations.contains(&n) {
                    out.citations.push(n);
                }
            } else {
                out.removed += 1;
            }
        }
        rest = &after[close + 1..];
    }
    out.text.push_str(rest);
    out.bare.push_str(rest);
    out.text = close_gaps(&out.text);
    out.bare = close_gaps(&out.bare);
    out
}

/// Removes the space a dropped citation leaves before punctuation.
fn close_gaps(s: &str) -> String {
    let mut out = text::line(s, MAX_REPLY);
    for mark in ['.', ',', ';', ':', '!', '?'] {
        out = out.replace(&format!(" {mark}"), &mark.to_string());
    }
    out
}

fn page_words(sources: &[Source]) -> Vec<HashSet<String>> {
    sources
        .iter()
        .map(|s| {
            let mut words = text::content_words(text::truncate(&s.text, MAX_SOURCE));
            words.extend(text::content_words(text::truncate(&s.title, 1000)));
            words
        })
        .collect()
}

/// The length of the citation marks a piece of text starts with.
fn leading_citations(piece: &str) -> usize {
    let mut end = 0;
    loop {
        let rest = &piece[end..];
        let trimmed = rest.trim_start();
        let Some(after) = trimmed.strip_prefix('[') else {
            return end;
        };
        match after.find(']') {
            Some(close) if numbers(&after[..close]).is_some() => {
                end += rest.len() - trimmed.len() + close + 2;
            }
            _ => return end,
        }
    }
}

/// Checks an answer that should cite `sources` by number.
pub fn check_answer(reply: &str, sources: &[Source]) -> CheckedAnswer {
    let tidy = tidy_reply(reply);
    // "A claim. [1] Another." puts the mark at the start of the next piece.
    let mut pieces: Vec<String> = Vec::new();
    for piece in text::sentences(&tidy) {
        let marks = leading_citations(piece);
        match pieces.last_mut() {
            Some(last) if marks > 0 => {
                last.push(' ');
                last.push_str(piece[..marks].trim());
                let rest = piece[marks..].trim();
                if rest.chars().any(char::is_alphanumeric) {
                    pieces.push(rest.to_string());
                }
            }
            _ => pieces.push(piece.to_string()),
        }
    }

    let pages = page_words(sources);
    let mut answer = CheckedAnswer::default();
    for piece in pieces.iter().take(MAX_SENTENCES) {
        let cited = read_citations(piece, sources.len());
        answer.removed_citations += cited.removed;
        if !cited.bare.chars().any(char::is_alphanumeric) {
            continue;
        }
        let words = text::content_words(&cited.bare);
        let support = if cited.citations.is_empty() {
            Support::Uncited
        } else if cited.citations.iter().any(|&n| {
            pages
                .get(n - 1)
                .is_some_and(|page| !page.is_disjoint(&words))
        }) {
            Support::Supported
        } else {
            Support::NotInSource
        };
        answer.sentences.push(CheckedSentence {
            text: cited.text,
            citations: cited.citations,
            support,
        });
    }
    answer
}

/// Removes list marks, headings and table bars from the start and end of a line.
fn strip_marks(line: &str) -> &str {
    let line = line.trim().trim_matches('|').trim();
    let line = line
        .trim_start_matches(['-', '*', '•', '#', '>'])
        .trim_start();
    let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    match after_number.strip_prefix(['.', ')']) {
        Some(rest) if after_number.len() < line.len() && rest.starts_with(' ') => rest.trim_start(),
        _ => line,
    }
}

/// Turns a reply of one claim per line into a table.
pub fn check_comparison(reply: &str, sources: &[Source]) -> ComparisonTable {
    let tidy = tidy_reply(reply);
    let pages = page_words(sources);
    let mut table = ComparisonTable::headed(sources);
    let mut lines = tidy.lines().peekable();
    while let Some(line) = lines.next() {
        if table.rows.len() >= MAX_ROWS {
            break;
        }
        // The line above a table's |---| rule is its heading.
        let ruled = |l: &&str| l.contains('-') && l.chars().all(|c| "|-: ".contains(c));
        if lines.peek().is_some_and(ruled) {
            continue;
        }
        let line = strip_marks(line).replace('|', " ").replace("**", "");
        let cited = read_citations(&line, sources.len());
        let claim = text::line(cited.bare.trim_end_matches([' ', '-', '–', ':']), 600);
        // Headings such as "Where they agree:" make no claim.
        let heading = cited.citations.is_empty() && line.trim_end().ends_with(':');
        if heading || !claim.chars().any(char::is_alphanumeric) {
            continue;
        }
        let words = text::content_words(&claim);
        let (found_in, unsupported) = cited.citations.iter().partition(|&&n| {
            pages
                .get(n - 1)
                .is_some_and(|page| !page.is_disjoint(&words))
        });
        table.rows.push(Row {
            claim,
            kind: None,
            quote: None,
            found_in,
            unsupported,
        });
    }
    table
}
