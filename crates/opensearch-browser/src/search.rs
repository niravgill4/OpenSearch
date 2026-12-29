//! Searching: this computer first, then the web, each search belonging to the tab that made it.

use opensearch_ai::{synthesize_extractive_overview, HybridSearchResult};
use opensearch_guard::providers::Provider;
use opensearch_guard::rules::RankAction;
use opensearch_ranker::SearchResult;

use crate::app::OpenSearchApp;
use crate::search_page::ImageResult;
use crate::tabs::{search_url, Search};
use crate::web_results::{extract_vqd, parse_ddg_html, parse_ddg_images, parse_wikimedia_images};

const PER_PAGE: usize = 10;
/// With this many results on the computer, "device first" does not ask the web.
const ENOUGH: usize = 15;
const LOCAL_LIMIT: usize = 100;

type NextForm = Option<Vec<(String, String)>>;

impl OpenSearchApp {
    pub(crate) fn search(&mut self, words: &str) {
        let words = words.trim();
        if words.is_empty() {
            return;
        }
        // The same search made again should ask again.
        let kind = self.tab_mut().search.take().map(|s| s.kind);
        self.tab_mut().go(&search_url(words), words);
        self.start_search(words);
        if let Some(kind) = kind.filter(|k| k != "all") {
            self.show_results_of(&kind);
        }
    }

    pub(crate) fn start_search(&mut self, query: &str) {
        let (response, near) = {
            let library = self.library.read().unwrap();
            (library.search(query, LOCAL_LIMIT), library.near(query, 5))
        };
        let enough = self.settings.device_first && response.results.len() >= ENOUGH;
        let overview = (!near.is_empty()).then(|| synthesize_extractive_overview(query, &near));
        let id = self.tab().id;
        self.tab_mut().search = Some(Search {
            query: query.to_string(),
            response,
            overview,
            images: Vec::new(),
            images_requested: false,
            kind: "all".to_string(),
            page: 1,
            next_form: None,
            waiting: 0,
            asked: 0,
        });
        self.tab_mut().needs_redraw = true;
        self.rank(id);
        self.rank_with_addons(id);
        if self.may_search_web() && !enough {
            self.ask_sources(id, query, None);
        }
    }

    fn may_search_web(&self) -> bool {
        self.settings.web_search && !self.is_offline()
    }

    /// Asks every source the user chose. `form` is what DuckDuckGo gave for its next page.
    fn ask_sources(&mut self, tab: u64, query: &str, form: NextForm) {
        let page = self.search_in(tab, query).map_or(1, |s| {
            s.asked += 1;
            s.asked
        });
        for source in self.settings.web_sources.clone() {
            match source {
                Provider::DuckDuckGo if page == 1 || form.as_ref().is_some_and(|f| !f.is_empty()) => {
                    self.ask_web(tab, query, form.clone());
                }
                Provider::DuckDuckGo => {}
                other => self.ask_source(tab, query, other, page),
            }
        }
    }

    fn ask_source(&mut self, tab: u64, query: &str, source: Provider, page: u32) {
        let Some(url) = source.request_url(query, page) else {
            return;
        };
        let query = query.to_string();
        self.waiting(tab, 1);
        self.fetch(&url, "search", move |app, answer| {
            let Some(search) = app.search_in(tab, &query) else {
                return;
            };
            search.waiting = search.waiting.saturating_sub(1);
            let hits = answer.and_then(|page| {
                source.parse(&page.body).map_err(|e| format!("{} gave no results: {e}.", source.name()))
            });
            let error = match hits {
                Ok(hits) => {
                    if !hits.is_empty() && search.next_form.is_none() {
                        // There may be more, though this source gives no form for it.
                        search.next_form = Some(Vec::new());
                    }
                    let hits = hits.into_iter().enumerate().map(|(at, hit)| SearchResult {
                        doc_id: u32::MAX,
                        url: hit.url,
                        title: hit.title,
                        snippet: hit.snippet,
                        score: 1.0 / (at + 1) as f32,
                    });
                    add_hits(search, hits.collect());
                    None
                }
                Err(e) => Some(e),
            };
            app.rank(tab);
            if let Some(tab) = app.tab_by_id(tab) {
                tab.needs_redraw = true;
                if error.is_some() {
                    tab.error = error;
                }
            }
        });
    }

    /// Puts results in the order the user's own rules ask for, and drops blocked websites.
    fn rank(&mut self, tab: u64) {
        let rules = self.private.ranking.clone();
        if rules.sites.is_empty() {
            return;
        }
        if let Some(search) = self.tab_by_id(tab).and_then(|t| t.search.as_mut()) {
            let results = &mut search.response.results;
            results.retain(|r| rules.action_for(&r.url) != Some(RankAction::Block));
            results.sort_by_key(|r| match rules.action_for(&r.url) {
                Some(RankAction::Pin) => 0,
                Some(RankAction::Boost) => 1,
                Some(RankAction::Lower) => 3,
                _ => 2,
            });
            search.response.total_hits = results.len();
        }
    }

