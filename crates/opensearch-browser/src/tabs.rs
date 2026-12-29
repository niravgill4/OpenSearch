//! What each tab shows and where it has been. No WebView or network code, so it can be tested.

use std::time::{Duration, Instant};

use opensearch_ai::AiOverview;
use opensearch_docs::reader::Article;
use opensearch_guard::scams::Alert;
use opensearch_identity::Secret;
use opensearch_ranker::SearchResponse;

use crate::features::Help;
use crate::search_page::ImageResult;

pub const HOME: &str = "opensearch://home";
const SEARCH: &str = "opensearch://search?q=";

/// A page that moves on by itself this soon was a redirect, which Back should skip.
const REDIRECT_WINDOW: Duration = Duration::from_millis(1500);

/// How a tab reaches the internet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Route {
    Direct,
    Tor,
    Vpn,
    Mixnet,
}

/// One search, belonging to the tab that made it.
pub struct Search {
    pub query: String,
    pub response: SearchResponse,
    pub overview: Option<AiOverview>,
    pub images: Vec<ImageResult>,
    /// Whether pictures have been asked for, so that they are fetched once.
    pub images_requested: bool,
    /// Which kind of result is shown: "all", "images" and so on.
    pub kind: String,
    pub page: usize,
    pub next_form: Option<Vec<(String, String)>>,
    /// Web requests still running.
    pub waiting: usize,
    /// How many pages of web results were asked for.
    pub asked: u32,
}

struct Entry {
    url: String,
    title: String,
}

pub struct Tab {
    pub id: u64,
    pub route: Route,
    /// Changes with every navigation, so that late answers for an earlier page are dropped.
    pub visit: u64,
    pub loading: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// A warning about the page, such as a likely scam.
    pub alert: Option<String>,
    pub alerts: Vec<Alert>,
    /// The article shown in the reading view, when that is open.
    pub article: Option<Article>,
    /// Saved sign-ins that fit this page: their ids and user names.
    pub offer: Vec<(String, String)>,
    /// A new password suggested for the form on this page.
    pub draft: Option<Secret>,
    /// Answers, summaries and the like about this page.
    pub help: Option<Help>,
    pub search: Option<Search>,
    /// The site whose cookies and storage the tab uses.
    pub container: String,
    /// The tab that opened this one as a window of its page, which the two can talk through.
    pub opener: Option<u64>,
    /// The tab whose Tor circuit this one shares, if not its own.
    pub circuit: Option<u64>,
    /// The browser's own rendering of the current website: a scriptless or reading view.
    pub html: Option<String>,
    /// The WebView has yet to be told to open the current address.
    pub needs_load: bool,
    /// The browser's own page has changed since it was drawn.
    pub needs_redraw: bool,
    entries: Vec<Entry>,
    position: usize,
    /// The current page finished loading.
    settled: bool,
    entered: Instant,
    /// When the user asked for the current page.
    pub asked: Instant,
    /// The website asked for has begun to answer.
    pub answered: bool,
    /// The WebView has been at the current address, rather than sent on by the server before.
    reached: bool,
    /// The address the WebView last reported.
    seen: String,
    /// The WebView has not reported an address in this tab yet.
    seen_nothing: bool,
}

impl Tab {
    pub fn new(id: u64, route: Route, url: &str, title: &str) -> Self {
        Self {
            id,
            route,
            visit: 1,
            loading: false,
            error: None,
            notice: None,
            alert: None,
            alerts: Vec::new(),
            article: None,
            offer: Vec::new(),
            draft: None,
            help: None,
            search: None,
            container: String::new(),
            opener: None,
            circuit: None,
            html: None,
            needs_load: true,
            needs_redraw: true,
            entries: vec![Entry { url: url.to_string(), title: title.to_string() }],
            position: 0,
            settled: false,
            entered: Instant::now(),
            asked: Instant::now(),
            answered: false,
            reached: false,
            seen: String::new(),
            seen_nothing: true,
        }
    }

    /// A window that `opener`'s page opened, whose WebView is already on its way to `url`.
    pub fn opened_by(opener: &Tab, id: u64, url: &str) -> Self {
        // An empty window belongs to the page that opened it.
        let url = if is_web_url(url) { url } else { opener.url() };
        let mut tab = Self::new(id, opener.route, url, &host_of(url).unwrap_or_default());
        tab.container = opener.container.clone();
        tab.opener = Some(opener.id);
        tab.circuit = Some(opener.circuit.unwrap_or(opener.id));
        tab.loading = true;
        tab.webview_sent();
        tab
    }

