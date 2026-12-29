//! Picks the subtree that holds the article, in one pass over the document.

use std::collections::{HashMap, HashSet};

use ego_tree::{iter::Edge, NodeId, NodeRef};
use scraper::{node::Element, Html, Node};

use crate::html::is_block;

const NEVER_CONTENT: &[&str] = &[
    "aside", "button", "canvas", "dialog", "footer", "form", "iframe", "input", "link", "meta",
    "nav", "noscript", "script", "select", "style", "svg", "template", "textarea",
];
/// Class or id words that usually mark page furniture (matched as prefixes).
const UNLIKELY: &[&str] = &[
    "banner",
    "breadcrumb",
    "comment",
    "consent",
    "cookie",
    "footer",
    "masthead",
    "menu",
    "modal",
    "navbar",
    "newsletter",
    "pagination",
    "popup",
    "promo",
    "recommend",
    "related",
    "share",
    "sidebar",
    "social",
    "sponsor",
    "subscribe",
    "widget",
    "advert",
];
const LIKELY: &[&str] = &[
    "article", "body", "content", "main", "post", "story", "entry",
];

#[derive(Default, Clone, Copy)]
struct Stats {
    text: usize,
    links: usize,
    direct_text: usize,
    commas: usize,
    /// Contains an `<article>` or `<h1>`, so a furniture-like class is not trusted.
    has_headline: bool,
}

impl Stats {
    fn link_density(&self) -> f32 {
        self.links as f32 / self.text.max(1) as f32
    }
}

pub(super) struct Selection<'a> {
    pub nodes: Vec<NodeRef<'a, Node>>,
    stats: HashMap<NodeId, Stats>,
    junk: HashSet<NodeId>,
    prune_link_lists: bool,
}

impl Selection<'_> {
    pub(super) fn is_clutter(&self, node: NodeRef<Node>) -> bool {
        if self.junk.contains(&node.id()) {
            return true;
        }
        let Some(element) = node.value().as_element() else {
            return false;
        };
        let container = matches!(element.name(), "div" | "section" | "ul" | "ol" | "table");
        let stats = self.stats.get(&node.id()).copied().unwrap_or_default();
        self.prune_link_lists && container && stats.text > 0 && stats.link_density() > 0.6
    }
}

/// With `keep_link_lists`, navigation inside the content survives.
pub(super) fn select(doc: &Html, keep_link_lists: bool) -> Selection<'_> {
    let (stats, junk) = measure(doc);
    let mut selection = Selection {
        nodes: Vec::new(),
        stats,
        junk,
        prune_link_lists: false,
    };
    let body = crate::html::select(doc, "body")
        .first()
        .map(|b| **b)
        .unwrap_or(*doc.root_element());
    match choose(body, &selection) {
        Some(nodes) => {
            selection.nodes = nodes;
            selection.prune_link_lists = !keep_link_lists;
        }
        // Nothing reads like an article, such as an index page: keep it whole.
        None => selection.nodes = vec![body],
    }
    selection
}

fn measure(doc: &Html) -> (HashMap<NodeId, Stats>, HashSet<NodeId>) {
    let mut stats: HashMap<NodeId, Stats> = HashMap::new();
    let mut junk = HashSet::new();
    for edge in doc.tree.root().traverse() {
        let Edge::Close(node) = edge else { continue };
        let mut own = stats.get(&node.id()).copied().unwrap_or_default();
        let is_junk = node
            .value()
            .as_element()
            .is_some_and(|e| is_junk(e, own.has_headline));
        match node.value() {
            Node::Text(text) => {
                let trimmed = text.trim();
                own.text = trimmed.chars().count();
                own.direct_text = own.text;
                own.commas = trimmed
                    .chars()
                    .filter(|c| matches!(c, ',' | '，' | '、'))
                    .count();
            }
            Node::Element(e) if e.name() == "a" => own.links = own.text,
            Node::Element(e) => own.has_headline |= matches!(e.name(), "article" | "h1"),
            _ => {}
        }
        stats.insert(node.id(), own);
        if is_junk {
            junk.insert(node.id());
            continue;
        }
        if let Some(parent) = node.parent() {
            let inline = node
                .value()
                .as_element()
                .is_none_or(|e| !is_block(e.name()));
            let total = stats.entry(parent.id()).or_default();
            total.text += own.text;
            total.links += own.links;
            total.commas += own.commas;
            total.has_headline |= own.has_headline;
            total.direct_text += if inline { own.direct_text } else { 0 };
        }
    }
    (stats, junk)
}

