use opensearch_ai::{hybrid_search_rrf, Embedder, LocalHashEmbedder, Sq8VectorIndex};
use opensearch_crawler::{canonicalize_url, extract_html, simhash_64};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ranker::{CsrLinkGraph, Ranker};
use opensearch_vault::{Argon2Params, HybridKeypair, Vault, PAGE_PAYLOAD_SIZE};
use rand::{CryptoRng, RngCore};
use opensearch_ipc::{encode_frame, BrokerRequest, BrokerResponse, SearchHitDto, TabRoutingMode};
use opensearch_net::*;
use std::{collections::HashMap, sync::Arc};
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
    net_fixtures(dir);
    ipc_fixtures(dir);
}

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

const NET_URLS: &[&str] = &[
    "https://www.google-analytics.com/collect?v=1", "https://a.b.doubleclick.net/", "https://notdoubleclick.net/", "https://example.com/Pixel.gif?x",
    "https://example.com/a?utm_source=x&b=2&FBCLID=y&a=1&si=2#sec", "https://example.com/?q=a%20b&q=%C5%BC&z", "https://example.com/?", "https://example.com",
    "https://user:pw@example.com:8443/p?igshid=1", "nonsense", "https://cdn.example/gpt/pubads_impl.js",
];

fn net_fixtures(dir: &Path) {
    let mut out = String::new();
    let t = TrackerBlocker::with_builtin_rules();
    for u in NET_URLS { writeln!(out, "url\t{u}\t{}\t{}", t.should_block(u), sanitize_url(u)).unwrap(); }
    for (name, level) in [("standard", SecurityLevel::Standard), ("safer", SecurityLevel::Safer), ("safest", SecurityLevel::Safest)] {
        let js = FingerprintShield::preload_hardening_js_with_level(12345, level);
        writeln!(out, "js\t{name}\t{}", blake3::hash(js.as_bytes()).to_hex()).unwrap();
    }
    writeln!(out, "dns\texample.com\t{}", hex(&dns::build_dns_a_query("example.com").unwrap())).unwrap();
    let state = SessionRoutingState { session_id: [5; 16], destination_hash: [6; 32], epoch: 42, route_flags: 0x8000_0001 };
    for s in SplitStateCoordinator::split(&state, 3, &[9; 32]).unwrap() {
        writeln!(out, "share\t{}\t{}\t{}", s.share_index, hex(&s.share_bytes), hex(&s.mac)).unwrap();
    }
    write(dir, "rust_net.txt", out.as_bytes());
}

fn ipc_fixtures(dir: &Path) {
    let requests = [
        BrokerRequest::Ping,
        BrokerRequest::FetchUrl { tab_id: 7, url: "https://example.com/ż".into(), top_level_site: "https://example.com".into(), routing: TabRoutingMode::TorIsolated },
        BrokerRequest::SearchQuery { query: "rust engine".into(), limit: 10 },
        BrokerRequest::Autocomplete { prefix: "ru".into(), limit: 5 },
    ];
    let hit = |doc_id, url: &str, title: &str, snippet: &str, score| SearchHitDto { doc_id, url: url.into(), title: title.into(), snippet: snippet.into(), score };
    let responses = [
        BrokerResponse::Pong,
        BrokerResponse::FetchedDocument { status: 200, content_type: Some("text/html".into()), body: "<p>hi</p>".into(), preload_js: "js".into() },
        BrokerResponse::FetchedDocument { status: 404, content_type: None, body: String::new(), preload_js: String::new() },
        BrokerResponse::Blocked { reason: "tracker".into() },
        BrokerResponse::SearchResults { total_hits: 2, elapsed_micros: 99, results: vec![hit(3, "u", "t", "s", 1.5), hit(4, "", "", "", -0.25)] },
        BrokerResponse::Suggestions(vec!["rust".into(), "ruby".into()]),
        BrokerResponse::Error("no".into()),
    ];
    let mut out = String::new();
    for r in &requests { writeln!(out, "{}", hex(&encode_frame(r).unwrap())).unwrap(); }
    for r in &responses { writeln!(out, "{}", hex(&encode_frame(r).unwrap())).unwrap(); }
    write(dir, "rust_ipc.txt", out.as_bytes());
}

/// Runs three Rust relays, the last one an exit, and prints `id port key` for each. Stops when
/// standard input closes.
fn serve_relays() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let directory = Arc::new(tokio::sync::RwLock::new(HashMap::new()));
    let blocker = Arc::new(TrackerBlocker::with_builtin_rules());
    let mut servers = Vec::new();
    for n in 1..=3u8 {
        let s = MixNodeServer::start(rt.handle(), [n; 16], "127.0.0.1:0", directory.clone(), n == 3, blocker.clone(), reqwest::Client::new()).unwrap();
        let i = s.info();
        rt.block_on(async { directory.write().await.insert(i.id, i.addr); });
        println!("{n} {} {}", i.addr.port(), hex(&i.public_key.to_bytes()));
        servers.push(s);
    }
    let _ = std::io::stdin().read_line(&mut String::new());
}

/// Sends a tracker request through the relays a file lists as `id port key`, and prints the reply.
/// The exit must refuse it, so nothing leaves this computer.
fn ask_relays(path: &str) {
    let route: Vec<MixRelayInfo> = fs::read_to_string(path).unwrap().lines().map(|l| {
        let p: Vec<&str> = l.split(' ').collect();
        let key: Vec<u8> = (0..p[2].len()).step_by(2).map(|i| u8::from_str_radix(&p[2][i..i + 2], 16).unwrap()).collect();
        MixRelayInfo { id: [p[0].parse().unwrap(); 16], addr: format!("127.0.0.1:{}", p[1]).parse().unwrap(), public_key: opensearch_vault::HybridPublicKey::from_bytes(&key).unwrap() }
    }).collect();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let r = rt.block_on(MixnetClient::send_request(&route, "GET", "https://ad.doubleclick.net/x", Vec::new())).unwrap();
    println!("{} {}", r.status, String::from_utf8_lossy(&r.body));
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
        ["serve-relays"] => serve_relays(),
        ["ask-relays", path] => ask_relays(path),
        _ => { eprintln!("usage: fixtures DIR | read-vault PATH PASS | read-index PATH PASS | serve-relays | ask-relays PATH"); std::process::exit(2) }
    }
}
