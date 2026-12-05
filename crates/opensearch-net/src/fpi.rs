use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use url::Url;

/// Partition key for First-Party Isolation (FPI): `(top_level_site, profile_id)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IsolationPartition {
    pub top_level_site: String,
    pub profile_id: String,
}

impl IsolationPartition {
    pub fn new(top_level_url: &str, profile_id: &str) -> Self {
        let site = extract_site_key(top_level_url);
        Self {
            top_level_site: site,
            profile_id: profile_id.to_string(),
        }
    }
}

/// First-Party Isolated cookie jar that blocks third-party cookies and prevents
/// cross-site cookie correlation.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct FirstPartyCookieJar {
    partitions: HashMap<IsolationPartition, HashMap<String, String>>,
}

impl FirstPartyCookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores a `Set-Cookie` (`name=value; ...`) only if `request_url` is first-party to `partition`.
    /// Returns `true` if stored, `false` if blocked as third-party.
    pub fn store_set_cookie(
        &mut self,
        partition: &IsolationPartition,
        request_url: &str,
        set_cookie_header: &str,
    ) -> bool {
        let req_site = extract_site_key(request_url);
        if req_site != partition.top_level_site {
            // Strict third-party cookie block
            return false;
        }

        let Some(nv) = set_cookie_header.split(';').next() else {
            return false;
        };
        let Some((name, val)) = nv.split_once('=') else {
            return false;
        };
        let name = name.trim();
        if name.is_empty() {
            return false;
        }

        self.partitions
            .entry(partition.clone())
            .or_default()
            .insert(name.to_string(), val.trim().to_string());
        true
    }

    /// Returns the `Cookie` header value for `request_url` within `partition` (only if first-party).
    pub fn cookie_header_for(
        &self,
        partition: &IsolationPartition,
        request_url: &str,
    ) -> Option<String> {
        let req_site = extract_site_key(request_url);
        if req_site != partition.top_level_site {
            return None;
        }
        let jar = self.partitions.get(partition)?;
        if jar.is_empty() {
            return None;
        }
        let mut pairs: Vec<String> = jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        pairs.sort();
        Some(pairs.join("; "))
    }

    /// Wipes all cookies for a given `profile_id` (e.g., on ephemeral tab close).
    pub fn wipe_profile(&mut self, profile_id: &str) {
        self.partitions.retain(|k, _| k.profile_id != profile_id);
    }
}

/// Extracts a normalized registrable-like site key (last 2 DNS labels, or full host for IP/localhost).
pub fn extract_site_key(raw_url: &str) -> String {
    let Ok(parsed) = Url::parse(raw_url) else {
        return raw_url.to_lowercase();
    };
    let Some(host) = parsed.host_str().map(|h| h.to_lowercase()) else {
        return String::new();
    };
    if host == "localhost" || host.parse::<std::net::IpAddr>().is_ok() {
        return host;
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() >= 2 {
        format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1])
    } else {
        host
    }
}
