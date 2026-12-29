//! Which network route each site uses.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::site::{lookup, site_key};
use crate::Route;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteRules {
    pub default_route: Route,
    pub sites: BTreeMap<String, Route>,
}

impl RouteRules {
    /// `None` returns the site to the default. Returns false if the input is not a site.
    pub fn set(&mut self, site: &str, route: Option<Route>) -> bool {
        let Some(key) = site_key(site) else {
            return false;
        };
        match route {
            Some(route) => self.sites.insert(key, route),
            None => self.sites.remove(&key),
        };
        true
    }

    pub fn route_for(&self, url: &str) -> Route {
        lookup(&self.sites, url).map_or(self.default_route, |(_, &route)| route)
    }
}
