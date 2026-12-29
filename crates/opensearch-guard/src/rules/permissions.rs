//! What each site may do with the camera, microphone, location and so on.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::site::{chain, host_of, site_key};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Permission {
    #[default]
    Camera,
    Microphone,
    Location,
    Notifications,
    Clipboard,
}

impl Permission {
    pub const ALL: [Permission; 5] = [
        Permission::Camera,
        Permission::Microphone,
        Permission::Location,
        Permission::Notifications,
        Permission::Clipboard,
    ];

    fn words(self) -> &'static str {
        match self {
            Permission::Camera => "use your camera",
            Permission::Microphone => "use your microphone",
            Permission::Location => "know your location",
            Permission::Notifications => "send you notifications",
            Permission::Clipboard => "read your clipboard",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Setting {
    #[default]
    Ask,
    Block,
    AllowOnce,
    /// Until the visit with this id ends.
    AllowVisit {
        visit: u64,
    },
    AllowUntil {
        until: u64,
    },
    Allow,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    #[default]
    Ask,
    Allow,
    Block,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SitePermissions {
    pub sites: BTreeMap<String, BTreeMap<Permission, Setting>>,
}

impl SitePermissions {
    /// `Setting::Ask` removes the grant. Returns false if the input is not a site.
    pub fn set(&mut self, site: &str, permission: Permission, setting: Setting) -> bool {
        let Some(key) = site_key(site) else {
            return false;
        };
        let grants = self.sites.entry(key).or_default();
        match setting {
            Setting::Ask => grants.remove(&permission),
            _ => grants.insert(permission, setting),
        };
        self.sites.retain(|_, grants| !grants.is_empty());
        true
    }

    /// The stored choice covering this address, most specific first.
    pub fn setting(&self, url: &str, permission: Permission) -> Setting {
        self.find(url, permission)
            .map_or(Setting::Ask, |(_, setting)| setting)
    }

    fn find(&self, url: &str, permission: Permission) -> Option<(String, Setting)> {
        let host = host_of(url)?;
        let found = chain(&host)
            .find_map(|level| Some((level.to_string(), *self.sites.get(level)?.get(&permission)?)));
        found
    }

    /// Answers a request. Uses up a one-time grant and drops an expired one. Pages loaded
    /// other than over `https` (or from this machine) are never allowed by a stored grant.
    pub fn check(&mut self, url: &str, permission: Permission, visit: u64, now: u64) -> Access {
        let Some((site, setting)) = self.find(url, permission) else {
            return Access::Ask;
        };
        if setting == Setting::Block {
            return Access::Block;
        }
        if is_exposed(url) {
            return Access::Ask;
        }
        let (access, spent) = match setting {
            Setting::Allow => (Access::Allow, false),
            Setting::AllowOnce => (Access::Allow, true),
            Setting::AllowVisit { visit: granted } if granted == visit => (Access::Allow, false),
            Setting::AllowUntil { until } if now < until => (Access::Allow, false),
            Setting::AllowUntil { .. } => (Access::Ask, true),
            _ => (Access::Ask, false),
        };
        if spent {
            self.set(&site, permission, Setting::Ask);
        }
        access
    }

    pub fn end_visit(&mut self, visit: u64) {
        self.retain(|setting| setting != Setting::AllowVisit { visit });
    }

    /// Call at start-up: visit ids start again, and unused one-time grants lapse.
    pub fn new_session(&mut self, now: u64) {
        self.retain(|setting| match setting {
            Setting::AllowOnce | Setting::AllowVisit { .. } => false,
            Setting::AllowUntil { until } => now < until,
            _ => true,
        });
    }

    fn retain(&mut self, keep: impl Fn(Setting) -> bool) {
        for grants in self.sites.values_mut() {
            grants.retain(|_, setting| keep(*setting));
        }
        self.sites.retain(|_, grants| !grants.is_empty());
    }

    /// "example.com wants to use your camera". International names stay in punycode, so
    /// that a lookalike cannot pose as the real site in the prompt.
    pub fn prompt_sentence(url: &str, permission: Permission) -> Option<String> {
        site_key(url).map(|host| format!("{host} wants to {}", permission.words()))
    }
}

/// Anything but `https`, or `http` to this machine. An address without a scheme counts.
fn is_exposed(url: &str) -> bool {
    !Url::parse(url.trim()).is_ok_and(|u| {
        let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        u.scheme() == "https" || (u.scheme() == "http" && local)
    })
}
