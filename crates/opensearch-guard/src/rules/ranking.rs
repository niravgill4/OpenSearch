//! The user's say over search results, per site.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::site::{lookup, site_key};

const BOOST: f64 = 2.0;
const LOWER: f64 = 0.5;
/// Large enough to outrank any real score while keeping pinned results in their own order.
const PIN: f64 = 1e12;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RankAction {
    #[default]
    Boost,
    Lower,
    Block,
    Pin,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjusted {
    pub score: f64,
    /// Empty when no rule applied.
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RankingRules {
    pub sites: BTreeMap<String, RankAction>,
}

impl RankingRules {
    /// `None` removes the rule. Returns false if the input is not a site.
    pub fn set(&mut self, site: &str, action: Option<RankAction>) -> bool {
        let Some(key) = site_key(site) else {
            return false;
        };
        match action {
            Some(action) => self.sites.insert(key, action),
            None => self.sites.remove(&key),
        };
        true
    }

    pub fn action_for(&self, url: &str) -> Option<RankAction> {
        lookup(&self.sites, url).map(|(_, &action)| action)
    }

    /// Scores are expected to be non-negative. `None` means the result must not be shown.
    pub fn apply(&self, score: f64, url: &str) -> Option<Adjusted> {
        let score = if score.is_finite() {
            score.max(0.0)
        } else {
            0.0
        };
        let Some((site, &action)) = lookup(&self.sites, url) else {
            return Some(Adjusted {
                score,
                why: String::new(),
            });
        };
        let (score, why) = match action {
            RankAction::Block => return None,
            RankAction::Boost => (score * BOOST, format!("Moved up because you boost {site}")),
            RankAction::Lower => (
                score * LOWER,
                format!("Moved down because you lower {site}"),
            ),
            RankAction::Pin => (
                score + PIN,
                format!("Kept on top because you pinned {site}"),
            ),
        };
        Some(Adjusted { score, why })
    }
}
