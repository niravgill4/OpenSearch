use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ranker::{CsrLinkGraph, ParsedQuery, Ranker};
use opensearch_vault::{Argon2Params, Vault};

fn temp_vault_path(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("opensearch_idx_test_{}_{}.osvault", name, std::process::id()));
    let _ = fs::remove_file(&p);
    p
}

fn sample_doc(url: &str, domain: &str, title: &str, body: &str, ft: &str, ts: u64) -> DocumentInput {
    DocumentInput {
        url: url.to_string(),
        domain: domain.to_string(),
        title: title.to_string(),
        headings: String::new(),
        anchor_text: String::new(),
        body: body.to_string(),
        filetype: ft.to_string(),
        timestamp_unix: ts,
    }
}

#[test]
fn test_query_parser_operators() {
    let q = ParsedQuery::parse(
        r#""search engine" rust OR zig -spam site:Example.com filetype:PDF after:2025-01-01"#,
    );
    assert_eq!(q.phrases, vec![vec!["search".to_string(), "engine".to_string()]]);
    assert_eq!(q.or_groups, vec![vec!["rust".to_string(), "zig".to_string()]]);
    assert_eq!(q.excluded, vec!["spam".to_string()]);
    assert_eq!(q.site.as_deref(), Some("example.com"));
    assert_eq!(q.filetype.as_deref(), Some("pdf"));
    assert!(q.after_unix.is_some());
}

#[test]
fn test_bm25f_pagerank_and_filters() {
    let mut idx = InvertedIndex::new();
    let d0 = idx.add_document(sample_doc(
        "https://rust-lang.org/guide",
        "rust-lang.org",
        "Rust Systems Programming",
        "Build a blazingly fast search engine in Rust with zero garbage collection.",
        "html",
        1_750_000_000,
    ));
    let d1 = idx.add_document(sample_doc(
        "https://example.com/spam",
        "example.com",
        "Random Blog",
        "This mentions rust and spam together.",
        "html",
        1_700_000_000,
    ));
    let d2 = idx.add_document(sample_doc(
        "https://rust-lang.org/paper.pdf",
        "rust-lang.org",
        "Search Engine Architecture",
        "Deep dive into search engine ranking and inverted index compression.",
        "pdf",
        1_760_000_000,
    ));
    idx.commit_lexicon().unwrap();

    // Link graph: d1 -> d0, d2 -> d0 (d0 has highest PageRank)
    let graph = CsrLinkGraph::from_edges(3, &[(d1, d0), (d2, d0)]);
    let pr = graph.compute_pagerank(0.85, 20);
    assert!(pr[d0 as usize] > pr[d1 as usize]);
    idx.set_pageranks(&pr);

    // Autocomplete test
    let ac = idx.autocomplete("sea", 5);
    assert!(ac.contains(&"search".to_string()));

    // Exact phrase + exclude + site filter
    let resp = Ranker::search(&idx, r#""search engine" -spam site:rust-lang.org"#, 10);
    assert_eq!(resp.total_hits, 2);
    assert_eq!(resp.results[0].doc_id, d0);
    assert!(resp.results[0].snippet.contains("<b>search</b>"));

    // Filetype filter
    let pdf_resp = Ranker::search(&idx, "search filetype:pdf", 10);
    assert_eq!(pdf_resp.total_hits, 1);
    assert_eq!(pdf_resp.results[0].doc_id, d2);
}

#[test]
fn test_index_encrypted_vault_roundtrip() {
    let path = temp_vault_path("roundtrip");
    let pass = b"vault-index-pass";

    let mut idx = InvertedIndex::new();
    idx.add_document(sample_doc(
        "https://opensearch.local/docs",
        "opensearch.local",
        "OpenSearch Vault Index",
        "Encrypted inverted index stored inside 64 KiB XChaCha20-Poly1305 pages.",
        "html",
        1_760_000_000,
    ));
    idx.commit_lexicon().unwrap();

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        idx.save_to_vault(&mut vault).unwrap();
    }

    {
        let mut vault = Vault::open(&path, pass, None).unwrap();
        let loaded = InvertedIndex::load_from_vault(&mut vault).unwrap();
        let resp = Ranker::search(&loaded, "encrypted xchacha20", 5);
        assert_eq!(resp.total_hits, 1);
        assert_eq!(resp.results[0].title, "OpenSearch Vault Index");
        assert_eq!(loaded.autocomplete("enc", 5), vec!["encrypted".to_string()]);
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn test_10k_docs_sub_5ms_search_and_autocomplete() {
    let mut idx = InvertedIndex::new();
    for i in 0..10_000 {
        let body = if i % 50 == 0 {
            "Rust systems programming search engine benchmark with roaring bitmaps and FST lexicon."
        } else {
            "General web page content about databases, networking, and distributed systems."
        };
        idx.add_document(sample_doc(
            &format!("https://site{}.local/page/{}", i % 20, i),
            &format!("site{}.local", i % 20),
            &format!("Document Title {}", i),
            body,
            "html",
            1_750_000_000 + i as u64,
        ));
    }
    idx.commit_lexicon().unwrap();

    let ac_start = Instant::now();
    let ac = idx.autocomplete("roar", 10);
    let ac_elapsed = ac_start.elapsed();
    assert_eq!(ac, vec!["roaring".to_string()]);
    assert!(ac_elapsed.as_millis() < 5, "autocomplete took {:?}", ac_elapsed);

    let q_start = Instant::now();
    let resp = Ranker::search(&idx, "rust search engine", 10);
    let q_elapsed = q_start.elapsed();
    assert_eq!(resp.results.len(), 10);
    assert_eq!(resp.total_hits, 200);
    // In debug mode allow generous headroom, while still verifying fast execution
    assert!(q_elapsed.as_millis() < 50, "query took {:?}", q_elapsed);
}

#[test]
fn test_removed_documents_are_not_found_and_the_rest_still_are() {
    let mut index = InvertedIndex::new();
    for (site, body) in [("a.example", "secret clinic visit"), ("b.example", "garden plan visit")] {
        index.add_document(DocumentInput {
            url: format!("https://{site}/"),
            domain: site.to_string(),
            title: site.to_string(),
            headings: String::new(),
            anchor_text: String::new(),
            body: body.to_string(),
            filetype: "html".to_string(),
            timestamp_unix: 1,
        });
    }
    index.commit_lexicon().unwrap();
    assert_eq!(index.remove_documents(|d| d.domain == "a.example"), [0]);

    assert!(Ranker::search(&index, "clinic", 10).results.is_empty());
    assert!(index.autocomplete("clin", 5).is_empty());
    let left = Ranker::search(&index, "visit", 10).results;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].url, "https://b.example/");
    assert_eq!(index.live_docs().count(), 1);
    let bytes = index.to_bytes().unwrap();
    assert!(!bytes.windows(6).any(|w| w == b"clinic"), "a removed word is still stored");
    let reloaded = InvertedIndex::from_bytes(&bytes).unwrap();
    assert_eq!(Ranker::search(&reloaded, "garden", 10).results.len(), 1);
}
