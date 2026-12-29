//! A saved site: sanitized reader copies of its pages, linked to each other.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::reader::{self, sanitize, ImagePolicy};

const SCHEME: &str = "opensearch-offline:";
const MAX_PAGES: usize = 2000;
const MAX_TOTAL_BYTES: usize = 64 << 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct OfflinePage {
    pub url: String,
    pub title: String,
    /// Sanitized reader HTML.
    pub html: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OfflineSite {
    pub root_url: String,
    pub title: String,
    /// Unix seconds.
    pub saved_at: u64,
    pub pages: Vec<OfflinePage>,
}

/// Ignores the fragment and a trailing slash.
fn key(url: &str) -> Option<String> {
    let mut url = sanitize::web_url(url)?;
    url.set_fragment(None);
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(&path);
    Some(url.into())
}

impl OfflinePage {
    fn size(&self) -> usize {
        self.url.len() + self.title.len() + self.html.len() + self.text.len()
    }
}

impl OfflineSite {
    pub fn new(root_url: &str, title: &str, saved_at: u64) -> Self {
        Self {
            root_url: root_url.into(),
            title: title.into(),
            saved_at,
            pages: Vec::new(),
        }
    }

    /// Saves a reader copy of `raw_html`, replacing an earlier one of the same
    /// page. Returns false for a non-web URL or when the site is full.
    pub fn add_page(&mut self, url: &str, raw_html: &str) -> bool {
        let Some(wanted) = key(url) else { return false };
        let article = reader::extract(url, raw_html, ImagePolicy::Omit, true);
        let page = OfflinePage {
            url: url.into(),
            title: article.title,
            html: article.html,
            text: article.text,
        };
        let existing = self
            .pages
            .iter()
            .position(|p| key(&p.url).as_ref() == Some(&wanted));
        let used: usize = self.pages.iter().map(OfflinePage::size).sum();
        let replaced = existing.map_or(0, |i| self.pages[i].size());
        if used - replaced + page.size() > MAX_TOTAL_BYTES
            || (existing.is_none() && self.pages.len() >= MAX_PAGES)
        {
            return false;
        }
        match existing {
            Some(i) => self.pages[i] = page,
            None => self.pages.push(page),
        }
        true
    }

    pub fn lookup(&self, url: &str) -> Option<&OfflinePage> {
        let wanted = key(url)?;
        self.pages
            .iter()
            .find(|p| key(&p.url).as_ref() == Some(&wanted))
    }

    /// The page's HTML, sanitized again, with links to other saved pages turned
    /// into `opensearch-offline:<n>` for [`link_target`](Self::link_target).
    pub fn render(&self, url: &str) -> Option<String> {
        let page = self.lookup(url)?;
        let targets: HashMap<String, usize> = self
            .pages
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((key(&p.url)?, i)))
            .collect();
        let rewrite = move |href: &str| {
            let index = targets.get(&key(href)?)?;
            let fragment = href
                .split_once('#')
                .map(|(_, f)| format!("#{f}"))
                .unwrap_or_default();
            Some(format!("{SCHEME}{index}{fragment}"))
        };
        Some(sanitize::clean(
            &page.html,
            sanitize::web_url(&page.url).as_ref(),
            Some(Box::new(rewrite)),
        ))
    }

    /// The saved page a link produced by [`render`](Self::render) points to.
    pub fn link_target(&self, href: &str) -> Option<&OfflinePage> {
        let rest = href.strip_prefix(SCHEME)?;
        let index = rest.split('#').next()?.parse::<usize>().ok()?;
        self.pages.get(index)
    }
}
