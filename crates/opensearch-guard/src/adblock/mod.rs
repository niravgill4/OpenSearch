//! Ad and tracker blocking on top of Brave's `adblock` engine (EasyList syntax).

mod css;
mod hosts;
mod lists;

pub use lists::{validate_list, ListError, ListInfo, ListSource, DAY};

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use ::adblock::lists::ParseOptions;
use ::adblock::request::Request;
use ::adblock::resources::Resource;
use ::adblock::{Engine, FilterSet};
use serde::{Deserialize, Serialize};

use crate::site::{covered, host_of, site_key};
use crate::text::truncate;
use hosts::HostRules;

const BUILTIN: &str = include_str!("builtin.txt");
const MAGIC: &[u8; 5] = b"OSGB\x01";
const MAX_RULE: usize = 8 * 1024;
const MAX_URL: usize = 64 * 1024;
const MAX_ELEMENT_NAMES: usize = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Verdict {
    pub blocked: bool,
    /// The blocking rule that matched, even when an exception then allowed the request.
    pub rule: Option<String>,
    pub exception: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdBlockSettings {
    pub disabled_sites: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counters {
    pub checked: u64,
    pub blocked: u64,
    pub excepted: u64,
    pub hosts_blocked: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum AdBlockError {
    #[error(
        "the saved filter engine is damaged or from another version; rebuild it from the lists"
    )]
    BadEngine,
    #[error("the scriptlet resources are not valid JSON")]
    BadResources,
}

/// A compiled set of filter lists. `Send + Sync`: share it between threads in an `Arc`.
pub struct AdBlocker {
    engine: Engine,
    hosts: HostRules,
    settings: RwLock<AdBlockSettings>,
    checked: AtomicU64,
    blocked: AtomicU64,
    excepted: AtomicU64,
    hosts_blocked: AtomicU64,
}

const _: () = {
    const fn shareable<T: Send + Sync>() {}
    shareable::<AdBlocker>();
};

impl AdBlocker {
    /// Only the built-in starter list.
    pub fn builtin() -> Self {
        Self::from_lists::<&str>(&[])
    }

    /// The built-in list plus the given list texts.
    pub fn from_lists<S: AsRef<str>>(texts: &[S]) -> Self {
        let lists: Vec<String> = std::iter::once(BUILTIN)
            .chain(texts.iter().map(AsRef::as_ref))
            .map(|text| {
                text.lines()
                    .filter(|l| l.len() <= MAX_RULE)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect();
        let hosts = HostRules::from_lists(&lists);
        // Debug mode keeps each rule's text, so that a block can be explained.
        let mut set = FilterSet::new(true);
        for list in lists {
            set.add_filter_list(list, ParseOptions::default());
        }
        Self::assemble(Engine::new_with_filter_set(set), hosts)
    }

    fn assemble(engine: Engine, hosts: HostRules) -> Self {
        AdBlocker {
            engine,
            hosts,
            settings: RwLock::default(),
            checked: AtomicU64::new(0),
            blocked: AtomicU64::new(0),
            excepted: AtomicU64::new(0),
            hosts_blocked: AtomicU64::new(0),
        }
    }

    /// The compiled engine, for a fast start. Settings and resources are saved separately.
    pub fn serialize(&self) -> Vec<u8> {
        // A struct of two string sets always serialises.
        let hosts = serde_json::to_vec(&self.hosts).unwrap_or_default();
        let length = u32::try_from(hosts.len()).unwrap_or(u32::MAX);
        [
            MAGIC.as_slice(),
            &length.to_le_bytes(),
            &hosts,
            &self.engine.serialize(),
        ]
        .concat()
    }

    /// Loads bytes written by [`AdBlocker::serialize`]. A checksum catches damage, but it is
    /// not authentication: only load bytes this application stored itself.
    pub fn deserialize(bytes: &[u8]) -> Result<Self, AdBlockError> {
        let bad = AdBlockError::BadEngine;
        let rest = bytes.strip_prefix(MAGIC.as_slice()).ok_or(bad)?;
        let (length, rest) = rest
            .split_first_chunk::<4>()
            .ok_or(AdBlockError::BadEngine)?;
        let length = u32::from_le_bytes(*length) as usize;
        let (hosts, compiled) = rest
            .split_at_checked(length)
            .ok_or(AdBlockError::BadEngine)?;
        let hosts = serde_json::from_slice(hosts).map_err(|_| AdBlockError::BadEngine)?;
        let mut engine = Engine::default();
        engine
            .deserialize(compiled)
            .map_err(|_| AdBlockError::BadEngine)?;
        Ok(Self::assemble(engine, hosts))
    }

    /// Loads scriptlets and redirect bodies in the engine's JSON resource format.
    pub fn load_resources(&mut self, json: &str) -> Result<usize, AdBlockError> {
        let resources: Vec<Resource> =
            serde_json::from_str(json).map_err(|_| AdBlockError::BadResources)?;
        let count = resources.len();
        self.engine.use_resources(resources);
        Ok(count)
    }

    /// `resource_type` is one of `document`, `subdocument`, `script`, `stylesheet`, `image`,
    /// `font`, `media`, `xmlhttprequest`, `websocket`, `ping` or `other`.
    pub fn check(&self, url: &str, source_url: &str, resource_type: &str) -> Verdict {
        let page = if source_url.is_empty() {
            url
        } else {
            source_url
        };
        if !self.is_site_enabled(page) {
            return Verdict::default();
        }
        self.checked.fetch_add(1, Ordering::Relaxed);
        let url = truncate(url, MAX_URL);
        let request = Request::new(url, truncate(source_url, MAX_URL), resource_type, "get")
            .or_else(|_| Request::new(url, "", resource_type, "get"));
        let Ok(request) = request else {
            return Verdict::default();
        };
        let result = self.engine.check_network_request(&request);
        let verdict = Verdict {
            blocked: result.should_block(),
            rule: result.filter.and_then(|f| f.raw_line),
            exception: result.exception.and_then(|f| f.raw_line),
        };
        self.blocked
            .fetch_add(u64::from(verdict.blocked), Ordering::Relaxed);
        self.excepted
            .fetch_add(u64::from(verdict.exception.is_some()), Ordering::Relaxed);
        verdict
    }

    /// For the proxy, which sees only host names. True only for rules that block a whole host.
    /// A site switched off by the user is allowed as a destination; the proxy cannot tell which
    /// page asked, so third-party hosts that page uses stay blocked here.
    pub fn blocks_host(&self, host: &str) -> bool {
        let Some(host) = host_of(host) else {
            return false;
        };
        let blocks = self.hosts.blocks(&host) && self.is_site_enabled(&host);
        self.hosts_blocked
            .fetch_add(u64::from(blocks), Ordering::Relaxed);
        blocks
    }

    /// CSS hiding the elements that list rules name for this page.
    pub fn cosmetic_css(&self, url: &str) -> String {
        if !self.is_site_enabled(url) {
            return String::new();
        }
        let found = self.engine.url_cosmetic_resources(truncate(url, MAX_URL));
        css::hide_rules(found.hide_selectors.into_iter().collect())
    }

    /// CSS for generic rules, given class names and ids that are present on the page.
    pub fn cosmetic_css_for_elements<S: AsRef<str>>(
        &self,
        url: &str,
        classes: &[S],
        ids: &[S],
    ) -> String {
        if !self.is_site_enabled(url) {
            return String::new();
        }
        let found = self.engine.url_cosmetic_resources(truncate(url, MAX_URL));
        if found.generichide {
            return String::new();
        }
        let exceptions: HashSet<String> = found.exceptions;
        let selectors = self.engine.hidden_class_id_selectors(
            classes.iter().take(MAX_ELEMENT_NAMES),
            ids.iter().take(MAX_ELEMENT_NAMES),
            &exceptions,
        );
        css::hide_rules(selectors)
    }

    /// Procedural and action filters for this page, as the engine's JSON, for a page script.
    pub fn procedural_actions(&self, url: &str) -> Vec<String> {
        if !self.is_site_enabled(url) {
            return Vec::new();
        }
        let found = self.engine.url_cosmetic_resources(truncate(url, MAX_URL));
        let mut actions: Vec<String> = found.procedural_actions.into_iter().collect();
        actions.sort_unstable();
        actions
    }

    /// Scriptlets to inject at document start. Empty until resources are loaded.
    pub fn injected_script(&self, url: &str) -> String {
        if !self.is_site_enabled(url) {
            return String::new();
        }
        self.engine
            .url_cosmetic_resources(truncate(url, MAX_URL))
            .injected_script
    }

    pub fn is_site_enabled(&self, url: &str) -> bool {
        !covered(
            &self
                .settings
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .disabled_sites,
            url,
        )
    }

    pub fn set_site_enabled(&self, site: &str, enabled: bool) {
        let Some(key) = site_key(site) else {
            return;
        };
        let mut settings = self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if enabled {
            settings.disabled_sites.remove(&key);
        } else {
            settings.disabled_sites.insert(key);
        }
    }

    pub fn settings(&self) -> AdBlockSettings {
        self.settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn apply_settings(&self, settings: &AdBlockSettings) {
        self.settings
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_from(settings);
    }

    pub fn counters(&self) -> Counters {
        Counters {
            checked: self.checked.load(Ordering::Relaxed),
            blocked: self.blocked.load(Ordering::Relaxed),
            excepted: self.excepted.load(Ordering::Relaxed),
            hosts_blocked: self.hosts_blocked.load(Ordering::Relaxed),
        }
    }
}
