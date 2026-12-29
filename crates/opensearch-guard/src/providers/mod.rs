//! Web search sources: what to request and how to read the answer. The app does the
//! fetching. Parsers follow each service's known markup, checked only against hand-written
//! fixtures, so a live page may differ.

mod merge;
mod parse;
mod urls;

pub use merge::{canonical_url, merge, MergedHit};

use serde::{Deserialize, Serialize};
use url::Url;

const MAX_QUERY: usize = 500;
const MAX_PAGE: u32 = 100;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    DuckDuckGo,
    Mojeek,
    Brave,
    Marginalia,
    Wikipedia,
    /// A SearXNG server, such as `https://searx.example`.
    Searx {
        instance: String,
    },
    /// Any search address with `%s` where the query goes.
    Custom {
        template: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    /// A captcha, rate limit or refusal; the text is the marker that gave it away.
    #[error("the search service blocked the request ({0})")]
    Blocked(String),
    #[error("the search page was not in a recognised form")]
    Unrecognised,
    #[error("the search page was too large")]
    TooLarge,
}

impl Provider {
    pub fn name(&self) -> &'static str {
        match self {
            Provider::DuckDuckGo => "DuckDuckGo",
            Provider::Mojeek => "Mojeek",
            Provider::Brave => "Brave",
            Provider::Marginalia => "Marginalia",
            Provider::Wikipedia => "Wikipedia",
            Provider::Searx { .. } => "SearXNG",
            Provider::Custom { .. } => "Custom",
        }
    }

    /// `page` starts at 1. `None` for an empty query, an unusable custom address, or a
    /// further page from a source that has only one.
    pub fn request_url(&self, query: &str, page: u32) -> Option<String> {
        let query = crate::text::truncate(query.trim(), MAX_QUERY);
        if query.is_empty() {
            return None;
        }
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        urls::build(self, &encoded, page.clamp(1, MAX_PAGE))
    }

    /// Where relative links on this source's pages lead.
    fn base(&self) -> Option<Url> {
        let fixed = match self {
            Provider::DuckDuckGo => "https://html.duckduckgo.com/",
            Provider::Mojeek => "https://www.mojeek.com/",
            Provider::Brave => "https://search.brave.com/",
            Provider::Marginalia => "https://api.marginalia.nu/",
            Provider::Wikipedia => "https://en.wikipedia.org/",
            Provider::Searx { instance } => instance,
            Provider::Custom { template } => template,
        };
        Url::parse(fixed).ok()
    }
}
