//! The rules that can be applied knowing only a host name, as the SOCKS proxy does.
//! Deliberately narrow: a rule limited by path, type or party never counts, and any
//! exception that mentions a host keeps that host reachable.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::site::is_public_suffix;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct HostRules {
    blocked: HashSet<String>,
    excepted: HashSet<String>,
}

impl HostRules {
    pub(super) fn from_lists(lists: &[String]) -> Self {
        let mut rules = HostRules::default();
        let mut cancelled = HashSet::new();
        for line in lists.iter().flat_map(|list| list.lines()).map(str::trim) {
            if let Some(exception) = line.strip_prefix("@@") {
                rules.excepted.extend(exception_host(exception));
            } else if let Some((host, is_badfilter)) = whole_host_rule(line) {
                if is_badfilter {
                    cancelled.insert(host);
                } else {
                    rules.blocked.insert(host);
                }
            }
        }
        rules.blocked.retain(|host| !cancelled.contains(host));
        rules
    }

    pub(super) fn blocks(&self, host: &str) -> bool {
        let parents =
            || std::iter::successors(Some(host), |h| h.split_once('.').map(|(_, parent)| parent));
        parents().any(|h| self.blocked.contains(h)) && !parents().any(|h| self.excepted.contains(h))
    }
}

/// `||host^`, optionally `$important`, `$all` or `$badfilter`; nothing else.
fn whole_host_rule(line: &str) -> Option<(String, bool)> {
    let rest = line.strip_prefix("||")?;
    let (host, options) = rest.split_once('^')?;
    let options: Vec<&str> = match options.strip_prefix('$') {
        Some(list) => list.split(',').collect(),
        None if options.is_empty() => Vec::new(),
        None => return None,
    };
    if !options
        .iter()
        .all(|o| matches!(*o, "important" | "all" | "badfilter"))
    {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let is_hostname = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    (is_hostname && !is_public_suffix(&host)).then(|| (host, options.contains(&"badfilter")))
}

fn exception_host(rule: &str) -> Option<String> {
    let rest = ["||", "|https://", "|http://", "|wss://"]
        .iter()
        .find_map(|p| rule.strip_prefix(p))?;
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || "-._".contains(c)))
        .unwrap_or(rest.len());
    let host = rest[..end].trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}
