//! Connects the window to the application: what `chrome_ui` shows, what its commands do, and the
//! page viewport. Drawing is in `chrome_ui.rs`; state and behaviour live in `app.rs`.

use eframe::egui;
use opensearch_ipc::TabRoutingMode;
use opensearch_net::{SecurityLevel, TorStatus};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::Rect;

pub use crate::app::{letterbox_bounds, OpenSearchApp};
use crate::chrome_ui::{self, ChromeView, TabView};
use crate::ipc_guard::seal_page;
use crate::search_page::{
    render_home_html, render_index_html, render_local_file_html, render_serp_html,
    render_vault_html, render_welcome_html, HomeView, ResultsView, Route, SavedPage, VaultState,
};

impl OpenSearchApp {
    fn view(&self) -> ChromeView {
        let tab = &self.broker.tabs[self.broker.active_tab];
        let tor = self.tor_proxy.as_ref().map(|t| t.status());
        ChromeView {
            tabs: self
                .broker
                .tabs
                .iter()
                .map(|t| TabView {
                    id: t.id,
                    title: t.title.clone(),
                    route: if t.routing == TabRoutingMode::TorIsolated { Route::Tor } else { Route::Direct },
                    loading: false,
                })
                .collect(),
            active: self.broker.active_tab,
            can_back: tab.history_pos > 0,
            can_forward: tab.history_pos + 1 < tab.history.len(),
            address: self.omnibox.clone(),
            offline: self.is_offline_locked(),
            tor_progress: match tor {
                Some(TorStatus::Bootstrapping(done)) => Some(done),
                _ => None,
            },
            security: self.security_level.label().to_ascii_lowercase(),
            letterbox: self.letterbox_enabled,
            web_search: self.web_fallback_enabled,
            tor_for_new_tabs: self.tor_default,
            saved: self.broker.index.read().unwrap().docs.len(),
            error: self.ui_error.clone(),
            alert: None,
            prompt: None,
            website: tab.url.starts_with("http"),
            bookmarked: false,
            vpn: false,
            status: match tor {
                Some(TorStatus::Error(e)) => format!("Tor could not connect: {e}"),
                _ => self.status_line.clone(),
            },
        }
    }

    fn open_new_tab(&mut self, tor: bool) {
        let route = if tor {
            if let Some(ref proxy) = self.tor_proxy {
                proxy.trigger_bootstrap();
            }
            TabRoutingMode::TorIsolated
        } else {
            TabRoutingMode::DirectShielded
        };
        self.broker.open_tab(route, tor);
        self.go_home();
    }

    fn run(&mut self, command: &str) {
        let (name, value) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "new_tab" => self.open_new_tab(self.tor_default || value == "tor"),
            "switch_tab" => {
                if let Some(at) = self.broker.tabs.iter().position(|t| t.id.to_string() == value) {
                    self.broker.active_tab = at;
                    let url = self.broker.tabs[at].url.clone();
                    self.restore_url(&url);
                }
            }
            "close_tab" => {
                if let (Ok(id), true) = (value.parse(), self.broker.tabs.len() > 1) {
                    self.tab_webviews.remove(&id);
                    self.broker.close_tab(id);
                    let url = self.broker.tabs[self.broker.active_tab].url.clone();
                    self.restore_url(&url);
                }
            }
            "back" => self.navigate_back(),
            "forward" => self.navigate_forward(),
            "reload" => {
                if let Some(tab) = self.active_webview() {
                    let _ = tab.evaluate_script("location.reload()");
                }
            }
            "focus_chrome" => {
                if let Some(tab) = self.active_webview() {
                    let _ = tab.focus_parent();
                }
            }
            "go" => self.submit_input(value),
            "letterbox" => self.letterbox_enabled = value == "on",
            "web_search" => self.web_fallback_enabled = value == "on",
            "tor_default" => {
                self.tor_default = value == "on";
                if let (true, Some(proxy)) = (self.tor_default, &self.tor_proxy) {
                    proxy.trigger_bootstrap();
                }
            }
            "dismiss" => self.ui_error = None,
            // The rest are the commands internal pages send too.
            _ => {
                let _ = self.ipc_tx.send(format!("{}{command}", self.ipc_token));
            }
        }
    }

    fn active_webview(&self) -> Option<&wry::WebView> {
        let id = self.broker.tabs[self.broker.active_tab].id;
        self.tab_webviews.get(&id).map(|t| &t.webview)
    }
}

