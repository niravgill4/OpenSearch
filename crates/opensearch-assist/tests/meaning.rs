//! Search by meaning. `meaning_dev.tsv` was used to choose the settings and the threshold;
//! `meaning_test.tsv` was written first and only measured. No query shares a word with its
//! document.
//!
//! Numbers: `cargo test --release -p opensearch-assist --test meaning -- --ignored --nocapture`

use std::collections::HashSet;
use std::time::Instant;

use opensearch_ai::{Embedder, LocalHashEmbedder};
use opensearch_assist::words::StaticEmbedder;

fn pairs(file: &str) -> Vec<(String, String)> {
    let path = format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| {
            let (query, document) = line.split_once('\t').unwrap();
            (query.to_string(), document.to_string())
        })
        .collect()
}

fn similarity(e: &dyn Embedder, a: &str, b: &str) -> f32 {
    e.embed(a).iter().zip(e.embed(b)).map(|(x, y)| x * y).sum()
}

struct Retrieval {
    top1: usize,
    top3: usize,
    mrr: f32,
}

fn retrieve(e: &dyn Embedder, data: &[(String, String)]) -> Retrieval {
    let documents: Vec<Vec<f32>> = data.iter().map(|(_, d)| e.embed(d)).collect();
    let mut result = Retrieval {
        top1: 0,
        top3: 0,
        mrr: 0.0,
    };
    for (i, (query, _)) in data.iter().enumerate() {
        let q = e.embed(query);
        let scores: Vec<f32> = documents
            .iter()
            .map(|d| d.iter().zip(&q).map(|(x, y)| x * y).sum())
            .collect();
        // A document tied with others takes the middle of the places they share.
        let above = scores.iter().filter(|s| **s > scores[i]).count();
        let tied = scores.iter().filter(|s| **s == scores[i]).count() - 1;
        let rank = 1.0 + above as f32 + tied as f32 / 2.0;
        result.top1 += usize::from(rank <= 1.0);
        result.top3 += usize::from(rank <= 3.0);
        result.mrr += 1.0 / rank / data.len() as f32;
    }
    result
}

/// Similarities of each query to its own document, and to the others'.
fn scores(e: &dyn Embedder, data: &[(String, String)]) -> (Vec<f32>, Vec<f32>) {
    let (mut related, mut unrelated) = (Vec::new(), Vec::new());
    for (i, (query, _)) in data.iter().enumerate() {
        for (j, (_, document)) in data.iter().enumerate() {
            let score = similarity(e, query, document);
            if i == j {
                related.push(score);
            } else {
                unrelated.push(score);
            }
        }
    }
    (related, unrelated)
}

/// Each query against long pages made of ten other documents.
fn long_page_scores(e: &dyn Embedder, data: &[(String, String)]) -> Vec<f32> {
    let mut out = Vec::new();
    for (i, (query, _)) in data.iter().enumerate() {
        for start in [1, 11] {
            let page: Vec<&str> = (start..start + 10)
                .map(|k| data[(i + k) % data.len()].1.as_str())
                .collect();
            out.push(similarity(e, query, &page.join(" ")));
        }
    }
    out
}

fn share_at_least(scores: &[f32], threshold: f32) -> f32 {
    scores.iter().filter(|&&s| s >= threshold).count() as f32 / scores.len() as f32
}