fn is_junk(element: &Element, has_headline: bool) -> bool {
    let name = element.name();
    let style: String = element
        .attr("style")
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let hidden = element.attr("hidden").is_some()
        || element.attr("aria-hidden") == Some("true")
        || style.contains("display:none")
        || style.contains("visibility:hidden");
    let role = element.attr("role").is_some_and(|r| {
        matches!(
            r,
            "navigation" | "banner" | "complementary" | "contentinfo" | "dialog"
        )
    });
    if NEVER_CONTENT.contains(&name) || hidden || role {
        return true;
    }
    if has_headline || matches!(name, "body" | "html" | "article" | "main") {
        return false;
    }
    let words = class_words(element);
    let unlikely = words
        .iter()
        .any(|w| w == "ad" || w == "ads" || UNLIKELY.iter().any(|u| w.starts_with(u)));
    unlikely && !words.iter().any(|w| LIKELY.contains(&w.as_str()))
}

fn class_words(element: &Element) -> Vec<String> {
    [element.attr("class"), element.attr("id")]
        .into_iter()
        .flatten()
        .flat_map(|v| v.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

fn base_weight(element: &Element) -> f32 {
    let tag = match element.name() {
        "article" => 10.0,
        "main" | "section" | "div" => 5.0,
        "pre" | "td" | "blockquote" => 3.0,
        "ul" | "ol" | "dl" | "dd" | "dt" | "li" => -3.0,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" => -5.0,
        _ => 0.0,
    };
    let words = class_words(element);
    let class = if words.iter().any(|w| LIKELY.contains(&w.as_str())) {
        25.0
    } else {
        0.0
    };
    tag + class
}

/// Scores containers by the paragraphs they hold and returns the best one, plus
/// any siblings that look like part of the same text.
fn choose<'a>(body: NodeRef<'a, Node>, selection: &Selection) -> Option<Vec<NodeRef<'a, Node>>> {
    let stats = |n: NodeRef<Node>| selection.stats.get(&n.id()).copied().unwrap_or_default();
    let mut scores: HashMap<NodeId, f32> = HashMap::new();
    let mut candidates: Vec<NodeRef<Node>> = Vec::new();
    let mut junk_depth = 0usize;
    for edge in body.traverse() {
        let node = match edge {
            Edge::Open(node) => {
                junk_depth += usize::from(selection.junk.contains(&node.id()));
                node
            }
            Edge::Close(node) => {
                junk_depth -= usize::from(selection.junk.contains(&node.id()));
                continue;
            }
        };
        let Some(name) = node.value().as_element().map(Element::name) else {
            continue;
        };
        let s = stats(node);
        let paragraph = matches!(name, "p" | "pre" | "td" | "blockquote" | "li");
        let length = if paragraph { s.text } else { s.direct_text };
        if junk_depth > 0 || length < 25 || !(paragraph || name == "div") {
            continue;
        }
        let points = 1.0 + s.commas as f32 + (length as f32 / 100.0).min(3.0);
        let own = (name == "div").then_some(node);
        let parents = own.into_iter().chain(node.ancestors()).take(2);
        for (level, container) in parents.enumerate() {
            let Some(element) = container.value().as_element() else {
                continue;
            };
            let score = scores.entry(container.id()).or_insert_with(|| {
                candidates.push(container);
                base_weight(element)
            });
            *score += points / (level as f32 + 1.0);
        }
    }
    let adjusted = |n: NodeRef<Node>| {
        scores
            .get(&n.id())
            .map(|s| s * (1.0 - stats(n).link_density()))
    };
    let best = candidates
        .iter()
        .filter_map(|&n| Some((n, adjusted(n)?)))
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let (top, score) = best?;
    let Some(parent) = top.parent().filter(|_| top.id() != body.id()) else {
        return Some(vec![top]);
    };
    let threshold = (score * 0.2).max(10.0);
    let nodes = parent
        .children()
        .filter(|&sibling| {
            let Some(name) = sibling.value().as_element().map(Element::name) else {
                return false;
            };
            let s = stats(sibling);
            sibling.id() == top.id()
                || adjusted(sibling).is_some_and(|score| score >= threshold)
                || (name == "p" && s.text > 80 && s.link_density() < 0.25)
                || matches!(name, "h2" | "h3" | "pre" | "blockquote")
        })
        .collect();
    Some(nodes)
}
