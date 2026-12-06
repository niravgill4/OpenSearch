use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, Margin, Pos2, RichText, Rounding, Sense, Stroke, Vec2};
use opensearch_ai::{
    hybrid_search_rrf, synthesize_extractive_overview, AiOverview, Embedder, LocalHashEmbedder,
    Sq8VectorIndex,
};
use opensearch_crawler::{ingest_local_dir, AsyncCrawler, ContentDeduplicator, CrawlConfig};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ipc::TabRoutingMode;
use opensearch_net::{
    DohResolver, EmbeddedTorProxy, FingerprintShield, IsolationPartition, RoutingPolicy,
    SecurityLevel, ShieldedClient, ShieldedSocksProxy, TorStatus, TrackerBlocker,
};
use opensearch_ranker::{Ranker, SearchResponse, SearchResult};
use opensearch_vault::{load_or_create_device_secret, Argon2Params, LockedKey, Vault};
use scraper::{Html, Selector};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{ProxyConfig, ProxyEndpoint, Rect, WebContext, WebView, WebViewBuilder};

use crate::broker::BrowserBroker;
use crate::renderer::RenderTree;
use crate::search_page::{
    normalize_snippet, render_home_html, render_index_html, render_local_file_html,
    render_scriptless_page_html, render_serp_html, render_vault_html, render_welcome_html,
    ImageResult,
};

// Warm Neutral Obsidian Palette (Linear / Raycast / Apple Dark Mode)
const BG_TABSTRIP: Color32 = Color32::from_rgb(20, 20, 22);     // #141416 base
const BG_TOOLBAR: Color32 = Color32::from_rgb(28, 28, 31);      // #1C1C1F elevated
const BG_OMNIBOX: Color32 = Color32::from_rgb(16, 16, 18);      // #101012 recessed pill
const BG_HOVER: Color32 = Color32::from_rgb(38, 38, 42);        // #26262A hover
const HAIRLINE: Color32 = Color32::from_rgb(44, 44, 49);        // #2C2C31 1px border
const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 245); // #F4F4F5
const TEXT_MUTED: Color32 = Color32::from_rgb(161, 161, 170);   // #A1A1AA
const GOOGLE_BLUE: Color32 = Color32::from_rgb(96, 165, 250);   // #60A5FA quiet blue
const GOOGLE_GREEN: Color32 = Color32::from_rgb(52, 211, 153);  // #34D399 emerald verified
const TOR_AMBER: Color32 = Color32::from_rgb(251, 191, 36);     // #FBBF24 tor amber
const ERROR_RED: Color32 = Color32::from_rgb(251, 113, 133);    // #FB7185 rose alert

struct TabWebView {
    webview: WebView,
    _web_context: WebContext,
    data_dir: PathBuf,
    rendered_state_key: String,
    security_level: SecurityLevel,
}

impl Drop for TabWebView {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// Snaps external viewport dimensions to 200x100px Tor-Browser-style letterboxing buckets
/// centered inside the available area so exact monitor/window sizes are not leaked.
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

/// GPU-accelerated (`wgpu` + `egui`) Chrome-style browser shell with Path A hardening:
/// - Per-tab isolated `WebContext` (cookies/cache wiped when tab closes)
/// - `SecurityLevel` slider (`Standard` / `Safer` / `Safest` scriptless mode)
/// - 200x100px Tor-style viewport letterboxing
/// - In-process `DoH + TrackerBlocker` & `arti` Tor SOCKS5 proxies
/// - DPAPI hardware-bound `.osvault` encryption + ephemeral session wipe on exit
pub struct OpenSearchApp {
    broker: BrowserBroker,
    runtime: tokio::runtime::Runtime,
    direct_proxy: Option<ShieldedSocksProxy>,
    tor_proxy: Option<EmbeddedTorProxy>,
    blocker: Arc<TrackerBlocker>,
    cached_clients: HashMap<String, ShieldedClient>,
    embedder: LocalHashEmbedder,
    vec_index: Sq8VectorIndex,
    dedup: ContentDeduplicator,
    session_dir: PathBuf,
    tab_webviews: HashMap<u64, TabWebView>,
    ipc_tx: Sender<String>,
    ipc_rx: Receiver<String>,
    vault_path: PathBuf,
    device_key_path: PathBuf,
    device_secret: Option<LockedKey>,
    vault_passphrase: String,
    vault_unlocked: bool,
    show_vault_panel: bool,
    omnibox: String,
    folder_input: String,
    crawl_url_input: String,
    show_index_panel: bool,
    show_privacy_panel: bool,
    web_fallback_enabled: bool,
    tor_default: bool,
    security_level: SecurityLevel,
    letterbox_enabled: bool,
    offline_lock: Arc<AtomicBool>,
    last_serp: Option<SearchResponse>,
    last_images: Vec<ImageResult>,
    images_loaded_for: String,
    ddg_next_form: Option<Vec<(String, String)>>,
    last_overview: Option<AiOverview>,
    serp_tab: String,
    serp_page: usize,
    bg_search_tx: Sender<BgSearchPayload>,
    bg_search_rx: Receiver<BgSearchPayload>,
    search_seq: u64,
    bg_search_pending: bool,
    bg_img_tx: Sender<(u64, String, Vec<ImageResult>)>,
    bg_img_rx: Receiver<(u64, String, Vec<ImageResult>)>,
    img_seq: u64,
    bg_img_pending: bool,
    onboard_marker_path: PathBuf,
    panel_notice: Option<String>,
    safest_html_cache: HashMap<String, String>,
    ui_error: Option<String>,
    status_line: String,
    theme_applied: bool,
    render_rev: u64,
}

struct BgSearchPayload {
    seq: u64,
    query: String,
    hits: Result<(Vec<SearchResult>, Option<Vec<(String, String)>>), String>,
}

impl OpenSearchApp {
    pub fn new(index: Arc<RwLock<InvertedIndex>>) -> Self {
        let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
        let blocker = Arc::new(TrackerBlocker::with_builtin_rules());
        let offline_lock = Arc::new(AtomicBool::new(false));
        let doh = Arc::new(
            DohResolver::new("https://1.1.1.1/dns-query").expect("DoH resolver init"),
        );

        let doh_warm = Arc::clone(&doh);
        runtime.spawn(async move {
            doh_warm.warm_up().await;
        });

        let direct_proxy =
            ShieldedSocksProxy::start(runtime.handle(), Arc::clone(&blocker), doh, Arc::clone(&offline_lock))
                .ok();
        let tor_proxy = EmbeddedTorProxy::start(
            runtime.handle(),
            Arc::clone(&blocker),
            Arc::clone(&offline_lock),
        )
        .ok();
        let tor_addr = tor_proxy
            .as_ref()
            .map(|p| p.socks5_addr())
            .unwrap_or_else(|| "127.0.0.1:9050".to_string());

        let mut broker = BrowserBroker::new(index, tor_addr);
        let embedder = LocalHashEmbedder::default();
        let vec_index = Sq8VectorIndex::new(embedder.dim());
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let vault_path = cwd.join("opensearch.osvault");
        let device_key_path = cwd.join("opensearch.device.key");
        let onboard_marker_path = cwd.join(".opensearch.onboarded");
        let device_secret = load_or_create_device_secret(&device_key_path).ok();
        let session_dir =
            std::env::temp_dir().join(format!("opensearch_session_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&session_dir);
        let (ipc_tx, ipc_rx) = mpsc::channel();
        let (bg_search_tx, bg_search_rx) = mpsc::channel();
        let (bg_img_tx, bg_img_rx) = mpsc::channel();

        let first_run = !onboard_marker_path.exists();
        let initial_omnibox = if first_run {
            if let Some(tab) = broker.tabs.first_mut() {
                tab.url = "opensearch://welcome".to_string();
                tab.title = "Welcome (Beta)".to_string();
            }
            "opensearch://welcome".to_string()
        } else {
            String::new()
        };

        Self {
            broker,
            runtime,
            direct_proxy,
            tor_proxy,
            blocker,
            cached_clients: HashMap::new(),
            embedder,
            vec_index,
            dedup: ContentDeduplicator::new(3),
            session_dir,
            tab_webviews: HashMap::new(),
            ipc_tx,
            ipc_rx,
            vault_path,
            device_key_path,
            device_secret,
            vault_passphrase: String::new(),
            vault_unlocked: false,
            show_vault_panel: false,
            omnibox: initial_omnibox,
            folder_input: cwd.display().to_string(),
            crawl_url_input: "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
            show_index_panel: false,
            show_privacy_panel: false,
            web_fallback_enabled: true,
            tor_default: false,
            security_level: SecurityLevel::Safer,
            letterbox_enabled: true,
            offline_lock,
            last_serp: None,
            last_images: Vec::new(),
            images_loaded_for: String::new(),
            ddg_next_form: None,
            last_overview: None,
            serp_tab: "all".to_string(),
            serp_page: 1,
            bg_search_tx,
            bg_search_rx,
            search_seq: 0,
            bg_search_pending: false,
            bg_img_tx,
            bg_img_rx,
            img_seq: 0,
            bg_img_pending: false,
            onboard_marker_path,
            panel_notice: None,
            safest_html_cache: HashMap::new(),
            ui_error: None,
            status_line: "Shielded (Per-Tab Isolation + DoH + Subresource Block)".to_string(),
            theme_applied: false,
            render_rev: 1,
        }
    }

    fn bump_rev(&mut self) {
        self.render_rev = self.render_rev.wrapping_add(1);
    }

    fn is_offline_locked(&self) -> bool {
        self.offline_lock.load(Ordering::Relaxed)
    }

    fn apply_chrome_theme(ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(7.0, 6.0);
        style.spacing.button_padding = Vec2::new(11.0, 5.5);
        style.spacing.window_margin = Margin::same(10.0);

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_TABSTRIP;
        visuals.window_fill = BG_TOOLBAR;
        visuals.extreme_bg_color = BG_OMNIBOX;
        visuals.faint_bg_color = BG_TOOLBAR;
        visuals.override_text_color = Some(TEXT_PRIMARY);
        visuals.selection.bg_fill = GOOGLE_BLUE.linear_multiply(0.24);
        visuals.selection.stroke = Stroke::new(1.0_f32, GOOGLE_BLUE);

        visuals.widgets.noninteractive.bg_fill = BG_TOOLBAR;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_MUTED);
        visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

        visuals.widgets.inactive.bg_fill = Color32::from_rgb(20, 23, 31);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(20, 23, 31);
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.inactive.rounding = Rounding::same(8.0);

        visuals.widgets.hovered.bg_fill = BG_HOVER;
        visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 74));
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.hovered.rounding = Rounding::same(8.0);

