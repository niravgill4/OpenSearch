//! The Rust half of the speed comparison with `bench/speed.blood`: same documents, same queries,
//! same order. Prints `name  milliseconds  check`; equal checks mean both did the same work.
use opensearch_ai::{hybrid_search_rrf, Embedder, LocalHashEmbedder, Sq8VectorIndex};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_net::TrackerBlocker;
use opensearch_ranker::Ranker;
use opensearch_vault::{derive_master_key, Argon2Params, HybridKeypair, Vault, PAGE_PAYLOAD_SIZE};
use std::{hint::black_box, time::Instant};

const DOCS: u64 = 5000;
const VOCABULARY: u64 = 4000;

struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    /// Low words come up far more often, as in real text.
    fn word(&mut self) -> String {
        let r = self.roll();
        word((r % VOCABULARY) * (r / VOCABULARY % VOCABULARY) / VOCABULARY)
    }
    fn words(&mut self, n: u64) -> String { (0..n).map(|_| self.word()).collect::<Vec<_>>().join(" ") }
}

fn word(n: u64) -> String {
    let part = ["ra", "ne", "to", "li", "mus", "ker", "do", "van", "si", "pel"];
    let mut out = String::new();
    let mut n = n + 10;
    while n > 0 { out.push_str(part[(n % 10) as usize]); n /= 10; }
    out
}

fn report(name: &str, from: Instant, check: u64) { println!("{name}\t{:.3}\t{check}", from.elapsed().as_nanos() as f64 / 1e6); }

fn main() {
    let mut dice = Dice(7);
    let docs: Vec<(String, String)> = (0..DOCS).map(|_| (dice.words(6), dice.words(200))).collect();
    let queries: Vec<String> = (0..200).map(|_| dice.words(3)).collect();

    let t = Instant::now();
    let mut x = InvertedIndex::new();
    for (i, (title, body)) in docs.iter().enumerate() {
        x.add_document(DocumentInput {
            url: format!("https://site{}.example/doc/{i}", i % 10), domain: format!("site{}.example", i % 10),
            title: title.clone(), headings: String::new(), anchor_text: String::new(), body: body.clone(),
            filetype: "html".into(), timestamp_unix: 1_760_000_000 + i as u64,
        });
    }
    x.commit_lexicon().unwrap();
    report("index", t, x.docs.len() as u64);

    let t = Instant::now();
    let embedder = LocalHashEmbedder::default();
    let mut vectors = Sq8VectorIndex::new(embedder.dim());
    for (i, (_, body)) in docs.iter().take(1000).enumerate() { vectors.insert(i as u32, &embedder.embed(body)).unwrap(); }
    report("embed", t, vectors.len() as u64);

    let t = Instant::now();
    let mut n = 0;
    for i in 0..2000 { n += x.autocomplete(&word(i)[..3], 10).len() as u64; }
    report("autocomplete", t, n);

    let t = Instant::now();
    let mut n = 0;
    for q in &queries { n += Ranker::search(&x, q, 10).total_hits as u64; }
    report("search", t, n);

    let t = Instant::now();
    let mut n = 0;
    for q in &queries { n += hybrid_search_rrf(&x, &vectors, &embedder, q, 10).unwrap().len() as u64; }
    report("hybrid", t, n);

    let blocker = TrackerBlocker::with_builtin_rules();
    let t = Instant::now();
    let mut n = 0;
    for i in 0..100_000 {
        let url = if i % 2 == 0 { "https://ad.doubleclick.net/pixel.gif" } else { "https://www.site.example/page" };
        n += blocker.should_block(black_box(url)) as u64;
    }
    report("trackers", t, n);

    let t = Instant::now();
    let key = derive_master_key(b"correct horse battery", &[7; 32], Argon2Params::production(), None).unwrap();
    report("passphrase", t, key.as_bytes()[0] as u64);

    let path = std::path::Path::new(&std::env::args().nth(1).expect("usage: speed DIR")).join("rust.osvault");
    let mut v = Vault::create(&path, b"p", Argon2Params::testing(), None).unwrap();
    let page = [42u8; PAGE_PAYLOAD_SIZE];
    let t = Instant::now();
    for _ in 0..1000 { let id = v.allocate_page().unwrap(); v.write_page(id, &page).unwrap(); }
    v.commit().unwrap();
    report("vault-write", t, v.page_count());
    let t = Instant::now();
    let mut n = 0;
    for id in 0..1000 { n += v.read_page(id).unwrap()[9] as u64; }
    report("vault-read", t, n);

    let t = Instant::now();
    let mut n = 0;
    for _ in 0..200 {
        let pair = HybridKeypair::generate(&mut rand::rngs::OsRng);
        let (ct, a) = pair.public.encapsulate(&mut rand::rngs::OsRng).unwrap();
        n += (pair.secret.decapsulate(&ct).unwrap().as_bytes() == a.as_bytes()) as u64;
    }
    report("key-exchange", t, n);
}
