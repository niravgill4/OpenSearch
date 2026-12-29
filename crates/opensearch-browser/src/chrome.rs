//! Connects the window to the application: what `chrome_ui` shows, and what each of the
//! browser's own pages contains. State and behaviour live in `app.rs`.

use eframe::egui;
use opensearch_net::TorStatus;

pub use crate::app::{letterbox_bounds, OpenSearchApp};
use crate::chrome_ui::{self, ChromeView, Prompt, TabView};
use crate::pages;
use crate::search_page::{self, HomeView, ResultsView, SavedPage, VaultState};
use crate::tabs::{file_path, Route};

/// Library words offered while typing on the home page.
const SUGGESTED_WORDS: usize = 200;
const RECENT_PAGES: usize = 12;
const MOST_STOPPED: usize = 5;

impl OpenSearchApp {
    fn view(&self) -> ChromeView {
        let tab = self.tab();
        let tor = self.tor_proxy.as_ref().map(|t| t.status());
        ChromeView {
            tabs: self
                .tabs
                .iter()
                .map(|t| TabView {
                    id: t.id,
                    title: t.title().to_string(),
                    route: shown_route(t.route),
                    asked: t.asked,
                    answered: t.answered,
                    loading: t.loading || t.search.as_ref().is_some_and(|s| s.waiting > 0),
                })
                .collect(),
            active: self.active,
            can_back: tab.can_go_back(),
            can_forward: tab.can_go_forward(),
            address: tab.address(),
            offline: self.is_offline(),
            tor_progress: match tor {
                Some(TorStatus::Bootstrapping(done)) => Some(done),
                _ => None,
            },
            security: self.settings.security.clone(),
            letterbox: self.settings.letterbox,
            web_search: self.settings.web_search,
            tor_for_new_tabs: self.settings.tor_for_new_tabs,
            saved: self.saved,
            error: tab.error.clone(),
            alert: tab.alert.clone(),
            prompt: self.prompt(),
            website: tab.is_website(),
            bookmarked: self.private.is_bookmarked(tab.url()),
            vpn: !self.settings.vpn_proxy.is_empty(),
            mixnet: !self.settings.mixnet_publisher.is_empty(),
            status: match tor {
                Some(TorStatus::Error(e)) => format!("Tor could not connect: {e}"),
                _ => self.status.clone(),
            },
        }
    }

    /// What to ask about the current page: a website's request first, then a saved sign-in.
    fn prompt(&self) -> Option<Prompt> {
        let owned = |(label, command): (&str, &str)| (label.to_string(), command.to_string());
        if let Some(question) = self.question() {
            let choices = [
                ("Allow for this visit", "permission:visit"),
                ("Always allow", "permission:always"),
                ("Not now", "permission:once_no"),
                ("Never", "permission:never"),
            ];
            return Some(Prompt { text: question.text.clone(), choices: choices.map(owned).to_vec() });
        }
        if let Some((text, asks)) = self.assistant_says() {
            let choices: &[(&str, &str)] = if asks {
                &[("Allow this", "assist_allow"), ("Don’t allow", "assist_refuse"), ("Stop", "assist_stop")]
            } else {
                &[("Show steps", "assist_show"), ("Stop", "assist_stop")]
            };
            return Some(Prompt { text, choices: choices.iter().copied().map(owned).collect() });
        }
        if let Some(prompt) = self.passkey_prompt().or_else(|| self.age_prompt()) {
            return Some(prompt);
        }
        let offer = &self.tab().offer;
        let mut choices: Vec<(String, String)> = offer
            .iter()
            .map(|(id, name)| {
                let label = if name.is_empty() { "Fill in".to_string() } else { format!("Fill in {name}") };
                (label, format!("password_fill:{id}"))
            })
            .collect();
        choices.push(owned(("Not now", "offer_dismiss")));
        (!offer.is_empty()).then(|| Prompt {
            text: "You have a saved sign-in for this website.".to_string(),
            choices,
        })
    }

    fn vault_state(&self) -> VaultState {
        if self.vault.is_some() {
            VaultState::Open
        } else if self.paths.vault.exists() {
            VaultState::Locked
        } else {
            VaultState::Missing
        }
    }