        visuals.widgets.active.bg_fill = BG_HOVER;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, GOOGLE_BLUE);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.active.rounding = Rounding::same(8.0);

        style.visuals = visuals;
        ctx.set_style(style);
    }

    fn push_history(&mut self, url: &str, title: &str) {
        if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
            if tab.url != url {
                tab.history.truncate(tab.history_pos + 1);
                tab.history.push(url.to_string());
                tab.history_pos = tab.history.len() - 1;
            }
            tab.url = url.to_string();
            tab.title = title.to_string();
        }
    }

    fn go_home(&mut self) {
        self.last_serp = None;
        self.last_images.clear();
        self.last_overview = None;
        self.ddg_next_form = None;
        self.ui_error = None;
        self.omnibox.clear();
        if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
            tab.rendered = None;
        }
        self.push_history("opensearch://home", "New Tab");
        self.bump_rev();
    }

    fn go_welcome(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.ui_error = None;
        self.omnibox = "opensearch://welcome".to_string();
        self.push_history("opensearch://welcome", "Welcome (Beta)");
        self.bump_rev();
    }

    fn go_vault(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.panel_notice = None;
        self.omnibox = "opensearch://vault".to_string();
        self.push_history("opensearch://vault", "Encrypted Vault");
        self.bump_rev();
    }

    fn go_index(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.panel_notice = None;
        self.omnibox = "opensearch://index".to_string();
        self.push_history("opensearch://index", "Index Library");
        self.bump_rev();
    }

    fn navigate_back(&mut self) {
        let target = {
            let tab = &mut self.broker.tabs[self.broker.active_tab];
            if tab.history_pos == 0 {
                return;
            }
            tab.history_pos -= 1;
            tab.history[tab.history_pos].clone()
        };
        self.restore_url(&target);
    }

    fn navigate_forward(&mut self) {
        let target = {
            let tab = &mut self.broker.tabs[self.broker.active_tab];
            if tab.history_pos + 1 >= tab.history.len() {
                return;
            }
            tab.history_pos += 1;
            tab.history[tab.history_pos].clone()
        };
        self.restore_url(&target);
    }

    fn restore_url(&mut self, url: &str) {
        if url == "opensearch://welcome" {
            self.last_serp = None;
            self.last_overview = None;
            self.omnibox = "opensearch://welcome".to_string();
            if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                tab.url = url.to_string();
                tab.title = "Welcome (Beta)".to_string();
            }
            self.bump_rev();
        } else if url == "opensearch://vault" {
            self.last_serp = None;
            self.last_overview = None;
            self.omnibox = "opensearch://vault".to_string();
            if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                tab.url = url.to_string();
                tab.title = "Encrypted Vault".to_string();
            }
            self.bump_rev();
        } else if url == "opensearch://index" {
            self.last_serp = None;
            self.last_overview = None;
            self.omnibox = "opensearch://index".to_string();
            if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                tab.url = url.to_string();
                tab.title = "Index Library".to_string();
            }
            self.bump_rev();
        } else if url == "opensearch://home" {
            self.last_serp = None;
            self.last_overview = None;
            self.omnibox.clear();
            if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                tab.url = url.to_string();
                tab.title = "New Tab".to_string();
            }
            self.bump_rev();
        } else if let Some(q) = url.strip_prefix("opensearch://search?q=") {
            self.run_search_internal(q, false);
        } else {
            self.open_url_internal(url, false);
        }
    }

    fn index_folder(&mut self, path_str: &str) {
        let path = PathBuf::from(path_str.trim());
        if !path.exists() {
            self.ui_error = Some(format!("Folder does not exist: {}", path.display()));
            return;
        }

        let start_doc_count;
        let added = {
            let mut idx = self.broker.index.write().unwrap();
            start_doc_count = idx.docs.len();
            match ingest_local_dir(&path, &mut idx, &mut self.dedup) {
                Ok(n) => {
                    let _ = idx.commit_lexicon();
                    for doc in &idx.docs[start_doc_count..] {
                        let emb = self.embedder.embed(&format!("{} {}", doc.title, doc.body_preview));
                        let _ = self.vec_index.insert(doc.doc_id, &emb);
                    }
                    n
                }
                Err(e) => {
                    self.ui_error = Some(format!("Failed to index folder: {e}"));
                    return;
                }
            }
        };

        self.ui_error = None;
        self.show_index_panel = false;
        self.status_line = format!("Indexed {added} local files ({} total)", start_doc_count + added);
        self.bump_rev();
    }

    fn crawl_seed_url(&mut self, seed: &str) {
        if self.is_offline_locked() {
            self.ui_error = Some("Offline Lock is active — external crawling is disabled.".to_string());
            return;
        }
        let seed_url = if seed.starts_with("http://") || seed.starts_with("https://") {
            seed.trim().to_string()
        } else {
            format!("https://{}", seed.trim())
        };

        let crawler = match AsyncCrawler::new(CrawlConfig {
            max_pages: 15,
            max_depth: 1,
            default_delay: Duration::from_millis(150),
            request_timeout: Duration::from_secs(8),
            user_agent: FingerprintShield::STANDARD_USER_AGENT.to_string(),
            respect_robots: true,
        }) {
            Ok(c) => c,
            Err(e) => {
                self.ui_error = Some(format!("Crawler init error: {e}"));
                return;
            }
        };

        let start_count;
        let report = {
            let mut idx = self.broker.index.write().unwrap();
            start_count = idx.docs.len();
            let res = self
                .runtime
                .block_on(crawler.crawl(&[&seed_url], &mut idx, &mut self.dedup));
            match res {
                Ok(r) => {
                    let _ = idx.commit_lexicon();
                    for doc in &idx.docs[start_count..] {
                        let emb = self.embedder.embed(&format!("{} {}", doc.title, doc.body_preview));
                        let _ = self.vec_index.insert(doc.doc_id, &emb);
                    }
                    r
                }
                Err(e) => {
                    self.ui_error = Some(format!("Crawl failed: {e}"));
                    return;
                }
            }
        };

        self.ui_error = None;
        self.show_index_panel = false;
        self.status_line = format!(
            "Crawled {} pages from {seed_url} ({} total)",
            report.pages_indexed,
            start_count + report.pages_indexed
        );
        self.bump_rev();
    }

    fn fetch_via_active_client(&mut self, url: &str, scope: &str) -> Result<String, String> {
        if self.is_offline_locked() {
            return Err("Offline Lock is active — external network requests are disabled.".to_string());
        }
        let active = self.broker.active_tab;
        let routing = self.broker.tabs[active].routing;
        let tab_id = self.broker.tabs[active].id;
        let partition = IsolationPartition::new(url, &format!("{scope}-{tab_id}"));

        if routing == TabRoutingMode::TorIsolated {
            if let Some(ref tor) = self.tor_proxy {
                tor.trigger_bootstrap();
                if let TorStatus::Bootstrapping(frac) = tor.status() {
                    if frac < 0.99 {
                        self.status_line =
                            format!("Tor bootstrapping ({:.0}%) — connecting...", frac * 100.0);
                    }
                }
            }
        }

        let socks_addr = match routing {
            TabRoutingMode::DirectShielded => self
                .direct_proxy
                .as_ref()
                .map(|p| p.socks5_addr())
                .unwrap_or_default(),
            TabRoutingMode::TorIsolated => self.broker.tor_socks_addr.clone(),
        };

        let isolation_id = format!("{scope}-{tab_id}");
        let page_res = if socks_addr.is_empty() {
            self.runtime
                .block_on(self.broker.direct_client.fetch_shielded(url, &partition))
        } else {
            let cache_key = format!("{socks_addr}|{isolation_id}");
            if !self.cached_clients.contains_key(&cache_key) {
                if let Ok(new_client) = ShieldedClient::new(
                    RoutingPolicy::TorIsolated {
                        socks5_addr: socks_addr,
                        isolation_id,
                    },
                    (*self.blocker).clone(),
                    "https://1.1.1.1/dns-query",
                ) {
                    self.cached_clients.insert(cache_key.clone(), new_client);
                }
            }
            if let Some(client) = self.cached_clients.get(&cache_key) {
                self.runtime.block_on(client.fetch_shielded(url, &partition))
            } else {
                self.runtime
                    .block_on(self.broker.direct_client.fetch_shielded(url, &partition))
            }
        };

        match page_res {
            Ok(page) => Ok(page.body),
            Err(e) => {
                if routing == TabRoutingMode::TorIsolated {
                    if let Some(ref tor) = self.tor_proxy {
                        match tor.status() {
                            TorStatus::Bootstrapping(f) => Err(format!(
                                "Embedded Tor (arti) is still bootstrapping ({:.0}%). Please wait a few seconds and retry.",
                                f * 100.0
                            )),
                            TorStatus::Error(err) => Err(format!("Embedded Tor error: {err}")),
                            _ => Err(format!("Tor request failed: {e}")),
                        }
                    } else {
                        Err(format!("Tor request failed: {e}"))
                    }
                } else {
                    Err(format!("Web request failed: {e}"))
                }
            }
        }
    }

    fn active_client_for(&mut self, scope: &str) -> (ShieldedClient, String) {
        let active = self.broker.active_tab;
        let routing = self.broker.tabs[active].routing;
        let tab_id = self.broker.tabs[active].id;

        if routing == TabRoutingMode::TorIsolated {
            if let Some(ref tor) = self.tor_proxy {
                tor.trigger_bootstrap();
            }
        }

        let socks_addr = match routing {
            TabRoutingMode::DirectShielded => self
                .direct_proxy
                .as_ref()
                .map(|p| p.socks5_addr())
                .unwrap_or_default(),
            TabRoutingMode::TorIsolated => self.broker.tor_socks_addr.clone(),
        };

        let isolation_id = format!("{scope}-{tab_id}");
        if !socks_addr.is_empty() {
            let cache_key = format!("{socks_addr}|{isolation_id}");
            if !self.cached_clients.contains_key(&cache_key) {
                if let Ok(new_client) = ShieldedClient::new(
                    RoutingPolicy::TorIsolated {
                        socks5_addr: socks_addr.clone(),
                        isolation_id: isolation_id.clone(),
                    },
                    (*self.blocker).clone(),
                    "https://1.1.1.1/dns-query",
                ) {
                    self.cached_clients.insert(cache_key.clone(), new_client);
                }
            }
            if let Some(c) = self.cached_clients.get(&cache_key) {
                return (c.clone(), isolation_id);
            }
        }
        (self.broker.direct_client.clone(), isolation_id)
    }

    fn spawn_bg_images_fetch(&mut self, query: &str) {
        if self.is_offline_locked() || !self.web_fallback_enabled {
            return;
        }
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let (client, isolation_id) = self.active_client_for("img");
        let tx = self.bg_img_tx.clone();
        self.img_seq = self.img_seq.wrapping_add(1);
        let seq = self.img_seq;
        let q_owned = query.to_string();
        self.bg_img_pending = true;

        self.runtime.spawn(async move {
            let mut images = Vec::new();
            let ddg_home = format!("https://duckduckgo.com/?q={encoded}");
            let part_home = IsolationPartition::new(&ddg_home, &isolation_id);
            if let Ok(page) = client.fetch_shielded(&ddg_home, &part_home).await {
                if let Some(vqd) = extract_vqd(&page.body) {
                    let ijs_url = format!(
                        "https://duckduckgo.com/i.js?l=us-en&o=json&q={encoded}&vqd={vqd}&f=,,,&p=1"
                    );
                    let part_ijs = IsolationPartition::new(&ijs_url, &isolation_id);
                    if let Ok(json_page) = client.fetch_shielded(&ijs_url, &part_ijs).await {
                        images = parse_ddg_images(&json_page.body);
                    }
                }
            }

            if images.is_empty() {
                let wiki_url = format!(
                    "https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrsearch={encoded}&gsrnamespace=6&gsrlimit=20&prop=imageinfo&iiprop=url&iiurlwidth=400&format=json"
                );
                let part_wiki = IsolationPartition::new(&wiki_url, &isolation_id);
                if let Ok(wiki_page) = client.fetch_shielded(&wiki_url, &part_wiki).await {
                    images = parse_wikimedia_images(&wiki_page.body);
                }
            }

            let _ = tx.send((seq, q_owned, images));
        });
    }

    fn process_bg_images(&mut self, ctx: &egui::Context) {
        if self.bg_img_pending {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        while let Ok((seq, q, imgs)) = self.bg_img_rx.try_recv() {
            self.bg_img_pending = false;
            if seq == self.img_seq {
                self.last_images = imgs;
                self.images_loaded_for = q;
                self.bump_rev();
            }
        }
    }

    fn device_secret_bytes(&self) -> Option<&[u8; 32]> {
        self.device_secret.as_ref().map(|k| k.as_bytes())
    }

    fn unlock_or_create_vault(&mut self) {
        let pass = self.vault_passphrase.as_bytes();
        if pass.is_empty() {
            self.ui_error = Some("Enter a vault passphrase first.".to_string());
            return;
        }
        let hw_secret = self.device_secret_bytes();

        if self.vault_path.exists() {
            match Vault::open(&self.vault_path, pass, hw_secret) {
                Ok(mut vault) => {
                    if let Ok(loaded) = InvertedIndex::load_from_vault(&mut vault) {
                        let count = loaded.docs.len();
                        let mut idx = self.broker.index.write().unwrap();
                        *idx = loaded;
                        self.vec_index = Sq8VectorIndex::new(self.embedder.dim());
                        for doc in &idx.docs {
                            let emb = self
                                .embedder
                                .embed(&format!("{} {}", doc.title, doc.body_preview));
                            let _ = self.vec_index.insert(doc.doc_id, &emb);
                        }
                        self.status_line = format!("Hardware+Vault Unlocked • {count} docs loaded");
                    } else {
                        self.status_line = "Hardware+Vault Unlocked".to_string();
                    }
                    self.vault_unlocked = true;
                    self.show_vault_panel = false;
                    self.ui_error = None;
                    self.panel_notice = Some(self.status_line.clone());
                    self.bump_rev();
                }
                Err(e) => {
                    let msg = format!("Failed to unlock vault: {e}");
                    self.ui_error = Some(msg.clone());
                    self.panel_notice = Some(msg);
                    self.bump_rev();
                }
            }
        } else {
            match Vault::create(&self.vault_path, pass, Argon2Params::production(), hw_secret) {
                Ok(mut vault) => {
                    {
                        let idx = self.broker.index.read().unwrap();
                        let _ = idx.save_to_vault(&mut vault);
                    }
                    self.vault_unlocked = true;
                    self.show_vault_panel = false;
                    self.ui_error = None;
                    self.status_line = "DPAPI-Bound Encrypted Vault Created".to_string();
                    self.panel_notice = Some(self.status_line.clone());
                    self.bump_rev();
                }
                Err(e) => {
                    let msg = format!("Failed to create vault: {e}");
                    self.ui_error = Some(msg.clone());
                    self.panel_notice = Some(msg);
                    self.bump_rev();
                }
            }
        }
    }

    fn save_index_to_vault(&mut self) {
        let pass = self.vault_passphrase.as_bytes();
        if pass.is_empty() || !self.vault_unlocked {
            self.show_vault_panel = true;
            self.ui_error = Some("Unlock your vault before saving.".to_string());
            return;
        }
        let hw_secret = self.device_secret_bytes();
        match Vault::open(&self.vault_path, pass, hw_secret) {
            Ok(mut vault) => {
                let idx = self.broker.index.read().unwrap();
                match idx.save_to_vault(&mut vault) {
                    Ok(()) => {
                        self.ui_error = None;
                        self.status_line = format!("Saved {} docs to .osvault", idx.docs.len());
                    }
                    Err(e) => self.ui_error = Some(format!("Vault save failed: {e}")),
                }
            }
            Err(e) => self.ui_error = Some(format!("Vault open failed: {e}")),
        }
    }

    fn panic_wipe_all(&mut self) {
        self.tab_webviews.clear();
        {
            let mut idx = self.broker.index.write().unwrap();
            *idx = InvertedIndex::new();
        }
        self.vec_index = Sq8VectorIndex::new(self.embedder.dim());
        self.last_serp = None;
        self.last_images.clear();
        self.last_overview = None;
        self.safest_html_cache.clear();

        if self.vault_path.exists() && !self.vault_passphrase.is_empty() {
            let hw = self.device_secret_bytes();
            if let Ok(mut v) = Vault::open(&self.vault_path, self.vault_passphrase.as_bytes(), hw) {
                let _ = v.panic_wipe();
            }
        }
        let _ = std::fs::remove_file(&self.vault_path);
        let _ = std::fs::remove_file(&self.device_key_path);
        self.vault_passphrase.clear();
        self.vault_unlocked = false;
        self.show_vault_panel = false;
        self.go_home();
        self.status_line = "PANIC WIPE COMPLETE • All local vault & history destroyed".to_string();
    }

    fn run_search(&mut self, query: &str) {
        self.run_search_internal(query, true);
    }

    fn run_search_internal(&mut self, query: &str, record_history: bool) {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        self.ui_error = None;
        self.omnibox = trimmed.to_string();
        self.ddg_next_form = None;
        self.serp_page = 1;
        self.search_seq = self.search_seq.wrapping_add(1);
        self.bg_search_pending = false;
        self.last_images.clear();
        self.images_loaded_for.clear();

        let resp = {
            let idx = self.broker.index.read().unwrap();
            Ranker::search(&idx, trimmed, 100)
        };

        if resp.results.len() < 15 && self.web_fallback_enabled && !self.is_offline_locked() {
            self.spawn_bg_ddg_fetch(trimmed, None);
        }

        if self.serp_tab == "images" && !self.is_offline_locked() {
            self.spawn_bg_images_fetch(trimmed);
        }

        let idx = self.broker.index.read().unwrap();
        let hybrid = hybrid_search_rrf(&idx, &self.vec_index, &self.embedder, trimmed, 5)
            .unwrap_or_default();
        self.last_overview = if resp.results.is_empty() {
            None
        } else {
            Some(synthesize_extractive_overview(trimmed, &hybrid))
        };
        self.last_serp = Some(resp);
        drop(idx);

        if record_history {
            self.push_history(
                &format!("opensearch://search?q={trimmed}"),
                &format!("{trimmed} - OpenSearch"),
            );
        } else if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
            tab.url = format!("opensearch://search?q={trimmed}");
            tab.title = format!("{trimmed} - OpenSearch");
        }
        self.bump_rev();
    }

    fn spawn_bg_ddg_fetch(&mut self, query: &str, form_params: Option<Vec<(String, String)>>) {
        if self.is_offline_locked() {
            return;
        }
        let active = self.broker.active_tab;
        let routing = self.broker.tabs[active].routing;
        let tab_id = self.broker.tabs[active].id;

        if routing == TabRoutingMode::TorIsolated {
            if let Some(ref tor) = self.tor_proxy {
                tor.trigger_bootstrap();
            }
        }

        let page_url = if let Some(params) = form_params {
            let qs: String = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(params.iter().map(|(k, v)| (k.as_str(), v.as_str())))
                .finish();
            format!("https://html.duckduckgo.com/html/?{qs}")
        } else {
            let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
            format!("https://html.duckduckgo.com/html/?q={encoded}")
        };

        let socks_addr = match routing {
            TabRoutingMode::DirectShielded => self
                .direct_proxy
                .as_ref()
                .map(|p| p.socks5_addr())
                .unwrap_or_default(),
            TabRoutingMode::TorIsolated => self.broker.tor_socks_addr.clone(),
        };

        let isolation_id = format!("search-{tab_id}");
        let cache_key = format!("{socks_addr}|{isolation_id}");
        if !socks_addr.is_empty() && !self.cached_clients.contains_key(&cache_key) {
            if let Ok(new_client) = ShieldedClient::new(
                RoutingPolicy::TorIsolated {
                    socks5_addr: socks_addr.clone(),
                    isolation_id: isolation_id.clone(),
                },
                (*self.blocker).clone(),
                "https://1.1.1.1/dns-query",
            ) {
                self.cached_clients.insert(cache_key.clone(), new_client);
            }
        }

        let client_opt = if socks_addr.is_empty() {
            None
        } else {
            self.cached_clients.get(&cache_key).cloned()
        };
        let fallback_client = self.broker.direct_client.clone();
        let partition = IsolationPartition::new(&page_url, &isolation_id);
        let tx = self.bg_search_tx.clone();
        let seq = self.search_seq;
        let q_owned = query.to_string();
        self.bg_search_pending = true;

        self.runtime.spawn(async move {
            let fetch_res = match client_opt {
                Some(c) => c.fetch_shielded(&page_url, &partition).await,
                None => fallback_client.fetch_shielded(&page_url, &partition).await,
            };
            let parsed = match fetch_res {
                Ok(page) => Ok(parse_ddg_html(&page.body)),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(BgSearchPayload {
                seq,
                query: q_owned,
                hits: parsed,
            });
        });
    }

    fn process_bg_search(&mut self, ctx: &egui::Context) {
        if self.bg_search_pending {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        while let Ok(payload) = self.bg_search_rx.try_recv() {
            self.bg_search_pending = false;
            if payload.seq != self.search_seq {
                continue;
            }
            match payload.hits {
                Ok((web_hits, next_form)) => {
                    self.ddg_next_form = next_form;
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);

                    {
                        let mut idx = self.broker.index.write().unwrap();
                        for hit in &web_hits {
                            if !self
                                .dedup
                                .is_duplicate_and_record(&format!("{} {}", hit.url, hit.snippet))
                            {
                                let domain = url::Url::parse(&hit.url)
                                    .ok()
                                    .and_then(|u| u.host_str().map(|h| h.to_string()))
                                    .unwrap_or_default();
                                let id = idx.add_document(DocumentInput {
                                    url: hit.url.clone(),
                                    domain,
                                    title: hit.title.clone(),
                                    headings: String::new(),
                                    anchor_text: String::new(),
                                    body: format!("{}. {}", hit.title, hit.snippet),
                                    filetype: "html".to_string(),
                                    timestamp_unix: ts,
                                });
                                let emb = self
                                    .embedder
                                    .embed(&format!("{} {}", hit.title, hit.snippet));
                                let _ = self.vec_index.insert(id, &emb);
                            }
                        }
                        let _ = idx.commit_lexicon();
                    }

                    if let Some(ref mut serp) = self.last_serp {
                        for hit in web_hits {
                            if !serp.results.iter().any(|r| r.url == hit.url) {
                                serp.results.push(hit);
                            }
                        }
                        serp.total_hits = serp.results.len();
                    }

                    let hybrid = {
                        let idx = self.broker.index.read().unwrap();
                        hybrid_search_rrf(
                            &idx,
                            &self.vec_index,
                            &self.embedder,
                            &payload.query,
                            5,
                        )
                        .unwrap_or_default()
                    };
                    if !hybrid.is_empty() {
                        self.last_overview =
                            Some(synthesize_extractive_overview(&payload.query, &hybrid));
                    }
                    self.bump_rev();
                }
                Err(err) => {
                    self.ui_error = Some(err);
                }
            }
        }
    }

    fn load_more_results(&mut self) {
        let Some(form) = self.ddg_next_form.clone() else {
            return;
        };
        let query = self.omnibox.clone();
        self.spawn_bg_ddg_fetch(&query, Some(form));
    }

    fn open_url(&mut self, raw_url: &str) {
        self.open_url_internal(raw_url, true);
    }

    fn open_url_internal(&mut self, raw_url: &str, record_history: bool) {
        let mut url = if raw_url.starts_with("http://")
            || raw_url.starts_with("https://")
            || raw_url.starts_with("file://")
        {
            raw_url.to_string()
        } else {
            format!("https://{raw_url}")
        };

        // HTTPS-Only mode: upgrade plaintext http:// to https:// for public domains.
        if let Some(rest) = url.strip_prefix("http://") {
            let is_local = rest.starts_with("localhost") || rest.starts_with("127.0.0.1");
            if !is_local {
                url = format!("https://{rest}");
            }
        }

        if (url.starts_with("http://") || url.starts_with("https://")) && self.is_offline_locked() {
            self.ui_error = Some(
                "Offline Lock is active — external website navigation is blocked.".to_string(),
            );
            return;
        }

        if url.starts_with("http") && self.broker.direct_client.blocker().should_block(&url) {
            self.ui_error = Some(format!("Blocked tracker/ad URL by Privacy Shield: {url}"));
            return;
        }

        // In Safest mode, fetch via ShieldedClient/Tor and render scriptless via pure-Rust RenderTree!
        if self.security_level == SecurityLevel::Safest
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            match self.fetch_via_active_client(&url, "safest") {
                Ok(raw_html) => {
                    let tree = RenderTree::from_html(&raw_html);
                    let page_html = render_scriptless_page_html(&url, &tree);
                    self.safest_html_cache.insert(url.clone(), page_html);
                }
                Err(err) => {
                    self.ui_error = Some(err);
                    return;
                }
            }
        }

        self.omnibox = url.clone();
        self.last_serp = None;
        self.ui_error = None;

        let host = url::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_string()))
            .unwrap_or_else(|| url.clone());
        if record_history {
            self.push_history(&url, &host);
        } else if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
            tab.url = url.clone();
            tab.title = host;
        }
        self.status_line = format!(
            "WebView2 ({})  •  {url}",
            self.security_level.label()
        );
        self.bump_rev();
    }

    fn submit_input(&mut self, raw: &str) {
        let input = raw.trim().to_string();
        if input.is_empty() {
            return;
        }
        match input.as_str() {
            "opensearch://home" => {
                self.go_home();
                return;
            }
            "opensearch://welcome" => {
                self.go_welcome();
                return;
            }
            "opensearch://vault" => {
                self.go_vault();
                return;
            }
            "opensearch://index" => {
                self.go_index();
                return;
            }
            _ => {}
        }
        let looks_like_url = input.starts_with("http://")
            || input.starts_with("https://")
            || input.starts_with("file://")
            || (!input.contains(' ') && input.contains('.'));

        if looks_like_url {
            self.open_url(&input);
        } else {
            self.run_search(&input);
        }
    }

    fn process_ipc_messages(&mut self) {
        while let Ok(msg) = self.ipc_rx.try_recv() {
            if let Some(q) = msg.strip_prefix("search:") {
                self.run_search(q);
            } else if let Some(url) = msg.strip_prefix("nav:") {
                self.open_url(url);
            } else if let Some(tab) = msg.strip_prefix("tab:") {
                self.serp_tab = tab.to_string();
                if self.serp_tab == "images" {
                    let q = self.omnibox.clone();
                    if !q.is_empty() && self.images_loaded_for != q {
                        self.spawn_bg_images_fetch(&q);
                    }
                }
                self.bump_rev();
            } else if msg == "more" || msg == "next_page" {
                self.serp_page = self.serp_page.saturating_add(1);
                let total_loaded = self
                    .last_serp
                    .as_ref()
                    .map(|s| s.results.len())
                    .unwrap_or(0);
                if self.serp_page * 10 > total_loaded && self.ddg_next_form.is_some() {
                    self.load_more_results();
                }
                self.bump_rev();
            } else if msg == "prev_page" {
                self.serp_page = self.serp_page.saturating_sub(1).max(1);
                self.bump_rev();
            } else if let Some(p_str) = msg.strip_prefix("page:") {
                if let Ok(p) = p_str.parse::<usize>() {
                    self.serp_page = p.max(1);
                    let total_loaded = self
                        .last_serp
                        .as_ref()
                        .map(|s| s.results.len())
                        .unwrap_or(0);
                    if self.serp_page * 10 > total_loaded && self.ddg_next_form.is_some() {
                        self.load_more_results();
                    }
                    self.bump_rev();
                }
            } else if msg == "home" {
                self.go_home();
            } else if msg == "open_welcome" {
                self.go_welcome();
            } else if msg == "finish_onboarding" {
                let _ = std::fs::write(&self.onboard_marker_path, b"v0.1.0-beta");
                self.go_home();
            } else if msg == "open_vault_onboarding" {
                let _ = std::fs::write(&self.onboard_marker_path, b"v0.1.0-beta");
                self.go_vault();
            } else if msg == "open_index" {
                self.go_index();
            } else if msg == "open_vault" {
                self.go_vault();
            } else if let Some(pass) = msg.strip_prefix("vault_submit:") {
                self.vault_passphrase = pass.to_string();
                self.unlock_or_create_vault();
            } else if msg == "vault_save" {
                self.save_index_to_vault();
                self.panel_notice = Some(
                    self.ui_error
                        .clone()
                        .unwrap_or_else(|| self.status_line.clone()),
                );
                self.bump_rev();
            } else if msg == "vault_wipe" {
                self.panic_wipe_all();
            } else if let Some(u) = msg.strip_prefix("crawl:") {
                self.crawl_url_input = u.to_string();
                self.crawl_seed_url(u);
                self.panel_notice = Some(
                    self.ui_error
                        .clone()
                        .unwrap_or_else(|| self.status_line.clone()),
                );
                self.bump_rev();
            } else if let Some(p) = msg.strip_prefix("index_folder:") {
                self.folder_input = p.to_string();
                self.index_folder(p);
                self.panel_notice = Some(
                    self.ui_error
                        .clone()
                        .unwrap_or_else(|| self.status_line.clone()),
                );
                self.bump_rev();
            } else if let Some(m) = msg.strip_prefix("set_mode:") {
                match m {
                    "direct" => {
                        self.offline_lock.store(false, Ordering::Relaxed);
                        self.tor_default = false;
                        if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                            tab.routing = TabRoutingMode::DirectShielded;
                        }
                    }
                    "tor" => {
                        self.offline_lock.store(false, Ordering::Relaxed);
                        self.tor_default = true;
                        if let Some(ref tor) = self.tor_proxy {
                            tor.trigger_bootstrap();
                        }
                        if let Some(tab) = self.broker.tabs.get_mut(self.broker.active_tab) {
                            tab.routing = TabRoutingMode::TorIsolated;
                        }
                    }
                    "offline" => {
                        self.offline_lock.store(true, Ordering::Relaxed);
                    }
                    _ => {}
                }
                self.bump_rev();
            } else if let Some(s) = msg.strip_prefix("set_sec:") {
                self.security_level = match s {
                    "standard" => SecurityLevel::Standard,
                    "safest" => SecurityLevel::Safest,
                    _ => SecurityLevel::Safer,
                };
                self.bump_rev();
            }
        }
    }

    fn ensure_tab_webview(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        tab_id: u64,
        routing: TabRoutingMode,
        bounds: Rect,
    ) {
        // Rebuild the tab's WebView if its SecurityLevel changed.
        if let Some(existing) = self.tab_webviews.get(&tab_id) {
            if existing.security_level == self.security_level {
                return;
            }
            self.tab_webviews.remove(&tab_id);
        }

        if routing == TabRoutingMode::TorIsolated {
            if let Some(ref tor) = self.tor_proxy {
                tor.trigger_bootstrap();
            }
        }

        let data_dir = self.session_dir.join(format!("tab_{tab_id}"));
        let _ = std::fs::create_dir_all(&data_dir);
        let mut web_ctx = WebContext::new(Some(data_dir.clone()));

        let blocker = Arc::clone(&self.blocker);
        let offline_flag = Arc::clone(&self.offline_lock);
        let preload =
            FingerprintShield::preload_hardening_js_with_level(tab_id as u32, self.security_level);
        let tx = self.ipc_tx.clone();
        let egui_ctx = ctx.clone();

        let safest_mode = self.security_level == SecurityLevel::Safest;
        let mut builder = WebViewBuilder::with_web_context(&mut web_ctx)
            .with_html("<html><body style='background:#202124'></body></html>")
            .with_bounds(bounds)
            .with_initialization_script(&preload)
            .with_ipc_handler(move |req| {
                let _ = tx.send(req.body().to_string());
                egui_ctx.request_repaint();
            })
            .with_navigation_handler(move |nav_url| {
                if offline_flag.load(Ordering::Relaxed)
                    && (nav_url.starts_with("http://") || nav_url.starts_with("https://"))
                {
                    return false;
                }
                if safest_mode
                    && nav_url.starts_with("http://")
                    && !nav_url.starts_with("http://127.0.0.1")
                    && !nav_url.starts_with("http://localhost")
                {
                    return false;
                }
                !blocker.should_block(&nav_url)
            })
            .with_new_window_req_handler(|_popup_url| false);

        let proxy_port = match routing {
            TabRoutingMode::DirectShielded => self.direct_proxy.as_ref().map(|p| p.port()),
            TabRoutingMode::TorIsolated => self.tor_proxy.as_ref().map(|p| p.port()),
        };
        if let Some(port) = proxy_port {
            builder = builder.with_proxy_config(ProxyConfig::Socks5(ProxyEndpoint {
                host: "127.0.0.1".to_string(),
                port: port.to_string(),
            }));
        }

        match builder.build_as_child(frame) {
            Ok(wv) => {
                self.tab_webviews.insert(
                    tab_id,
                    TabWebView {
                        webview: wv,
                        _web_context: web_ctx,
                        data_dir,
                        rendered_state_key: String::new(),
                        security_level: self.security_level,
                    },
                );
            }
            Err(e) => self.ui_error = Some(format!("Tab WebView2 init failed: {e}")),
        }
    }
}

