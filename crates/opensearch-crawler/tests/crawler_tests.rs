use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use opensearch_crawler::{
    canonicalize_url, extract_html, ingest_local_dir, AsyncCrawler, ContentDeduplicator,
    CrawlConfig, CrawlerError, FetchedPage, PageFetcher, RobotsRules,
};
use opensearch_index::InvertedIndex;
use opensearch_ranker::{CsrLinkGraph, Ranker};

#[test]
fn test_canonicalize_strips_tracking_and_fragments() {
    let u = canonicalize_url("HTTPS://Example.COM/path?b=2&utm_source=x&fbclid=y&a=1#sec")
        .unwrap();
    assert_eq!(u, "https://example.com/path?a=1&b=2");
}

#[test]
fn test_robots_txt_allow_disallow() {
    let rules = RobotsRules::parse(
        "User-agent: *\nDisallow: /private/\nAllow: /private/public.html\nCrawl-delay: 1.5\n",
    );
    assert!(!rules.is_allowed("/private/secret.html"));
    assert!(rules.is_allowed("/private/public.html"));
    assert!(rules.is_allowed("/index.html"));
    assert_eq!(rules.crawl_delay_ms, Some(1500));
}

#[test]
fn test_simhash_near_duplicate_detection() {
    let mut dedup = ContentDeduplicator::new(4);
    let doc1 = "Rust is a systems programming language focused on safety, speed, and concurrency.";
    let doc2 = "Rust is a systems programming language focused on safety, speed, and concurrency!";
    let doc3 = "Python and JavaScript are dynamic languages commonly used for web scripting.";

    assert!(!dedup.is_duplicate_and_record(doc1));
    assert!(dedup.is_duplicate_and_record(doc2));
    assert!(!dedup.is_duplicate_and_record(doc3));
}

#[test]
fn test_html_extractor_skips_scripts_and_resolves_links() {
    let html = r#"
        <html>
          <head><title>OpenSearch Home</title><script>var secret = 1;</script></head>
          <body>
            <h1>Fast Local Search</h1>
            <p>Zero external tracking.</p>
            <a href="/docs?utm_medium=nav">Docs</a>
          </body>
        </html>
    "#;
    let extracted = extract_html("https://opensearch.local/index.html", html);
    assert_eq!(extracted.title, "OpenSearch Home");
    assert_eq!(extracted.headings, "Fast Local Search");
    assert!(!extracted.body.contains("var secret"));
    assert!(extracted.body.contains("Zero external tracking."));
    assert_eq!(
        extracted.outbound_links,
        vec![("https://opensearch.local/docs".to_string(), "Docs".to_string())]
    );
}

#[test]
fn test_local_dir_ingestion() {
    let mut dir: PathBuf = std::env::temp_dir();
    dir.push(format!("opensearch_local_ingest_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("notes.md"),
        "# Local Knowledge\nPost-quantum XChaCha20-Poly1305 vault notes.",
    )
    .unwrap();

    let mut idx = InvertedIndex::new();
    let mut dedup = ContentDeduplicator::new(3);
    let count = ingest_local_dir(&dir, &mut idx, &mut dedup).unwrap();
    assert_eq!(count, 1);
    idx.commit_lexicon().unwrap();

    let resp = Ranker::search(&idx, "xchacha20 vault", 5);
    assert_eq!(resp.total_hits, 1);

    let _ = fs::remove_dir_all(&dir);
}

struct MockFetcher {
    pages: HashMap<String, FetchedPage>,
}

impl PageFetcher for MockFetcher {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<FetchedPage, CrawlerError>> + Send + 'a>> {
        Box::pin(async move {
            Ok(self.pages.get(url).cloned().unwrap_or(FetchedPage {
                status: 404,
                content_type: Some("text/plain".to_string()),
                body: "Not found".to_string(),
            }))
        })
    }
}

#[tokio::test]
async fn test_async_crawler_end_to_end_mock_site() {
    let mut pages = HashMap::new();
    pages.insert(
        "https://opensearch.local/robots.txt".to_string(),
        FetchedPage {
            status: 200,
            content_type: Some("text/plain".to_string()),
            body: "User-agent: *\nDisallow: /secret\n".to_string(),
        },
    );
    pages.insert(
        "https://opensearch.local/".to_string(),
        FetchedPage {
            status: 200,
            content_type: Some("text/html".to_string()),
            body: "<html><head><title>Root</title></head><body><p>Welcome to local crawler root page.</p><a href=\"/page2\">Page 2</a><a href=\"/secret\">Secret</a></body></html>".to_string(),
        },
    );
    pages.insert(
        "https://opensearch.local/page2".to_string(),
        FetchedPage {
            status: 200,
            content_type: Some("text/html".to_string()),
            body: "<html><head><title>Page Two</title></head><body><p>Sub-5ms Rust search engine indexing.</p></body></html>".to_string(),
        },
    );
    pages.insert(
        "https://opensearch.local/secret".to_string(),
        FetchedPage {
            status: 200,
            content_type: Some("text/html".to_string()),
            body: "<html><head><title>Secret</title></head><body><p>Disallowed by robots.txt.</p></body></html>".to_string(),
        },
    );

    let crawler = AsyncCrawler::with_fetcher(
        MockFetcher { pages },
        CrawlConfig {
            max_pages: 10,
            max_depth: 2,
            default_delay: Duration::from_millis(1),
            request_timeout: Duration::from_secs(2),
            user_agent: "OpenSearchTest/0.1".to_string(),
            respect_robots: true,
            same_host: false,
        },
    );

    let mut idx = InvertedIndex::new();
    let mut dedup = ContentDeduplicator::new(3);
    let report = crawler
        .crawl(&["https://opensearch.local/"], &mut idx, &mut dedup)
        .await
        .unwrap();

    assert_eq!(report.pages_indexed, 2);
    assert_eq!(report.edges.len(), 1);

    let graph = CsrLinkGraph::from_edges(idx.docs.len(), &report.edges);
    let pr = graph.compute_pagerank(0.85, 10);
    idx.set_pageranks(&pr);
    idx.commit_lexicon().unwrap();

    let resp = Ranker::search(&idx, "rust search engine", 5);
    assert_eq!(resp.total_hits, 1);
    assert_eq!(resp.results[0].title, "Page Two");

    let secret_resp = Ranker::search(&idx, "disallowed", 5);
    assert_eq!(secret_resp.total_hits, 0);
}
