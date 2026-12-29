//! Settings, choices for one website, and the lists of ads to block.

use opensearch_guard::adblock::{AdBlocker, ListSource};
use opensearch_guard::providers::Provider;
use opensearch_guard::rules::{Permission, RankAction, Setting};
use opensearch_guard::site_of;
use opensearch_net::IsolationPartition;

use super::Form;
use crate::app::{now, Job, OpenSearchApp};
use crate::filters::Filters;
use crate::pages::preferences;
use crate::search_page::count;
use crate::tabs::Route;

/// The sources offered by name. Others are added by address.
pub(crate) const SOURCES: [(&str, Provider); 5] = [
    ("duckduckgo", Provider::DuckDuckGo),
    ("mojeek", Provider::Mojeek),
    ("brave", Provider::Brave),
    ("marginalia", Provider::Marginalia),
    ("wikipedia", Provider::Wikipedia),
];

impl OpenSearchApp {
    pub(super) fn preferences_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "vpn_proxy" => {
                let address = Form::read(value).text("vpn_proxy").trim().trim_start_matches("socks5://").to_string();
                let valid = address.rsplit_once(':').is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok());
                if !address.is_empty() && !valid {
                    self.tell(id, "Type it as host:port, such as 127.0.0.1:1080.");
                    return true;
                }
                self.settings.vpn_proxy = address;
                self.save_settings();
                // Pages already open keep the way out they were opened with.
                self.tell(id, "Saved. It applies to websites you open from now on.");
            }
            "source" => {
                let (name, on) = value.split_once(':').unwrap_or((value, "on"));
                if let Some((_, provider)) = SOURCES.iter().find(|(n, _)| *n == name) {
                    self.settings.web_sources.retain(|p| p != provider);
                    if on == "on" {
                        self.settings.web_sources.push(provider.clone());
                    }
                    self.save_settings();
                }
            }
            "source_add" => {
                let address = value.trim().trim_end_matches('/').to_string();
                let provider = if address.contains("%s") {
                    Provider::Custom { template: address }
                } else {
                    Provider::Searx { instance: address }
                };
                if provider.request_url("test", 1).is_none() {
                    self.tell(id, "That is not a complete https address.");
                } else {
                    self.settings.web_sources.push(provider);
                    self.save_settings();
                    self.redraw_own_pages();
                }
            }
            "source_remove" => {
                self.settings.web_sources.retain(|p| source_address(p).is_none_or(|a| a != value));
                self.save_settings();
                self.redraw_own_pages();
            }
            "ads_update" => self.update_lists(),
            "site_settings" => {
                let site = site_of(value);
                if site.is_empty() {
                    self.tell(id, "That is not a website address.");
                } else {
                    self.open_page("site", &[("site", &site)]);
                }
            }
            "site_route" | "site_rank" | "site_ads" | "site_remember" | "site_permission" => {
                if let Some(site) = self.page_argument("site") {
                    self.set_for_site(&site, name, value);
                    self.changed();
                    self.redraw_own_pages();
                }
            }
            _ => return false,
        }
        true
    }

    fn set_for_site(&mut self, site: &str, what: &str, value: &str) {
        let private = &mut self.private;
        match what {
            "site_route" => {
                let route = match value {
                    "tor" => Some(opensearch_guard::Route::Tor),
                    "vpn" => Some(opensearch_guard::Route::Vpn),
                    "mixnet" => Some(opensearch_guard::Route::Mixnet),
                    _ => None,
                };
                private.routes.set(site, route);
            }
            "site_rank" => {
                let action = match value {
                    "pin" => Some(RankAction::Pin),
                    "boost" => Some(RankAction::Boost),
                    "lower" => Some(RankAction::Lower),
                    "block" => Some(RankAction::Block),
                    _ => None,
                };
                private.ranking.set(site, action);
            }
            "site_ads" => {
                let ads = self.filters.ads().read().unwrap();
                ads.set_site_enabled(site, value == "on");
                private.ads = ads.settings();
            }
            "site_remember" => match value {
                "never" => drop(private.forget.never_remember(site)),
                "always" => drop(private.forget.always_remember(site)),
                _ => private.forget.forget_choice(site),
            },
            _ => {
                let (name, setting) = value.split_once(':').unwrap_or_default();
                if let Some(permission) = Permission::ALL.into_iter().find(|p| format!("{p:?}") == name) {
                    let setting = match setting {
                        "allow" => Setting::Allow,
                        "block" => Setting::Block,
                        _ => Setting::Ask,
                    };
                    private.permissions.set(site, permission, setting);
                }
            }
        }
    }

    pub(super) fn preferences_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        Some(match name {
            "settings" => preferences::settings(&preferences::SettingsView {
                settings: &self.settings,
                lists: &load_lists(&self.paths.filters),
                site: &self.last_website().unwrap_or_default(),
                now: now(),
                notice,
            }),
            "site" => {
                let site = self.page_argument("site")?;
                let url = format!("https://{site}/");
                preferences::site(&preferences::SiteView {
                    site: &site,
                    route: self.private.routes.sites.get(&site).copied(),
                    rank: self.private.ranking.action_for(&url),
                    ads: self.filters.ads().read().unwrap().is_site_enabled(&url),
                    remember: if self.private.forget.never.contains(&site) {
                        "never"
                    } else if self.private.forget.allowed.contains(&site) {
                        "always"
                    } else {
                        "usual"
                    },
                    permissions: Permission::ALL.map(|p| (p, self.private.permissions.setting(&url, p))).to_vec(),
                    vpn: !self.settings.vpn_proxy.is_empty(),
                    mixnet: !self.settings.mixnet_publisher.is_empty(),
                    kept: self.vault.is_some(),
                    notice,
                })
            }
            _ => return None,
        })
    }

    /// Moves the current tab to the connection the user chose for `url`'s site. A choice never
    /// takes a tab off Tor, because the user may have picked Tor for this visit.
    pub(crate) fn use_route_for(&mut self, url: &str) {
        let site = site_of(url);
        let route = match self.private.routes.sites.get(&site) {
            Some(opensearch_guard::Route::Tor) => Route::Tor,
            Some(opensearch_guard::Route::Vpn) => Route::Vpn,
            Some(opensearch_guard::Route::Mixnet) => Route::Mixnet,
            _ => return,
        };
        if self.tab().route == Route::Direct {
            if route == Route::Tor {
                self.wake_tor();
            }
            self.tab_mut().route = route;
        }
    }

    /// Downloads the lists of ads and trackers, and uses them at once.
    fn update_lists(&mut self) {
        let tab = self.tab().id;
        let client = match self.client(self.tab().route, "lists") {
            Ok(client) => client,
            Err(e) => return self.tell(tab, e),
        };
        self.tell(tab, "Downloading the lists…");
        let folder = self.paths.filters.clone();
        self.spawn(async move {
            let mut lists = load_lists(&folder);
            let mut failed = 0;
            let _ = std::fs::create_dir_all(&folder);
            for (at, list) in lists.iter_mut().enumerate() {
                let page = client.fetch_shielded(&list.url, &IsolationPartition::new(&list.url, "lists")).await;
                let kept = page.is_ok_and(|page| {
                    page.status == 200
                        && list.apply_download(&page.body, None, now()).is_ok()
                        && std::fs::write(folder.join(format!("{at}.txt")), &page.body).is_ok()
                });
                failed += usize::from(!kept);
            }
            let done = lists.len() - failed;
            let saved = serde_json::to_vec(&lists).map(|json| std::fs::write(folder.join("lists.json"), json));
            let blocker = tokio::task::spawn_blocking(move || Filters::blocker_from(&folder)).await.ok().flatten();
            Box::new(move |app: &mut OpenSearchApp| {
                if let Some(blocker) = blocker {
                    blocker.apply_settings(&app.private.ads);
                    *app.filters.ads().write().unwrap() = blocker;
                }
                let failed = match (failed, saved) {
                    (0, Ok(Ok(()))) => String::new(),
                    (0, _) => " They could not be saved, so they are used until you close OpenSearch.".to_string(),
                    (n, _) => format!(" {} not be downloaded.", count(n, "list could", "lists could")),
                };
                app.tell(tab, format!("Updated {}.{failed}", count(done, "list", "lists")));
            }) as Job
        });
    }
}

/// The address of a source the user added, or `None` for the usual ones.
pub(crate) fn source_address(provider: &Provider) -> Option<&str> {
    match provider {
        Provider::Searx { instance } => Some(instance),
        Provider::Custom { template } => Some(template),
        _ => None,
    }
}

fn load_lists(folder: &std::path::Path) -> Vec<ListSource> {
    std::fs::read(folder.join("lists.json"))
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_else(ListSource::defaults)
}

impl Filters {
    /// The blocker made from downloaded lists, if there are any.
    pub fn blocker_from(folder: &std::path::Path) -> Option<AdBlocker> {
        let texts: Vec<String> = (0..load_lists(folder).len())
            .filter_map(|at| std::fs::read_to_string(folder.join(format!("{at}.txt"))).ok())
            .collect();
        (!texts.is_empty()).then(|| AdBlocker::from_lists(&texts))
    }
}
