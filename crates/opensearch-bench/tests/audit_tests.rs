use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use opensearch_ai::{hybrid_search_rrf, Embedder, LocalHashEmbedder, Sq8VectorIndex};
use opensearch_browser::RenderTree;
use opensearch_crawler::{canonicalize_url, extract_html, RobotsRules};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ipc::{decode_frame, BrokerRequest};
use opensearch_net::{parse_dns_a_response, TrackerBlocker};
use opensearch_ranker::ParsedQuery;
use opensearch_vault::{Argon2Params, Vault};
use rand::rngs::StdRng;
use rand::{RngCore, SeedableRng};

fn temp_vault_path(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("opensearch_audit_{}_{}.osvault", name, std::process::id()));
    let _ = fs::remove_file(&p);
    p
}

#[test]
fn fuzz_ipc_and_dns_parsers_never_panic() {
    let mut rng = StdRng::seed_from_u64(0xDEAD_BEEF_CAFE_BABEu64);
    let mut buf = vec![0u8; 512];

    for len in 0..512 {
        rng.fill_bytes(&mut buf[..len]);
        let _ = decode_frame::<BrokerRequest>(&buf[..len]);
        let _ = parse_dns_a_response(&buf[..len]);
    }
}

#[test]
fn fuzz_html_query_and_url_parsers_never_panic() {
    let adversarial_inputs = [
        "",
        "\"unclosed quote OR - - site: filetype: after:9999-99-99",
        "<<<<<script>alert(1)</script><h1><div><p>nested",
        "javascript:alert(1)",
        "http://[::1]:8080/path?utm_source=x#frag",
        &"<a>".repeat(500),
        &"\"a\" ".repeat(200),
    ];

    for input in adversarial_inputs {
        let _ = ParsedQuery::parse(input);
        let _ = canonicalize_url(input);
        let _ = RobotsRules::parse(input);
        let _ = extract_html("https://audit.local/", input);
        let tree = RenderTree::from_html("https://example.com/", input);
        assert!(!format!("{:?}", tree.nodes).contains("alert(1)"));
    }
}

#[test]
fn audit_end_to_end_encrypted_pipeline_and_canary_check() {
    let path = temp_vault_path("e2e");
    let canary = b"AUDIT_CANARY_ZERO_PLAINTEXT_777";
    let embedder = LocalHashEmbedder::default();

    let mut idx = InvertedIndex::new();
    let doc_id = idx.add_document(DocumentInput {
        url: "https://audit.local/secret".to_string(),
        domain: "audit.local".to_string(),
        title: "Encrypted Audit Record".to_string(),
        headings: "Security".to_string(),
        anchor_text: String::new(),
        body: "AUDIT_CANARY_ZERO_PLAINTEXT_777 post-quantum XChaCha20-Poly1305.".to_string(),
        filetype: "html".to_string(),
        timestamp_unix: 1_760_000_000,
    });
    idx.commit_lexicon().unwrap();

    let mut vec_idx = Sq8VectorIndex::new(embedder.dim());
    vec_idx
        .insert(doc_id, &embedder.embed("post-quantum XChaCha20-Poly1305"))
        .unwrap();

    // Save index starting at page 0, then vector index after index pages.
    let vec_start_page: u64;
    {
        let mut vault = Vault::create(&path, b"audit-pass", Argon2Params::testing(), None).unwrap();
        idx.save_to_vault(&mut vault).unwrap();
        vec_start_page = vault.page_count();
        vec_idx.save_to_vault(&mut vault, vec_start_page).unwrap();
    }

    // Forensic scan: canary must never appear in raw .osvault bytes
    let raw_disk = fs::read(&path).unwrap();
    assert!(
        !raw_disk.windows(canary.len()).any(|w| w == canary),
        "plaintext canary leaked to .osvault!"
    );

    // Reopen and run Hybrid RRF search
    {
        let mut vault = Vault::open(&path, b"audit-pass", None).unwrap();
        let loaded_idx = InvertedIndex::load_from_vault(&mut vault).unwrap();
        let loaded_vec = Sq8VectorIndex::load_from_vault(&mut vault, vec_start_page).unwrap();

        let hits = hybrid_search_rrf(
            &loaded_idx,
            &loaded_vec,
            &embedder,
            "post-quantum xchacha20",
            5,
        )
        .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Encrypted Audit Record");
    }

    let _ = fs::remove_file(&path);
}

#[test]
fn audit_tracker_blocker_throughput_gate() {
    let blocker = TrackerBlocker::with_builtin_rules();
    let t = Instant::now();
    for _ in 0..10_000 {
        assert!(blocker.should_block("https://ad.doubleclick.net/pixel.gif"));
        assert!(!blocker.should_block("https://rust-lang.org/learn"));
    }
    let elapsed = t.elapsed();
    assert!(
        elapsed.as_millis() < 1000,
        "20k tracker checks took too long: {:?}",
        elapsed
    );
}
