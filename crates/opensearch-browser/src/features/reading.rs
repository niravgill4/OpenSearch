//! Remembering what was read: history, the text of pages, their earlier versions, the reading
//! view with its highlights, and warnings about the page.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use opensearch_docs::reader::{extract_article, Highlight};
use opensearch_guard::scams::{check_page, Alert, HtmlHints};
use opensearch_index::DocumentInput;
use serde::Deserialize;

use crate::app::{now, Job, OpenSearchApp};
use crate::pages::memory;
use crate::private_data::Visit;
use crate::tabs::{host_of, Route};
use crate::webviews::Pane;

const HISTORY_KEPT: usize = 20_000;
/// Pages often fill in their text after they have loaded.
const SETTLING: Duration = Duration::from_millis(1500);
/// Shorter pages are menus, errors and sign-in forms.
const WORTH_REMEMBERING: usize = 400;

/// What a page says about itself. The page may have forged any of it.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct PageRead {
    pub url: String,
    pub title: String,
    pub text: String,
    pub html: String,
    pub signals: String,
    hints: Hints,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Hints {
    password: bool,
    card: bool,
    ticked: Vec<String>,
    actions: Vec<String>,
}

/// Reads the current page. `__SIGNALS__` is the name the site report's counter goes by.
const READ_PAGE: &str = r#"(() => {
  const cut = (s, n) => String(s || '').slice(0, n);
  const inputs = [...document.querySelectorAll('input')].slice(0, 500);
  let signals = '';
  try { signals = window['__SIGNALS__'](); } catch {}
  return JSON.stringify({
    url: location.href,
    title: cut(document.title, 500),
    text: cut(document.body && document.body.innerText, 400000),
    html: cut(document.documentElement.outerHTML, 4000000),
    signals: cut(signals, 100000),
    hints: {
      password: inputs.some((i) => i.type === 'password'),
      card: inputs.some((i) => /\bcc-|card.?num|cvc|cvv/i.test(i.autocomplete + ' ' + i.name + ' ' + i.id)),
      ticked: inputs.filter((i) => i.type === 'checkbox' && i.defaultChecked)
        .map((i) => cut(i.labels && i.labels[0] && i.labels[0].innerText, 300)).slice(0, 50),
      actions: [...document.forms].map((f) => { try { return new URL(f.action, location).hostname; } catch { return ''; } }).slice(0, 50),
    },
  });
})()"#;

impl OpenSearchApp {
    /// Reads the website in `tab`, then runs `then`. A page that has been left is not reported.
    pub(crate) fn read_page(
        &mut self,
        tab: u64,
        then: impl FnOnce(&mut Self, PageRead) + Send + 'static,
    ) {
        let Some(visit) = self.tab_by_id(tab).filter(|t| t.is_website()).map(|t| t.visit) else {
            return;
        };
        let report = self.reporter();
        let script = READ_PAGE.replace("__SIGNALS__", &self.signals_name);
        let Some(webview) = self.webviews.get(tab, Pane::Web) else {
            return;
        };
        let then = std::sync::Mutex::new(Some(then));
        let _ = webview.evaluate_script_with_callback(&script, move |answer| {
            // The answer is a JSON string that holds the page as JSON.
            let page = serde_json::from_str::<String>(&answer)
                .ok()
                .and_then(|page| serde_json::from_str::<PageRead>(&page).ok());
            let then = then.lock().unwrap_or_else(PoisonError::into_inner).take();
            let (Some(page), Some(then)) = (page, then) else {
                return;
            };
            report(Box::new(move |app: &mut Self| {
                if app.tab_by_id(tab).is_some_and(|t| t.visit == visit) {
                    then(app, page);
                }
            }));
        });
    }

