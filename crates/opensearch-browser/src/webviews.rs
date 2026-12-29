//! The WebViews behind the tabs. Each tab has one for the browser's own pages and, once it opens
//! a website, a second one for websites, which has no way to send the browser commands.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use eframe::egui;
use opensearch_identity::age::{AgeQuestion, Offer};
use opensearch_guard::rules::Permission;
use opensearch_net::{FingerprintShield, IsolatedListener, ProxyPort, SecurityLevel};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{PageLoadEvent, ProxyConfig, ProxyEndpoint, Rect, WebContext, WebView, WebViewBuilder};

use crate::filters::Filters;
use crate::tabs::{host_of, is_web_url, Route};
#[cfg(windows)]
use crate::webview_args::browser_args;

/// Something a WebView reports. Handlers cannot touch the app, so they queue these.
pub enum WebEvent {
    /// A command from one of the browser's own pages, still carrying its secret.
    Command(String),
    Started { tab: u64 },
    Finished { tab: u64 },
    Title { tab: u64, title: String },
    Downloaded { url: String, path: Option<PathBuf>, success: bool },
    /// A link that asks for a tab of its own.
    NewTab { from: u64, url: String },
    /// The page tried to go to `url`, which was stopped for the reason given.
    Stopped { tab: u64, url: String, reason: Stop },
    /// A browser shortcut pressed while a page had the keyboard.
    Shortcut(&'static str),
    /// A website asks to use something, and waits for the answer.
    Permission { tab: u64, url: String, permission: Permission, answer: Answer },
    /// The page at `url` asks for a passkey. The message is the page's own and not to be trusted.
    Passkey { tab: u64, url: String, message: String },
    /// The page tried to open a link that asks for a proof of age, or offers some.
    AgeLink { tab: u64, url: String },
}

pub type Answer = Box<dyn FnOnce(bool)>;

pub enum Stop {
    Offline,
    Blocked,
    Insecure,
    /// It belongs to another site, which must open in that site's own container.
    OtherSite,
}

/// A set of cookies and storage with its own way to the internet. Tabs with the same site and
/// route share one, so that opening a link in a new tab does not sign the user out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ContainerKey {
    pub route: Route,
    pub name: String,
}

impl ContainerKey {
    /// The site this container is for. Tor containers have their tab's number after it.
    fn site(&self) -> &str {
        self.name.split('#').next().unwrap_or_default()
    }
}

struct Container {
    folder: PathBuf,
    port: Port,
}

/// Keeps the container's proxy port open.
pub enum Port {
    Proxy(ProxyPort),
    Tor(IsolatedListener),
}