    pub fn url(&self) -> &str {
        &self.entries[self.position].url
    }

    pub fn title(&self) -> &str {
        &self.entries[self.position].title
    }

    pub fn is_website(&self) -> bool {
        is_web_url(self.url())
    }

    /// What the address bar shows: the words of a search, or an address.
    pub fn address(&self) -> String {
        match (search_query(self.url()), self.url()) {
            (Some(query), _) => query,
            (None, HOME) => String::new(),
            (None, url) => url.to_string(),
        }
    }

    /// How many pages back the first one is.
    pub fn position(&self) -> usize {
        self.position
    }

    pub fn can_go_back(&self) -> bool {
        self.position > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.position + 1 < self.entries.len()
    }

    /// Goes to `url`, forgetting any pages ahead.
    pub fn go(&mut self, url: &str, title: &str) {
        if self.url() != url {
            self.push(url, title);
        }
        if self.is_website() {
            self.container = opensearch_guard::site_of(url);
            self.circuit = None;
        }
        self.arrive();
    }

    /// Moves through the history, and returns whether there was somewhere to go.
    pub fn step(&mut self, forward: bool) -> bool {
        match forward {
            true if self.can_go_forward() => self.position += 1,
            false if self.can_go_back() => self.position -= 1,
            _ => return false,
        }
        self.arrive();
        true
    }

    /// Opens the current address again.
    pub fn arrive(&mut self) {
        self.visit += 1;
        self.asked = Instant::now();
        self.answered = false;
        self.loading = self.is_website();
        self.leave_page();
        self.html = None;
        if search_query(self.url()) != self.search.as_ref().map(|s| s.query.clone()) {
            self.search = None;
        }
        self.needs_load = true;
        self.needs_redraw = true;
        self.settled = false;
        self.entered = Instant::now();
    }

    /// Drops what belonged to the page being left.
    fn leave_page(&mut self) {
        self.error = None;
        self.notice = None;
        self.alert = None;
        self.alerts.clear();
        self.article = None;
        self.offer.clear();
        self.draft = None;
        self.help = None;
    }

    pub fn set_title(&mut self, title: &str) {
        let title = title.trim();
        if !title.is_empty() {
            self.entries[self.position].title = title.to_string();
        }
    }

    pub fn page_started(&mut self) {
        self.loading = true;
        self.answered = true;
    }

    pub fn page_finished(&mut self) {
        self.loading = false;
        self.settled = true;
    }

    /// Whether the tab is still waiting for the first answer from `host`.
    pub fn is_opening(&self, host: &str) -> bool {
        self.is_website()
            && !self.settled
            && self.html.is_none()
            && host_of(self.url()).is_some_and(|h| h.trim_end_matches('.').eq_ignore_ascii_case(host))
    }

    /// Shows one of the browser's own pages in place of the website, under its address.
    pub fn show_instead(&mut self, page: String) {
        self.html = Some(page);
        self.loading = false;
        self.settled = true;
        self.needs_redraw = true;
    }

    /// Goes back from `show_instead` to the website, which is still open behind it.
    pub fn show_website(&mut self) {
        self.html = None;
        self.article = None;
        self.help = None;
        self.needs_redraw = true;
    }

    /// The WebView reports its address. Returns whether the user has moved to a new page, by
    /// following a link for example.
    pub fn webview_at(&mut self, url: &str) -> bool {
        if !is_web_url(url) || self.seen == url {
            return false;
        }
        self.seen = url.to_string();
        // Until it has opened what it was told to, the WebView is still on the previous page.
        if !self.is_website() || self.needs_load || self.html.is_some() {
            return false;
        }
        if self.url() == url {
            self.reached = true;
            self.seen_nothing = false;
            return false;
        }
        // A page often opens an empty window first and then sends it somewhere.
        let first = self.opener.is_some() && self.seen_nothing;
        self.seen_nothing = false;
        let redirected = first || !self.settled && (!self.reached || self.entered.elapsed() < REDIRECT_WINDOW);
        self.reached = true;
        let title = host_of(url).unwrap_or_else(|| url.to_string());
        if redirected {
            self.entries[self.position] = Entry { url: url.to_string(), title };
        } else {
            self.push(url, &title);
            self.visit += 1;
            self.leave_page();
            self.settled = !self.loading;
            self.entered = Instant::now();
        }
        true
    }

