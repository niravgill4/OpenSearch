use std::cmp::Ordering;
use std::collections::HashMap;
use std::time::Instant;

use opensearch_index::{InvertedIndex, StoredDocument};
use roaring::RoaringBitmap;

use crate::query_parser::ParsedQuery;

/// Single ranked search result with highlighted snippet.
#[derive(Debug, Clone)]
pub struct SearchResult {
    pub doc_id: u32,
    pub url: String,
    pub title: String,
    pub snippet: String,
    pub score: f32,
}

/// Complete search response including Google-style timing and total hit count.
#[derive(Debug, Clone)]
pub struct SearchResponse {
    pub results: Vec<SearchResult>,
    pub total_hits: usize,
    pub elapsed_micros: u64,
}

/// Multi-signal Google-inspired ranker (BM25F + PageRank + Phrase/Proximity + Freshness).
pub struct Ranker;

impl Ranker {
    /// Executes a parsed search query against `index`, returning top-`limit` ranked results.
    pub fn search(index: &InvertedIndex, query_str: &str, limit: usize) -> SearchResponse {
        let start = Instant::now();
        let query = ParsedQuery::parse(query_str);
        let total_docs = index.stats.total_docs;

        if total_docs == 0
            || (query.terms.is_empty() && query.or_groups.is_empty() && query.phrases.is_empty())
        {
            return SearchResponse {
                results: Vec::new(),
                total_hits: 0,
                elapsed_micros: start.elapsed().as_micros() as u64,
            };
        }

        // 1. Build candidate bitmap via RoaringBitmap intersections.
        let mut candidates: Option<RoaringBitmap> = None;

        if let Some(ref site) = query.site {
            if let Some(bm) = index.filter_by_domain(site) {
                candidates = Some(bm.clone());
            } else {
                return empty_response(start);
            }
        }

        if let Some(ref ft) = query.filetype {
            if let Some(bm) = index.filter_by_filetype(ft) {
                candidates = Some(match candidates {
                    Some(c) => c & bm,
                    None => bm.clone(),
                });
            } else {
                return empty_response(start);
            }
        }

        for term in &query.terms {
            if let Some(postings) = index.lookup_term(term) {
                candidates = Some(match candidates {
                    Some(c) => c & &postings.bitmap,
                    None => postings.bitmap.clone(),
                });
            } else {
                return empty_response(start);
            }
        }

        for group in &query.or_groups {
            let mut group_bm = RoaringBitmap::new();
            for term in group {
                if let Some(postings) = index.lookup_term(term) {
                    group_bm |= &postings.bitmap;
                }
            }
            if group_bm.is_empty() {
                return empty_response(start);
            }
            candidates = Some(match candidates {
                Some(c) => c & group_bm,
                None => group_bm,
            });
        }

        let mut candidate_bm = match candidates {
            Some(c) => c,
            None => return empty_response(start),
        };

        // Subtract excluded terms (`-term`).
        for neg in &query.excluded {
            if let Some(postings) = index.lookup_term(neg) {
                candidate_bm -= &postings.bitmap;
            }
        }

        if candidate_bm.is_empty() {
            return empty_response(start);
        }

        // 2. Collect all scoring terms (required + OR terms).
        let mut all_terms: Vec<String> = query.terms.clone();
        for group in &query.or_groups {
            for t in group {
                if !all_terms.contains(t) {
                    all_terms.push(t.clone());
                }
            }
        }

        // 3. Accumulate BM25F scores over candidate docs.
        let mut scores: HashMap<u32, f32> = HashMap::with_capacity(candidate_bm.len() as usize);
        let n_f = total_docs as f32;
        let k1 = 1.2f32;
        let b = 0.75f32;

        let avg_title = index.stats.avg_title();
        let avg_heading = index.stats.avg_heading();
        let avg_url = index.stats.avg_url();
        let avg_anchor = index.stats.avg_anchor();
        let avg_body = index.stats.avg_body();

        for term in &all_terms {
            let Some(postings) = index.lookup_term(term) else {
                continue;
            };
            let df = postings.doc_freq as f32;
            let idf = ((n_f - df + 0.5) / (df + 0.5) + 1.0).ln();

            for posting in postings.iter() {
                if !candidate_bm.contains(posting.doc_id) {
                    continue;
                }
                let doc = &index.docs[posting.doc_id as usize];

                // Date range filters
                if let Some(after) = query.after_unix {
                    if doc.timestamp_unix < after {
                        continue;
                    }
                }
                if let Some(before) = query.before_unix {
                    if doc.timestamp_unix > before {
                        continue;
                    }
                }

                let norm_tf =
                    5.0 * (posting.tf_title as f32) / ((1.0 - b) + b * (doc.len_title as f32 / avg_title))
                    + 3.0 * (posting.tf_heading as f32) / ((1.0 - b) + b * (doc.len_heading as f32 / avg_heading))
                    + 2.5 * (posting.tf_url as f32) / ((1.0 - b) + b * (doc.len_url as f32 / avg_url))
                    + 2.0 * (posting.tf_anchor as f32) / ((1.0 - b) + b * (doc.len_anchor as f32 / avg_anchor))
                    + 1.0 * (posting.tf_body as f32) / ((1.0 - b) + b * (doc.len_body as f32 / avg_body));

                let bm25f = idf * ((norm_tf * (k1 + 1.0)) / (norm_tf + k1));
                *scores.entry(posting.doc_id).or_insert(0.0) += bm25f;
            }
        }

        // 4. Verify exact phrases (`"exact match"`) and drop non-matching docs.
        if !query.phrases.is_empty() {
            scores.retain(|&doc_id, _| {
                query
                    .phrases
                    .iter()
                    .all(|phrase| doc_matches_phrase(index, doc_id, phrase))
            });
        }

        // 5. Add PageRank + phrase bonus.
        for (&doc_id, score) in scores.iter_mut() {
            let doc = &index.docs[doc_id as usize];
            *score += 2.0 * (1.0 + doc.pagerank * 1000.0).ln();
            if !query.phrases.is_empty() {
                *score += 3.0;
            }
        }

        let total_hits = scores.len();
        let mut ranked: Vec<(u32, f32)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        ranked.truncate(limit);

        let results = ranked
            .into_iter()
            .map(|(doc_id, score)| {
                let doc = &index.docs[doc_id as usize];
                SearchResult {
                    doc_id,
                    url: doc.url.clone(),
                    title: doc.title.clone(),
                    snippet: build_snippet(doc, &all_terms),
                    score,
                }
            })
            .collect();

        SearchResponse {
            results,
            total_hits,
            elapsed_micros: start.elapsed().as_micros() as u64,
        }
    }
}

