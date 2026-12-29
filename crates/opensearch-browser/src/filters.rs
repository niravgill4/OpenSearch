//! Decides which hosts, pages and requests are blocked, for the proxies and WebViews alike.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::RwLock;

use opensearch_guard::adblock::AdBlocker;
use opensearch_net::{HostFilter, TrackerBlocker};

use crate::tabs::host_of;

pub struct Filters {
    trackers: TrackerBlocker,
    ads: RwLock<AdBlocker>,
    stopped: AtomicUsize,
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
            stopped: AtomicUsize::new(0),
        }
    }

    /// Whether opening `url` as a page should be refused. Only its host counts: patterns meant
    /// for a page's parts, such as `/adserver`, also match pages people want to read.
    pub fn blocks_page(&self, url: &str) -> bool {
        host_of(url).is_some_and(|host| self.blocked_by(&host).is_some())
    }

    /// Whether `page` may load `url`, where `kind` is what it is for, such as "script".
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn blocks_request(&self, url: &str, page: &str, kind: &str) -> bool {
        self.count(self.ads.read().unwrap().check(url, page, kind).blocked)
    }

    /// Styles that hide the empty places blocked ads leave on `url`.
    pub fn tidying_css(&self, url: &str) -> String {
        self.ads.read().unwrap().cosmetic_css(url)
    }

    /// Requests to ads and trackers refused so far. Pages the user tried to open are not counted.
    pub fn stopped(&self) -> usize {
        self.stopped.load(Ordering::Relaxed)
    }

    fn count(&self, blocked: bool) -> bool {
        self.stopped.fetch_add(usize::from(blocked), Ordering::Relaxed);
        blocked
    }

    fn blocked_by(&self, host: &str) -> Option<String> {
        self.trackers
            .blocks(host)
            .or_else(|| self.ads.read().unwrap().blocks_host(host).then(|| "ad".to_string()))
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
        let rule = self.blocked_by(host);
        self.count(rule.is_some());
        rule
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_counted_and_pages_are_not() {
        let filters = Filters::new();
        assert!(filters.blocks_page("https://doubleclick.net/"));
        assert_eq!(filters.stopped(), 0);
        assert!(filters.blocks("doubleclick.net").is_some());
        assert!(filters.blocks("example.org").is_none());
        assert_eq!(filters.stopped(), 1);
    }
}
