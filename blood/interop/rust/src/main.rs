use opensearch_ai::{hybrid_search_rrf, Embedder, LocalHashEmbedder, Sq8VectorIndex};
use opensearch_crawler::{canonicalize_url, extract_html, simhash_64};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ranker::{CsrLinkGraph, Ranker};
use opensearch_vault::{Argon2Params, HybridKeypair, Vault, PAGE_PAYLOAD_SIZE};
use rand::{CryptoRng, RngCore};
use std::{env, fmt::Write as _, fs, path::Path};

/// Emits 0, 1, 2, ... 250, 0, ... so the Blood side can replay the same "random" bytes.
struct CountingRng(u8);
impl RngCore for CountingRng {
    fn next_u32(&mut self) -> u32 { rand_core_u32(self) }
    fn next_u64(&mut self) -> u64 { (self.next_u32() as u64) | ((self.next_u32() as u64) << 32) }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for b in dest { *b = self.0; self.0 = (self.0 + 1) % 251; }
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> { self.fill_bytes(dest); Ok(()) }
}
impl CryptoRng for CountingRng {}
fn rand_core_u32(r: &mut CountingRng) -> u32 { let mut b = [0u8; 4]; r.fill_bytes(&mut b); u32::from_le_bytes(b) }

fn write(dir: &Path, name: &str, bytes: &[u8]) { fs::write(dir.join(name), bytes).unwrap(); }

fn fixtures(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let mut rng = CountingRng(0);
    let kp = HybridKeypair::generate(&mut rng);
    let (ct, ss) = kp.public.encapsulate(&mut rng).unwrap();
    assert_eq!(ss.as_bytes(), kp.secret.decapsulate(&ct).unwrap().as_bytes());
    write(dir, "kem_pk.bin", &kp.public.to_bytes());
    write(dir, "kem_ct.bin", &ct.to_bytes());
    write(dir, "kem_ss.bin", ss.as_bytes());

    let path = dir.join("rust_vault.bin");
    let _ = fs::remove_file(&path);
    let tpm = [0x5Au8; 32];
    let params = Argon2Params { m_cost_kib: 1024, t_cost: 2, p_cost: 4 };
    let mut v = Vault::create(&path, b"written by rust", params, Some(&tpm)).unwrap();
    for n in 0..3u8 {
        let id = v.allocate_page().unwrap();
        let mut page = [n; PAGE_PAYLOAD_SIZE];
        page[..11].copy_from_slice(b"rust page !");
        page[10] = b'0' + n;
        v.write_page(id, &page).unwrap();
    }
    v.commit().unwrap();
    search_fixtures(dir);
    crawl_fixtures(dir);
}

const QUERIES: &[&str] = &[
    "rust", "rust engine", "\"search engine\"", "rust OR zig", "search -spam", "vault site:site1.local",
    "search filetype:pdf", "engine after:2025-06-01", "engine before:2025-06-01", "zażółć", "straße café",
    "\"encrypted vault\" rust", "missingword", "site:site2.local", "document 7", "-rust engine",
];

/// Sixty documents built from word lists, so every field and most operators have something to match.
fn corpus() -> (InvertedIndex, Sq8VectorIndex) {
    let words = ["rust", "search", "engine", "encrypted", "vault", "zig", "spam", "tor", "Zażółć", "Straße", "café", "index", "page", "privacy"];
    let embedder = LocalHashEmbedder::default();
    let mut idx = InvertedIndex::new();
    let mut vecs = Sq8VectorIndex::new(embedder.dim());
    let mut x = 7u32;
    let mut pick = |n: usize| -> String {
        (0..n).map(|_| { x = x.wrapping_mul(1103515245).wrapping_add(12345); words[(x >> 16) as usize % words.len()] }).collect::<Vec<_>>().join(" ")
    };
    for i in 0..60usize {
        let body = format!("{}. {}, {}", pick(9), pick(12 + i % 17), pick(5));
        let id = idx.add_document(DocumentInput {
            url: format!("https://site{}.local/{}/{i}", i % 4, words[i % 8]),
            domain: format!("Site{}.local", i % 4),
            title: format!("Document {i} {}", pick(2)),
            headings: if i % 3 == 0 { pick(3) } else { String::new() },
            anchor_text: if i % 5 == 0 { pick(2) } else { String::new() },
            filetype: if i % 6 == 0 { "PDF" } else { "html" }.to_string(),
            timestamp_unix: 1_735_689_600 + i as u64 * 604_800,
            body: body.clone(),
        });
        vecs.insert(id, &embedder.embed(&body)).unwrap();
    }
    let edges: Vec<(u32, u32)> = (0..60u32).flat_map(|i| [(i, i / 3), (i, (i * 7 + 1) % 60)]).collect();
    idx.set_pageranks(&CsrLinkGraph::from_edges(60, &edges).compute_pagerank(0.85, 20));
    idx.commit_lexicon().unwrap();
    (idx, vecs)
}