    fn ask_web(&mut self, tab: u64, query: &str, form: NextForm) {
        let mut parameters = url::form_urlencoded::Serializer::new(String::new());
        match &form {
            Some(form) => parameters.extend_pairs(form),
            None => parameters.append_pair("q", query),
        };
        let url = format!("https://html.duckduckgo.com/html/?{}", parameters.finish());
        let query = query.to_string();
        self.waiting(tab, 1);
        self.fetch(&url, "search", move |app, page| {
            let Some(search) = app.search_in(tab, &query) else {
                return;
            };
            search.waiting = search.waiting.saturating_sub(1);
            let error = match page {
                Err(e) => Some(e),
                Ok(page) => {
                    let (hits, next_form) = parse_ddg_html(&page.body);
                    let refused = hits.is_empty() && (page.status != 200 || page.body.contains("anomaly"));
                    add_hits(search, hits);
                    search.next_form = next_form.or(search.next_form.take());
                    refused.then(|| {
                        "The search site refused to answer, which often passes in a few minutes.".to_string()
                    })
                }
            };
            search.page = search.page.clamp(1, pages(search));
            app.rank(tab);
            if let Some(tab) = app.tab_by_id(tab) {
                tab.needs_redraw = true;
                if error.is_some() {
                    tab.error = error;
                }
            }
        });
    }

    fn ask_for_images(&mut self, tab: u64, query: &str) {
        let words: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let query = query.to_string();
        self.waiting(tab, 1);
        let home = format!("https://duckduckgo.com/?q={words}");
        self.fetch(&home, "images", move |app, page| {
            let key = page.ok().and_then(|page| extract_vqd(&page.body));
            let Some(key) = key else {
                app.ask_wikimedia(tab, query, words);
                return;
            };
            let url = format!("https://duckduckgo.com/i.js?l=us-en&o=json&q={words}&vqd={key}&f=,,,&p=1");
            app.fetch(&url, "images", move |app, page| {
                let images = page.map(|page| parse_ddg_images(&page.body)).unwrap_or_default();
                if images.is_empty() {
                    app.ask_wikimedia(tab, query, words);
                } else {
                    app.show_images(tab, &query, Ok(images));
                }
            });
        });
    }

    fn ask_wikimedia(&mut self, tab: u64, query: String, words: String) {
        let url = format!(
            "https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrsearch={words}&gsrnamespace=6&gsrlimit=20&prop=imageinfo&iiprop=url&iiurlwidth=400&format=json"
        );
        self.fetch(&url, "images", move |app, page| {
            app.show_images(tab, &query, page.map(|page| parse_wikimedia_images(&page.body)));
        });
    }

    fn show_images(&mut self, tab: u64, query: &str, images: Result<Vec<ImageResult>, String>) {
        let Some(search) = self.search_in(tab, query) else {
            return;
        };
        search.waiting = search.waiting.saturating_sub(1);
        let error = images.map(|images| search.images = images).err();
        if let Some(tab) = self.tab_by_id(tab) {
            tab.needs_redraw = true;
            if error.is_some() {
                tab.error = error;
            }
        }
    }

    /// The search for `query` in that tab, if the tab still shows it.
    fn search_in(&mut self, tab: u64, query: &str) -> Option<&mut Search> {
        self.tab_by_id(tab)?.search.as_mut().filter(|s| s.query == query)
    }

    fn waiting(&mut self, tab: u64, more: usize) {
        if let Some(tab) = self.tab_by_id(tab) {
            tab.needs_redraw = true;
            if let Some(search) = &mut tab.search {
                search.waiting += more;
            }
        }
    }

    pub(crate) fn show_results_of(&mut self, kind: &str) {
        let may_search_web = self.may_search_web();
        let tab = self.tab_mut();
        let id = tab.id;
        let Some(search) = &mut tab.search else {
            return;
        };
        search.kind = kind.to_string();
        search.page = 1;
        tab.needs_redraw = true;
        if kind == "images" && !search.images_requested && may_search_web {
            search.images_requested = true;
            let query = search.query.clone();
            self.ask_for_images(id, &query);
        }
    }

    pub(crate) fn turn_page(&mut self, step: isize) {
        let may_search_web = self.may_search_web();
        let tab = self.tab_mut();
        let id = tab.id;
        let Some(search) = &mut tab.search else {
            return;
        };
        let wanted = search.page.saturating_add_signed(step).max(1);
        if wanted <= pages(search) {
            search.page = wanted;
        } else if let (true, 0, Some(form)) = (may_search_web, search.waiting, search.next_form.take()) {
            search.page = wanted;
            let query = search.query.clone();
            self.ask_sources(id, &query, Some(form));
        }
        self.tab_mut().needs_redraw = true;
    }

    pub(crate) fn show_results_page(&mut self, page: usize) {
        if let Some(search) = &mut self.tab_mut().search {
            search.page = page.clamp(1, pages(search));
        }
        self.tab_mut().needs_redraw = true;
    }
}

fn pages(search: &Search) -> usize {
    let shown = search
        .response
        .results
        .iter()
        .filter(|r| search.kind != "local" || r.url.starts_with("file://"))
        .count();
    shown.div_ceil(PER_PAGE).max(1)
}

/// Adds results from the web after those on the computer, and quotes them too.
fn add_hits(search: &mut Search, hits: Vec<SearchResult>) {
    if search.overview.is_none() {
        let quoted: Vec<HybridSearchResult> = hits
            .iter()
            .filter(|hit| !hit.snippet.is_empty())
            .take(3)
            .map(|hit| HybridSearchResult {
                doc_id: hit.doc_id,
                url: hit.url.clone(),
                title: hit.title.clone(),
                snippet: hit.snippet.clone(),
                rrf_score: hit.score,
            })
            .collect();
        if !quoted.is_empty() {
            search.overview = Some(synthesize_extractive_overview(&search.query, &quoted));
        }
    }
    let results = &mut search.response.results;
    for hit in hits {
        if !results.iter().any(|r| r.url == hit.url) {
            results.push(hit);
        }
    }
    search.response.total_hits = results.len();
}
