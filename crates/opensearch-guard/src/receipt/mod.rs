//! The privacy receipt: who a page contacted, in plain words.

mod companies;
mod export;
mod log;

pub use crate::Route;
pub use companies::{company_of, Category, Company};
pub use log::ReceiptLog;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::site::site_of;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    #[default]
    Allowed,
    Blocked {
        reason: String,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connection {
    pub time: u64,
    pub tab: u64,
    pub page_site: String,
    pub host: String,
    pub port: u16,
    pub route: Route,
    pub outcome: Outcome,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

/// Everything that happened with one host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contact {
    pub host: String,
    pub company: Option<String>,
    pub category: Option<Category>,
    /// Same registrable domain as the page. False when the page is unknown.
    pub first_party: bool,
    pub requests: u64,
    pub allowed: u64,
    pub blocked: u64,
    pub failed: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub routes: Vec<Route>,
    pub reasons: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Receipt {
    pub pages: Vec<String>,
    pub contacts: Vec<Contact>,
    pub requests: u64,
    pub blocked: u64,
    pub failed: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub routes: Vec<Route>,
    pub first_time: u64,
    pub last_time: u64,
}

impl Receipt {
    pub fn from_connections(connections: &[Connection]) -> Self {
        let mut hosts: BTreeMap<&str, Contact> = BTreeMap::new();
        for c in connections {
            let contact = hosts
                .entry(c.host.as_str())
                .or_insert_with(|| Contact::new(&c.host));
            contact.add(c);
        }
        let mut contacts: Vec<Contact> = hosts.into_values().collect();
        contacts.iter_mut().for_each(Contact::summarise);
        contacts.sort_by(|a, b| {
            (b.first_party, b.requests, &a.host).cmp(&(a.first_party, a.requests, &b.host))
        });
        let total =
            |field: fn(&Contact) -> u64| contacts.iter().map(field).fold(0, u64::saturating_add);
        let pages: BTreeSet<&str> = connections
            .iter()
            .map(|c| c.page_site.as_str())
            .filter(|p| !p.is_empty())
            .collect();
        let routes: BTreeSet<Route> = connections.iter().map(|c| c.route).collect();
        Receipt {
            pages: pages.into_iter().map(String::from).collect(),
            requests: total(|c| c.requests),
            blocked: total(|c| c.blocked),
            failed: total(|c| c.failed),
            bytes_up: total(|c| c.bytes_up),
            bytes_down: total(|c| c.bytes_down),
            routes: routes.into_iter().collect(),
            first_time: connections.iter().map(|c| c.time).min().unwrap_or(0),
            last_time: connections.iter().map(|c| c.time).max().unwrap_or(0),
            contacts,
        }
    }
}

impl Contact {
    fn new(host: &str) -> Self {
        let known = company_of(host);
        Contact {
            host: host.to_string(),
            company: known.map(|c| c.name.to_string()),
            category: known.map(|c| c.category),
            ..Contact::default()
        }
    }

    fn add(&mut self, c: &Connection) {
        let page = site_of(&c.page_site);
        self.first_party |= !page.is_empty() && site_of(&c.host) == page;
        self.requests += 1;
        self.bytes_up = self.bytes_up.saturating_add(c.bytes_up);
        self.bytes_down = self.bytes_down.saturating_add(c.bytes_down);
        if !self.routes.contains(&c.route) {
            self.routes.push(c.route);
        }
        let reason = match &c.outcome {
            Outcome::Allowed => {
                self.allowed += 1;
                return;
            }
            Outcome::Blocked { reason } => {
                self.blocked += 1;
                reason
            }
            Outcome::Failed { reason } => {
                self.failed += 1;
                reason
            }
        };
        if !reason.is_empty() && self.reasons.len() < 5 && !self.reasons.contains(reason) {
            self.reasons.push(reason.clone());
        }
    }

    fn summarise(&mut self) {
        let who = match (&self.company, self.category) {
            (Some(company), Some(category)) => format!(" ({company}, {})", category.words()),
            _ => String::new(),
        };
        let party = if self.first_party {
            "the site itself"
        } else {
            "third party"
        };
        let why = if self.reasons.is_empty() {
            String::new()
        } else {
            format!(" ({})", self.reasons.join("; "))
        };
        let mut events = Vec::new();
        if self.allowed > 0 {
            events.push(format!("contacted {}", times(self.allowed)));
        }
        if self.blocked > 0 {
            events.push(format!("blocked {}", times(self.blocked)));
        }
        if self.failed > 0 {
            events.push(format!("failed {}", times(self.failed)));
        }
        self.summary = format!("{}{who}, {party}: {}{why}", self.host, events.join(", "));
    }
}

fn times(n: u64) -> String {
    if n == 1 {
        "once".into()
    } else {
        format!("{n} times")
    }
}