fn empty_response(start: Instant) -> SearchResponse {
    SearchResponse {
        results: Vec::new(),
        total_hits: 0,
        elapsed_micros: start.elapsed().as_micros() as u64,
    }
}

fn doc_matches_phrase(index: &InvertedIndex, doc_id: u32, phrase: &[String]) -> bool {
    if phrase.is_empty() {
        return true;
    }
    let mut pos_lists: Vec<&[u32]> = Vec::with_capacity(phrase.len());
    for term in phrase {
        let Some(postings) = index.lookup_term(term) else {
            return false;
        };
        let Some(p) = postings.iter().find(|p| p.doc_id == doc_id) else {
            return false;
        };
        if p.positions.is_empty() {
            return false;
        }
        pos_lists.push(&p.positions);
    }

    for &start_pos in pos_lists[0] {
        let mut matched = true;
        for (offset, list) in pos_lists.iter().enumerate().skip(1) {
            let target = start_pos + offset as u32;
            if list.binary_search(&target).is_err() {
                matched = false;
                break;
            }
        }
        if matched {
            return true;
        }
    }
    false
}

/// Characters shown before the first match, and in all.
const LEAD: usize = 40;
const SNIPPET: usize = 180;

/// The part of the text round the first match, with every match in `<b>`.
fn build_snippet(doc: &StoredDocument, terms: &[String]) -> String {
    let text: Vec<char> = doc.body_preview.chars().collect();
    // One character each, so that positions stay the same as in the text.
    let lower: Vec<char> = text.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let terms: Vec<Vec<char>> = terms.iter().map(|t| t.chars().collect()).collect();
    let starts_word = |at: usize| at == 0 || !lower[at - 1].is_alphanumeric();
    // Terms follow one another without spaces in some languages.
    let matched = |at: usize| {
        let found = terms.iter().filter(|t| t.len() >= 2 || !lower[at].is_ascii());
        let found = found.filter(|t| !t.is_empty() && lower[at..].starts_with(t) && (starts_word(at) || !lower[at].is_ascii()));
        found.map(Vec::len).max()
    };

    let first = (0..text.len()).find(|&at| matched(at).is_some()).unwrap_or(0);
    let earliest = first.saturating_sub(LEAD);
    let start = (earliest..first)
        .find(|&at| starts_word(at) && lower[at].is_alphanumeric())
        .unwrap_or(first);
    let mut end = (start + SNIPPET).min(text.len());
    if end < text.len() && text[end].is_alphanumeric() && text[end - 1].is_alphanumeric() {
        let whole_words = (start..end).rev().find(|&at| !text[at].is_alphanumeric());
        end = whole_words.filter(|&at| at > first).unwrap_or(end);
    }

    let mut snippet = String::with_capacity(end - start + 32);
    let mut at = start;
    while at < end {
        match matched(at) {
            Some(length) => {
                snippet.push_str("<b>");
                snippet.extend(&text[at..at + length]);
                snippet.push_str("</b>");
                at += length;
            }
            None => {
                snippet.push(text[at]);
                at += 1;
            }
        }
    }
    snippet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snippet(text: &str, terms: &[&str]) -> String {
        let mut index = InvertedIndex::new();
        let id = index.add_document(opensearch_index::DocumentInput {
            url: "https://a.example/".into(),
            domain: "a.example".into(),
            title: String::new(),
            headings: String::new(),
            anchor_text: String::new(),
            body: text.into(),
            filetype: "html".into(),
            timestamp_unix: 0,
        });
        let terms: Vec<String> = terms.iter().map(|t| t.to_string()).collect();
        let doc = index.live_docs().find(|d| d.doc_id == id).unwrap().clone();
        build_snippet(&doc, &terms)
    }

    #[test]
    fn snippets_begin_and_end_with_whole_words() {
        let text = "Lighthouse visits, summer 1974: bring boots, the causeway floods and nobody waits. ".repeat(5);
        let found = snippet(&text, &["causeway"]);
        assert!(found.starts_with("visits, summer 1974: bring boots, the <b>causeway</b>"), "{found}");
        assert!(text.contains(&format!(" {} ", found.replace("<b>", "").replace("</b>", "").trim())), "{found}");
    }

    #[test]
    fn letters_that_change_length_in_lower_case_do_not_move_the_match() {
        assert_eq!(snippet("İİİİ İstanbul harbour", &["harbour"]), "İİİİ İstanbul <b>harbour</b>");
        assert_eq!(snippet("the <b> tag, bold", &["b", "bold"]), "the <b> tag, <b>bold</b>");
    }
}
