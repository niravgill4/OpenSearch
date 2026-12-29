//! Application state and behaviour: navigation, search, vault, tab WebViews and the string
//! commands that internal pages and the window chrome send. Drawing lives in `chrome.rs`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;
use opensearch_ai::{
    hybrid_search_rrf, synthesize_extractive_overview, AiOverview, Embedder, LocalHashEmbedder,
    Sq8VectorIndex,
};
use opensearch_crawler::{ingest_local_dir, AsyncCrawler, ContentDeduplicator, CrawlConfig};
use opensearch_index::{DocumentInput, InvertedIndex};
use opensearch_ipc::TabRoutingMode;
use opensearch_net::{
    DohResolver, EmbeddedTorProxy, FingerprintShield, IsolatedListener, IsolationPartition, RoutingPolicy,
    SecurityLevel, ShieldedClient, ShieldedSocksProxy, TorStatus, TrackerBlocker,
};
use opensearch_ranker::{Ranker, SearchResponse, SearchResult};
use opensearch_vault::{load_or_create_device_secret, Argon2Params, LockedKey, Vault};
use scraper::{Html, Selector};
use wry::{ProxyConfig, ProxyEndpoint, Rect, WebContext, WebView, WebViewBuilder};

use crate::broker::BrowserBroker;
use crate::ipc_guard::{new_token, open_message};
use crate::renderer::RenderTree;
#[cfg(windows)]
use crate::webview_args::browser_args;
use crate::search_page::{normalize_snippet, render_scriptless_page_html, ImageResult};

pub(crate) struct TabWebView {
    pub(crate) webview: WebView,
    pub(crate) _web_context: WebContext,
    pub(crate) data_dir: PathBuf,
    pub(crate) rendered_state_key: String,
    pub(crate) security_level: SecurityLevel,
    pub(crate) routing: TabRoutingMode,
    /// The tab's own Tor port, closed with the tab.
    pub(crate) _tor_port: Option<IsolatedListener>,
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
    pub(crate) broker: BrowserBroker,
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) direct_proxy: Option<ShieldedSocksProxy>,
    pub(crate) tor_proxy: Option<EmbeddedTorProxy>,
    pub(crate) blocker: Arc<TrackerBlocker>,
    pub(crate) cached_clients: HashMap<String, ShieldedClient>,
    pub(crate) embedder: LocalHashEmbedder,
    pub(crate) vec_index: Sq8VectorIndex,
    pub(crate) dedup: ContentDeduplicator,
    pub(crate) session_dir: PathBuf,
    pub(crate) tab_webviews: HashMap<u64, TabWebView>,
    pub(crate) ipc_token: String,
    pub(crate) webviews_built: u64,
    pub(crate) wipe_armed: bool,
    pub(crate) ipc_tx: Sender<String>,
    pub(crate) ipc_rx: Receiver<String>,
    pub(crate) vault_path: PathBuf,
    pub(crate) device_key_path: PathBuf,
    pub(crate) device_secret: Option<LockedKey>,
    pub(crate) vault_passphrase: String,
    pub(crate) vault_unlocked: bool,
    pub(crate) show_vault_panel: bool,
    pub(crate) omnibox: String,
    pub(crate) folder_input: String,
    pub(crate) crawl_url_input: String,
    pub(crate) show_index_panel: bool,
    pub(crate) show_privacy_panel: bool,
    pub(crate) web_fallback_enabled: bool,
    pub(crate) tor_default: bool,
    pub(crate) security_level: SecurityLevel,
    pub(crate) letterbox_enabled: bool,
    pub(crate) offline_lock: Arc<AtomicBool>,
    pub(crate) last_serp: Option<SearchResponse>,
    pub(crate) last_images: Vec<ImageResult>,
    pub(crate) images_loaded_for: String,
    pub(crate) ddg_next_form: Option<Vec<(String, String)>>,
    pub(crate) last_overview: Option<AiOverview>,
    pub(crate) serp_tab: String,
    pub(crate) serp_page: usize,
    pub(crate) bg_search_tx: Sender<BgSearchPayload>,
    pub(crate) bg_search_rx: Receiver<BgSearchPayload>,
    pub(crate) search_seq: u64,
    pub(crate) bg_search_pending: bool,
    pub(crate) bg_img_tx: Sender<(u64, String, Vec<ImageResult>)>,
    pub(crate) bg_img_rx: Receiver<(u64, String, Vec<ImageResult>)>,
    pub(crate) img_seq: u64,
    pub(crate) bg_img_pending: bool,
    pub(crate) onboard_marker_path: PathBuf,
    pub(crate) panel_notice: Option<String>,
    pub(crate) safest_html_cache: HashMap<String, String>,
    pub(crate) ui_error: Option<String>,
    pub(crate) status_line: String,
    pub(crate) theme_applied: bool,
    pub(crate) render_rev: u64,
}

