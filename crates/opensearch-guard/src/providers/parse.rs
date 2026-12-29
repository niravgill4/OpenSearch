//! Reading result pages.

use std::sync::LazyLock;

use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use url::Url;

use super::{Provider, ProviderError, WebHit};
use crate::text::{squash, truncate};

const MAX_BODY: usize = 2 * 1024 * 1024;
/// Parsing is quadratic in nesting depth: this many tags costs about two seconds at worst.
const MAX_TAGS: usize = 30_000;
const MAX_HITS: usize = 50;
const MAX_TITLE: usize = 300;
const MAX_SNIPPET: usize = 1_000;
const MAX_URL: usize = 4_096;

const BLOCK_MARKERS: &[&str] = &[
    "anomaly-modal",
    "challenge-form",
    "bots use duckduckgo",
    "captcha",
    "are you a robot",
    "not a bot",
    "verify you are human",
    "unusual traffic",
    "automated queries",
    "403 forbidden",
    "too many requests",
    "rate limit",
    "just a moment",
    "access denied",
];
const EMPTY_MARKERS: &[&str] = &["no-results", "no results", "no pages found"];

/// Where the results are on one service's page.
struct Layout {
    result: &'static str,
    link: &'static str,
    title: Option<&'static str>,
    snippet: &'static str,
}

const SEARX: Layout = Layout {
    result: "article.result",
    link: "h3 a",
    title: None,
    snippet: "p.content",
};

fn layout(provider: &Provider) -> Option<Layout> {
    match provider {
        Provider::DuckDuckGo => Some(Layout {
            result: "div.result:not(.result--ad)",
            link: "a.result__a",
            title: None,
            snippet: ".result__snippet",
        }),
        Provider::Mojeek => Some(Layout {
            result: "ul.results-standard > li",
            link: "h2 a",
            title: None,
            snippet: "p.s",
        }),
        Provider::Brave => Some(Layout {
            result: r#"div.snippet[data-type="web"]"#,
            link: "a[href]",
            title: Some(".title, .snippet-title"),
            snippet: ".snippet-description, .generic-snippet .content",
        }),
        Provider::Searx { .. } | Provider::Custom { .. } => Some(SEARX),
        Provider::Marginalia | Provider::Wikipedia => None,
    }
}

static HEADLINE_LINK: LazyLock<Selector> =
    LazyLock::new(|| selector("h2 a[href], h3 a[href], h4 a[href]"));
static PARAGRAPH: LazyLock<Selector> = LazyLock::new(|| selector("p"));

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("the selectors are fixed and tested")
}

impl Provider {
    /// Reads an HTML or JSON answer. An empty list means the service found nothing.
    pub fn parse(&self, body: &str) -> Result<Vec<WebHit>, ProviderError> {
        if body.len() > MAX_BODY || body.matches('<').count() > MAX_TAGS {
            return Err(ProviderError::TooLarge);
        }
        if body.trim_start().starts_with('{') {
            if let Some(hits) = json(self, body) {
                return Ok(hits);
            }
        } else if !matches!(self, Provider::Wikipedia | Provider::Marginalia) {
            let mut hits = html(self, body);
            if !hits.is_empty() {
                hits.truncate(MAX_HITS);
                return Ok(hits);
            }
        }
        // Only a page without results is examined for these, so results about captchas pass.
        let lower = body.to_ascii_lowercase();
        if let Some(marker) = BLOCK_MARKERS.iter().find(|m| lower.contains(**m)) {
            return Err(ProviderError::Blocked(marker.to_string()));
        }
        if EMPTY_MARKERS.iter().any(|m| lower.contains(m)) {
            return Ok(Vec::new());
        }
        Err(ProviderError::Unrecognised)
    }
}

fn html(provider: &Provider, body: &str) -> Vec<WebHit> {
    let document = Html::parse_document(body);
    let base = provider.base();
    let mut hits = match layout(provider) {
        Some(layout) => by_layout(&document, &layout, base.as_ref()),
        None => Vec::new(),
    };
    if hits.is_empty() {
        hits = by_headlines(&document, base.as_ref());
    }
    hits
}

fn by_layout(document: &Html, layout: &Layout, base: Option<&Url>) -> Vec<WebHit> {
    let link = selector(layout.link);
    let title = layout.title.map(selector);
    let snippet = selector(layout.snippet);
    document
        .select(&selector(layout.result))
        .take(MAX_HITS)
        .filter_map(|result| {
            let anchor = result.select(&link).next()?;
            let heading = title
                .as_ref()
                .and_then(|t| result.select(t).next())
                .unwrap_or(anchor);
            let summary = result.select(&snippet).next();
            hit(
                base,
                anchor.value().attr("href")?,
                &text(heading, MAX_TITLE),
                summary.map(|s| text(s, MAX_SNIPPET)),
            )
        })
        .collect()
}