    /// Forgets the address the WebView was at, because it has been replaced or sent elsewhere.
    pub fn webview_sent(&mut self) {
        self.needs_load = false;
        self.reached = false;
        self.entered = Instant::now();
    }

    fn push(&mut self, url: &str, title: &str) {
        self.entries.truncate(self.position + 1);
        self.entries.push(Entry { url: url.to_string(), title: title.to_string() });
        self.position += 1;
    }
}

pub fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

pub fn search_url(query: &str) -> String {
    let words: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
    format!("{SEARCH}{words}")
}

pub fn search_query(url: &str) -> Option<String> {
    let words = url.strip_prefix(SEARCH)?;
    url::form_urlencoded::parse(format!("q={words}").as_bytes())
        .next()
        .map(|(_, query)| query.into_owned())
}

pub fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_string)
}

/// What the user typed in the address bar.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Address(String),
    Words(String),
}

/// Tells addresses from searches the way other browsers do: a name needs an ending that exists,
/// so `node.js` and `3.14` are searches and `example.com/a b` is not.
pub fn understand(typed: &str) -> Option<Typed> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    let lower = typed.to_ascii_lowercase();
    if ["http://", "https://", "file://", "opensearch://"].iter().any(|s| lower.starts_with(s)) {
        return Some(Typed::Address(typed.to_string()));
    }
    let is_windows_path = typed.as_bytes().get(1..3).is_some_and(|b| b == b":\\" || b == b":/");
    if is_windows_path || typed.starts_with('/') {
        return Some(Typed::Address(file_url(typed)));
    }
    let host_part = typed.split(['/', '?', '#']).next().unwrap_or(typed);
    if host_part.contains(char::is_whitespace) || host_part.contains('@') {
        return Some(Typed::Words(typed.to_string()));
    }
    let name = host_part.rsplit_once(':').map_or(host_part, |(name, port)| {
        if port.parse::<u16>().is_ok() { name } else { host_part }
    });
    let is_address = name.parse::<std::net::Ipv4Addr>().is_ok()
        || name == "localhost"
        || (name.contains('.') && has_known_ending(name));
    Some(if is_address {
        Typed::Address(format!("https://{typed}"))
    } else {
        Typed::Words(typed.to_string())
    })
}

fn has_known_ending(name: &str) -> bool {
    let ascii = url::Host::parse(name.trim_end_matches('.')).map(|h| h.to_string());
    ascii.is_ok_and(|name| {
        psl::suffix(name.as_bytes()).is_some_and(|suffix| suffix.is_known())
            && psl::domain(name.as_bytes()).is_some()
            || name.ends_with(".onion")
    })
}

pub fn file_url(path: &str) -> String {
    let path = path.replace('\\', "/");
    if path.starts_with('/') { format!("file://{path}") } else { format!("file:///{path}") }
}

