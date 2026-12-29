//! Bounded HTML parsing and iterative tree walking. Nothing here recurses on
//! input depth.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use ego_tree::{iter::Edge, NodeRef};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::{Rawtext, Rcdata, ScriptData};
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer,
};
use scraper::{ElementRef, Html, Node, Selector};

use crate::text::{tidy_lines, truncate_bytes};

const MAX_HTML_BYTES: usize = 5 << 20;
/// The tree builder is quadratic in nesting depth, so deeper input is cut off.
const MAX_DEPTH: usize = 2000;
const MAX_FORMATTING: usize = 64;
const MAX_REOPENED: usize = 1_000_000;
/// The tokenizer is quadratic in the attributes of one tag.
const MAX_SEPARATORS_IN_TOKEN: usize = 15_000;
const MAX_ATTRIBUTE_COMPARISONS: usize = 250_000_000;
const FORMATTING: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "image", "img", "input", "keygen", "link", "meta",
    "param", "source", "track", "wbr",
];
/// Closed implicitly by the parser, so unclosed ones do not nest.
const IMPLIED: &[&str] = &[
    "p", "li", "dt", "dd", "tr", "td", "th", "option", "thead", "tbody", "tfoot", "rt", "rp",
    "html", "head", "body",
];
const HIDDEN: &[&str] = &[
    "script", "style", "noscript", "template", "iframe", "svg", "head",
];
const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "br",
    "caption",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

pub(crate) fn is_block(tag: &str) -> bool {
    BLOCK.contains(&tag)
}

pub(crate) fn parse_document(html: &str) -> Html {
    Html::parse_document(bounded(html))
}

pub(crate) fn parse_fragment(html: &str) -> Html {
    Html::parse_fragment(bounded(html))
}

fn bounded(html: &str) -> &str {
    let html = truncate_bytes(html, MAX_HTML_BYTES);
    &html[..depth_cutoff(html)]
}

/// What the tags seen so far would cost the tree builder.
#[derive(Default)]
struct Depth {
    open: HashMap<String, usize>,
    total: usize,
    foreign: usize,
    formatting: Formatting,
    tokens: usize,
    comparisons: usize,
}

/// The parser's list of unclosed formatting elements. It re-creates them in each
/// later block, so both its length and the total re-creation must be bounded.
#[derive(Default)]
struct Formatting {
    active: Vec<(String, u64)>,
    reopened: usize,
}

impl Formatting {
    fn tag(&mut self, name: &str, tag: &Tag) {
        self.reopened += self.active.len();
        if !FORMATTING.contains(&name) {
            return;
        }
        if tag.kind == TagKind::EndTag {
            if let Some(at) = self.active.iter().rposition(|(n, _)| n == name) {
                self.active.remove(at);
            }
            return;
        }
        let mut hasher = DefaultHasher::new();
        let mut attrs: Vec<(&str, &str)> = tag
            .attrs
            .iter()
            .map(|a| (&*a.name.local, &*a.value))
            .collect();
        attrs.sort_unstable();
        attrs.hash(&mut hasher);
        let entry = (name.to_string(), hasher.finish());
        // As in the parser: links do not nest, and three identical entries are the most kept.
        let limit = if matches!(name, "a" | "nobr") { 1 } else { 3 };
        let same = |e: &(String, u64)| e.0 == entry.0 && (limit == 1 || e.1 == entry.1);
        if self.active.iter().filter(|e| same(e)).count() >= limit {
            if let Some(oldest) = self.active.iter().position(same) {
                self.active.remove(oldest);
            }
        }
        self.active.push(entry);
    }

    fn is_excessive(&self) -> bool {
        self.active.len() > MAX_FORMATTING || self.reopened > MAX_REOPENED
    }
}

impl Depth {
    fn is_excessive(&self) -> bool {
        self.total > MAX_DEPTH
            || self.comparisons > MAX_ATTRIBUTE_COMPARISONS
            || self.formatting.is_excessive()
    }

