use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use opensearch_index::InvertedIndex;
use opensearch_ipc::{BrokerRequest, BrokerResponse, SearchHitDto, TabRoutingMode};
use opensearch_net::{
    FingerprintShield, IsolationPartition, NetError, RoutingPolicy, ShieldedClient, TrackerBlocker,
};
use opensearch_ranker::Ranker;

use crate::renderer::RenderTree;
use crate::sandbox::{JobSandbox, SandboxConfig};

/// Represents a single isolated browser tab managed by the Broker.
pub struct BrowserTab {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub history: Vec<String>,
    pub history_pos: usize,
    pub routing: TabRoutingMode,
    pub ephemeral: bool,
    pub suspended: bool,
    pub last_active: Instant,
    pub sandbox: JobSandbox,
    pub rendered: Option<RenderTree>,
}

/// Trusted Broker Process coordinating the local search index, privacy shield, and tab sandboxes.
pub struct BrowserBroker {
    pub index: Arc<RwLock<InvertedIndex>>,
    pub direct_client: ShieldedClient,
    pub tor_socks_addr: String,
    pub tabs: Vec<BrowserTab>,
    pub active_tab: usize,
    next_tab_id: u64,
}

impl BrowserBroker {
    pub fn new(index: Arc<RwLock<InvertedIndex>>, tor_socks_addr: impl Into<String>) -> Self {
        let direct_client = ShieldedClient::new(
            RoutingPolicy::DirectShielded,
            TrackerBlocker::with_builtin_rules(),
            "https://dns.quad9.net/dns-query",
        )
        .expect("direct shielded client init");

        let mut broker = Self {
            index,
            direct_client,
            tor_socks_addr: tor_socks_addr.into(),
            tabs: Vec::new(),
            active_tab: 0,
            next_tab_id: 1,
        };
        broker.open_tab(TabRoutingMode::DirectShielded, false);
        broker
    }

    /// Spawns a new OS-sandboxed tab and returns its `tab_id`.
    pub fn open_tab(&mut self, routing: TabRoutingMode, ephemeral: bool) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let sandbox = JobSandbox::create(SandboxConfig::default())
            .expect("Windows Job Object sandbox creation");

        self.tabs.push(BrowserTab {
            id,
            title: "OpenSearch".to_string(),
            url: "opensearch://home".to_string(),
            history: vec!["opensearch://home".to_string()],
            history_pos: 0,
            routing,
            ephemeral,
            suspended: false,
            last_active: Instant::now(),
            sandbox,
            rendered: None,
        });
        self.active_tab = self.tabs.len() - 1;
        id
    }

    /// Closes `tab_id` (always keeping at least 1 tab open).
    pub fn close_tab(&mut self, tab_id: u64) {
        if self.tabs.len() <= 1 {
            return;
        }
        if let Some(pos) = self.tabs.iter().position(|t| t.id == tab_id) {
            self.tabs.remove(pos);
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
        }
    }

    /// Suspends background tabs inactive longer than `idle_timeout` to conserve 16 GB host RAM.
    pub fn suspend_idle_tabs(&mut self, idle_timeout: Duration) -> usize {
        let now = Instant::now();
        let active_idx = self.active_tab;
        let mut suspended_count = 0;

        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == active_idx || tab.suspended {
                continue;
            }
            if now.duration_since(tab.last_active) >= idle_timeout {
                tab.rendered = None;
                tab.suspended = true;
                suspended_count += 1;
            }
        }
        suspended_count
    }

    /// Handles an IPC request from a sandboxed tab worker.
    pub async fn handle_ipc(&self, req: BrokerRequest) -> BrokerResponse {
        match req {
            BrokerRequest::Ping => BrokerResponse::Pong,
            BrokerRequest::Autocomplete { prefix, limit } => {
                let guard = self.index.read().unwrap();
                BrokerResponse::Suggestions(guard.autocomplete(&prefix, limit))
            }
            BrokerRequest::SearchQuery { query, limit } => {
                let guard = self.index.read().unwrap();
                let resp = Ranker::search(&guard, &query, limit);
                let results = resp
                    .results
                    .into_iter()
                    .map(|r| SearchHitDto {
                        doc_id: r.doc_id,
                        url: r.url,
                        title: r.title,
                        snippet: r.snippet,
                        score: r.score,
                    })
                    .collect();
                BrokerResponse::SearchResults {
                    total_hits: resp.total_hits,
                    elapsed_micros: resp.elapsed_micros,
                    results,
                }
            }
            BrokerRequest::FetchUrl {
                tab_id,
                url,
                top_level_site,
                routing,
            } => {
                let partition = IsolationPartition::new(&top_level_site, &format!("tab-{tab_id}"));
                let client_res = match routing {
                    TabRoutingMode::DirectShielded => {
                        self.direct_client.fetch_shielded(&url, &partition).await
                    }
                    TabRoutingMode::TorIsolated => {
                        let isolation_id = format!("{}-{}", partition.top_level_site, tab_id);
                        match ShieldedClient::new(
                            RoutingPolicy::TorIsolated {
                                socks5_addr: self.tor_socks_addr.clone(),
                                isolation_id,
                            },
                            TrackerBlocker::with_builtin_rules(),
                            "https://dns.quad9.net/dns-query",
                        ) {
                            Ok(tor_client) => tor_client.fetch_shielded(&url, &partition).await,
                            Err(e) => Err(e),
                        }
                    }
                };

                match client_res {
                    Ok(page) => BrokerResponse::FetchedDocument {
                        status: page.status,
                        content_type: page.content_type,
                        body: page.body,
                        preload_js: FingerprintShield::preload_hardening_js(tab_id as u32),
                    },
                    Err(NetError::BlockedByShield { url }) => BrokerResponse::Blocked {
                        reason: format!("Blocked tracker/ad URL: {url}"),
                    },
                    Err(e) => BrokerResponse::Error(e.to_string()),
                }
            }
        }
    }
}
