use std::time::Instant;

use opensearch_ai::{hybrid_search_rrf, Embedder, LocalHashEmbedder, Sq8VectorIndex};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_net::TrackerBlocker;
use opensearch_ranker::Ranker;

fn main() {
    let doc_count = 5_000usize;
    let mut idx = InvertedIndex::new();
    let embedder = LocalHashEmbedder::default();
    let mut vec_idx = Sq8VectorIndex::new(embedder.dim());

    let t_index = Instant::now();
    for i in 0..doc_count {
        let title = format!("OpenSearch Benchmark Document {i}");
        let body = if i % 25 == 0 {
            "Post-quantum encrypted local Rust search engine with Tor stream isolation and AI."
        } else {
            "Distributed systems, memory safety, and zero-copy IPC over Windows named pipes."
        };
        let doc_id = idx.add_document(DocumentInput {
            url: format!("https://bench{}.local/doc/{i}", i % 10),
            domain: format!("bench{}.local", i % 10),
            title: title.clone(),
            headings: String::new(),
            anchor_text: String::new(),
            body: body.to_string(),
            filetype: "html".to_string(),
            timestamp_unix: 1_760_000_000 + i as u64,
        });
        vec_idx.insert(doc_id, &embedder.embed(body)).unwrap();
    }
    idx.commit_lexicon().unwrap();
    println!("Indexed {doc_count} docs in {:?}", t_index.elapsed());

    let t_ac = Instant::now();
    let _ = idx.autocomplete("enc", 10);
    println!("FST autocomplete: {:?}", t_ac.elapsed());

    let t_lex = Instant::now();
    let lex = Ranker::search(&idx, "rust search engine", 10);
    println!(
        "BM25F+PageRank query ({} hits): {:?}",
        lex.total_hits,
        t_lex.elapsed()
    );

    let t_hyb = Instant::now();
    let _ = hybrid_search_rrf(&idx, &vec_idx, &embedder, "encrypted rust browser", 10).unwrap();
    println!("Hybrid RRF (BM25F + SQ8): {:?}", t_hyb.elapsed());

    let blocker = TrackerBlocker::with_builtin_rules();
    let t_blk = Instant::now();
    for _ in 0..10_000 {
        let _ = blocker.should_block("https://ad.doubleclick.net/pixel.gif");
    }
    println!("10k TrackerBlocker checks: {:?}", t_blk.elapsed());
}
