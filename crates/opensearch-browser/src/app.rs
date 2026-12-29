//! Application state and behaviour. The window (`chrome.rs`) and the browser's own pages act
//! only through the string commands handled in [`OpenSearchApp::command`].
//!
//! Slow work runs on other threads and hands back a [`Job`], which the window's thread runs at
//! the start of the next frame. Nothing here waits for the network or the disk.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use opensearch_crawler::FetchedPage;
use opensearch_ai::Embedder;
use opensearch_assist::words::StaticEmbedder;
use opensearch_docs::maps::KeptMap;
use opensearch_guard::receipt::ReceiptLog;
use opensearch_guard::report::signal_script;
use opensearch_guard::rules::{Access, Permission, Setting, SitePermissions};
use opensearch_gecko::MaskedWindow;
use opensearch_identity::age::Offer;
use opensearch_mixnet::Mixnet;
use opensearch_identity::passkeys::page_script;
use opensearch_net::{
    ConnectionEvent, Outcome, Dial, DohResolver, EmbeddedTorProxy, Gate, IsolationPartition, RoutingPolicy, SecurityLevel,
    ShieldedClient, ShieldedSocksProxy, TorStatus,
};
use opensearch_vault::{load_or_create_device_secret, LockedKey, Vault};

use crate::filters::Filters;
use crate::ipc_guard::{new_token, open_message};
use crate::library::Library;
use crate::pages;
use crate::paths::{new_session_folder, Paths};
use crate::features::{
    load_addons, record_connection, source_name, Assistant, Check, Download, Installed, Models, AgeAsk, PasskeyAsk, Records, RECORDS_KEPT,
};
use crate::private_data::PrivateData;
use crate::settings::Settings;
use crate::tabs::{self, host_of, is_web_url, Route, Tab, Typed, HOME};
use crate::webviews::{delete_folder, Answer, ContainerKey, NavigationRules, Pane, Port, Stop, WebEvent, WebViews};

/// Work to do on the window's thread when something slow has finished.
pub type Job = Box<dyn FnOnce(&mut OpenSearchApp) + Send>;

/// How long after a change the vault is written.
const SAVE_AFTER: Duration = Duration::from_secs(45);
const WELCOME: &str = "opensearch://welcome";

/// How long the window shows that a website is being opened before it shows the empty page.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// Where the browser's own pages are kept, one place for each tab on Tor.
fn own_container(route: Route, tab: u64) -> ContainerKey {
    let name = if route == Route::Tor { format!("#{tab}") } else { String::new() };
    ContainerKey { route, name, interpreted: false }
}

/// Snaps a website's area to steps of 200 by 100 pixels, centred, so that sites do not learn the
/// exact size of the window.
pub fn letterbox_bounds(
    min_x: f32,
    min_y: f32,
    width: f32,
    height: f32,
    enabled: bool,
) -> (f64, f64, f64, f64) {
    let w = width.max(200.0);
    let h = height.max(100.0);
    if !enabled {
        return (min_x as f64, min_y as f64, w as f64, h as f64);
    }
    let snapped_w = ((w / 200.0).floor() * 200.0).max(200.0);
    let snapped_h = ((h / 100.0).floor() * 100.0).max(100.0);
    let x = min_x + ((w - snapped_w) * 0.5).max(0.0);
    let y = min_y + ((h - snapped_h) * 0.5).max(0.0);
    (x as f64, y as f64, snapped_w as f64, snapped_h as f64)
}

/// A website's request to use the camera and the like, waiting for the user.
pub(crate) struct Question {
    tab: u64,
    visit: u64,
    url: String,
    permission: Permission,
    pub(crate) text: String,
    answer: Answer,
}

pub struct OpenSearchApp {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) ctx: Option<egui::Context>,
    job_tx: Sender<Job>,
    job_rx: Receiver<Job>,
    web_events: Receiver<WebEvent>,
    connections: Receiver<ConnectionEvent>,
    ipc_token: String,

    pub(crate) paths: Paths,
    pub(crate) session_folder: PathBuf,
    pub(crate) settings: Settings,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: usize,
    next_tab: u64,
    pub(crate) webviews: WebViews,

    pub(crate) direct_proxy: Option<ShieldedSocksProxy>,
    pub(crate) tor_proxy: Option<EmbeddedTorProxy>,
    pub(crate) offline: Arc<AtomicBool>,
    strict_sites: Arc<AtomicBool>,
    insecure_hosts: Arc<Mutex<HashSet<String>>>,
    routed_sites: Arc<Mutex<HashSet<String>>>,
    pub(crate) filters: Arc<Filters>,
    pub(crate) records: Records,
    /// What the site report's counter is called inside websites, different in every run.
    pub(crate) signals_name: String,
    /// What answers to requests for passkeys are called inside websites.
    pub(crate) passkeys_name: String,
    pub(crate) passkey_asks: Vec<PasskeyAsk>,
    /// Windows of Firefox's engine, each with its own way out.
    pub(crate) masked: Vec<(MaskedWindow, Port)>,
    pub(crate) mixnet: Option<Arc<Mixnet>>,
    pub(crate) age_asks: Vec<AgeAsk>,
    /// Proofs of age an issuer offers, waiting for the user.
    pub(crate) age_offer: Option<Offer>,
    /// When the vault was last opened with its passphrase.
    pub(crate) vault_opened_at: Option<Instant>,
    clients: HashMap<String, ShieldedClient>,

    pub(crate) library: Arc<RwLock<Library>>,
    /// How many documents the library holds, counted once per frame at most.
    pub(crate) saved: usize,
    pub(crate) private: PrivateData,
    pub(crate) device_secret: Option<LockedKey>,
    /// The open vault. It holds derived keys only, so the passphrase itself is not kept.
    pub(crate) vault: Option<Arc<Mutex<Vault>>>,
    pub(crate) vault_busy: bool,
    /// Goes up when everything is locked or erased, so that work begun before is dropped.
    pub(crate) vault_epoch: u64,
    /// After erasing everything: the files that could not be deleted.
    pub(crate) wipe_result: Option<Vec<PathBuf>>,
    pub(crate) models: Models,
    pub(crate) assistant: Option<Assistant>,
    pub(crate) addons: Vec<Arc<Installed>>,
    pub(crate) leaks: Vec<Check>,
    pub(crate) downloads: Vec<Download>,
    /// Set to stop listening for a spoken command, while that goes on.
    pub(crate) listening: Option<Arc<AtomicBool>>,
    /// The map being looked at, by its file's name.
    pub(crate) open_map: Option<(String, Arc<Mutex<KeptMap>>)>,
    changed_at: Option<Instant>,
    questions: Vec<Question>,

    /// The last addresses typed on the library page, offered again.
    pub(crate) crawl_address: String,
    pub(crate) folder: String,
    pub(crate) status: String,
    window_title: String,
    /// A tab number whose start page is drawn already, for the next new tab, and its route.
    ready_tab: Option<(u64, Route)>,
    /// When the user last did something, or a page was last loading.
    busy_at: Instant,
    /// Something could not be made ahead of time, so it is not tried again.
    ahead_failed: bool,
    /// Until the first page is there, which the window draws a likeness of meanwhile.
    starting: Option<Starting>,
    counted_at: Option<Instant>,
    /// The tab whose page was told whether the window has the keyboard, and what it was told.
    told_away: Option<(u64, bool)>,
}

