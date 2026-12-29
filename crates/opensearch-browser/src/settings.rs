//! Choices that apply before the vault is open. Nothing here says what the user has browsed.

use std::path::Path;

use opensearch_guard::providers::Provider;
use opensearch_net::SecurityLevel;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// "standard", "safer", "safest" or "text".
    pub security: String,
    pub letterbox: bool,
    pub web_search: bool,
    /// Ask the web only when this computer has few results.
    pub device_first: bool,
    pub tor_for_new_tabs: bool,
    /// Remember the text of pages that are read. Off until the user turns it on.
    pub remember_pages: bool,
    /// Keep every website's cookies, storage and Tor circuit apart, even across links.
    pub strict_sites: bool,
    /// The VPN's SOCKS5 proxy, as `host:port`. Empty when there is none.
    pub vpn_proxy: String,
    /// Where the list of a mix network's relays is, and the public key of who signs it. Both are
    /// empty when there is none.
    pub mixnet_list: String,
    pub mixnet_publisher: String,
    /// Where web searches go.
    pub web_sources: Vec<Provider>,
    pub personas: Vec<String>,
    /// Ask for Windows Hello before a saved password is used.
    pub confirm_person: bool,
    /// The local model that helps, as Ollama names it. Empty when there is none.
    pub model: String,
    /// The add-ons that are on, by the checksum of their files.
    pub addons: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            security: "standard".to_string(),
            letterbox: false,
            web_search: true,
            device_first: false,
            tor_for_new_tabs: false,
            remember_pages: false,
            strict_sites: false,
            vpn_proxy: String::new(),
            mixnet_list: String::new(),
            mixnet_publisher: String::new(),
            web_sources: vec![Provider::DuckDuckGo],
            personas: Vec::new(),
            confirm_person: false,
            model: String::new(),
            addons: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let next = path.with_extension("json.new");
        std::fs::write(&next, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(next, path)
    }

    pub fn security_level(&self) -> SecurityLevel {
        match self.security.as_str() {
            "safest" => SecurityLevel::Safest,
            "text" => SecurityLevel::TextOnly,
            "safer" => SecurityLevel::Safer,
            _ => SecurityLevel::Standard,
        }
    }
}