impl Port {
    pub(crate) fn number(&self) -> u16 {
        match self {
            Port::Proxy(port) => port.port(),
            Port::Tor(port) => port.port(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pane {
    Own,
    Web,
}

/// Left, top, width and height within the window.
pub type Area = (f64, f64, f64, f64);

fn rect((x, y, width, height): Area) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(width, height).into() }
}

struct Pagelet {
    webview: WebView,
    _context: WebContext,
    container: ContainerKey,
    level: SecurityLevel,
    bounds: Area,
    shown: bool,
}

/// What every website WebView checks before it goes anywhere.
#[derive(Clone)]
pub struct NavigationRules {
    pub offline: Arc<AtomicBool>,
    pub strict_sites: Arc<AtomicBool>,
    pub filters: Arc<Filters>,
    /// Hosts the user agreed to visit without encryption, in this run.
    pub insecure_hosts: Arc<Mutex<HashSet<String>>>,
}

impl NavigationRules {
    fn stops(&self, container_site: &str, url: &str) -> Option<Stop> {
        if !is_web_url(url) {
            return None;
        }
        if self.offline.load(Ordering::Relaxed) {
            return Some(Stop::Offline);
        }
        if self.filters.blocks_page(url) {
            return Some(Stop::Blocked);
        }
        let host = host_of(url).unwrap_or_default();
        if url.starts_with("http://") && !self.insecure_hosts.lock().unwrap().contains(&host) {
            return Some(Stop::Insecure);
        }
        let other_site = !container_site.is_empty() && opensearch_guard::site_of(url) != container_site;
        (self.strict_sites.load(Ordering::Relaxed) && other_site).then_some(Stop::OtherSite)
    }
}

pub struct WebViews {
    panes: HashMap<(u64, Pane), Pagelet>,
    containers: HashMap<ContainerKey, Container>,
    scripts: Vec<String>,
    session: PathBuf,
    folders_made: u64,
    events: Sender<WebEvent>,
    rules: NavigationRules,
}

impl WebViews {
    /// `scripts` run in every website before its own.
    pub fn new(scripts: Vec<String>, session: PathBuf, events: Sender<WebEvent>, rules: NavigationRules) -> Self {
        Self { panes: HashMap::new(), containers: HashMap::new(), scripts, session, folders_made: 0, events, rules }
    }

    /// Whether the pane must be made, or made again because its container or level changed.
    pub fn is_missing(&self, tab: u64, pane: Pane, container: &ContainerKey, level: SecurityLevel) -> bool {
        self.panes
            .get(&(tab, pane))
            .is_none_or(|p| p.container != *container || p.level != level)
    }

    pub fn has_container(&self, key: &ContainerKey) -> bool {
        self.containers.contains_key(key)
    }

    pub fn port(&self, key: &ContainerKey) -> Option<u16> {
        self.containers.get(key).map(|c| c.port.number())
    }

    pub fn add_container(&mut self, key: ContainerKey, port: Port) {
        self.folders_made += 1;
        let folder = self.session.join(format!("site_{}", self.folders_made));
        let _ = std::fs::create_dir_all(&folder);
        self.containers.insert(key, Container { folder, port });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        tab: u64,
        pane: Pane,
        key: &ContainerKey,
        level: SecurityLevel,
        bounds: Area,
    ) -> Result<(), String> {
        self.panes.remove(&(tab, pane));
        let container = self.containers.get(key).ok_or("The page has no connection to use.")?;
        let port = container.port.number();
        let mut context = WebContext::new(Some(container.folder.clone()));

        // Shown until the page has loaded, so it is the window's own colour.
        let [r, g, b, a] = ctx.style().visuals.panel_fill.to_array();
        let mut builder = WebViewBuilder::with_web_context(&mut context)
            .with_background_color((r, g, b, a))
            .with_bounds(rect(bounds))
            .with_visible(false)
            .with_proxy_config(ProxyConfig::Socks5(ProxyEndpoint {
                host: "127.0.0.1".to_string(),
                port: port.to_string(),
            }));
        #[cfg(windows)]
        {
            use wry::WebViewBuilderExtWindows;
            builder = builder.with_additional_browser_args(browser_args(port));
        }
        let repaint = ctx.clone();
        let events = self.events.clone();
        let send = move |event: WebEvent| {
            let _ = events.send(event);
            repaint.request_repaint();
        };
        builder = match pane {
            Pane::Own => own_page_handlers(builder, tab, send.clone()),
            Pane::Web => {
                let seed = tab as u32;
                builder = builder.with_initialization_script(
                    &FingerprintShield::preload_hardening_js_with_level(seed, level),
                );
                for script in &self.scripts {
                    builder = builder.with_initialization_script(script);
                }
                website_handlers(builder, tab, key.site().to_string(), self.rules.clone(), send.clone())
            }
        };

        let webview = builder
            .build_as_child(frame)
            .map_err(|e| format!("The page could not be shown: {e}"))?;
        #[cfg(windows)]
        {
            use crate::webview_windows::{ask_for_permissions, block_requests, forward_shortcuts, hear_passkeys};
            let added = forward_shortcuts(&webview, send.clone()).and_then(|()| match pane {
                Pane::Own => Ok(()),
                Pane::Web => block_requests(&webview, Arc::clone(&self.rules.filters))
                    .and_then(|()| ask_for_permissions(&webview, tab, send.clone()))
                    .and_then(|()| hear_passkeys(&webview, tab, send)),
            });
            // Without these a website could show ads or use the camera unasked.
            added.map_err(|e| format!("The page could not be protected, so it was not opened: {e}"))?;
        }
        #[cfg(target_os = "linux")]
        if matches!(pane, Pane::Web) {
            hear_passkeys(&webview, tab, send);
        }
        self.panes.insert(
            (tab, pane),
            Pagelet { webview, _context: context, container: key.clone(), level, bounds, shown: false },
        );
        Ok(())
    }

    pub fn get(&self, tab: u64, pane: Pane) -> Option<&WebView> {
        self.panes.get(&(tab, pane)).map(|p| &p.webview)
    }

    /// Shows one pane at `bounds` and hides the rest, touching only what has changed.
    pub fn show_only(&mut self, tab: u64, pane: Pane, bounds: Area) {
        for (key, pagelet) in &mut self.panes {
            let wanted = *key == (tab, pane);
            let appears = wanted && !pagelet.shown;
            if pagelet.shown != wanted {
                let _ = pagelet.webview.set_visible(wanted);
                pagelet.shown = wanted;
                rest_or_wake(&pagelet.webview, wanted);
            }
            // A new size does not always reach a page that is hidden.
            if wanted && (appears || pagelet.bounds != bounds) {
                let _ = pagelet.webview.set_bounds(rect(bounds));
                pagelet.bounds = bounds;
            }
        }
    }

    pub fn close_tab(&mut self, tab: u64) {
        self.panes.retain(|(id, _), _| *id != tab);
        // A Tor container belongs to one tab and is not used again.
        let used: HashSet<&ContainerKey> = self.panes.values().map(|p| &p.container).collect();
        let unused: Vec<ContainerKey> = self
            .containers
            .keys()
            .filter(|key| key.route == Route::Tor && !used.contains(key))
            .cloned()
            .collect();
        for key in unused {
            if let Some(container) = self.containers.remove(&key) {
                let _ = std::fs::remove_dir_all(&container.folder);
            }
        }
    }

    /// Closes every page and deletes all website data. Returns what could not be deleted yet.
    pub fn clear(&mut self) -> Vec<PathBuf> {
        for pagelet in self.panes.values() {
            let _ = pagelet.webview.clear_all_browsing_data();
        }
        self.panes.clear();
        #[cfg(windows)]
        crate::windows_connections::end_web_processes(std::time::Duration::from_secs(1));
        self.containers
            .drain()
            .map(|(_, container)| container.folder)
            .filter(|folder| !delete_folder(folder))
            .collect()
    }
}

#[cfg(target_os = "linux")]
fn hear_passkeys(webview: &WebView, tab: u64, send: impl Fn(WebEvent) + 'static) {
    use webkit2gtk::{UserContentManagerExt, WebViewExt};
    use wry::WebViewExtUnix;
    const NAME: &str = "passkeys";
    let webview = webview.webview();
    let Some(manager) = webview.user_content_manager() else { return };
    // A weak reference, because the WebView owns the manager.
    let page = gtk::glib::object::ObjectExt::downgrade(&webview);
    manager.connect_script_message_received(Some(NAME), move |_, said| {
        let url = page.upgrade().and_then(|w| w.uri());
        if let (Some(url), Some(message)) = (url, said.js_value()) {
            send(WebEvent::Passkey { tab, url: url.to_string(), message: message.to_string() });
        }
    });
    manager.register_script_message_handler(NAME);
}

/// Deletes `folder`, trying again for a moment because Windows frees the files of a process a
/// little after it ends. Returns whether it is gone.
pub(crate) fn delete_folder(folder: &std::path::Path) -> bool {
    for _ in 0..20 {
        if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

/// Lets a hidden page use less memory.
fn rest_or_wake(webview: &WebView, shown: bool) {
    #[cfg(windows)]
    {
        use wry::{MemoryUsageLevel, WebViewExtWindows};
        let level = if shown { MemoryUsageLevel::Normal } else { MemoryUsageLevel::Low };
        let _ = webview.set_memory_usage_level(level);
    }
    #[cfg(not(windows))]
    let _ = (webview, shown);
}

fn own_page_handlers<'a>(
    builder: WebViewBuilder<'a>,
    tab: u64,
    send: impl Fn(WebEvent) + Clone + 'static,
) -> WebViewBuilder<'a> {
    let finished = send.clone();
    builder
        .with_ipc_handler(move |request| send(WebEvent::Command(request.body().clone())))
        // Links on these pages are sent as commands. Nothing may replace the page itself.
        .with_navigation_handler(|url| !is_web_url(&url) && !url.starts_with("file:"))
        .with_new_window_req_handler(|_| false)
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, PageLoadEvent::Finished) {
                finished(WebEvent::Finished { tab });
            }
        })
}