pub(crate) struct BgSearchPayload {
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
            ipc_token: new_token(),
            webviews_built: 0,
            wipe_armed: false,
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

    pub(crate) fn bump_rev(&mut self) {
        self.render_rev = self.render_rev.wrapping_add(1);
    }

    pub(crate) fn is_offline_locked(&self) -> bool {
        self.offline_lock.load(Ordering::Relaxed)
    }

    pub(crate) fn push_history(&mut self, url: &str, title: &str) {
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

    pub(crate) fn go_home(&mut self) {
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

    pub(crate) fn go_welcome(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.ui_error = None;
        self.omnibox = "opensearch://welcome".to_string();
        self.push_history("opensearch://welcome", "Welcome (Beta)");
        self.bump_rev();
    }

    pub(crate) fn go_vault(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.panel_notice = None;
        self.omnibox = "opensearch://vault".to_string();
        self.push_history("opensearch://vault", "Encrypted Vault");
        self.bump_rev();
    }

    pub(crate) fn go_index(&mut self) {
        self.last_serp = None;
        self.last_overview = None;
        self.panel_notice = None;
        self.omnibox = "opensearch://index".to_string();
        self.push_history("opensearch://index", "Index Library");
        self.bump_rev();
    }

    pub(crate) fn navigate_back(&mut self) {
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

    pub(crate) fn navigate_forward(&mut self) {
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

    pub(crate) fn restore_url(&mut self, url: &str) {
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

    pub(crate) fn index_folder(&mut self, path_str: &str) {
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

    pub(crate) fn crawl_seed_url(&mut self, seed: &str) {
        if self.is_offline_locked() {
            self.ui_error = Some("Offline Lock is active — external crawling is disabled.".to_string());
            return;
        }
        let seed_url = if seed.starts_with("http://") || seed.starts_with("https://") {
            seed.trim().to_string()
        } else {
            format!("https://{}", seed.trim())
        };

        // Over the tab's route, so a crawl shows no more than browsing does.
        let client = match self.active_client_for("crawl") {
            Ok((client, _)) => client,
            Err(e) => {
                self.ui_error = Some(e);
                return;
            }
        };
        let tor_tab =
            self.broker.tabs[self.broker.active_tab].routing == TabRoutingMode::TorIsolated;
        if tor_tab && !matches!(self.tor_proxy.as_ref().map(|t| t.status()), None | Some(TorStatus::Ready)) {
            self.ui_error = Some("Tor is still connecting. Try the crawl again in a moment.".to_string());
            return;
        }
        let crawler = AsyncCrawler::with_fetcher(
            client,
            CrawlConfig {
                max_pages: 15,
                max_depth: 1,
                default_delay: Duration::from_millis(150),
                request_timeout: Duration::from_secs(8),
                user_agent: FingerprintShield::STANDARD_USER_AGENT.to_string(),
                respect_robots: true,
            },
        );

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

    pub(crate) fn fetch_via_active_client(&mut self, url: &str, scope: &str) -> Result<String, String> {
        if self.is_offline_locked() {
            return Err("Offline Lock is active — external network requests are disabled.".to_string());
        }
        let active = self.broker.active_tab;
        let routing = self.broker.tabs[active].routing;
        let tab_id = self.broker.tabs[active].id;
        let partition = IsolationPartition::new(url, &format!("{scope}-{tab_id}"));

        if routing == TabRoutingMode::TorIsolated {
            if let Some(TorStatus::Bootstrapping(frac)) = self.tor_proxy.as_ref().map(|t| t.status())
            {
                if frac < 0.99 {
                    self.status_line =
                        format!("Tor bootstrapping ({:.0}%) — connecting...", frac * 100.0);
                }
            }
        }

        let client = self.client_for(routing, &format!("{scope}-{tab_id}"))?;
        let page_res = self.runtime.block_on(client.fetch_shielded(url, &partition));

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

    /// The client for `routing`. It fails rather than connect without the route's proxy.
    pub(crate) fn client_for(
        &mut self,
        routing: TabRoutingMode,
        isolation_id: &str,
    ) -> Result<ShieldedClient, String> {
        let socks5_addr = match routing {
            TabRoutingMode::DirectShielded => self
                .direct_proxy
                .as_ref()
                .map(|p| p.socks5_addr())
                .ok_or("The privacy proxy is not running, so nothing was sent.")?,
            TabRoutingMode::TorIsolated => {
                if let Some(ref tor) = self.tor_proxy {
                    tor.trigger_bootstrap();
                }
                self.broker.tor_socks_addr.clone()
            }
        };
        let cache_key = format!("{socks5_addr}|{isolation_id}");
        if let Some(client) = self.cached_clients.get(&cache_key) {
            return Ok(client.clone());
        }
        let client = ShieldedClient::new(
            RoutingPolicy::TorIsolated {
                socks5_addr,
                isolation_id: isolation_id.to_string(),
            },
            (*self.blocker).clone(),
            "https://1.1.1.1/dns-query",
        )
        .map_err(|e| format!("Could not set up the connection, so nothing was sent: {e}"))?;
        self.cached_clients.insert(cache_key, client.clone());
        Ok(client)
    }

    pub(crate) fn active_client_for(&mut self, scope: &str) -> Result<(ShieldedClient, String), String> {
        let tab = &self.broker.tabs[self.broker.active_tab];
        let (routing, isolation_id) = (tab.routing, format!("{scope}-{}", tab.id));
        let client = self.client_for(routing, &isolation_id)?;
        Ok((client, isolation_id))
    }

    pub(crate) fn spawn_bg_images_fetch(&mut self, query: &str) {
        if self.is_offline_locked() || !self.web_fallback_enabled {
            return;
        }
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        let (client, isolation_id) = match self.active_client_for("img") {
            Ok(found) => found,
            Err(e) => {
                self.ui_error = Some(e);
                return;
            }
        };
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

    pub(crate) fn process_bg_images(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn device_secret_bytes(&self) -> Option<&[u8; 32]> {
        self.device_secret.as_ref().map(|k| k.as_bytes())
    }

    pub(crate) fn unlock_or_create_vault(&mut self) {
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

    pub(crate) fn save_index_to_vault(&mut self) {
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

    pub(crate) fn panic_wipe_all(&mut self) {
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

    pub(crate) fn run_search(&mut self, query: &str) {
        self.run_search_internal(query, true);
    }

    pub(crate) fn run_search_internal(&mut self, query: &str, record_history: bool) {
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

    pub(crate) fn spawn_bg_ddg_fetch(&mut self, query: &str, form_params: Option<Vec<(String, String)>>) {
        if self.is_offline_locked() {
            return;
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

        let (client, isolation_id) = match self.active_client_for("search") {
            Ok(found) => found,
            Err(e) => {
                self.ui_error = Some(e);
                return;
            }
        };
        let partition = IsolationPartition::new(&page_url, &isolation_id);
        let tx = self.bg_search_tx.clone();
        let seq = self.search_seq;
        let q_owned = query.to_string();
        self.bg_search_pending = true;

        self.runtime.spawn(async move {
            let fetch_res = client.fetch_shielded(&page_url, &partition).await;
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

    pub(crate) fn process_bg_search(&mut self, ctx: &egui::Context) {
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

    pub(crate) fn load_more_results(&mut self) {
        let Some(form) = self.ddg_next_form.clone() else {
            return;
        };
        let query = self.omnibox.clone();
        self.spawn_bg_ddg_fetch(&query, Some(form));
    }

    pub(crate) fn open_url(&mut self, raw_url: &str) {
        self.open_url_internal(raw_url, true);
    }

    pub(crate) fn open_url_internal(&mut self, raw_url: &str, record_history: bool) {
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

    pub(crate) fn submit_input(&mut self, raw: &str) {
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

    pub(crate) fn process_ipc_messages(&mut self) {
        while let Ok(sealed) = self.ipc_rx.try_recv() {
            let Some(msg) = open_message(&sealed, &self.ipc_token) else {
                continue;
            };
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

    pub(crate) fn ensure_tab_webview(
        &mut self,
        ctx: &egui::Context,
        frame: &eframe::Frame,
        tab_id: u64,
        routing: TabRoutingMode,
        bounds: Rect,
    ) {
        // Rebuild the tab's WebView if its SecurityLevel or route changed: the proxy is fixed
        // when a WebView is made.
        if let Some(existing) = self.tab_webviews.get(&tab_id) {
            if existing.security_level == self.security_level && existing.routing == routing {
                return;
            }
            self.tab_webviews.remove(&tab_id);
        }

        let mut tor_port = None;
        let proxy_port = match routing {
            TabRoutingMode::DirectShielded => self.direct_proxy.as_ref().map(|p| p.port()),
            TabRoutingMode::TorIsolated => {
                if let Some(ref tor) = self.tor_proxy {
                    tor.trigger_bootstrap();
                    tor_port = tor.listen_isolated(&format!("tab-{tab_id}")).ok();
                }
                tor_port.as_ref().map(IsolatedListener::port)
            }
        };
        let Some(proxy_port) = proxy_port else {
            self.ui_error = Some("The privacy proxy is not running, so the page was not opened.".to_string());
            return;
        };

        // A folder is not reused: the previous WebView may still hold it, with its old proxy.
        self.webviews_built += 1;
        let data_dir = self
            .session_dir
            .join(format!("tab_{tab_id}_{}", self.webviews_built));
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

        builder = builder.with_proxy_config(ProxyConfig::Socks5(ProxyEndpoint {
            host: "127.0.0.1".to_string(),
            port: proxy_port.to_string(),
        }));
        #[cfg(windows)]
        {
            use wry::WebViewBuilderExtWindows;
            builder = builder.with_additional_browser_args(browser_args(proxy_port));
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
                        routing,
                        _tor_port: tor_port,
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
