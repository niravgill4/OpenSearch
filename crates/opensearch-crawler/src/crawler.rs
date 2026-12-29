use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opensearch_index::{DocumentInput, InvertedIndex};
use url::Url;

use crate::dedup::ContentDeduplicator;
use crate::error::CrawlerError;
use crate::extractor::extract_html;
use crate::frontier::{RobotsRules, UrlFrontier};

/// Raw HTTP response returned by a [`PageFetcher`].
#[derive(Debug, Clone)]
pub struct FetchedPage {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: String,
}

/// Pluggable async page fetcher (allows swapping `reqwest` for `opensearch-net` or test mocks).
pub trait PageFetcher: Send + Sync {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<FetchedPage, CrawlerError>> + Send + 'a>>;
}

/// Default `reqwest`-based pure-Rust TLS fetcher with OS proxy bypass.
pub struct ReqwestFetcher {
    client: reqwest::Client,
}

impl ReqwestFetcher {
    pub fn new(user_agent: &str, timeout: Duration) -> Result<Self, CrawlerError> {
        let client = reqwest::Client::builder()
            .user_agent(user_agent)
            .timeout(timeout)
            .no_proxy()
            .build()?;
        Ok(Self { client })
    }
}

impl PageFetcher for ReqwestFetcher {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<FetchedPage, CrawlerError>> + Send + 'a>> {
        Box::pin(async move {
            let resp = self.client.get(url).send().await?;
            let status = resp.status().as_u16();
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let body = resp.text().await?;
            Ok(FetchedPage {
                status,
                content_type,
                body,
            })
        })
    }
}

/// Configuration for the polite async web crawler.
#[derive(Debug, Clone)]
pub struct CrawlConfig {
    pub max_pages: usize,
    pub max_depth: u32,
    pub default_delay: Duration,
    pub request_timeout: Duration,
    pub user_agent: String,
    pub respect_robots: bool,
    /// Follow only links to the host each page came from.
    pub same_host: bool,
}

impl Default for CrawlConfig {
    fn default() -> Self {
        Self {
            max_pages: 100,
            max_depth: 3,
            default_delay: Duration::from_millis(250),
            request_timeout: Duration::from_secs(10),
            user_agent: "OpenSearchBot/0.1 (+local)".to_string(),
            respect_robots: true,
            same_host: false,
        }
    }
}

/// Result summary from a crawl run, including link edges for PageRank.
pub struct CrawlReport {
    pub pages_indexed: usize,
    pub edges: Vec<(u32, u32)>,
}

/// A page a crawl found, with its source and the addresses it links to.
pub struct CrawledPage {
    pub document: DocumentInput,
    pub html: String,
    pub links: Vec<String>,
}

/// Polite async web crawler that populates `InvertedIndex` and records the link graph.
pub struct AsyncCrawler<F: PageFetcher = ReqwestFetcher> {
    fetcher: F,
    config: CrawlConfig,
}

impl AsyncCrawler<ReqwestFetcher> {
    pub fn new(config: CrawlConfig) -> Result<Self, CrawlerError> {
        let fetcher = ReqwestFetcher::new(&config.user_agent, config.request_timeout)?;
        Ok(Self { fetcher, config })
    }
}

impl<F: PageFetcher> AsyncCrawler<F> {
    pub fn with_fetcher(fetcher: F, config: CrawlConfig) -> Self {
        Self { fetcher, config }
    }

    /// Crawls from `seeds`, indexing HTML pages into `index` and returning link edges.
    pub async fn crawl(
        &self,
        seeds: &[&str],
        index: &mut InvertedIndex,
        dedup: &mut ContentDeduplicator,
    ) -> Result<CrawlReport, CrawlerError> {
        let pages = self.collect(seeds, dedup, |_| {}).await;
        let first = index.docs.len() as u32;
        let ids: HashMap<String, u32> = pages
            .iter()
            .zip(first..)
            .map(|(page, id)| (page.document.url.clone(), id))
            .collect();
        let edges = pages
            .iter()
            .zip(first..)
            .flat_map(|(page, id)| page.links.iter().filter_map(|to| ids.get(to)).map(move |&to| (id, to)))
            .collect();
        let pages_indexed = pages.len();
        for page in pages {
            index.add_document(page.document);
        }
        Ok(CrawlReport { pages_indexed, edges })
    }

    /// Crawls from `seeds` and returns the pages without indexing them, so that a caller need not
    /// hold its index for as long as the network takes. `progress` is told the count so far.
    pub async fn collect(
        &self,
        seeds: &[&str],
        dedup: &mut ContentDeduplicator,
        progress: impl Fn(usize),
    ) -> Vec<CrawledPage> {
        let mut frontier = UrlFrontier::new(self.config.default_delay, self.config.max_depth);
        for &seed in seeds {
            frontier.push(seed, 0, 100);
        }
        let mut robots_cache: HashMap<String, RobotsRules> = HashMap::new();
        let mut pages: Vec<CrawledPage> = Vec::new();

        while pages.len() < self.config.max_pages && !frontier.is_empty() {
            let Some(task) = frontier.pop_ready(None) else {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            };

            if self.config.respect_robots {
                if !robots_cache.contains_key(&task.host) {
                    let rules = self.fetch_robots(&task.url).await;
                    robots_cache.insert(task.host.clone(), rules);
                }
                let allowed = Url::parse(&task.url)
                    .is_ok_and(|parsed| robots_cache[&task.host].is_allowed(parsed.path()));
                if !allowed {
                    continue;
                }
            }

            let Some(html) = self.fetch_html(&task.url).await else {
                continue;
            };
            let extracted = extract_html(&task.url, &html);
            if extracted.body.trim().is_empty() || dedup.is_duplicate_and_record(&extracted.body) {
                continue;
            }

            let mut links = Vec::with_capacity(extracted.outbound_links.len());
            for (target, _anchor) in extracted.outbound_links {
                let same_host = Url::parse(&target)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| h == task.host))
                    .unwrap_or(false);
                if same_host || !self.config.same_host {
                    frontier.push(&target, task.depth + 1, 50);
                }
                links.push(target);
            }
            pages.push(CrawledPage {
                document: DocumentInput {
                    title: if extracted.title.is_empty() { task.url.clone() } else { extracted.title },
                    url: task.url,
                    domain: task.host,
                    headings: extracted.headings,
                    anchor_text: String::new(),
                    body: extracted.body,
                    filetype: "html".to_string(),
                    timestamp_unix: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0),
                },
                html,
                links,
            });
            progress(pages.len());
        }
        pages
    }

    async fn fetch_html(&self, url: &str) -> Option<String> {
        let resp = self.fetcher.fetch(url).await.ok()?;
        let is_html = resp
            .content_type
            .as_deref()
            .is_none_or(|ct| ct.to_lowercase().contains("text/html"));
        ((200..300).contains(&resp.status) && is_html).then_some(resp.body)
    }

    async fn fetch_robots(&self, page_url: &str) -> RobotsRules {
        let Ok(mut parsed) = Url::parse(page_url) else {
            return RobotsRules::default();
        };
        parsed.set_path("/robots.txt");
        parsed.set_query(None);
        parsed.set_fragment(None);

        match self.fetcher.fetch(parsed.as_str()).await {
            Ok(resp) if (200..300).contains(&resp.status) => RobotsRules::parse(&resp.body),
            _ => RobotsRules::default(),
        }
    }
}