    fn tag(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        self.comparisons = self
            .comparisons
            .saturating_add(tag.attrs.len().saturating_mul(tag.attrs.len()));
        self.formatting.tag(name, tag);
        if VOID.contains(&name) || IMPLIED.contains(&name) || FORMATTING.contains(&name) {
            return TokenSinkResult::Continue;
        }
        let is_foreign_root = matches!(name, "svg" | "math");
        if tag.kind == TagKind::EndTag {
            if let Some(count) = self.open.get_mut(name).filter(|c| **c > 0) {
                *count -= 1;
                self.total -= 1;
                self.foreign -= usize::from(is_foreign_root);
            }
            return TokenSinkResult::Continue;
        }
        // Self-closing only counts for something inside SVG and MathML.
        if tag.self_closing && (self.foreign > 0 || is_foreign_root) {
            return TokenSinkResult::Continue;
        }
        *self.open.entry(name.to_string()).or_default() += 1;
        self.total += 1;
        self.foreign += usize::from(is_foreign_root);
        match name {
            _ if self.foreign > 0 => TokenSinkResult::Continue,
            "script" => TokenSinkResult::RawData(ScriptData),
            "textarea" | "title" => TokenSinkResult::RawData(Rcdata),
            "iframe" | "noembed" | "noframes" | "noscript" | "style" | "xmp" => {
                TokenSinkResult::RawData(Rawtext)
            }
            _ => TokenSinkResult::Continue,
        }
    }
}

impl TokenSink for Depth {
    type Handle = ();

    fn process_token(&mut self, token: Token, _line: u64) -> TokenSinkResult<()> {
        if !matches!(token, Token::ParseError(_)) {
            self.tokens += 1;
        }
        match token {
            Token::TagToken(tag) => self.tag(&tag),
            _ => TokenSinkResult::Continue,
        }
    }
}

/// Every further attribute needs one of these before it.
fn separator_runs(text: &str) -> usize {
    let separates = |b: u8| b.is_ascii_whitespace() || matches!(b, b'/' | b'"' | b'\'');
    let bytes = text.as_bytes();
    let starts = bytes
        .windows(2)
        .filter(|w| !separates(w[0]) && separates(w[1]))
        .count();
    starts + bytes.first().map_or(0, |&b| usize::from(separates(b)))
}

/// How much of `html` can be parsed before the tree grows out of proportion.
fn depth_cutoff(html: &str) -> usize {
    let mut tokenizer = Tokenizer::new(Depth::default(), Default::default());
    let mut queue = BufferQueue::default();
    let (mut at, mut pending) = (0, 0);
    while at < html.len() {
        let chunk = truncate_bytes(&html[at..], 1024);
        let tokens = tokenizer.sink.tokens;
        queue.push_back(StrTendril::from_slice(chunk));
        let _ = tokenizer.feed(&mut queue);
        // Nothing comes out while the tokenizer is inside one long tag.
        pending = if tokenizer.sink.tokens == tokens {
            pending + separator_runs(chunk)
        } else {
            0
        };
        if pending > MAX_SEPARATORS_IN_TOKEN || tokenizer.sink.is_excessive() {
            return at;
        }
        at += chunk.len();
    }
    html.len()
}

/// Readable text below `root`, one line per block, without scripts or styles.
pub(crate) fn visible_text(root: NodeRef<Node>) -> String {
    bounded_text(root, usize::MAX, usize::MAX)
}

