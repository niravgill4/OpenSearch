//! Marks saved passages in article HTML.

use std::collections::HashMap;
use std::ops::Range;

use ego_tree::{iter::Edge, NodeId};
use scraper::{Html, Node};
use serde::{Deserialize, Serialize};

use super::sanitize;
use crate::html::{self, Visit};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Highlight {
    pub url: String,
    pub text: String,
    pub note: Option<String>,
    /// Unix seconds.
    pub created: u64,
}

/// Wraps the first occurrence of each highlight in `<mark>`, which may span
/// several elements. The result is sanitized whatever the input was.
pub fn apply_highlights(article_html: &str, highlights: &[Highlight]) -> String {
    let fragment = html::parse_fragment(article_html);
    let flat = Flat::read(&fragment);
    let marks = flat.marks(highlights);
    let mut raw = String::new();
    html::serialize(*fragment.root_element(), &mut raw, &mut |node| match (
        node.value(),
        marks.get(&node.id()),
    ) {
        (Node::Text(text), Some(ranges)) => Visit::Replace(wrap(text, ranges, highlights)),
        _ => Visit::Keep,
    });
    sanitize::clean(&raw, None, None)
}

/// The document's text with whitespace collapsed, and where each byte came from.
#[derive(Default)]
struct Flat {
    text: String,
    origin: Vec<Option<(NodeId, usize)>>,
}

impl Flat {
    fn read(fragment: &Html) -> Self {
        let mut flat = Flat::default();
        let mut hidden = 0usize;
        for edge in fragment.root_element().traverse() {
            let (node, opening) = match edge {
                Edge::Open(node) => (node, true),
                Edge::Close(node) => (node, false),
            };
            match node.value() {
                Node::Element(e) => {
                    if matches!(e.name(), "script" | "style" | "template" | "noscript") {
                        hidden = if opening { hidden + 1 } else { hidden - 1 };
                    }
                    if html::is_block(e.name()) {
                        flat.push_space(None);
                    }
                }
                Node::Text(text) if opening && hidden == 0 => flat.push_text(node.id(), text),
                _ => {}
            }
        }
        flat
    }

    fn push_space(&mut self, origin: Option<(NodeId, usize)>) {
        if !self.text.is_empty() && !self.text.ends_with(' ') {
            self.text.push(' ');
            self.origin.push(origin);
        }
    }

    fn push_text(&mut self, node: NodeId, text: &str) {
        for (at, c) in text.char_indices() {
            if c.is_whitespace() {
                self.push_space(Some((node, at)));
            } else {
                self.text.push(c);
                self.origin
                    .extend((at..at + c.len_utf8()).map(|byte| Some((node, byte))));
            }
        }
    }

    /// Byte ranges to mark in each text node, sorted and non-overlapping.
    fn marks(&self, highlights: &[Highlight]) -> HashMap<NodeId, Vec<(Range<usize>, usize)>> {
        let mut marks: HashMap<NodeId, Vec<(Range<usize>, usize)>> = HashMap::new();
        for (index, highlight) in highlights.iter().enumerate() {
            let needle = crate::text::collapse_whitespace(&highlight.text);
            let Some(start) = self.text.find(&needle).filter(|_| !needle.is_empty()) else {
                continue;
            };
            let mut spans: Vec<(NodeId, Range<usize>)> = Vec::new();
            for &(node, byte) in self.origin[start..start + needle.len()].iter().flatten() {
                match spans.last_mut() {
                    Some((last, range)) if *last == node => range.end = byte + 1,
                    _ => spans.push((node, byte..byte + 1)),
                }
            }
            for (node, range) in spans {
                let ranges = marks.entry(node).or_default();
                if ranges
                    .iter()
                    .all(|(r, _)| r.end <= range.start || range.end <= r.start)
                {
                    ranges.push((range, index));
                    ranges.sort_by_key(|(r, _)| r.start);
                }
            }
        }
        marks
    }
}

fn wrap(text: &str, ranges: &[(Range<usize>, usize)], highlights: &[Highlight]) -> String {
    let mut out = String::new();
    let mut done = 0;
    for (range, index) in ranges {
        let (Some(before), Some(inside)) = (text.get(done..range.start), text.get(range.clone()))
        else {
            continue;
        };
        done = range.end;
        html::escape(before, &mut out);
        // Indentation between blocks is not worth a mark of its own.
        if inside.contains('\n') && inside.trim().is_empty() {
            html::escape(inside, &mut out);
            continue;
        }
        out.push_str("<mark");
        if let Some(note) = &highlights[*index].note {
            out.push_str(" title=\"");
            html::escape(note, &mut out);
            out.push('"');
        }
        out.push('>');
        html::escape(inside, &mut out);
        out.push_str("</mark>");
    }
    html::escape(text.get(done..).unwrap_or(""), &mut out);
    out
}