/// The path in a `file://` address, whether written `file://C:/a` or `file:///C:/a`.
pub fn file_path(url: &str) -> Option<String> {
    let path = url.strip_prefix("file://")?;
    let drive = path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':'));
    Some(drive.unwrap_or(path).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_of_a_page_stays_with_its_opener() {
        let mut shop = Tab::new(3, Route::Tor, HOME, "Home");
        shop.go("https://shop.example/", "Shop");
        let mut window = Tab::opened_by(&shop, 9, "about:blank");
        assert_eq!((window.url(), window.circuit, window.opener), ("https://shop.example/", Some(3), Some(3)));
        window.page_finished();
        assert!(window.webview_at("https://pay.example/"));
        assert!(window.url() == "https://pay.example/" && !window.can_go_back());
        assert!(!window.needs_load, "loading it again would cut it off from its opener");
        // A window of that window is still on the first one's circuit.
        assert_eq!(Tab::opened_by(&window, 10, "https://bank.example/").circuit, Some(3));
        window.go("https://other.example/", "Other");
        assert_eq!(window.circuit, None);
    }


    fn website(url: &str) -> Tab {
        let mut tab = Tab::new(1, Route::Direct, HOME, "New tab");
        tab.go(url, "x");
        tab.webview_sent();
        tab.webview_at(url);
        tab.page_finished();
        tab
    }

    #[test]
    fn a_followed_link_becomes_the_address_and_back_returns() {
        let mut tab = website("https://a.example/");
        tab.page_started();
        assert!(tab.webview_at("https://b.example/page"));
        assert_eq!(tab.url(), "https://b.example/page");
        assert!(!tab.needs_load, "the page must not be opened a second time");
        assert!(tab.step(false));
        assert_eq!(tab.url(), "https://a.example/");
        assert!(tab.needs_load);
        assert!(tab.step(false));
        assert_eq!(tab.url(), HOME);
        assert!(!tab.can_go_back());
        assert!(tab.step(true) && tab.step(true) && !tab.can_go_forward());
    }

    #[test]
    fn a_redirect_replaces_the_page_it_came_from() {
        let mut tab = Tab::new(1, Route::Direct, HOME, "New tab");
        tab.go("https://a.example/", "a");
        tab.webview_sent();
        tab.webview_at("https://a.example/");
        assert!(tab.webview_at("https://www.a.example/"));
        assert!(tab.step(false));
        assert_eq!(tab.url(), HOME, "Back must not land on the redirect");
    }

    #[test]
    fn a_slow_redirect_is_still_one() {
        let mut tab = Tab::new(1, Route::Direct, HOME, "New tab");
        tab.go("https://www.a.example/", "a");
        tab.webview_sent();
        tab.entered = Instant::now().checked_sub(Duration::from_secs(20)).unwrap();
        assert!(tab.webview_at("https://a.example/"));
        tab.page_finished();
        assert!(tab.webview_at("https://a.example/link"));
        tab.step(false);
        assert_eq!(tab.url(), "https://a.example/");
        tab.step(false);
        assert_eq!(tab.url(), HOME);
    }

    #[test]
    fn the_previous_page_is_not_mistaken_for_a_followed_link() {
        let mut tab = website("https://a.example/");
        tab.go("https://b.example/", "b");
        assert!(!tab.webview_at("https://a.example/#x"));
        assert_eq!(tab.url(), "https://b.example/");
    }

    #[test]
    fn pages_that_change_address_without_loading_are_all_kept() {
        let mut tab = website("https://a.example/");
        tab.webview_at("https://a.example/1");
        tab.webview_at("https://a.example/2");
        tab.step(false);
        assert_eq!(tab.url(), "https://a.example/1");
    }

    #[test]
    fn a_search_survives_leaving_and_coming_back() {
        let mut tab = Tab::new(1, Route::Direct, HOME, "New tab");
        tab.go(&search_url("50% off & more"), "s");
        assert_eq!(tab.address(), "50% off & more");
        tab.search = Some(Search {
            query: "50% off & more".to_string(),
            response: SearchResponse { results: Vec::new(), total_hits: 0, elapsed_micros: 0 },
            overview: None,
            images: Vec::new(),
            images_requested: false,
            kind: "all".to_string(),
            page: 1,
            next_form: None,
            waiting: 0,
            asked: 1,
        });
        tab.search.as_mut().unwrap().page = 3;
        tab.arrive();
        assert_eq!(tab.search.as_ref().unwrap().page, 3);
        tab.go("https://a.example/", "a");
        assert!(tab.search.is_none());
    }

    #[test]
    fn typed_text_is_understood() {
        let address = |s: &str| Some(Typed::Address(s.to_string()));
        let words = |s: &str| Some(Typed::Words(s.to_string()));
        assert_eq!(understand("example.com"), address("https://example.com"));
        assert_eq!(understand("example.co.uk/a b"), address("https://example.co.uk/a b"));
        assert_eq!(understand("example.com:8443/x"), address("https://example.com:8443/x"));
        assert_eq!(understand(" http://x.test "), address("http://x.test"));
        assert_eq!(understand("C:\\notes\\a.md"), address("file:///C:/notes/a.md"));
        assert_eq!(understand("node.js"), words("node.js"));
        assert_eq!(understand("3.14"), words("3.14"));
        assert_eq!(understand("what is example.com"), words("what is example.com"));
        assert_eq!(understand("me@example.com"), words("me@example.com"));
        assert_eq!(understand("site:example.com cats"), words("site:example.com cats"));
        assert_eq!(understand("com"), words("com"));
        assert_eq!(understand("  "), None);
        assert_eq!(file_path("file:///C:/a.md").as_deref(), Some("C:/a.md"));
        assert_eq!(file_path("file://C:/a.md").as_deref(), Some("C:/a.md"));
        assert_eq!(file_path("file:///home/a.md").as_deref(), Some("/home/a.md"));
    }
}
