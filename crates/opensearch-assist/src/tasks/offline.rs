//! Summaries and answers without a model: sentences copied from the pages.

use std::collections::{HashMap, HashSet};

use opensearch_ai::Embedder;

use super::{Source, MAX_SOURCES};
use crate::text;
use crate::words::StaticEmbedder;

const MAX_TEXT: usize = 200_000;
/// Sentences compared with each other. The work grows with its square.
const MAX_RANKED: usize = 400;
const MAX_SENTENCE: usize = 600;

/// A sentence copied from a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub sentence: String,
    /// The page's number, from 1.
    pub source: usize,
}

/// Sentences worth quoting: not menu entries or lone headings.
fn prose(text: &str) -> impl Iterator<Item = String> + '_ {
    text::sentences(text::truncate(text, MAX_TEXT))
        .into_iter()
        .map(|s| text::line(s, MAX_SENTENCE))
        .filter(|s| s.split_whitespace().count() >= 4)
}

/// The `count` sentences that have most in common with the rest of the text (TextRank), in
/// the order they appear.
pub fn extractive_summary(page_text: &str, count: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut sentences: Vec<String> = prose(page_text)
        .filter(|s| seen.insert(s.clone()))
        .take(MAX_RANKED)
        .collect();
    if sentences.is_empty() {
        // Text with no sentences of any length, such as a list: give what there is.
        sentences = text::sentences(text::truncate(page_text, MAX_TEXT))
            .into_iter()
            .take(count)
            .map(|s| text::line(s, MAX_SENTENCE))
            .collect();
    }
    if sentences.len() <= count {
        return sentences;
    }
    let words: Vec<HashSet<String>> = sentences.iter().map(|s| text::content_words(s)).collect();
    let n = sentences.len();
    let mut links = vec![0.0f32; n * n];
    for i in 0..n {
        for j in (i + 1)..n {
            let shared = words[i].intersection(&words[j]).count() as f32;
            if shared > 0.0 {
                let size = (words[i].len() as f32 + 1.0).ln() + (words[j].len() as f32 + 1.0).ln();
                links[i * n + j] = shared / size;
                links[j * n + i] = shared / size;
            }
        }
    }
    let totals: Vec<f32> = links.chunks(n).map(|row| row.iter().sum()).collect();
    let mut rank = vec![1.0f32; n];
    for _ in 0..30 {
        rank = (0..n)
            .map(|i| {
                let incoming: f32 = (0..n)
                    .filter(|&j| totals[j] > 0.0)
                    .map(|j| links[j * n + i] / totals[j] * rank[j])
                    .sum();
                0.15 + 0.85 * incoming
            })
            .collect();
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| rank[b].total_cmp(&rank[a]).then(a.cmp(&b)));
    order.truncate(count);
    order.sort_unstable();
    order.into_iter().map(|i| sentences[i].clone()).collect()
}

/// The sentences that bear most on a question, by shared words and by meaning. Empty when
/// nothing does.
pub fn extractive_answer(question: &str, sources: &[Source], count: usize) -> Vec<Quote> {
    let embedder = StaticEmbedder::new();
    let question = text::truncate(question, 2000);
    let wanted = text::content_words(question);
    let query = embedder.embed(question);

    let mut sentences: Vec<(Quote, HashSet<String>)> = Vec::new();
    let mut seen = HashSet::new();
    for (i, source) in sources.iter().take(MAX_SOURCES).enumerate() {
        for sentence in prose(&source.text).take(2000) {
            if seen.insert(sentence.clone()) {
                let words = text::content_words(&sentence);
                sentences.push((
                    Quote {
                        sentence,
                        source: i + 1,
                    },
                    words,
                ));
            }
        }
    }

    // A word that is in few sentences says more about which one is meant.
    let total = sentences.len() as f32;
    let weights: HashMap<&String, f32> = wanted
        .iter()
        .map(|w| {
            let holding = sentences.iter().filter(|(_, s)| s.contains(w)).count() as f32;
            (w, ((total + 1.0) / (holding + 0.5)).ln().max(0.1))
        })
        .collect();
    let all: f32 = weights.values().sum();

    let mut scored: Vec<(f32, &Quote)> = sentences
        .iter()
        .filter_map(|(quote, words)| {
            let shared: f32 = weights
                .iter()
                .filter(|(w, _)| words.contains(**w))
                .map(|(_, weight)| weight)
                .sum();
            let words_share = if all > 0.0 { shared / all } else { 0.0 };
            let meaning: f32 = embedder
                .embed(&quote.sentence)
                .iter()
                .zip(&query)
                .map(|(a, b)| a * b)
                .sum();
            let relevant = words_share >= 0.5
                || (words_share > 0.0 && meaning >= embedder.threshold())
                || meaning >= embedder.threshold() + 0.1;
            relevant.then_some((words_share + meaning, quote))
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored
        .into_iter()
        .take(count)
        .map(|(_, quote)| quote.clone())
        .collect()
}
