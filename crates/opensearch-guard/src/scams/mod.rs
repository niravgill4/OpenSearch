//! Warnings about pages that try to deceive. Heuristics: they can miss scams and, more
//! rarely, question honest pages, so each alert quotes what it saw.

mod domains;
mod language;

pub use crate::Severity;

use serde::{Deserialize, Serialize};

use crate::site::host_of;
use crate::text::{clean, squash, truncate};

const MAX_TEXT: usize = 200 * 1024;
const MAX_TITLE: usize = 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AlertKind {
    #[default]
    LookalikeDomain,
    RiskyCredentialForm,
    Urgency,
    Scarcity,
    HiddenFees,
    PreTickedExtras,
    SubscriptionTrap,
    FakeShop,
    TechSupport,
    CryptoScam,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alert {
    pub kind: AlertKind,
    pub severity: Severity,
    /// Quoted from the page or its address.
    pub evidence: String,
    pub explanation: String,
}

impl Alert {
    fn new(kind: AlertKind, severity: Severity, evidence: &str, explanation: &str) -> Self {
        let evidence = clean(evidence, 800).chars().take(200).collect();
        Alert {
            kind,
            severity,
            evidence,
            explanation: explanation.to_string(),
        }
    }
}

/// What the app can read from the page's markup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HtmlHints {
    pub has_password_field: bool,
    pub has_card_field: bool,
    /// Labels of checkboxes and radio buttons that arrive already selected.
    pub prechecked_labels: Vec<String>,
    /// Hosts that the page's login or payment forms submit to.
    pub form_action_hosts: Vec<String>,
}

/// All warnings for one page, most severe first. `text` is the page's visible text.
pub fn check_page(url: &str, title: &str, text: &str, hints: &HtmlHints) -> Vec<Alert> {
    let mut alerts = Vec::new();
    domains::check(url, hints, &mut alerts);
    let page = format!(
        "{}. {}",
        truncate(title, MAX_TITLE),
        truncate(text, MAX_TEXT)
    );
    let page = squash(&page, MAX_TEXT);
    let risky_address = host_of(url).is_some_and(|h| domains::risky_suffix(&h));
    language::check(risky_address, &page, hints, &mut alerts);
    alerts.sort_by_key(|a| std::cmp::Reverse(a.severity));
    alerts
}