struct Starting {
    began: Instant,
    #[cfg(windows)]
    engine: Option<crate::engine_windows::Engine>,
    #[cfg(windows)]
    thread: Option<crate::engine_thread::Engine>,
    seen: std::cell::Cell<Instant>,
}

impl Starting {
    /// Whether making a page now would make the window stand still for long.
    fn is_waiting(&self) -> bool {
        #[cfg(windows)]
        let ready = self.engine.as_ref().is_none_or(crate::engine_windows::Engine::is_ready)
            && self.thread.as_ref().is_none_or(crate::engine_thread::Engine::is_ready);
        #[cfg(not(windows))]
        let ready = true;
        !ready && self.began.elapsed() < LONGEST_WAIT
    }
}

impl Default for OpenSearchApp {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenSearchApp {
    pub fn new() -> Self {
        Self::with_paths(Paths::locate())
    }

    pub(crate) fn with_paths(paths: Paths) -> Self {
        let runtime = tokio::runtime::Runtime::new().expect("the system can start threads");
        let settings = Settings::load(&paths.settings);
        let session_folder = new_session_folder();

        let addons = load_addons(&paths.addons());
        let filters = Arc::new(Filters::with_lists(&paths.filters));
        let offline = Arc::new(AtomicBool::new(false));
        let records: Records = Arc::new(ReceiptLog::new(RECORDS_KEPT));
        let (connection_tx, connections) = mpsc::channel();
        let gate = |route: Route| {
            let mut gate = Gate::new(Arc::clone(&filters) as _, Arc::clone(&offline));
            let (records, tx) = (Arc::clone(&records), Mutex::new(connection_tx.clone()));
            gate.sink = Some(Arc::new(move |event| {
                record_connection(&records, route, &event);
                let _ = tx.lock().unwrap().send(event);
            }));
            gate
        };
        let doh = DohResolver::new("https://1.1.1.1/dns-query")
            .map(|doh| doh.with_fallback("https://9.9.9.9/dns-query"));
        let direct_proxy = doh.ok().and_then(|doh| {
            ShieldedSocksProxy::start(runtime.handle(), gate(Route::Direct), Arc::new(doh)).ok()
        });
        let tor_proxy = EmbeddedTorProxy::start(runtime.handle(), gate(Route::Tor)).ok();

        let strict_sites = Arc::new(AtomicBool::new(settings.strict_sites));
        let insecure_hosts = Arc::default();
        let routed_sites = Arc::default();
        let (event_tx, web_events) = mpsc::channel();
        let signals_name = format!("s{}", new_token());
        let passkeys_name = format!("p{}", new_token());
        let webviews = WebViews::new(
            vec![signal_script(&signals_name).unwrap_or_default(), page_script(&passkeys_name)],
            session_folder.clone(),
            event_tx,
            NavigationRules {
                offline: Arc::clone(&offline),
                strict_sites: Arc::clone(&strict_sites),
                filters: Arc::clone(&filters),
                insecure_hosts: Arc::clone(&insecure_hosts),
                routed_sites: Arc::clone(&routed_sites),
            },
        );
        let (job_tx, job_rx) = mpsc::channel();
        let first_page = if paths.onboarded.exists() { HOME } else { WELCOME };

        let mut app = Self {
            ctx: None,
            job_tx,
            job_rx,
            web_events,
            connections,
            ipc_token: new_token(),
            device_secret: load_or_create_device_secret(&paths.device_key).ok(),
            paths,
            session_folder,
            tabs: Vec::new(),
            active: 0,
            next_tab: 1,
            webviews,
            direct_proxy,
            tor_proxy,
            offline,
            strict_sites,
            insecure_hosts,
            routed_sites,
            filters,
            records,
            signals_name,
            passkeys_name,
            passkey_asks: Vec::new(),
            masked: Vec::new(),
            mixnet: None,
            age_asks: Vec::new(),
            age_offer: None,
            vault_opened_at: None,
            clients: HashMap::new(),
            library: Arc::new(RwLock::new(Library::new(embedder()))),
            saved: 0,
            private: PrivateData::default(),
            vault: None,
            vault_busy: false,
            vault_epoch: 0,
            wipe_result: None,
            models: Models::Unknown,
            assistant: None,
            addons,
            leaks: Vec::new(),
            downloads: Vec::new(),
            listening: None,
            open_map: None,
            changed_at: None,
            questions: Vec::new(),
            crawl_address: String::new(),
            folder: String::new(),
            status: String::new(),
            window_title: String::new(),
            ready_tab: None,
            busy_at: Instant::now(),
            ahead_failed: false,
            starting: None,
            counted_at: None,
            told_away: None,
            settings,
            runtime,
        };
        let route = app.default_route();
        app.add_first_tab(route, first_page);
        crate::reached("browser made");
        app
    }

    /// Begins what the first page needs, before the window is shown.
    pub(crate) fn start_engine(&mut self) {
        #[cfg(windows)]
        let (engine, thread) = {
            let key = own_container(self.tab().route, self.tab().id);
            // Showing the page reports what went wrong here.
            let ok = self.ensure_container(&key).is_ok();
            if !ok {
                (None, None)
            } else if std::env::var_os("X_THREAD").is_some() {
                (None, self.webviews.start_thread(&key))
            } else {
                (self.webviews.start_engine(&key), None)
            }
        };
        self.starting = Some(Starting {
            began: Instant::now(),
            #[cfg(windows)]
            engine,
            #[cfg(windows)]
            thread,
            seen: std::cell::Cell::new(Instant::now()),
        });
    }