    /// Called when a website has loaded or changed its address.
    pub(crate) fn visited(&mut self, id: u64) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == id).filter(|t| t.is_website() && t.html.is_none()) else {
            return;
        };
        let (url, title, visit) = (tab.url().to_string(), tab.title().to_string(), tab.visit);
        // Tor tabs leave no trace.
        if tab.route != Route::Tor && self.private.forget.should_remember(&url, &title).remember {
            match self.private.history.last_mut() {
                Some(last) if last.url == url => last.title = title,
                _ => self.private.history.push(Visit { url, title, time: now() }),
            }
            let extra = self.private.history.len().saturating_sub(HISTORY_KEPT);
            self.private.history.drain(..extra);
            self.changed();
        }
        self.spawn(async move {
            tokio::time::sleep(SETTLING).await;
            Box::new(move |app: &mut Self| {
                if app.tab_by_id(id).is_some_and(|t| t.visit == visit && !t.loading) {
                    app.read_page(id, move |app, page| app.look_over(id, page));
                }
            }) as Job
        });
    }

    /// Looks for signs of a scam, offers a saved sign-in, and remembers the page's text if the
    /// user wants that.
    fn look_over(&mut self, id: u64, page: PageRead) {
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        let (address, visit, route) = (tab.url().to_string(), tab.visit, tab.route);
        let decision = self.private.forget.should_remember(&address, &page.title);
        let remember = self.settings.remember_pages
            && route != Route::Tor
            && decision.remember
            && !page.hints.password
            && page.text.len() >= WORTH_REMEMBERING;
        if remember {
            self.keep(document(&address, &page), "");
            self.private.versions.record(&address, &page.text, now());
        }
        if page.hints.password {
            self.offer_sign_in(id);
        }
        self.run_addons(id, &address, &page.text);
        self.spawn_blocking(move || {
            let hints = HtmlHints {
                has_password_field: page.hints.password,
                has_card_field: page.hints.card,
                prechecked_labels: page.hints.ticked.into_iter().filter(|l| !l.is_empty()).collect(),
                form_action_hosts: page.hints.actions.into_iter().filter(|h| !h.is_empty()).collect(),
            };
            let alerts = check_page(&address, &page.title, &page.text, &hints);
            Box::new(move |app| {
                if let Some(tab) = app.tab_by_id(id).filter(|t| t.visit == visit) {
                    tab.warn(alerts);
                }
            })
        });
    }

    /// Adds one document to the library in the background, then says `message`.
    fn keep(&mut self, document: DocumentInput, message: &str) {
        let (tab, epoch, message) = (self.tab().id, self.vault_epoch, message.to_string());
        let library = Arc::clone(&self.library);
        self.spawn_blocking(move || {
            library.write().unwrap_or_else(PoisonError::into_inner).add_all(vec![document]);
            Box::new(move |app| app.documents_added(tab, epoch, message))
        });
    }

    pub(super) fn reading_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "save_page" => self.read_page(id, |app, page| {
                let address = app.tab().url().to_string();
                app.private.versions.record(&address, &page.text, now());
                app.keep(document(&address, &page), "Saved to your library.");
            }),
            "reader" => self.toggle_reader(),
            "highlight" => self.highlight(value),
            "unhighlight" => {
                let address = self.tab().url().to_string();
                self.private.highlights.retain(|h| h.url != address || h.created.to_string() != value);
                self.changed();
                self.redraw_reader();
            }
            "versions" => {
                let address = self.tab().url().to_string();
                self.open_page("versions", &[("url", &address)]);
            }
            "page_alerts" => {
                let page = memory::alerts(&self.tab().alerts);
                self.tab_mut().show_instead(page);
            }
            "leave_view" => self.tab_mut().show_website(),
            "find_memory" => self.open_page("memory", &[("find", value)]),
            "forget" => self.forget(value),
            "never_remember" => {
                if self.private.forget.never_remember(value) {
                    let site = opensearch_guard::site_of(value);
                    self.forget(&format!("site:{site}"));
                } else {
                    self.tell(id, "That is not a website address.");
                }
            }
            "stop_forgetting" => {
                self.private.forget.never.remove(value);
                self.changed();
                self.redraw_own_pages();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn reading_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        Some(match name {
            "memory" => memory::memory(&memory::MemoryView {
                visits: &self.private.history,
                find: &self.page_argument("find").unwrap_or_default(),
                remember_pages: self.settings.remember_pages,
                never: &self.private.forget.never,
                kept: self.vault.is_some(),
                now: now(),
                notice,
            }),
            "versions" => {
                let url = self.page_argument("url").unwrap_or_default();
                let list = self.private.versions.list(&url);
                let chosen = self
                    .page_argument("at")
                    .and_then(|at| at.parse::<usize>().ok())
                    .unwrap_or(list.len().saturating_sub(1));
                let text = |at: usize| self.private.versions.text(&url, at).unwrap_or_default();
                let before = chosen.checked_sub(1).map(text);
                memory::versions(&url, &list, chosen, before.as_deref(), &text(chosen))
            }
            _ => return None,
        })
    }

    /// Forgets `page:<address>`, `site:<name>`, `hour`, `day` or `all`, everywhere it is kept.
    fn forget(&mut self, what: &str) {
        let since = match what {
            "hour" => Some(now().saturating_sub(3600)),
            "day" => Some(now().saturating_sub(86_400)),
            "all" => Some(0),
            _ => None,
        };
        let matches = |url: &str, time: u64| match (since, what.split_once(':')) {
            (Some(since), _) => time >= since,
            (_, Some(("page", page))) => url == page,
            (_, Some(("site", site))) => !site.is_empty() && opensearch_guard::site_of(url) == site,
            _ => false,
        };
        let before = self.private.history.len();
        self.private.history.retain(|v| !matches(&v.url, v.time));
        // Files and pages the user added on purpose are not browsing history.
        let texts = self
            .library
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .forget(|d| d.filetype == REMEMBERED && matches(&d.url, d.timestamp_unix));
        self.private.versions.forget_where(matches);
        self.changed();
        // What was forgotten must not wait in the old vault for the next save.
        self.save_vault(false);
        let gone = before - self.private.history.len();
        self.redraw_own_pages();
        self.tell(self.tab().id, memory::forgotten(gone, texts));
    }

    fn toggle_reader(&mut self) {
        if self.tab().article.is_some() {
            self.tab_mut().show_website();
            return;
        }
        let id = self.tab().id;
        self.read_page(id, move |app, page| {
            let Some(visit) = app.tab_by_id(id).map(|t| t.visit) else {
                return;
            };
            app.spawn_blocking(move || {
                let article = extract_article(&page.url, &page.html);
                Box::new(move |app| {
                    let Some(tab) = app.tab_by_id(id).filter(|t| t.visit == visit) else {
                        return;
                    };
                    if article.word_count < 40 {
                        tab.error = Some("There is no article on this page to show.".to_string());
                    } else {
                        tab.article = Some(article);
                        app.redraw_reader();
                    }
                })
            });
        });
    }

    fn redraw_reader(&mut self) {
        let address = self.tab().url().to_string();
        let marks: Vec<Highlight> =
            self.private.highlights.iter().filter(|h| h.url == address).cloned().collect();
        let tab = self.tab_mut();
        if let Some(article) = &tab.article {
            let host = host_of(&address).unwrap_or_default();
            let page = memory::reader(&host, article, &marks);
            tab.show_instead(page);
        }
    }

    fn highlight(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let url = self.tab().url().to_string();
        self.private.highlights.push(Highlight { url, text: text.to_string(), note: None, created: now() });
        self.changed();
        self.redraw_reader();
    }
}

/// Marks documents that were remembered by reading them rather than added by the user.
const REMEMBERED: &str = "page";

fn document(address: &str, page: &PageRead) -> DocumentInput {
    DocumentInput {
        url: address.to_string(),
        domain: host_of(address).unwrap_or_default(),
        title: if page.title.is_empty() { address.to_string() } else { page.title.clone() },
        headings: String::new(),
        anchor_text: String::new(),
        body: page.text.clone(),
        filetype: REMEMBERED.to_string(),
        timestamp_unix: now(),
    }
}

impl crate::tabs::Tab {
    fn warn(&mut self, alerts: Vec<Alert>) {
        use opensearch_guard::Severity;
        let worst = alerts.iter().max_by_key(|a| a.severity).filter(|a| a.severity >= Severity::Medium);
        self.alert = worst.map(|a| a.explanation.clone());
        self.alerts = alerts;
    }
}