fn bounded_text(root: NodeRef<Node>, max_bytes: usize, max_edges: usize) -> String {
    let mut out = String::new();
    let mut hidden = 0usize;
    for edge in root.traverse().take(max_edges) {
        if out.len() >= max_bytes {
            break;
        }
        match edge {
            Edge::Open(node) => match node.value() {
                Node::Element(e) => {
                    hidden += usize::from(HIDDEN.contains(&e.name()));
                    if is_block(e.name()) {
                        out.push('\n');
                    }
                }
                Node::Text(t) if hidden == 0 => {
                    let room = max_bytes - out.len();
                    push_inline(&mut out, truncate_bytes(t, room));
                }
                _ => {}
            },
            Edge::Close(node) => {
                if let Node::Element(e) = node.value() {
                    hidden -= usize::from(HIDDEN.contains(&e.name()));
                    if is_block(e.name()) {
                        out.push('\n');
                    }
                }
            }
        }
    }
    tidy_lines(&out)
}

/// Appends text with source newlines treated as ordinary spaces.
fn push_inline(out: &mut String, text: &str) {
    out.extend(
        text.chars()
            .map(|c| if c.is_whitespace() { ' ' } else { c }),
    );
}

pub(crate) fn select<'a>(doc: &'a Html, css: &str) -> Vec<ElementRef<'a>> {
    Selector::parse(css)
        .map(|s| doc.select(&s).collect())
        .unwrap_or_default()
}

/// The start of an element's text on one line, without scripts or styles.
pub(crate) fn element_text(element: ElementRef) -> String {
    crate::text::collapse_whitespace(&bounded_text(*element, 8 << 10, 4000))
}

/// The `content` of the first `<meta>` whose name or property is one of `keys`.
pub(crate) fn meta_content(doc: &Html, keys: &[&str]) -> Option<String> {
    let metas = select(doc, "meta[content]");
    keys.iter().find_map(|key| {
        metas
            .iter()
            .map(|m| m.value())
            .filter(|m| {
                [m.attr("property"), m.attr("name")]
                    .iter()
                    .flatten()
                    .any(|k| k.eq_ignore_ascii_case(key))
            })
            .filter_map(|m| m.attr("content").map(str::trim))
            .find(|c| !c.is_empty())
            .map(str::to_string)
    })
}

pub(crate) fn document_title(doc: &Html) -> Option<String> {
    select(doc, "title")
        .first()
        .map(|t| crate::text::collapse_whitespace(&t.text().collect::<String>()))
        .filter(|t| !t.is_empty())
}

pub(crate) fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

pub(crate) enum Visit {
    Keep,
    Skip,
    /// Emit this markup instead of the node and its children.
    Replace(String),
}

/// Serializes a subtree, letting `visit` drop or rewrite nodes. The result is
/// NOT safe to display: it must still go through `reader::sanitize::clean`.
pub(crate) fn serialize(
    root: NodeRef<Node>,
    out: &mut String,
    visit: &mut dyn FnMut(NodeRef<Node>) -> Visit,
) {
    let mut skipping = None;
    for edge in root.traverse() {
        match edge {
            Edge::Open(node) if skipping.is_none() => match visit(node) {
                Visit::Keep => open_node(node.value(), out),
                Visit::Skip => skipping = Some(node.id()),
                Visit::Replace(markup) => {
                    out.push_str(&markup);
                    skipping = Some(node.id());
                }
            },
            Edge::Open(_) => {}
            Edge::Close(node) => match skipping {
                Some(id) if id == node.id() => skipping = None,
                Some(_) => {}
                None => close_node(node.value(), out),
            },
        }
    }
}

fn open_node(node: &Node, out: &mut String) {
    match node {
        Node::Text(text) => escape(text, out),
        Node::Element(e) => {
            out.push('<');
            out.push_str(e.name());
            for (name, value) in e.attrs() {
                if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    out.push(' ');
                    out.push_str(name);
                    out.push_str("=\"");
                    escape(value, out);
                    out.push('"');
                }
            }
            out.push('>');
        }
        _ => {}
    }
}

fn close_node(node: &Node, out: &mut String) {
    if let Node::Element(e) = node {
        if !VOID.contains(&e.name()) {
            out.push_str("</");
            out.push_str(e.name());
            out.push('>');
        }
    }
}