impl Drop for OpenSearchApp {
    fn drop(&mut self) {
        self.tab_webviews.clear();
        if self.vault_unlocked {
            self.save_index_to_vault();
        }
        self.vault_passphrase.clear();
        let _ = std::fs::remove_dir_all(&self.session_dir);
    }
}

fn extract_vqd(html: &str) -> Option<String> {
    for marker in ["vqd=\"", "vqd='", "vqd="] {
        if let Some(pos) = html.find(marker) {
            let rest = &html[pos + marker.len()..];
            let end = rest
                .find(|c: char| !c.is_alphanumeric() && c != '-')
                .unwrap_or(rest.len());
            let tok = &rest[..end];
            if tok.len() >= 8 {
                return Some(tok.to_string());
            }
        }
    }
    None
}

fn extract_ddg_target_url(href: &str) -> String {
    if let Some(pos) = href.find("uddg=") {
        let rest = &href[pos + 5..];
        let encoded = rest.split('&').next().unwrap_or(rest);
        let decoded: String = url::form_urlencoded::parse(format!("u={encoded}").as_bytes())
            .find(|(k, _)| k == "u")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        if !decoded.is_empty() {
            return decoded;
        }
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    href.to_string()
}

fn parse_ddg_html(
    html_body: &str,
) -> (Vec<SearchResult>, Option<Vec<(String, String)>>) {
    let doc = Html::parse_document(html_body);
    let result_sel = Selector::parse(".result").unwrap();
    let title_sel = Selector::parse("a.result__a").unwrap();
    let snippet_sel = Selector::parse(".result__snippet").unwrap();
    let next_form_sel = Selector::parse(".nav-link form input[type='hidden']").unwrap();

    let next_params: Vec<(String, String)> = doc
        .select(&next_form_sel)
        .filter_map(|inp| {
            let name = inp.value().attr("name")?.to_string();
            let val = inp.value().attr("value").unwrap_or("").to_string();
            Some((name, val))
        })
        .collect();
    let next_form = if next_params.is_empty() {
        None
    } else {
        Some(next_params)
    };

    let mut web_hits = Vec::new();
    for (rank, el) in doc.select(&result_sel).take(30).enumerate() {
        let Some(a) = el.select(&title_sel).next() else {
            continue;
        };
        let title = normalize_snippet(&a.text().collect::<String>());
        let raw_href = a.value().attr("href").unwrap_or("");
        let final_url = extract_ddg_target_url(raw_href);
        if title.is_empty() || !final_url.starts_with("http") {
            continue;
        }
        let snippet = el
            .select(&snippet_sel)
            .next()
            .map(|s| normalize_snippet(&s.text().collect::<String>()))
            .unwrap_or_default();

        web_hits.push(SearchResult {
            doc_id: rank as u32,
            url: final_url,
            title,
            snippet,
            score: 100.0 - rank as f32,
        });
    }

    (web_hits, next_form)
}

fn parse_ddg_images(json_str: &str) -> Vec<ImageResult> {
    let mut images = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return images;
    };
    let Some(arr) = val.get("results").and_then(|r| r.as_array()) else {
        return images;
    };
    for item in arr.iter().take(24) {
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Image")
            .to_string();
        let image_url = item
            .get("image")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let thumb_url = item
            .get("thumbnail")
            .and_then(|v| v.as_str())
            .unwrap_or(&image_url)
            .to_string();
        let source_url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or(&image_url)
            .to_string();
        let domain = url::Url::parse(&source_url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
            .unwrap_or_else(|| "web".to_string());
        if !thumb_url.is_empty() && !source_url.is_empty() {
            images.push(ImageResult {
                title,
                image_url,
                thumb_url,
                source_url,
                domain,
            });
        }
    }
    images
}

fn parse_wikimedia_images(json_str: &str) -> Vec<ImageResult> {
    let mut images = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return images;
    };
    let Some(pages) = val
        .get("query")
        .and_then(|q| q.get("pages"))
        .and_then(|p| p.as_object())
    else {
        return images;
    };
    for (_id, page) in pages {
        let title = page
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Image")
            .trim_start_matches("File:")
            .to_string();
        if let Some(info) = page
            .get("imageinfo")
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
        {
            let image_url = info
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let thumb_url = info
                .get("thumburl")
                .and_then(|v| v.as_str())
                .unwrap_or(&image_url)
                .to_string();
            let source_url = info
                .get("descriptionurl")
                .and_then(|v| v.as_str())
                .unwrap_or(&image_url)
                .to_string();
            if !thumb_url.is_empty() {
                images.push(ImageResult {
                    title,
                    image_url,
                    thumb_url,
                    source_url,
                    domain: "commons.wikimedia.org".to_string(),
                });
            }
        }
    }
    images
}