#[test]
fn queries_and_documents_share_no_words() {
    for file in ["meaning_test.tsv", "meaning_dev.tsv"] {
        let data = pairs(file);
        assert_eq!(data.len(), 30);
        for (query, document) in data {
            let words = |s: &str| -> HashSet<String> {
                s.to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| !w.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            assert!(words(&query).is_disjoint(&words(&document)), "{query}");
        }
    }
}

#[test]
fn the_word_list_is_there() {
    assert_eq!(StaticEmbedder::new().vocabulary_len(), 50_000);
}

#[test]
fn meaning_is_found_without_shared_words() {
    let e = StaticEmbedder::new();
    assert!(similarity(&e, "car", "automobile") > 0.6);
    assert!(similarity(&e, "car", "automobile") > similarity(&e, "car", "banana") + 0.3);
    let found = retrieve(&e, &pairs("meaning_test.tsv"));
    let before = retrieve(&LocalHashEmbedder::default(), &pairs("meaning_test.tsv"));
    // Measured: 23 and 27. A little room, so that a harmless change does not fail.
    assert!(found.top1 >= 21, "top1 {}", found.top1);
    assert!(found.top3 >= 26, "top3 {}", found.top3);
    assert!(found.top1 > before.top1 + 10);
}

#[test]
fn the_threshold_separates_related_from_unrelated() {
    let e = StaticEmbedder::new();
    let (related, unrelated) = scores(&e, &pairs("meaning_test.tsv"));
    assert!(share_at_least(&related, e.threshold()) >= 0.8);
    assert!(share_at_least(&unrelated, e.threshold()) <= 0.05);
    let long = long_page_scores(&e, &pairs("meaning_test.tsv"));
    assert!(share_at_least(&long, e.threshold()) <= 0.15);
}

#[test]
fn names_still_match_by_spelling() {
    let e = StaticEmbedder::new();
    let name = "Zyxoria Vantablum";
    assert!(similarity(&e, name, "zyxoria vantablum") > 0.99);
    assert!(similarity(&e, "Vantablum", "About Vantablum Zyxoria") > e.threshold());
    // A near spelling of an unknown name is closer than another unknown name.
    assert!(similarity(&e, "Vantablum", "Vantablums") > similarity(&e, "Vantablum", "Krelmoqi"));
    // In a longer text the name still ranks that text above one without it.
    let with = "The council praised Vantablum for restoring the old library building";
    let without = "The council praised residents for restoring the old library building";
    assert!(similarity(&e, "Vantablum", with) > similarity(&e, "Vantablum", without) + 0.05);
}

#[test]
fn hostile_text_gives_a_usable_vector() {
    let e = StaticEmbedder::new();
    let long = "a".repeat(2_000_000);
    let many = "car ".repeat(200_000);
    for text in [
        "",
        " \u{0}\u{1}\u{202e}!!! ",
        "the of and",
        "汽车 🚗 ۴۵",
        long.as_str(),
        many.as_str(),
    ] {
        let v = e.embed(text);
        assert_eq!(v.len(), e.dim());
        let length: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!(v.iter().all(|x| x.is_finite()));
        assert!(length < 1e-6 || (length - 1.0).abs() < 1e-3);
    }
}

fn resident_kib() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn percentile(scores: &[f32], p: f32) -> f32 {
    let mut sorted = scores.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted[((sorted.len() - 1) as f32 * p).round() as usize]
}

/// Run alone, in release, for the numbers.
#[test]
#[ignore = "prints measurements"]
fn measure() {
    let before = resident_kib();
    let start = Instant::now();
    let e = StaticEmbedder::new();
    println!("load: {:?}", start.elapsed());
    let after = resident_kib();
    if let (Some(a), Some(b)) = (before, after) {
        println!("memory held by the word list: {} KiB", b.saturating_sub(a));
    }
    let hash = LocalHashEmbedder::default();
    for file in ["meaning_test.tsv", "meaning_dev.tsv"] {
        let data = pairs(file);
        for (name, embedder) in [
            ("static", &e as &dyn Embedder),
            ("hash", &hash as &dyn Embedder),
        ] {
            let r = retrieve(embedder, &data);
            let (related, unrelated) = scores(embedder, &data);
            println!(
                "{file} {name}: top1 {}/30 top3 {}/30 mrr {:.3}; related p10 {:.3} median {:.3}; \
                 unrelated median {:.3} p95 {:.3} p99 {:.3}",
                r.top1,
                r.top3,
                r.mrr,
                percentile(&related, 0.1),
                percentile(&related, 0.5),
                percentile(&unrelated, 0.5),
                percentile(&unrelated, 0.95),
                percentile(&unrelated, 0.99),
            );
        }
        let (related, unrelated) = scores(&e, &data);
        let long = long_page_scores(&e, &data);
        for t in [0.25, 0.30, 0.34, 0.36, 0.38, 0.40, 0.42, 0.45, 0.50] {
            println!(
                "  threshold {t:.2}: related kept {:.3}, unrelated let through {:.3}, \
                 long unrelated pages let through {:.3}",
                share_at_least(&related, t),
                share_at_least(&unrelated, t),
                share_at_least(&long, t)
            );
        }
    }
    let sentence = "A mechanic explains how to fix your car without spending much money.";
    let page = sentence.repeat(60);
    for (name, embedder) in [
        ("static", &e as &dyn Embedder),
        ("hash", &hash as &dyn Embedder),
    ] {
        for (kind, text) in [("sentence", sentence), ("4000-char page", page.as_str())] {
            let start = Instant::now();
            for _ in 0..2000 {
                std::hint::black_box(embedder.embed(std::hint::black_box(text)));
            }
            println!("{name} {kind}: {:?} each", start.elapsed() / 2000);
        }
    }
}