fn website_handlers<'a>(
    builder: WebViewBuilder<'a>,
    tab: u64,
    site: String,
    rules: NavigationRules,
    send: impl Fn(WebEvent) + Clone + 'static,
) -> WebViewBuilder<'a> {
    let (stopped, opened, titled, saved, loaded) = (send.clone(), send.clone(), send.clone(), send.clone(), send);
    builder
        .with_navigation_handler(move |url| match rules.stops(&site, &url) {
            Some(reason) => {
                stopped(WebEvent::Stopped { tab, url, reason });
                false
            }
            None if Offer::is_link(&url) && !is_web_url(&url) || AgeQuestion::is_link(&url) => {
                stopped(WebEvent::AgeLink { tab, url });
                false
            }
            None => is_web_url(&url) || url.starts_with("about:") || url.starts_with("blob:"),
        })
        .with_new_window_req_handler(move |url| {
            if AgeQuestion::is_link(&url) {
                opened(WebEvent::AgeLink { tab, url });
            } else if is_web_url(&url) {
                opened(WebEvent::NewTab { from: tab, url });
            }
            false
        })
        .with_download_started_handler(|_, path| {
            if path.parent().is_none_or(|folder| folder.as_os_str().is_empty()) {
                *path = crate::paths::downloads_folder().join(&*path);
            }
            true
        })
        .with_download_completed_handler(move |url, path, success| saved(WebEvent::Downloaded { url, path, success }))
        .with_document_title_changed_handler(move |title| titled(WebEvent::Title { tab, title }))
        .with_on_page_load_handler(move |event, _| {
            loaded(match event {
                PageLoadEvent::Started => WebEvent::Started { tab },
                PageLoadEvent::Finished => WebEvent::Finished { tab },
            })
        })
}