// Vector Icon Helpers
fn icon_button(
    ui: &mut egui::Ui,
    enabled: bool,
    tooltip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> bool {
    let size = Vec2::new(28.0, 28.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        if enabled && resp.hovered() {
            ui.painter().circle_filled(rect.center(), 14.0, BG_HOVER);
        }
        let col = if !enabled {
            Color32::from_rgb(95, 99, 104)
        } else if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        draw_fn(ui.painter(), rect.center(), col);
    }
    resp.on_hover_text(tooltip).clicked() && enabled
}

fn draw_arrow_left(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(5.5, 0.0)], s);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(-0.5, -5.0)], s);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(-0.5, 5.0)], s);
}

fn draw_arrow_right(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(5.5, 0.0)], s);
    p.line_segment([c + Vec2::new(5.5, 0.0), c + Vec2::new(0.5, -5.0)], s);
    p.line_segment([c + Vec2::new(5.5, 0.0), c + Vec2::new(0.5, 5.0)], s);
}

fn draw_reload(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    let r = 5.5_f32;
    let pts: Vec<Pos2> = (0..=18)
        .map(|i| {
            let a = -0.3 + (i as f32 / 18.0) * std::f32::consts::PI * 1.55;
            Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, s));
    let tip = Pos2::new(c.x + r * (-0.3_f32).cos(), c.y + r * (-0.3_f32).sin());
    p.line_segment([tip, tip + Vec2::new(-4.0, -0.8)], s);
    p.line_segment([tip, tip + Vec2::new(-0.2, -4.0)], s);
}

