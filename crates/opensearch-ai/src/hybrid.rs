use std::cmp::Ordering;
use std::collections::HashMap;

use opensearch_index::InvertedIndex;
use opensearch_ranker::Ranker;

use crate::embedder::Embedder;
use crate::error::AiError;
use crate::vector_index::Sq8VectorIndex;

/// Combined lexical (BM25F + PageRank) and semantic (HNSW/SQ8) search result.
#[derive(Debug, Clone)]
pub struct HybridSearchResult {
    pub doc_id: u32,
    pub url: String,
    pub title: String,
    pub snippet: String,
    pub rrf_score: f32,
}

/// Executes Hybrid Search combining BM25F+PageRank and SQ8 vector similarity via
/// Reciprocal Rank Fusion (`RRF(d) = 1/(k + rank_lex) + 1/(k + rank_vec)`, `k = 60`).
pub fn hybrid_search_rrf(
    index: &InvertedIndex,
    vec_index: &Sq8VectorIndex,
    embedder: &dyn Embedder,
    query: &str,
    limit: usize,
) -> Result<Vec<HybridSearchResult>, AiError> {
    let k = 60.0f32;
    let candidate_k = (limit * 3).max(20);

    let lex_resp = Ranker::search(index, query, candidate_k);
    let q_vec = embedder.embed(query);
    let vec_hits = vec_index.search(&q_vec, candidate_k)?;

    let mut rrf_scores: HashMap<u32, f32> = HashMap::new();
    let mut snippets: HashMap<u32, String> = HashMap::new();

    for (rank, hit) in lex_resp.results.iter().enumerate() {
        *rrf_scores.entry(hit.doc_id).or_insert(0.0) += 1.0 / (k + (rank as f32) + 1.0);
        snippets.insert(hit.doc_id, hit.snippet.clone());
    }

    for (rank, &(doc_id, _sim)) in vec_hits.iter().enumerate() {
        *rrf_scores.entry(doc_id).or_insert(0.0) += 1.0 / (k + (rank as f32) + 1.0);
    }

    let mut ranked: Vec<(u32, f32)> = rrf_scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    ranked.truncate(limit);

    let results = ranked
        .into_iter()
        .filter_map(|(doc_id, rrf_score)| {
            let doc = index.docs.get(doc_id as usize)?;
            let snippet = snippets
                .remove(&doc_id)
                .unwrap_or_else(|| doc.body_preview.chars().take(180).collect());
            Some(HybridSearchResult {
                doc_id,
                url: doc.url.clone(),
                title: doc.title.clone(),
                snippet,
                rrf_score,
            })
        })
        .collect();

    Ok(results)
}