    /// The current page, when it is one of the browser's own.
    pub(crate) fn page_html(&self) -> String {
        let tab = self.tab();
        if let Some(html) = &tab.html {
            return html.clone();
        }
        if tab.is_website() {
            return search_page::page_shell("Loading", r#"<p role="status">Loading…</p>"#);
        }
        if let Some(search) = &tab.search {
            return search_page::render_serp_html(&ResultsView {
                query: &search.query,
                response: &search.response,
                images: &search.images,
                excerpts: search.overview.as_ref(),
                tab: &search.kind,
                saved: self.saved,
                more: search.next_form.is_some(),
                page: search.page,
                searching: search.waiting > 0,
                web: self.settings.web_search && !self.is_offline(),
            });
        }
        if let Some(path) = file_path(tab.url()) {
            return local_file_html(&path);
        }
        let notice = tab.notice.as_deref();
        match tab.url().strip_prefix("opensearch://").unwrap_or_default() {
            "home" => self.home_html(tab.route),
            "welcome" => search_page::render_welcome_html(
                self.settings.tor_for_new_tabs,
                &self.settings.security,
                self.is_offline(),
            ),
            "vault" => search_page::render_vault_html(
                self.paths.vault.exists(),
                self.vault.is_some(),
                self.device_secret.is_some(),
                self.saved,
                notice,
            ),
            "index" => {
                let recent = recent_pages(&self.library.read().unwrap());
                search_page::render_index_html(self.saved, &self.crawl_address, &self.folder, &recent, notice)
            }
            "erased" => pages::erased::erased(self.wipe_result.as_deref().unwrap_or_default()),
            other => self.feature_page(other.split('?').next().unwrap_or_default()).unwrap_or_else(|| search_page::page_shell(
                "No such page",
                r#"<h1>There is no such page</h1><div class="actions"><button class="primary" data-send="home">Go to the home page</button></div>"#,
            )),
        }
    }

    pub(crate) fn home_html(&self, route: Route) -> String {
        let library = self.library.read().unwrap();
        search_page::render_home_html(&HomeView {
            saved: self.saved,
            words: &library.words("", SUGGESTED_WORDS),
            route: if self.is_offline() {
                search_page::Route::Offline
            } else {
                shown_route(route)
            },
            vault: self.vault_state(),
            recent: &recent_pages(&library),
            places: &self.places(),
            stopped: self.filters.stopped(),
            most_stopped: &self.filters.most_stopped(MOST_STOPPED),
            web_search: self.settings.web_search,
        })
    }

    /// The user's bookmarks, then the websites they opened last, each once.
    fn places(&self) -> Vec<SavedPage> {
        let bookmarks = self.private.bookmarks.search("").into_iter().map(|b| (b.title.as_str(), b.url.as_str()));
        let visits = self.private.history.iter().rev().map(|v| ("", v.url.as_str()));
        let mut hosts = std::collections::HashSet::new();
        bookmarks
            .chain(visits)
            .filter_map(|(title, url)| {
                let host = crate::tabs::host_of(url)?;
                (hosts.insert(host.clone()) || !title.is_empty()).then(|| {
                    let name = host.trim_start_matches("www.").to_string();
                    // A website that was only opened is offered as its first page.
                    let first = url::Url::parse(url).ok().and_then(|u| u.join("/").ok());
                    match first {
                        Some(first) if title.is_empty() => SavedPage { title: name, url: first.into() },
                        _ => SavedPage { title: if title.is_empty() { name } else { title.to_string() }, url: url.to_string() },
                    }
                })
            })
            .take(search_page::PLACES)
            .collect()
    }
}

fn recent_pages(library: &crate::library::Library) -> Vec<SavedPage> {
    let recent = library.recent().into_iter().take(RECENT_PAGES);
    recent.map(|d| SavedPage { title: d.title.clone(), url: d.url.clone() }).collect()
}

fn shown_route(route: Route) -> search_page::Route {
    match route {
        Route::Direct => search_page::Route::Direct,
        Route::Tor => search_page::Route::Tor,
        Route::Vpn => search_page::Route::Vpn,
        Route::Mixnet => search_page::Route::Mixnet,
    }
}

fn local_file_html(path: &str) -> String {
    let shown = format!("file://{path}");
    if let Some((_, text)) = crate::saving::read_document(std::path::Path::new(path)) {
        return search_page::render_local_file_html(&shown, &text);
    }
    match std::fs::read(path) {
        Ok(bytes) => search_page::render_local_file_html(&shown, &String::from_utf8_lossy(&bytes)),
        Err(e) => search_page::render_local_file_html(&shown, &format!("This file could not be read: {e}")),
    }
}

impl OpenSearchApp {
    /// Gives the window its fonts and colours. Call before its first frame.
    pub fn dress(&mut self, ctx: &egui::Context) {
        self.start_engine();
        chrome_ui::install(ctx);
        crate::reached("window made");
    }
}

impl eframe::App for OpenSearchApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.tick(ctx);
        for command in chrome_ui::draw(ctx, &self.view()) {
            self.command(&command);
            ctx.request_repaint();
        }
        let fill = ctx.style().visuals.panel_fill;
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(fill))
            .show(ctx, |_| {});
        let area = chrome_ui::page_area(ctx, self.tab().is_website());
        self.show_page(ctx, frame, area);
    }
}