fn draw_home(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    p.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(0.0, -5.5)], s);
    p.line_segment([c + Vec2::new(0.0, -5.5), c + Vec2::new(6.0, 0.0)], s);
    p.line_segment([c + Vec2::new(-4.2, -1.5), c + Vec2::new(-4.2, 5.5)], s);
    p.line_segment([c + Vec2::new(4.2, -1.5), c + Vec2::new(4.2, 5.5)], s);
    p.line_segment([c + Vec2::new(-4.2, 5.5), c + Vec2::new(4.2, 5.5)], s);
}

impl eframe::App for OpenSearchApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.theme_applied {
            Self::apply_chrome_theme(ctx);
            self.theme_applied = true;
        }

        self.process_ipc_messages();
        self.process_bg_search(ctx);
        self.process_bg_images(ctx);

        // Row 1: Chrome-style Tab Strip
        egui::TopBottomPanel::top("tab_strip")
            .frame(
                egui::Frame::none()
                    .fill(BG_TABSTRIP)
                    .inner_margin(Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut switch_to = None;
                    let mut close_id = None;
                    for (i, tab) in self.broker.tabs.iter().enumerate() {
                        let selected = i == self.broker.active_tab;
                        let fill = if selected { BG_TOOLBAR } else { Color32::TRANSPARENT };
                        let dot_col = match tab.routing {
                            TabRoutingMode::DirectShielded => GOOGLE_GREEN,
                            TabRoutingMode::TorIsolated => TOR_AMBER,
                        };
                        let label_color = if selected { TEXT_PRIMARY } else { TEXT_MUTED };

                        let stroke = if selected {
                            Stroke::new(1.0_f32, HAIRLINE)
                        } else {
                            Stroke::NONE
                        };
                        egui::Frame::none()
                            .fill(fill)
                            .stroke(stroke)
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (drect, _) =
                                        ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(drect.center(), 3.2, dot_col);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&tab.title)
                                                    .size(12.5)
                                                    .color(label_color),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        switch_to = Some(i);
                                    }
                                    if self.broker.tabs.len() > 1
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("\u{00D7}")
                                                        .size(13.0)
                                                        .color(TEXT_MUTED),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                    {
                                        close_id = Some(tab.id);
                                    }
                                });
                            });
                    }
                    if let Some(i) = switch_to {
                        self.broker.active_tab = i;
                        let url = self.broker.tabs[i].url.clone();
                        self.restore_url(&url);
                    }
                    if let Some(id) = close_id {
                        self.tab_webviews.remove(&id);
                        self.broker.close_tab(id);
                        self.bump_rev();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("+").size(16.0).color(TEXT_MUTED))
                                .frame(false),
                        )
                        .on_hover_text("New Tab")
                        .clicked()
                    {
                        let mode = if self.tor_default {
                            if let Some(ref tor) = self.tor_proxy {
                                tor.trigger_bootstrap();
                            }
                            TabRoutingMode::TorIsolated
                        } else {
                            TabRoutingMode::DirectShielded
                        };
                        self.broker.open_tab(mode, self.tor_default);
                        self.go_home();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("+ Tor").size(12.0).color(TOR_AMBER))
                                .frame(false),
                        )
                        .on_hover_text("New Tor-Isolated Tab (arti)")
                        .clicked()
                    {
                        if let Some(ref tor) = self.tor_proxy {
                            tor.trigger_bootstrap();
                        }
                        self.broker.open_tab(TabRoutingMode::TorIsolated, true);
                        self.go_home();
                    }
                });
            });

        // Row 2: Vector Navigation Icons + Pill Omnibox + Security Level / Letterbox / Offline / Index / Vault
        egui::TopBottomPanel::top("nav_toolbar")
            .frame(
                egui::Frame::none()
                    .fill(BG_TOOLBAR)
                    .inner_margin(Margin::symmetric(10.0, 6.0))
                    .stroke(Stroke::new(1.0_f32, HAIRLINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let active_tab_id = self.broker.tabs[self.broker.active_tab].id;
                    let can_back = self.broker.tabs[self.broker.active_tab].history_pos > 0;
                    let can_fwd = self.broker.tabs[self.broker.active_tab].history_pos + 1
                        < self.broker.tabs[self.broker.active_tab].history.len();

                    if icon_button(ui, can_back, "Back", draw_arrow_left) {
                        self.navigate_back();
                    }
                    if icon_button(ui, can_fwd, "Forward", draw_arrow_right) {
                        self.navigate_forward();
                    }
                    if icon_button(ui, true, "Reload", draw_reload) {
                        if let Some(twv) = self.tab_webviews.get(&active_tab_id) {
                            let _ = twv.webview.evaluate_script("location.reload()");
                        }
                    }
                    if icon_button(ui, true, "Home", draw_home) {
                        self.go_home();
                    }

                    let om_width = (ui.available_width() - 375.0).max(160.0);
                    let active_routing = self.broker.tabs[self.broker.active_tab].routing;
                    egui::Frame::none()
                        .fill(BG_OMNIBOX)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(12.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (badge, col) = if self.is_offline_locked() {
                                    ("Offline", TOR_AMBER)
                                } else {
                                    match active_routing {
                                        TabRoutingMode::DirectShielded => ("Shielded", GOOGLE_GREEN),
                                        TabRoutingMode::TorIsolated => ("Tor", TOR_AMBER),
                                    }
                                };
                                ui.label(RichText::new(badge).size(11.5).color(col));
                                let resp = ui.add_sized(
                                    [(om_width - 75.0).max(90.0), 22.0],
                                    egui::TextEdit::singleline(&mut self.omnibox)
                                        .frame(false)
                                        .hint_text("Search locally, search the web, or enter URL"),
                                );
                                if resp.clicked() || resp.gained_focus() {
                                    if let Some(twv) = self.tab_webviews.get(&active_tab_id) {
                                        let _ = twv.webview.focus_parent();
                                    }
                                    resp.request_focus();
                                }
                                if resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    let q = self.omnibox.clone();
                                    self.submit_input(&q);
                                }
                            });
                        });

                    // Security Level Slider (Standard -> Safer -> Safest)
                    let sec_col = match self.security_level {
                        SecurityLevel::Standard => TEXT_MUTED,
                        SecurityLevel::Safer => GOOGLE_GREEN,
                        SecurityLevel::Safest => TOR_AMBER,
                    };
                    if ui
                        .button(
                            RichText::new(format!("Sec: {}", self.security_level.label()))
                                .size(12.0)
                                .color(sec_col),
                        )
                        .on_hover_text("Cycle Security Level: Standard -> Safer (no WebGL/Audio) -> Safest (scriptless HTML)")
                        .clicked()
                    {
                        self.security_level = match self.security_level {
                            SecurityLevel::Standard => SecurityLevel::Safer,
                            SecurityLevel::Safer => SecurityLevel::Safest,
                            SecurityLevel::Safest => SecurityLevel::Standard,
                        };
                        self.bump_rev();
                    }

                    let priv_col = if self.is_offline_locked() || self.tor_default {
                        TOR_AMBER
                    } else if self.show_privacy_panel {
                        GOOGLE_BLUE
                    } else {
                        TEXT_PRIMARY
                    };
                    if ui
                        .button(RichText::new("Privacy").size(12.0).color(priv_col))
                        .on_hover_text("Tor Default, Letterboxing (200x100), and Offline Lock controls")
                        .clicked()
                    {
                        self.show_privacy_panel = !self.show_privacy_panel;
                        self.show_index_panel = false;
                        self.show_vault_panel = false;
                    }

                    if ui
                        .button(RichText::new("Index").size(12.0).color(TEXT_PRIMARY))
                        .on_hover_text("Open Local & Web Index Library")
                        .clicked()
                    {
                        self.show_privacy_panel = false;
                        self.go_index();
                    }

                    let vault_lbl = if self.vault_unlocked {
                        RichText::new("Vault").size(12.0).color(GOOGLE_GREEN)
                    } else {
                        RichText::new("Vault").size(12.0).color(TEXT_PRIMARY)
                    };
                    if ui
                        .button(vault_lbl)
                        .on_hover_text("Open OS-Cascade Encrypted Vault")
                        .clicked()
                    {
                        self.show_privacy_panel = false;
                        self.go_vault();
                    }

                    if ui
                        .button(RichText::new("Guide").size(12.0).color(TEXT_MUTED))
                        .on_hover_text("Open the OpenSearch Beta Tour & Plain-English Guide")
                        .clicked()
                    {
                        self.go_welcome();
                    }
                });

                if self.show_privacy_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let lb_col = if self.letterbox_enabled { GOOGLE_GREEN } else { TEXT_MUTED };
                        if ui
                            .button(RichText::new(if self.letterbox_enabled { "Letterbox: ON" } else { "Letterbox: OFF" }).size(12.0).color(lb_col))
                            .on_hover_text("Snap external web viewports to 200x100px buckets to hide screen size")
                            .clicked()
                        {
                            self.letterbox_enabled = !self.letterbox_enabled;
                        }

                        let td_col = if self.tor_default { TOR_AMBER } else { TEXT_MUTED };
                        if ui
                            .button(RichText::new(if self.tor_default { "Tor Default: ON" } else { "Tor Default: OFF" }).size(12.0).color(td_col))
                            .on_hover_text("Route all new tabs through embedded Tor (arti) automatically")
                            .clicked()
                        {
                            self.tor_default = !self.tor_default;
                            if self.tor_default {
                                if let Some(ref tor) = self.tor_proxy {
                                    tor.trigger_bootstrap();
                                }
                            }
                        }

                        let locked = self.is_offline_locked();
                        if ui
                            .button(RichText::new(if locked { "Offline Lock: ON" } else { "Offline Lock: OFF" }).size(12.0).color(if locked { TOR_AMBER } else { TEXT_MUTED }))
                            .on_hover_text("Cut all external network connections completely")
                            .clicked()
                        {
                            self.offline_lock.store(!locked, Ordering::Relaxed);
                            self.bump_rev();
                        }

                        ui.checkbox(&mut self.web_fallback_enabled, "Live Web Search");
                    });
                }

                if self.show_index_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Crawl URL:").color(TEXT_MUTED));
                        ui.add_sized(
                            [260.0, 24.0],
                            egui::TextEdit::singleline(&mut self.crawl_url_input),
                        );
                        if ui.button("Crawl Site").clicked() {
                            let u = self.crawl_url_input.clone();
                            self.crawl_seed_url(&u);
                        }
                        ui.separator();
                        ui.label(RichText::new("Folder:").color(TEXT_MUTED));
                        ui.add_sized(
                            [220.0, 24.0],
                            egui::TextEdit::singleline(&mut self.folder_input),
                        );
                        if ui.button("Index Folder").clicked() {
                            let p = self.folder_input.clone();
                            self.index_folder(&p);
                        }
                    });
                }

                if self.show_vault_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("DPAPI + Vault Passphrase:").color(TEXT_MUTED));
                        ui.add_sized(
                            [220.0, 24.0],
                            egui::TextEdit::singleline(&mut self.vault_passphrase).password(true),
                        );
                        let action_lbl = if self.vault_path.exists() {
                            "Unlock & Load"
                        } else {
                            "Create Vault"
                        };
                        if ui.button(action_lbl).clicked() {
                            self.unlock_or_create_vault();
                        }
                        if self.vault_unlocked && ui.button("Save Index").clicked() {
                            self.save_index_to_vault();
                        }
                        if ui
                            .add(egui::Button::new(RichText::new("Panic Wipe").color(ERROR_RED)))
                            .clicked()
                        {
                            self.panic_wipe_all();
                        }
                    });
                }

                if let Some(err_msg) = self.ui_error.clone() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&err_msg).color(ERROR_RED));
                        if ui.button("Dismiss").clicked() {
                            self.ui_error = None;
                        }
                    });
                }
            });

        // Footer Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(BG_TABSTRIP)
                    .inner_margin(Margin::symmetric(14.0, 5.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let tor_note = match self.tor_proxy.as_ref().map(|t| t.status()) {
                        Some(TorStatus::Ready) => "Tor: Connected".to_string(),
                        Some(TorStatus::Bootstrapping(f)) => {
                            ctx.request_repaint_after(std::time::Duration::from_millis(250));
                            format!("Tor: Bootstrapping {:.0}%", f * 100.0)
                        }
                        Some(TorStatus::Error(e)) => format!("Tor Error: {e}"),
                        Some(TorStatus::Idle) => "Tor: Standby".to_string(),
                        None => "Tor: Unavailable".to_string(),
                    };
                    let hw_note = if self.device_secret.is_some() {
                        "DPAPI Sealed"
                    } else {
                        "Passphrase Only"
                    };
                    let doc_count = self.broker.index.read().unwrap().docs.len();
                    ui.label(
                        RichText::new(format!(
                            "{}  |  {tor_note}  |  {hw_note}  |  {} tabs isolated",
                            self.status_line,
                            self.broker.tabs.len()
                        ))
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.is_offline_locked() {
                            ui.checkbox(&mut self.web_fallback_enabled, "Live Web Search");
                        } else {
                            ui.label(
                                RichText::new("0 External Network")
                                    .size(11.5)
                                    .color(TOR_AMBER),
                            );
                        }
                        ui.label(
                            RichText::new(format!("{doc_count} local docs cached"))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });

        // Main Viewport: Per-Tab Isolated WebView2 with Optional 200x100px Letterboxing
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_TABSTRIP))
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
                    "rev:{}:{}:{}:{}:{}",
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
                    Some(render_home_html(count, &terms, offline_locked))
                } else if let Some(q) = active_url.strip_prefix("opensearch://search?q=") {
                    let count = self.broker.index.read().unwrap().docs.len();
                    self.last_serp.as_ref().map(|serp| {
                        render_serp_html(
                            q,
                            serp,
                            &self.last_images,
                            self.last_overview.as_ref(),
                            &self.serp_tab,
                            count,
                            self.ddg_next_form.is_some(),
                            self.serp_page,
                        )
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
                            let _ = twv.webview.load_html(&html);
                        } else {
                            let _ = twv.webview.load_url(&active_url);
                        }
                        twv.rendered_state_key = state_key;
                    }
                }
            });
    }
}
