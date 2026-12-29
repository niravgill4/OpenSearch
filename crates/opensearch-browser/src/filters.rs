//! Decides which hosts and pages are blocked, for the proxies and the WebViews alike.

use opensearch_net::{HostFilter, TrackerBlocker};

use crate::tabs::host_of;

pub struct Filters {
    builtin: TrackerBlocker,
}

impl Filters {
    pub fn new() -> Self {
        Self { builtin: TrackerBlocker::with_builtin_rules() }
    }

    /// Whether opening `url` as a page should be refused. Only its host counts: patterns meant
    /// for a page's parts, such as `/adserver`, also match pages people want to read.
    pub fn blocks_page(&self, url: &str) -> bool {
        host_of(url).is_some_and(|host| self.blocks(&host).is_some())
    }
}

impl Default for Filters {
    fn default() -> Self {
        Self::new()
    }
}

impl HostFilter for Filters {
    fn blocks(&self, host: &str) -> Option<String> {
        self.builtin.blocks(host)
    }
}