    pub(crate) fn add_first_tab(&mut self, route: Route, url: &str) {
        if route == Route::Tor {
            self.wake_tor();
        }
        let id = self.tab_number(route);
        self.tabs.push(Tab::new(id, route, url, page_title(url)));
    }

    /// The number for a new tab: one whose start page is drawn already, if there is one.
    fn tab_number(&mut self, route: Route) -> u64 {
        if let Some((id, _)) = self.ready_tab.take_if(|(_, ready)| *ready == route) {
            return id;
        }
        self.next_tab += 1;
        self.next_tab - 1
    }

    // Tabs

    pub(crate) fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub(crate) fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub(crate) fn tab_by_id(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub(crate) fn new_tab(&mut self, route: Route, url: &str) {
        if route == Route::Tor {
            self.wake_tor();
        }
        let id = self.tab_number(route);
        self.tabs.insert(self.active + 1, Tab::new(id, route, HOME, page_title(HOME)));
        self.active += 1;
        if url != HOME {
            self.open(url);
        }
    }

    fn close_tab(&mut self, id: u64) {
        let Some(at) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.webviews.close_tab(id);
        let closed = self.tabs.remove(at);
        if self.tabs.is_empty() {
            self.active = 0;
            let route = self.default_route();
            self.add_first_tab(route, HOME);
        } else if let (true, Some(opener)) = (
            at == self.active,
            closed.opener.and_then(|opener| self.tabs.iter().position(|t| t.id == opener)),
        ) {
            self.active = opener;
        } else if at < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
    }

    pub(crate) fn default_route(&self) -> Route {
        if self.settings.tor_for_new_tabs { Route::Tor } else { Route::Direct }
    }

    pub(crate) fn wake_tor(&self) {
        // Offline means that nothing is contacted, Tor included.
        if let (Some(tor), false) = (&self.tor_proxy, self.is_offline()) {
            tor.trigger_bootstrap();
        }
    }

    pub(crate) fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    // Going to pages

    /// Opens what was typed: an address or a search.
    pub(crate) fn go(&mut self, typed: &str) {
        match tabs::understand(typed) {
            Some(Typed::Address(address)) => self.open(&address),
            Some(Typed::Words(words)) => self.search(&words),
            None => {}
        }
    }

    /// Opens `url` in a tab that may not be the one shown.
    pub(crate) fn open_in(&mut self, id: u64, url: &str) {
        if let Some(at) = self.tabs.iter().position(|t| t.id == id) {
            let shown = std::mem::replace(&mut self.active, at);
            self.open(url);
            self.active = shown;
        }
    }

    pub(crate) fn open(&mut self, url: &str) {
        let url = url.trim();
        if self.open_saved_link(url) {
            return;
        }
        if let Some(query) = tabs::search_query(url) {
            self.search(&query);
            return;
        }
        if url.starts_with("opensearch://") {
            self.tab_mut().go(url, page_title(url));
            return;
        }
        if let Some(path) = tabs::file_path(url) {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            self.tab_mut().go(&tabs::file_url(&path), &name);
            return;
        }
        let Ok(parsed) = url::Url::parse(url) else {
            self.tab_mut().error = Some("That is not a complete address.".to_string());
            return;
        };
        if !is_web_url(parsed.as_str()) {
            self.tab_mut().error = Some(format!("Addresses that start with {}: can't be opened.", parsed.scheme()));
            return;
        }
        let host = parsed.host_str().unwrap_or_default().to_string();
        let mut url = parsed.to_string();
        if let Some(rest) = url.strip_prefix("http://") {
            if !self.insecure_hosts.lock().unwrap().contains(&host) {
                url = format!("https://{rest}");
            }
        }
        if self.is_offline() {
            self.tab_mut().error = Some("You are offline, so the website was not opened.".to_string());
            return;
        }
        if self.filters.blocks_page(&url) {
            self.tab_mut().error = Some(format!("{host} is a known tracker or advertiser, so it was not opened."));
            return;
        }
        self.use_route_for(&url);
        if let (Route::Direct, Some(proxy)) = (self.tab().route, &self.direct_proxy) {
            // The page's view will ask for this a moment later.
            proxy.look_up(&host);
        }
        self.tab_mut().go(&url, &host);
        self.arrived();
    }

    /// Starts whatever the current page needs besides its WebView.
    fn arrived(&mut self) {
        let tab = self.tab();
        if let (Some(query), true) = (tabs::search_query(tab.url()), tab.search.is_none()) {
            self.start_search(&query);
        } else if tab.is_website() && self.settings.security_level() == SecurityLevel::TextOnly {
            self.fetch_without_scripts();
        }
    }

    fn step(&mut self, forward: bool) {
        if self.tab_mut().step(forward) {
            self.arrived();
        }
    }

    fn reload(&mut self) {
        let tab = self.tab_mut();
        tab.search = None;
        tab.arrive();
        self.arrived();
    }

    fn stop(&mut self) {
        let tab = self.tab_mut();
        tab.loading = false;
        let id = tab.id;
        if let Some(webview) = self.webviews.get(id, Pane::Web) {
            let _ = webview.evaluate_script("window.stop()");
        }
    }

    /// At the "Text only" level the browser fetches the page itself and shows only its text.
    fn fetch_without_scripts(&mut self) {
        let (id, visit, url) = (self.tab().id, self.tab().visit, self.tab().url().to_string());
        self.fetch(&url.clone(), "page", move |app, result| {
            let Some(tab) = app.tab_by_id(id).filter(|t| t.visit == visit) else {
                return;
            };
            tab.page_finished();
            match result {
                Ok(page) => {
                    let tree = crate::renderer::RenderTree::from_html(&url, &page.body);
                    tab.set_title(&tree.title);
                    tab.html = Some(crate::search_page::render_scriptless_page_html(&url, &tree));
                    tab.needs_redraw = true;
                }
                Err(e) => tab.error = Some(e),
            }
        });
    }

    // The network

    /// Fetches `url` over the current tab's route, then runs `then` on the window's thread.
    pub(crate) fn fetch(
        &mut self,
        url: &str,
        purpose: &str,
        then: impl FnOnce(&mut Self, Result<FetchedPage, String>) + Send + 'static,
    ) {
        let (route, tab) = (self.tab().route, self.tab().id);
        let url = url.to_string();
        let identity = format!("{purpose}-{tab}");
        let client = self.client(route, &identity);
        self.spawn(async move {
            let result = match client {
                Ok(client) => client
                    .fetch_shielded(&url, &IsolationPartition::new(&url, &identity))
                    .await
                    .map_err(|_| {
                        let host = host_of(&url).unwrap_or_default();
                        format!("{host} did not answer. Check your connection, or try again in a moment.")
                    }),
                Err(e) => Err(e),
            };
            Box::new(move |app: &mut Self| then(app, result)) as Job
        });
    }

    /// The client for `route`. It fails rather than connect some other way.
    pub(crate) fn client(&mut self, route: Route, identity: &str) -> Result<ShieldedClient, String> {
        if self.is_offline() {
            return Err("You are offline, so nothing was sent.".to_string());
        }
        const NO_PROXY: &str = "The privacy proxy is not running, so nothing was sent.";
        let key = format!("{route:?}|{identity}");
        if let Some(client) = self.clients.get(&key) {
            return Ok(client.clone());
        }
        let address = match route {
            Route::Direct => self.direct_proxy.as_ref().ok_or(NO_PROXY)?.socks5_addr(),
            Route::Tor => {
                self.wake_tor();
                self.tor_proxy.as_ref().ok_or(NO_PROXY)?.socks5_addr()
            }
            Route::Vpn | Route::Mixnet => {
                let key = ContainerKey { route, name: "fetch".to_string(), interpreted: false };
                self.ensure_container(&key)?;
                format!("127.0.0.1:{}", self.webviews.port(&key).ok_or(NO_PROXY)?)
            }
        };
        let policy = RoutingPolicy::TorIsolated {
            socks5_addr: address,
            isolation_id: identity.to_string(),
        };
        let blocker = opensearch_net::TrackerBlocker::with_builtin_rules();
        let client = ShieldedClient::new(policy, blocker, "https://1.1.1.1/dns-query")
            .map_err(|e| format!("The connection could not be set up, so nothing was sent: {e}"))?;
        self.clients.insert(key, client.clone());
        Ok(client)
    }

    /// Runs `work` in the background and its job on the window's thread.
    pub(crate) fn spawn(&self, work: impl std::future::Future<Output = Job> + Send + 'static) {
        let (jobs, ctx) = (self.job_tx.clone(), self.ctx.clone());
        self.runtime.spawn(async move {
            let _ = jobs.send(work.await);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    /// Like [`Self::spawn`], for work that keeps a processor or the disk busy.
    pub(crate) fn spawn_blocking(&self, work: impl FnOnce() -> Job + Send + 'static) {
        let (jobs, ctx) = (self.job_tx.clone(), self.ctx.clone());
        self.runtime.spawn_blocking(move || {
            let _ = jobs.send(work());
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    /// Lets background work report progress before it is finished.
    pub(crate) fn reporter(&self) -> impl Fn(Job) + Clone + Send + 'static {
        let (jobs, ctx) = (self.job_tx.clone(), self.ctx.clone());
        move |job| {
            let _ = jobs.send(job);
            if let Some(ctx) = &ctx {
                ctx.request_repaint();
            }
        }
    }

    // WebViews

    pub(crate) fn ensure_container(&mut self, key: &ContainerKey) -> Result<(), String> {
        if self.webviews.has_container(key) {
            return Ok(());
        }
        let port = self.open_port(key)?;
        self.webviews.add_container(key.clone(), port);
        Ok(())
    }

    /// Opens a way to the internet for `key`, recorded under its name.
    pub(crate) fn open_port(&mut self, key: &ContainerKey) -> Result<Port, String> {
        let label = &source_name(key);
        Ok(match key.route {
            Route::Direct | Route::Vpn | Route::Mixnet => {
                let dial = if key.route == Route::Direct {
                    Dial::Direct
                } else if key.route == Route::Mixnet {
                    Dial::Mixnet(self.mixnet()?.lane())
                } else if self.settings.vpn_proxy.is_empty() {
                    return Err("Add your VPN's proxy address in Settings first.".to_string());
                } else {
                    Dial::Upstream(self.settings.vpn_proxy.clone())
                };
                let proxy = self.direct_proxy.as_ref().ok_or("The privacy proxy is not running.")?;
                Port::Proxy(proxy.listen(label, dial).map_err(|e| e.to_string())?)
            }
            Route::Tor => {
                self.wake_tor();
                let tor = self.tor_proxy.as_ref().ok_or("Tor could not be started.")?;
                Port::Tor(tor.listen_isolated(label).map_err(|e| e.to_string())?)
            }
        })
    }

    /// The container for the current page. Tor tabs never share one, so that each has its own
    /// circuit. A tab that followed a link to another site stays where it is unless sites are
    /// kept strictly apart, because many sign-ins pass through a second site.
    fn container_for(&self, tab: &Tab, pane: Pane) -> ContainerKey {
        if pane == Pane::Own {
            return own_container(tab.route, tab.id);
        }
        let name = match tab.route {
            Route::Tor => format!("{}#{}", tab.container, tab.circuit.unwrap_or(tab.id)),
            _ => tab.container.clone(),
        };
        ContainerKey { route: tab.route, name, interpreted: self.settings.security_level() == SecurityLevel::Safest }
    }

    /// Shows the current page in `area`. Called once per frame.
    pub(crate) fn show_page(&mut self, ctx: &egui::Context, frame: &eframe::Frame, area: egui::Rect) {
        crate::reached("X first frame");
        for e in ctx.input(|i| i.events.clone()) {
            let what = match e {
                egui::Event::Text(t) => format!("text {t}"),
                egui::Event::Key { key, pressed: true, .. } => format!("key {key:?}"),
                egui::Event::WindowFocused(f) => format!("window focus {f}"),
                _ => continue,
            };
            crate::since_start(&format!("X event {what}, address {}", ctx.memory(|m| m.has_focus(egui::Id::new("address")))));
        }
        if let Some(s) = &self.starting {
            let seen = s.seen.replace(Instant::now());
            if seen.elapsed() > Duration::from_millis(100) {
                crate::timing("X pause", seen);
            }
        }
        let level = self.settings.security_level();
        let tab = self.tab();
        let on_web = tab.is_website() && tab.html.is_none() && level != SecurityLevel::TextOnly;
        let (id, pane) = (tab.id, if on_web { Pane::Web } else { Pane::Own });
        let bounds = letterbox_bounds(
            area.min.x,
            area.min.y,
            area.width(),
            area.height(),
            self.settings.letterbox && on_web,
        );

        let key = self.container_for(self.tab(), pane);
        if self.webviews.is_missing(id, pane, &key, level) {
            // Making the first page takes a while, so draw the window before it.
            if ctx.cumulative_pass_nr() < 2 {
                self.draw_likeness(ctx, area);
                ctx.request_repaint();
                return;
            }
            crate::reached("window shown");
            // Everything else in the window can be used meanwhile.
            if self.starting.as_ref().is_some_and(Starting::is_waiting) {
                if on_web {
                    self.draw_opening(ctx, area);
                } else {
                    self.draw_likeness(ctx, area);
                }
                return;
            }
            crate::reached("engine started");
            let began = Instant::now();
            let ready = on_web && self.webviews.use_spare(id, &key, level, &source_name(&key));
            #[cfg(windows)]
            let nudge = std::env::var_os("X_THREAD").is_some_and(|v| v == "nudge").then(|| unsafe {
                windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, 50, None)
            });
            let built = if ready {
                Ok(())
            } else {
                self.ensure_container(&key)
                    .and_then(|()| self.webviews.build(ctx, frame, id, pane, &key, level, bounds))
            };
            #[cfg(windows)]
            if let Some(n) = nudge {
                let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(None, n) };
            }
            crate::timing(&format!("window stood still to make a {pane:?} view"), began);
            let tab = self.tab_mut();
            match built {
                Ok(()) => {
                    tab.needs_load = true;
                    tab.needs_redraw = true;
                }
                Err(e) => {
                    // Trying again every frame would make thousands of windows.
                    tab.loading = false;
                    if tab.error.is_none() {
                        tab.error = Some(e);
                    }
                    return;
                }
            }
        }

        let home_drawn = !on_web && self.tab().needs_redraw && self.tab().url() == HOME;
        if on_web && self.tab().needs_load {
            let url = self.tab().url().to_string();
            if let Some(webview) = self.webviews.get(id, pane) {
                let _ = webview.load_url(&url);
            }
            self.tab_mut().webview_sent();
        } else if !on_web && self.tab().needs_redraw {
            let html = self.page_html();
            let (url, position) = (self.tab().url().to_string(), self.tab().position());
            self.webviews.draw(id, &html, &url, position, &self.ipc_token);
            self.tab_mut().needs_redraw = false;
        }
        // The first page is shown when it is whole.
        if self.starting.as_ref().is_some_and(|s| s.began.elapsed() > LONGEST_WAIT) {
            self.starting = None;
        }
        let mut arrived = false;
        if !on_web && self.starting.is_some() {
            if !self.webviews.has_arrived(id) {
                self.webviews.hide_all();
                self.draw_likeness(ctx, area);
                #[cfg(target_os = "linux")]
                self.webviews.keep_hidden();
                return;
            }
            self.starting = None;
            arrived = self.tab().url() == HOME;
        }
        // Until a website answers, its view is an empty sheet over the window.
        let waiting = on_web && self.tab().loading && self.tab().asked.elapsed() < LONGEST_WAIT;
        if waiting && self.webviews.is_blank(id, pane) {
            self.webviews.hide_all();
            self.draw_opening(ctx, area);
        } else {
            self.webviews.show_only(id, pane, bounds);
        }
        let away = Some((id, !ctx.input(|i| i.focused)));
        if !on_web && self.told_away != away {
            self.told_away = away;
            if let Some(webview) = self.webviews.get(id, pane) {
                let _ = webview.evaluate_script(&format!("window.osAway && osAway({})", away.is_some_and(|(_, a)| a)));
            }
        }
        self.prepare(ctx, frame, bounds, level);
        #[cfg(target_os = "linux")]
        self.webviews.keep_hidden();
        // The home page's search field is ready to type in, unless the user is in the address bar.
        if (home_drawn || arrived) && ctx.memory(|m| m.focused().is_none()) {
            crate::since_start("X page takes the keyboard");
            if let Some(webview) = self.webviews.get(id, pane) {
                let _ = webview.focus();
            }
        }
    }

    /// Draws what the first page will look like in its place.
    fn draw_likeness(&self, ctx: &egui::Context, area: egui::Rect) {
        if self.starting.is_some() && self.tab().url() == HOME {
            // Its search field can't be typed in yet, and the address bar does the same.
            let field = crate::chrome_ui::start_page(ctx, area);
            if ctx.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|at| field.contains(at))) {
                ctx.memory_mut(|m| m.request_focus(egui::Id::new("address")));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    fn draw_opening(&self, ctx: &egui::Context, area: egui::Rect) {
        let tab = self.tab();
        let host = host_of(tab.url()).unwrap_or_default();
        crate::chrome_ui::opening(ctx, area, &host, tab.route == Route::Tor, tab.asked.elapsed().as_secs_f32());
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    /// Makes what the user is likely to want next while nothing else is going on, because making
    /// it takes long enough to be felt. Nothing is contacted for it.
    fn prepare(&mut self, ctx: &egui::Context, frame: &eframe::Frame, bounds: (f64, f64, f64, f64), level: SecurityLevel) {
        const QUIET: Duration = Duration::from_millis(700);
        if self.tab().loading || ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
            self.busy_at = Instant::now();
        }
        let route = self.default_route();
        let page = self.ready_tab.is_none_or(|(id, ready)| {
            ready != route || self.webviews.is_missing(id, Pane::Own, &own_container(ready, id), level)
        });
        let site = route == Route::Direct && level != SecurityLevel::TextOnly && !self.webviews.has_spare(level);
        if self.ahead_failed || !(page || site) || self.starting.as_ref().is_some_and(Starting::is_waiting) {
            return;
        }
        if let Some(wait) = QUIET.checked_sub(self.busy_at.elapsed()) {
            ctx.request_repaint_after(wait);
            return;
        }
        let began = Instant::now();
        let made = if page {
            self.draw_next_tab(ctx, frame, bounds, level, route)
        } else {
            let key = ContainerKey { route, name: String::new(), interpreted: level == SecurityLevel::Safest };
            self.open_port(&key)
                .and_then(|port| self.webviews.build_spare(ctx, frame, route, port, level, bounds))
        };
        crate::timing(if page { "ahead: a start page" } else { "ahead: a website view" }, began);
        self.ahead_failed = made.is_err();
        // One at a time, with room between them for whatever the user does.
        self.busy_at = Instant::now();
        ctx.request_repaint_after(QUIET);
    }

    /// Closes the start page drawn ahead, which names what was saved last.
    pub(crate) fn drop_ready_tab(&mut self) {
        if let Some((id, _)) = self.ready_tab.take() {
            self.webviews.close_tab(id);
        }
    }

    fn draw_next_tab(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        bounds: (f64, f64, f64, f64),
        level: SecurityLevel,
        route: Route,
    ) -> Result<(), String> {
        self.drop_ready_tab();
        let id = self.tab_number(route);
        let key = own_container(route, id);
        self.ensure_container(&key)?;
        self.webviews.build(ctx, frame, id, Pane::Own, &key, level, bounds)?;
        let html = self.home_html(route);
        self.webviews.draw_ahead(id, &html, &self.ipc_token);
        self.ready_tab = Some((id, route));
        Ok(())
    }

    /// Handles everything that happened since the last frame.
    pub(crate) fn tick(&mut self, ctx: &egui::Context) {
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        #[cfg(target_os = "linux")]
        {
            while gtk::is_initialized_main_thread() && gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        while let Ok(job) = self.job_rx.try_recv() {
            job(self);
            self.counted_at = None;
        }
        // Before the events, so that a new page's title is not given to the page before it.
        self.follow_webview();
        while let Ok(event) = self.web_events.try_recv() {
            self.web_event(event);
        }
        while let Ok(event) = self.connections.try_recv() {
            self.connection(event);
        }
        let routed = &self.private.routes.sites;
        let mut known = self.routed_sites.lock().unwrap();
        if known.len() != routed.len() || !routed.keys().all(|site| known.contains(site)) {
            *known = routed.keys().cloned().collect();
        }
        drop(known);
        self.drop_old_questions();
        self.drop_closed_masked();
        let title = format!("{} - OpenSearch", self.tab().title());
        if title != self.window_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
        if self.counted_at.is_none_or(|at| at.elapsed() > Duration::from_millis(500)) {
            if let Ok(library) = self.library.try_read() {
                self.saved = library.len();
                self.counted_at = Some(Instant::now());
            }
        }
        if matches!(self.tor_proxy.as_ref().map(|t| t.status()), Some(TorStatus::Bootstrapping(_))) {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        if self.tab().is_website() {
            // The WebView does not say when a page changes its own address.
            ctx.request_repaint_after(Duration::from_millis(400));
        }
        if self.changed_at.is_some_and(|at| at.elapsed() >= SAVE_AFTER) {
            self.save_vault(false);
        }
    }

    fn connection(&mut self, event: ConnectionEvent) {
        if let Outcome::Failed(reason) = event.outcome {
            // The WebView's own message would not say why, or offer another way in.
            for tab in self.tabs.iter_mut().filter(|t| t.is_opening(&event.host)) {
                let page = pages::problem::unreachable(tab.url(), &event.host, event.port, &reason);
                tab.show_instead(page);
                // It may have been noted already, but nothing was read.
                self.private.history.pop_if(|last| last.url == tab.url());
            }
        }
    }

    fn follow_webview(&mut self) {
        let id = self.tab().id;
        let Some(Ok(url)) = self.webviews.get(id, Pane::Web).map(|w| w.url()) else {
            return;
        };
        if self.tab_mut().webview_at(&url) {
            self.visited(id);
        }
    }

    fn web_event(&mut self, event: WebEvent) {
        match event {
            WebEvent::Command(sealed) => {
                if let Some(command) = open_message(&sealed, &self.ipc_token) {
                    self.command(&command.to_string());
                }
            }
            WebEvent::Started { tab } => {
                self.webviews.website_answered(tab);
                if let Some(tab) = self.tab_by_id(tab).filter(|t| t.is_website()) {
                    crate::timing("website answers", tab.asked);
                    tab.page_started();
                }
            }
            WebEvent::Finished { tab } => {
                self.webviews.website_answered(tab);
                if let Some(state) = self.tab_by_id(tab).filter(|t| t.is_website()) {
                    state.page_finished();
                    crate::timing(&format!("website finished {}", state.url()), state.asked);
                    self.tidy(tab);
                    self.visited(tab);
                }
            }
            WebEvent::Downloaded { url, path, success } => self.downloaded(url, path, success),
            WebEvent::Title { tab, title } => {
                if let Some(tab) = self.tab_by_id(tab).filter(|t| t.is_website()) {
                    tab.set_title(&title);
                }
            }
            WebEvent::NewTab { from, url } => {
                let Some(at) = self.tabs.iter().position(|t| t.id == from) else {
                    return;
                };
                let (route, container) = (self.tabs[at].route, self.tabs[at].container.clone());
                self.active = at;
                self.new_tab(route, &url);
                if !self.settings.strict_sites && self.tab().is_website() {
                    self.tab_mut().container = container;
                }
            }
            WebEvent::Popup { from, tab, url } => self.window_opened(from, tab, &url),
            // One that opened no window may have closed itself too, and is gone all the same.
            WebEvent::Closed { tab } => self.close_tab(tab),
            WebEvent::Shortcut(command) => self.shortcut(command),
            WebEvent::Permission { tab, url, permission, answer } => {
                self.permission_asked(tab, &url, permission, answer);
            }
            WebEvent::Passkey { tab, url, message } => self.passkey_asked(tab, &url, &message),
            WebEvent::AgeLink { tab, url } => self.age_link(tab, &url),
            WebEvent::Stopped { tab, url, reason } => self.stopped(tab, &url, reason),
        }
    }

    /// Shows a window that `from`'s page opened as a tab beside it.
    fn window_opened(&mut self, from: u64, id: u64, url: &str) {
        let Some(at) = self.tabs.iter().position(|t| t.id == from) else {
            return;
        };
        if self.webviews.use_popup(id, from) {
            let tab = Tab::opened_by(&self.tabs[at], id, url);
            self.tabs.insert(at + 1, tab);
            self.active = at + 1;
        }
    }

    /// Hides the empty places that blocked ads leave.
    fn tidy(&mut self, id: u64) {
        let Some(css) = self.tab_by_id(id).map(|t| t.url().to_string()).map(|url| self.filters.tidying_css(&url)) else {
            return;
        };
        self.add_style(id, &css);
    }

    fn shortcut(&mut self, command: &str) {
        let step = match command {
            "close_tab" => return self.close_tab(self.tab().id),
            "edit_address" => {
                self.command("focus_chrome");
                if let Some(ctx) = &self.ctx {
                    ctx.memory_mut(|m| m.request_focus(egui::Id::new("address")));
                }
                return;
            }
            "next_tab" => 1,
            "previous_tab" => self.tabs.len() - 1,
            _ => return self.command(command),
        };
        self.active = (self.active + step) % self.tabs.len();
    }

    /// Answers from what the user decided before, or asks.
    fn permission_asked(&mut self, tab: u64, url: &str, permission: Permission, answer: Answer) {
        let visit = self.tab_by_id(tab).map_or(0, |t| t.visit);
        match self.private.permissions.check(url, permission, visit, now()) {
            Access::Allow => answer(true),
            Access::Block => answer(false),
            Access::Ask => match SitePermissions::prompt_sentence(url, permission) {
                Some(text) => {
                    self.questions.push(Question { tab, visit, url: url.to_string(), permission, text, answer });
                }
                None => answer(false),
            },
        }
    }

    /// The question to show now: one about the current page.
    pub(crate) fn question(&self) -> Option<&Question> {
        let tab = self.tab();
        self.questions.iter().find(|q| q.tab == tab.id && q.visit == tab.visit)
    }

    fn answer_question(&mut self, choice: &str) {
        let tab = self.tab();
        let (id, visit) = (tab.id, tab.visit);
        let Some(at) = self.questions.iter().position(|q| q.tab == id && q.visit == visit) else {
            return;
        };
        let question = self.questions.remove(at);
        let setting = match choice {
            "visit" => Setting::AllowVisit { visit },
            "always" => Setting::Allow,
            "never" => Setting::Block,
            _ => Setting::Ask,
        };
        (question.answer)(matches!(choice, "visit" | "always"));
        self.private.permissions.set(&question.url, question.permission, setting);
        self.changed();
    }

    /// Refuses what was asked by pages that are no longer open.
    fn drop_old_questions(&mut self) {
        let open: Vec<(u64, u64)> = self.tabs.iter().map(|t| (t.id, t.visit)).collect();
        let (current, old) = std::mem::take(&mut self.questions)
            .into_iter()
            .partition(|q| open.contains(&(q.tab, q.visit)));
        self.questions = current;
        for question in old {
            (question.answer)(false);
        }
        // The pages that asked these are gone, so nothing waits for an answer.
        self.passkey_asks.retain(|a| open.contains(&(a.tab, a.visit)));
        self.age_asks.retain(|a| open.contains(&(a.tab, a.visit)));
    }

    fn stopped(&mut self, id: u64, url: &str, reason: Stop) {
        let host = host_of(url).unwrap_or_else(|| url.to_string());
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        match reason {
            Stop::Offline => tab.error = Some(format!("You are offline, so {host} was not opened.")),
            Stop::Blocked => {
                tab.error = Some(format!("{host} is a known tracker or advertiser, so it was not opened."));
            }
            Stop::Insecure => {
                let secure = url.replacen("http://", "https://", 1);
                // The secure address sent the page back here, so trying it again would loop.
                if tab.url() == secure {
                    let page = pages::problem::not_secure(url, &host);
                    tab.show_instead(page);
                } else {
                    tab.go(&secure, &host);
                }
            }
            Stop::OtherSite => tab.go(url, &host),
        }
    }

    // Saving

    /// Notes that something kept in the vault has changed.
    pub(crate) fn changed(&mut self) {
        self.changed_at.get_or_insert_with(Instant::now);
    }

    pub(crate) fn has_unsaved(&self) -> bool {
        self.changed_at.is_some()
    }

    pub(crate) fn take_changed(&mut self) -> bool {
        self.changed_at.take().is_some()
    }

    pub(crate) fn save_settings(&mut self) {
        self.strict_sites.store(self.settings.strict_sites, Ordering::Relaxed);
        if let Err(e) = self.settings.save(&self.paths.settings) {
            self.status = format!("Your settings could not be saved: {e}");
        }
    }

    /// Shows a message on the current page of the browser's own.
    pub(crate) fn tell(&mut self, tab: u64, message: impl Into<String>) {
        let message = message.into();
        self.status.clone_from(&message);
        if let Some(tab) = self.tab_by_id(tab) {
            tab.notice = Some(message);
            tab.needs_redraw = true;
        }
    }

    /// Draws the browser's own pages again where they show something that has changed.
    pub(crate) fn redraw_own_pages(&mut self) {
        for tab in self.tabs.iter_mut().filter(|t| !t.is_website()) {
            tab.needs_redraw = true;
        }
    }

    // Commands

    pub(crate) fn command(&mut self, command: &str) {
        // A page or tab that was just asked for comes before anything made ahead.
        self.busy_at = Instant::now();
        let (name, value) = command.split_once(':').unwrap_or((command, ""));
        match name {
            "new_tab" => {
                let route = if value == "tor" { Route::Tor } else { self.default_route() };
                self.new_tab(route, HOME);
            }
            "close_tab" => {
                if let Ok(id) = value.parse() {
                    self.close_tab(id);
                }
            }
            "switch_tab" => {
                if let Some(at) = self.tabs.iter().position(|t| t.id.to_string() == value) {
                    self.active = at;
                    self.refresh_stopped_count();
                }
            }
            "back" => self.step(false),
            "forward" => self.step(true),
            "reload" => self.reload(),
            "stop" => self.stop(),
            "home" => self.open(HOME),
            "go" => self.go(value),
            "nav" => self.open(value),
            "focus_chrome" => {
                let id = self.tab().id;
                for pane in [Pane::Own, Pane::Web] {
                    if let Some(webview) = self.webviews.get(id, pane) {
                        let _ = webview.focus_parent();
                    }
                }
            }
            "drawn" => {
                if let Ok(number) = value.parse() {
                    self.webviews.is_drawn(number);
                    let tab = self.tab();
                    if !tab.is_website() && self.webviews.is_current(tab.id, number) {
                        crate::reached("first page");
                        crate::timing(&format!("own page {}", tab.url()), tab.asked);
                    }
                }
            }
            "permission" => self.answer_question(value),
            "dismiss" => self.tab_mut().error = None,
            "open_insecure" => self.open_insecure(value),

            "search" => self.search(value),
            "tab" => self.show_results_of(value),
            "more" | "next_page" => self.turn_page(1),
            "prev_page" => self.turn_page(-1),
            "page" => self.show_results_page(value.parse().unwrap_or(1)),

            "open_welcome" => self.open("opensearch://welcome"),
            "open_vault" => self.open("opensearch://vault"),
            "open_index" => self.open("opensearch://index"),
            "finish_onboarding" => self.finish_onboarding(HOME),
            "open_vault_onboarding" => self.finish_onboarding("opensearch://vault"),

            "vault_submit" => self.open_vault(value.to_string()),
            "vault_save" => self.save_vault(true),
            "vault_lock" => self.lock_vault(),
            "vault_wipe" => self.wipe_everything(),
            "crawl" => self.crawl(value),
            "index_folder" => self.index_folder(value),

            "set_mode" => self.set_mode(value),
            "set_sec" => self.set_level(value),
            "letterbox" => self.set(|s, on| s.letterbox = on, value),
            "web_search" => self.set(|s, on| s.web_search = on, value),
            "device_first" => self.set(|s, on| s.device_first = on, value),
            "remember_pages" => self.set(|s, on| s.remember_pages = on, value),
            "strict_sites" => self.set(|s, on| s.strict_sites = on, value),
            "tor_default" => {
                self.set(|s, on| s.tor_for_new_tabs = on, value);
                if value == "on" {
                    self.wake_tor();
                }
            }
            _ => {
                self.feature_command(name, value);
            }
        }
    }

    fn set(&mut self, apply: impl Fn(&mut Settings, bool), value: &str) {
        apply(&mut self.settings, value == "on");
        self.save_settings();
    }

    fn set_level(&mut self, level: &str) {
        let text_only = |app: &Self| app.settings.security_level() == SecurityLevel::TextOnly;
        let before = text_only(self);
        self.settings.security = level.to_string();
        self.save_settings();
        if text_only(self) == before {
            return;
        }
        // Pages open now were shown the other way.
        let shown = self.active;
        for at in 0..self.tabs.len() {
            if self.tabs[at].is_website() {
                self.active = at;
                self.reload();
            }
        }
        self.active = shown;
    }

    fn set_mode(&mut self, mode: &str) {
        let offline = mode == "offline";
        if self.offline.swap(offline, Ordering::Relaxed) != offline {
            for tab in self.tabs.iter_mut().filter(|t| t.url() == HOME) {
                tab.needs_redraw = true;
            }
        }
        // `online` goes back to the connection each tab had.
        if offline || mode == "online" {
            return;
        }
        let route = match mode {
            "tor" => Route::Tor,
            "vpn" => Route::Vpn,
            "mixnet" => Route::Mixnet,
            _ => Route::Direct,
        };
        if self.tab().url() == WELCOME {
            // Setting up is about every tab, and elsewhere the choice is for this one.
            self.settings.tor_for_new_tabs = route == Route::Tor;
            self.save_settings();
        }
        if route == Route::Tor {
            self.wake_tor();
        }
        let tab = self.tab_mut();
        if tab.route != route {
            tab.route = route;
            // A website must not carry on over the old connection.
            if tab.is_website() {
                tab.arrive();
                self.arrived();
            } else {
                tab.needs_redraw = tab.url() != WELCOME;
            }
        }
    }

    /// Brings the count on a home page up to date without drawing the page again, which would
    /// lose what is typed there.
    fn refresh_stopped_count(&self) {
        let tab = self.tab();
        if tab.url() != HOME {
            return;
        }
        if let Some(webview) = self.webviews.get(tab.id, Pane::Own) {
            let count = crate::search_page::grouped(self.filters.stopped(), "", "").0;
            let _ = webview.evaluate_script(&format!("window.osNumber && osNumber('stopped', '{count}')"));
        }
    }

    fn finish_onboarding(&mut self, next: &str) {
        let _ = std::fs::write(&self.paths.onboarded, b"0.2");
        self.open(next);
    }

    fn open_insecure(&mut self, url: &str) {
        if let (Some(host), true) = (host_of(url), url.starts_with("http://")) {
            self.insecure_hosts.lock().unwrap().insert(host);
            self.open(url);
        }
    }

    /// Closes every website and forgets this run's cookies and connections.
    pub(crate) fn forget_session(&mut self) -> Vec<PathBuf> {
        self.clients.clear();
        self.records.clear();
        self.downloads.clear();
        self.insecure_hosts.lock().unwrap().clear();
        self.masked.clear();
        self.ready_tab = None;
        self.starting = None;
        self.webviews.clear()
    }
}

impl Drop for OpenSearchApp {
    fn drop(&mut self) {
        // A vault still being opened has yet to receive what was gathered before.
        while self.vault_busy {
            match self.job_rx.recv_timeout(Duration::from_secs(20)) {
                Ok(job) => job(self),
                Err(_) => break,
            }
        }
        self.save_vault_now();
        self.forget_session();
        delete_folder(&self.session_folder);
    }
}

pub(crate) fn embedder() -> Box<dyn Embedder> {
    Box::new(StaticEmbedder::new())
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn page_title(url: &str) -> &'static str {
    match url.strip_prefix("opensearch://").unwrap_or_default().split('?').next().unwrap_or_default() {
        "welcome" => "Set up",
        "vault" => "Vault",
        "memory" => "Pages you’ve read",
        "bookmarks" => "Bookmarks",
        "projects" | "project" => "Projects",
        "passwords" => "Passwords",
        "aliases" => "Email aliases",
        "import" => "Import",
        "offline" => "Saved for offline",
        "saved" => "Saved page",
        "archive" => "Archive",
        "map" => "Map",
        "pack" => "Topic pack",
        "settings" => "Settings",
        "site" => "Website settings",
        "leaks" => "Leak check",
        "downloads" => "Downloads",
        "nearby" => "Nearby devices",
        "sync" => "Keep devices in step",
        "recovery" => "Recovery",
        "travel" => "Travel",
        "personas" => "Personas",
        "ask" => "Ask your library",
        "compare" => "Compare tabs",
        "model" => "Local model",
        "assistant" => "Assistant",
        "addons" => "Add-ons",
        "voice" => "Spoken commands",
        "age" => "Proof of age",
        "mixnet" => "Mixnet",
        "masked" => "Masked windows",
        "receipt" => "Privacy receipt",
        "versions" => "Earlier versions",
        "index" => "Library",
        "erased" => "Everything erased",
        _ => "Home",
    }
}
