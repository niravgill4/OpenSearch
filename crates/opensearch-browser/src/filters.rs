//! Decides which hosts, pages and requests are blocked, for the proxies and WebViews alike.

use std::sync::RwLock;

use opensearch_guard::adblock::AdBlocker;
use opensearch_net::{HostFilter, TrackerBlocker};

use crate::tabs::host_of;

pub struct Filters {
    trackers: TrackerBlocker,
    ads: RwLock<AdBlocker>,
}

impl Filters {
    /// Uses the lists downloaded to `folder`, or the short built-in ones.
    pub fn with_lists(folder: &std::path::Path) -> Self {
        let filters = Self::new();
        if let Some(blocker) = Self::blocker_from(folder) {
            *filters.ads.write().unwrap() = blocker;
        }
        filters
    }

    pub fn new() -> Self {
        Self {
            trackers: TrackerBlocker::with_builtin_rules(),
            ads: RwLock::new(AdBlocker::builtin()),
        }
    }

    /// Whether opening `url` as a page should be refused. Only its host counts: patterns meant
    /// for a page's parts, such as `/adserver`, also match pages people want to read.
    pub fn blocks_page(&self, url: &str) -> bool {
        host_of(url).is_some_and(|host| self.blocks(&host).is_some())
    }

    /// Whether `page` may load `url`, where `kind` is what it is for, such as "script".
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn blocks_request(&self, url: &str, page: &str, kind: &str) -> bool {
        self.ads.read().unwrap().check(url, page, kind).blocked
    }

    /// Styles that hide the empty places blocked ads leave on `url`.
    pub fn tidying_css(&self, url: &str) -> String {
        self.ads.read().unwrap().cosmetic_css(url)
    }

    pub fn ads(&self) -> &RwLock<AdBlocker> {
        &self.ads
    }
}

impl Default for Filters {
    fn default() -> Self {
        Self::new()
    }
}

impl HostFilter for Filters {
    fn blocks(&self, host: &str) -> Option<String> {
        self.trackers
            .blocks(host)
            .or_else(|| self.ads.read().unwrap().blocks_host(host).then(|| "ad".to_string()))
    }
}
