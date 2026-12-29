//! Decides which hosts, pages and requests are blocked, for the proxies and WebViews alike.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};

use opensearch_guard::adblock::AdBlocker;
use opensearch_net::{HostFilter, TrackerBlocker};

use crate::tabs::host_of;

pub struct Filters {
    trackers: TrackerBlocker,
    ads: RwLock<AdBlocker>,
    stopped: AtomicUsize,
    /// How often each host was refused. Kept in memory only.
    refused: Mutex<HashMap<String, usize>>,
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
            refused: Mutex::default(),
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
        let blocked = self.ads.read().unwrap().check(url, page, kind).blocked;
        if blocked {
            self.count(&host_of(url).unwrap_or_default());
        }
        blocked
    }

    /// Styles that hide the empty places blocked ads leave on `url`.
    pub fn tidying_css(&self, url: &str) -> String {
        self.ads.read().unwrap().cosmetic_css(url)
    }

    /// Requests to ads and trackers refused so far. Pages the user tried to open are not counted.
    pub fn stopped(&self) -> usize {
        self.stopped.load(Ordering::Relaxed)
    }

    /// The hosts refused most often, with how many times.
    pub fn most_stopped(&self, at_most: usize) -> Vec<(String, usize)> {
        let mut hosts: Vec<(String, usize)> =
            self.refused.lock().unwrap().iter().map(|(host, times)| (host.clone(), *times)).collect();
        hosts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        hosts.truncate(at_most);
        hosts
    }

    /// Forgets which hosts were refused, which says something about the pages read.
    pub fn forget_hosts(&self) {
        self.refused.lock().unwrap().clear();
    }

    fn count(&self, host: &str) {
        self.stopped.fetch_add(1, Ordering::Relaxed);
        if !host.is_empty() {
            *self.refused.lock().unwrap().entry(host.to_string()).or_default() += 1;
        }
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
        if rule.is_some() {
            self.count(host);
        }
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
        assert_eq!(filters.most_stopped(3), [("doubleclick.net".to_string(), 1)]);
        filters.forget_hosts();
        assert!(filters.most_stopped(3).is_empty());
        assert_eq!(filters.stopped(), 1);
    }
}
