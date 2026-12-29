pub mod crawler;
pub mod dedup;
pub mod error;
pub mod extractor;
pub mod frontier;
pub mod local_ingestor;

pub use crawler::{AsyncCrawler, CrawlConfig, CrawlReport, CrawledPage, FetchedPage, PageFetcher, ReqwestFetcher};
pub use dedup::{simhash_64, ContentDeduplicator};
pub use error::CrawlerError;
pub use extractor::{extract_html, ExtractedPage};
pub use frontier::{canonicalize_url, CrawlTask, RobotsRules, UrlFrontier};
pub use local_ingestor::{collect_local_dir, ingest_local_dir};