/// One line per query: the query, the hit count, then `id:score` in rank order. Equal scores are
/// put in id order here, because the Rust ranker leaves them in hash order.
fn rankings(idx: &InvertedIndex) -> String {
    let mut out = String::new();
    for q in QUERIES {
        let mut r = Ranker::search(idx, q, 1000);
        r.results.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.doc_id.cmp(&b.doc_id)));
        write!(out, "{q}\t{}\t", r.total_hits).unwrap();
        for h in &r.results { write!(out, "{}:{:.4} ", h.doc_id, h.score).unwrap(); }
        out.push('\n');
    }
    out
}

fn search_fixtures(dir: &Path) {
    let (idx, vecs) = corpus();
    let path = dir.join("rust_index.bin");
    let _ = fs::remove_file(&path);
    let mut v = Vault::create(&path, b"written by rust", Argon2Params::testing(), None).unwrap();
    idx.save_to_vault(&mut v).unwrap();
    let start = v.page_count();
    vecs.save_to_vault(&mut v, start).unwrap();
    write(dir, "rust_rankings.txt", rankings(&idx).as_bytes());

    let embedder = LocalHashEmbedder::default();
    let mut near = String::new();
    for q in QUERIES {
        write!(near, "{q}\t").unwrap();
        for (id, sim) in vecs.search(&embedder.embed(q), 5).unwrap() { write!(near, "{id}:{sim:.4} ").unwrap(); }
        near.push('\n');
    }
    write(dir, "rust_nearest.txt", near.as_bytes());
    hybrid_search_rrf(&idx, &vecs, &embedder, "rust vault", 10).unwrap();
}

const PAGES: &[&str] = &[
    "<html><head><title> A &amp; B </title><script>var secret = '</p>';</script></head><body><h1>One</h1><p>x<b>y</b>z<h2>Two <i>and</i></h2><a href=\"/docs?utm_medium=nav&b=2&a=1\">Docs</a><style>p{}</style></body></html>",
    "<p>No head at all<br>second line<img src=x alt='q'><a href=page2>next</a><a href='mailto:a@b.c'>mail</a>",
    "<title>T</title><noscript><p>hidden</p></noscript><svg><text>drawn</text></svg><ul><li>one<li>two</ul><!-- note --><h3></h3><h3>three</h3>",
    "<body><a href='https://Other.example/P#frag'>o &lt;tag&gt; &copy; &#x41;&#66;</a><textarea><b>raw</b></textarea><table><tr><td>c1<td>c2</table>",
    "plain text, no tags & a stray < sign",
];
const URLS: &[&str] = &[
    "HTTPS://Example.COM/path?b=2&utm_source=x&fbclid=y&a=1#sec", "http://a.b", "https://a.b/x y?q=a+b&q=%C5%BC",
    "ftp://a.b/", "https://a.b:443/../c/./d", "https://a.b/?utm_id=1", "https://a.b/?z&y=&x=1%262", " https://a.b/t ", "nonsense",
];
const TEXTS: &[&str] = &["", "one", "one two three four", "Rust is a systems programming language focused on safety, speed, and concurrency."];

fn crawl_fixtures(dir: &Path) {
    let mut out = String::new();
    for u in URLS { writeln!(out, "url\t{u}\t{}", canonicalize_url(u).unwrap_or_default()).unwrap(); }
    for t in TEXTS { writeln!(out, "simhash\t{t}\t{:016x}", simhash_64(t)).unwrap(); }
    for p in PAGES {
        let e = extract_html("https://base.example/dir/index.html", p);
        let links: Vec<String> = e.outbound_links.iter().map(|(u, a)| format!("{u} [{a}]")).collect();
        writeln!(out, "page\t{p}\t{}\t{}\t{}\t{}", e.title, e.headings, e.body, links.join(" | ")).unwrap();
    }
    write(dir, "rust_crawl.txt", out.as_bytes());
}

/// Loads an index the Blood version saved and prints its rankings, in the fixture's format.
fn read_index(path: &str, pass: &str) {
    let mut v = Vault::open(path, pass.as_bytes(), None).unwrap();
    print!("{}", rankings(&InvertedIndex::load_from_vault(&mut v).unwrap()));
}

/// Opens a vault the Blood version wrote and prints the start of every page.
fn read_vault(path: &str, pass: &str) {
    let mut v = Vault::open(path, pass.as_bytes(), None).unwrap();
    for id in 0..v.page_count() {
        let p = v.read_page(id).unwrap();
        println!("{id} {} {}", String::from_utf8_lossy(&p[..12]), p[PAGE_PAYLOAD_SIZE - 1]);
    }
}

fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["fixtures", dir] => fixtures(Path::new(dir)),
        ["read-vault", path, pass] => read_vault(path, pass),
        ["read-index", path, pass] => read_index(path, pass),
        _ => { eprintln!("usage: fixtures DIR | read-vault PATH PASS | read-index PATH PASS"); std::process::exit(2) }
    }
}
