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
        }
    }
}

/// Result summary from a crawl run, including link edges for PageRank.
pub struct CrawlReport {
    pub pages_indexed: usize,
    pub edges: Vec<(u32, u32)>,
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

    /// Crawls starting from `seeds`, indexing HTML pages into `index` and returning link edges.
    pub async fn crawl(
        &self,
        seeds: &[&str],
        index: &mut InvertedIndex,
        dedup: &mut ContentDeduplicator,
    ) -> Result<CrawlReport, CrawlerError> {
        let mut frontier = UrlFrontier::new(self.config.default_delay, self.config.max_depth);
        for &seed in seeds {
            frontier.push(seed, 0, 100);
        }

        let mut robots_cache: HashMap<String, RobotsRules> = HashMap::new();
        let mut url_to_doc_id: HashMap<String, u32> = HashMap::new();
        let mut raw_edges: Vec<(u32, String)> = Vec::new();
        let mut pages_indexed = 0usize;

        while pages_indexed < self.config.max_pages && !frontier.is_empty() {
            let Some(task) = frontier.pop_ready(None) else {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            };

            if self.config.respect_robots {
                let rules = if let Some(r) = robots_cache.get(&task.host) {
                    r.clone()
                } else {
                    let r = self.fetch_robots(&task.url).await;
                    robots_cache.insert(task.host.clone(), r.clone());
                    r
                };

                if let Ok(parsed) = Url::parse(&task.url) {
                    if !rules.is_allowed(parsed.path()) {
                        continue;
                    }
                }
            }

            let Ok(resp) = self.fetcher.fetch(&task.url).await else {
                continue;
            };
            if !(200..300).contains(&resp.status) {
                continue;
            }
            let is_html = resp
                .content_type
                .as_deref()
                .map(|ct| ct.to_lowercase().contains("text/html"))
                .unwrap_or(true);
            if !is_html {
                continue;
            }

            let extracted = extract_html(&task.url, &resp.body);
            if extracted.body.trim().is_empty() || dedup.is_duplicate_and_record(&extracted.body) {
                continue;
            }

            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let title = if extracted.title.is_empty() {
                task.url.clone()
            } else {
                extracted.title
            };

            let doc_id = index.add_document(DocumentInput {
                url: task.url.clone(),
                domain: task.host.clone(),
                title,
                headings: extracted.headings,
                anchor_text: String::new(),
                body: extracted.body,
                filetype: "html".to_string(),
                timestamp_unix: ts,
            });
            url_to_doc_id.insert(task.url.clone(), doc_id);
            pages_indexed += 1;

            for (target_url, _anchor) in extracted.outbound_links {
                raw_edges.push((doc_id, target_url.clone()));
                frontier.push(&target_url, task.depth + 1, 50);
            }
        }

        let edges = raw_edges
            .into_iter()
            .filter_map(|(src, dst_url)| url_to_doc_id.get(&dst_url).map(|&dst| (src, dst)))
            .collect();

        Ok(CrawlReport {
            pages_indexed,
            edges,
        })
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