/// For a layout that has changed: links in headings, outside the page's furniture.
fn by_headlines(document: &Html, base: Option<&Url>) -> Vec<WebHit> {
    let own_host = base.and_then(Url::host_str);
    document
        .select(&HEADLINE_LINK)
        .take(MAX_HITS * 2)
        .filter(|a| !in_furniture(*a))
        .filter_map(|a| {
            let summary = a
                .ancestors()
                .take(3)
                .filter_map(ElementRef::wrap)
                .find_map(|parent| parent.select(&PARAGRAPH).next())
                .map(|p| text(p, MAX_SNIPPET));
            hit(base, a.value().attr("href")?, &text(a, MAX_TITLE), summary)
        })
        .filter(|h| Url::parse(&h.url).is_ok_and(|u| u.host_str() != own_host))
        .take(MAX_HITS)
        .collect()
}

fn in_furniture(element: ElementRef) -> bool {
    element
        .ancestors()
        .filter_map(ElementRef::wrap)
        .take(20)
        .any(|a| matches!(a.value().name(), "nav" | "header" | "footer" | "aside"))
}

fn text(element: ElementRef, max: usize) -> String {
    squash(&element.text().take(200).collect::<String>(), max)
}

fn hit(base: Option<&Url>, href: &str, title: &str, snippet: Option<String>) -> Option<WebHit> {
    let url = destination(base, href)?;
    (!title.is_empty()).then(|| WebHit {
        title: title.to_string(),
        url,
        snippet: snippet.unwrap_or_default(),
    })
}

/// The real target of a link, seeing through the service's redirect pages. Its other links
/// to itself, such as advertisements, are dropped.
fn destination(base: Option<&Url>, href: &str) -> Option<String> {
    let href = href.trim();
    if href.len() > MAX_URL || href.starts_with('#') {
        return None;
    }
    let mut url = match base {
        Some(base) => base.join(href).ok()?,
        None => Url::parse(href).ok()?,
    };
    let own = base
        .and_then(Url::host_str)
        .map(|h| h.trim_start_matches("www.").trim_start_matches("html."));
    let is_own = |own: &str| {
        url.host_str().is_some_and(|h| {
            h.strip_suffix(own)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
        })
    };
    if own.is_some_and(is_own) {
        let wanted: &[&str] = match url.path() {
            "/l/" => &["uddg"],
            "/url" => &["q", "url"],
            _ => return None,
        };
        let target = url
            .query_pairs()
            .find(|(k, _)| wanted.contains(&k.as_ref()))?
            .1
            .into_owned();
        url = Url::parse(&target).ok()?;
    }
    matches!(url.scheme(), "http" | "https").then(|| url.to_string())
}

fn json(provider: &Provider, body: &str) -> Option<Vec<WebHit>> {
    let value: Value = serde_json::from_str(body).ok()?;
    let (list, snippet_key) = match provider {
        Provider::Wikipedia => (value.get("query")?.get("search")?, "snippet"),
        Provider::Marginalia => (value.get("results")?, "description"),
        _ => (value.get("results")?, "content"),
    };
    let field = |item: &Value, key: &str| {
        truncate(item.get(key).and_then(Value::as_str).unwrap_or(""), MAX_URL).to_string()
    };
    let hits = list.as_array()?.iter().take(MAX_HITS).filter_map(|item| {
        let title = squash(&field(item, "title"), MAX_TITLE);
        let (url, snippet) = match provider {
            Provider::Wikipedia => (article(&title)?, plain(&field(item, snippet_key))),
            _ => (field(item, "url"), field(item, snippet_key)),
        };
        hit(None, &url, &title, Some(squash(&snippet, MAX_SNIPPET)))
    });
    Some(hits.collect())
}

fn article(title: &str) -> Option<String> {
    if title.is_empty() {
        return None;
    }
    let mut url = Url::parse("https://en.wikipedia.org/wiki").ok()?;
    url.path_segments_mut().ok()?.push(&title.replace(' ', "_"));
    Some(url.to_string())
}

/// Wikipedia highlights matches with markup inside its JSON.
fn plain(fragment: &str) -> String {
    Html::parse_fragment(fragment)
        .root_element()
        .text()
        .collect()
}
