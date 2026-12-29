//! Everything the browser has been told about one site.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Decision, ForgetRules, Permission, RankAction, RankingRules, RouteRules, Setting,
    SitePermissions,
};
use crate::site::site_key;
use crate::Route;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteReport {
    pub site: String,
    pub remember: Decision,
    pub ranking: Option<RankAction>,
    pub route: Route,
    /// Only the permissions with a stored choice.
    pub permissions: BTreeMap<Permission, Setting>,
    /// The same facts as sentences.
    pub lines: Vec<String>,
}

impl SiteReport {
    pub fn build(
        url: &str,
        forget: &ForgetRules,
        ranking: &RankingRules,
        routes: &RouteRules,
        permissions: &SitePermissions,
    ) -> Self {
        let remember = forget.should_remember(url, "");
        let action = ranking.action_for(url);
        let route = routes.route_for(url);
        let granted: BTreeMap<Permission, Setting> = Permission::ALL
            .iter()
            .map(|&p| (p, permissions.setting(url, p)))
            .filter(|&(_, setting)| setting != Setting::Ask)
            .collect();
        let memory = match remember.remember {
            true => "Pages here are remembered.".to_string(),
            false => format!("Pages here are not remembered: {}.", remember.reason),
        };
        let order = match action {
            None => "Search results from here are ranked normally.",
            Some(RankAction::Boost) => "Search results from here are moved up.",
            Some(RankAction::Lower) => "Search results from here are moved down.",
            Some(RankAction::Block) => "Search results from here are hidden.",
            Some(RankAction::Pin) => "Search results from here are pinned to the top.",
        };
        let allowed = granted.values().filter(|&&s| s != Setting::Block).count();
        let lines = vec![
            memory,
            order.to_string(),
            format!("Traffic uses: {}.", route.words()),
            format!(
                "Permissions: {allowed} allowed, {} blocked.",
                granted.len() - allowed
            ),
        ];
        SiteReport {
            site: site_key(url).unwrap_or_default(),
            remember,
            ranking: action,
            route,
            permissions: granted,
            lines,
        }
    }
}
