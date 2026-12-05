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

fn build_snippet(doc: &StoredDocument, terms: &[String]) -> String {
    let preview = &doc.body_preview;
    let lower = preview.to_lowercase();
    let first_hit = terms
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .unwrap_or(0);

    let start = first_hit.saturating_sub(40);
    let slice_start = preview
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| i >= start)
        .unwrap_or(0);
    let mut snippet: String = preview[slice_start..].chars().take(180).collect();

    for term in terms {
        if term.len() >= 2 {
            // Simple case-insensitive highlight pass
            let mut out = String::with_capacity(snippet.len() + 16);
            let s_lower = snippet.to_lowercase();
            let mut cursor = 0;
            while let Some(pos) = s_lower[cursor..].find(term.as_str()) {
                let abs = cursor + pos;
                out.push_str(&snippet[cursor..abs]);
                out.push_str("<b>");
                out.push_str(&snippet[abs..abs + term.len()]);
                out.push_str("</b>");
                cursor = abs + term.len();
            }
            out.push_str(&snippet[cursor..]);
            snippet = out;
        }
    }
    snippet
}