impl eframe::App for OpenSearchApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.theme_applied {
            chrome_ui::install(ctx);
            self.theme_applied = true;
        }

        for command in chrome_ui::draw(ctx, &self.view()) {
            self.run(&command);
            ctx.request_repaint();
        }
        self.process_ipc_messages();
        self.process_bg_search(ctx);
        self.process_bg_images(ctx);

        // Main Viewport: Per-Tab Isolated WebView2 with Optional 200x100px Letterboxing
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(ctx.style().visuals.panel_fill))
            .show(ctx, |_ui| {
                let avail = ctx.available_rect();
                let active_tab = &self.broker.tabs[self.broker.active_tab];
                let active_tab_id = active_tab.id;
                let active_routing = active_tab.routing;
                let active_url = active_tab.url.clone();
                let is_external_http =
                    active_url.starts_with("http://") || active_url.starts_with("https://");

                let (bx, by, bw, bh) = letterbox_bounds(
                    avail.min.x,
                    avail.min.y,
                    avail.width(),
                    avail.height(),
                    self.letterbox_enabled && is_external_http,
                );
                let bounds = Rect {
                    position: LogicalPosition::new(bx, by).into(),
                    size: LogicalSize::new(bw, bh).into(),
                };

                self.ensure_tab_webview(ctx, frame, active_tab_id, active_routing, bounds);

                let offline_locked = self.is_offline_locked();
                let state_key = format!(
                    "rev:{}:{}:{}:{}:{}:{}",
                    self.bg_search_pending,
                    self.render_rev,
                    self.security_level.label(),
                    offline_locked,
                    active_tab_id,
                    active_url
                );

                // Hide all inactive tab WebViews
                for (&tid, twv) in self.tab_webviews.iter() {
                    if tid != active_tab_id {
                        let _ = twv.webview.set_visible(false);
                    }
                }

                let home_or_serp_html = if active_url == "opensearch://welcome" {
                    Some(render_welcome_html(
                        self.tor_default,
                        self.security_level.label(),
                        offline_locked,
                    ))
                } else if active_url == "opensearch://vault" {
                    let count = self.broker.index.read().unwrap().docs.len();
                    Some(render_vault_html(
                        self.vault_path.exists(),
                        self.vault_unlocked,
                        self.device_secret.is_some(),
                        count,
                        self.panel_notice.as_deref(),
                    ))
                } else if active_url == "opensearch://index" {
                    let count = self.broker.index.read().unwrap().docs.len();
                    Some(render_index_html(
                        count,
                        &self.crawl_url_input,
                        &self.folder_input,
                        self.panel_notice.as_deref(),
                    ))
                } else if active_url == "opensearch://home" {
                    let idx = self.broker.index.read().unwrap();
                    let count = idx.docs.len();
                    let terms = idx.autocomplete("", 60);
                    let recent: Vec<SavedPage> = idx
                        .docs
                        .iter()
                        .rev()
                        .take(6)
                        .map(|d| SavedPage { title: d.title.clone(), url: d.url.clone() })
                        .collect();
                    Some(render_home_html(&HomeView {
                        saved: count,
                        words: &terms,
                        route: if offline_locked {
                            Route::Offline
                        } else if active_routing == TabRoutingMode::TorIsolated {
                            Route::Tor
                        } else {
                            Route::Direct
                        },
                        vault: if self.vault_unlocked {
                            VaultState::Open
                        } else if self.vault_path.exists() {
                            VaultState::Locked
                        } else {
                            VaultState::Missing
                        },
                        recent: &recent,
                    }))
                } else if let Some(q) = active_url.strip_prefix("opensearch://search?q=") {
                    let count = self.broker.index.read().unwrap().docs.len();
                    self.last_serp.as_ref().map(|serp| {
                        render_serp_html(&ResultsView {
                            query: q,
                            response: serp,
                            images: &self.last_images,
                            excerpts: self.last_overview.as_ref(),
                            tab: &self.serp_tab,
                            saved: count,
                            more: self.ddg_next_form.is_some(),
                            page: self.serp_page,
                            searching: self.bg_search_pending,
                            web: self.web_fallback_enabled && !offline_locked,
                        })
                    })
                } else if let Some(file_path) = active_url.strip_prefix("file://") {
                    let content = std::fs::read_to_string(file_path)
                        .unwrap_or_else(|e| format!("Could not read file: {e}"));
                    Some(render_local_file_html(&active_url, &content))
                } else if self.security_level == SecurityLevel::Safest && is_external_http {
                    self.safest_html_cache.get(&active_url).cloned()
                } else {
                    None
                };

                if let Some(twv) = self.tab_webviews.get_mut(&active_tab_id) {
                    let _ = twv.webview.set_bounds(bounds);
                    let _ = twv.webview.set_visible(true);

                    if twv.rendered_state_key != state_key {
                        if let Some(html) = home_or_serp_html {
                            let _ = twv.webview.load_html(&seal_page(&html, &self.ipc_token));
                        } else {
                            let _ = twv.webview.load_url(&active_url);
                        }
                        twv.rendered_state_key = state_key;
                    }
                }
            });
    }
}
