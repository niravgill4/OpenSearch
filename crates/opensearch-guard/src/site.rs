//! Hosts and "sites" (registrable domains, by the public suffix list).

use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

use url::Url;

use crate::text::truncate;

/// Enough to hold any scheme, credentials and host that are worth believing.
const MAX_AUTHORITY_SCAN: usize = 4096;
const MAX_HOST: usize = 253;
const HOSTLESS_SCHEMES: &[&str] = &[
    "about:",
    "data:",
    "javascript:",
    "mailto:",
    "file:",
    "tel:",
    "blob:",
];

/// The ASCII (punycode), lower-case host of a URL or bare host, without a trailing dot.
pub fn host_of(url_or_host: &str) -> Option<String> {
    let input = truncate(url_or_host.trim(), MAX_AUTHORITY_SCAN);
    let lower = truncate(input, 16).to_ascii_lowercase();
    if input.is_empty() || HOSTLESS_SCHEMES.iter().any(|s| lower.starts_with(s)) {
        return None;
    }
    let first = input.split(['/', '?', '#']).next().unwrap_or(input);
    let has_scheme = first.ends_with(':') && input[first.len()..].starts_with("//");
    let parsed = if has_scheme {
        Url::parse(input)
    } else {
        Url::parse(&format!("http://{input}"))
    };
    let host = parsed
        .ok()?
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    (!host.is_empty() && host.len() <= MAX_HOST).then_some(host)
}

/// The registrable domain (`example.co.uk`, `user.github.io`). Addresses and single labels
/// are their own site; input without a host gives an empty string.
pub fn site_of(url_or_host: &str) -> String {
    host_of(url_or_host)
        .map(|h| registrable(&h).to_string())
        .unwrap_or_default()
}

pub(crate) fn is_ip(host: &str) -> bool {
    host.starts_with('[') || host.parse::<Ipv4Addr>().is_ok()
}

fn registrable(host: &str) -> &str {
    if is_ip(host) {
        return host;
    }
    psl::domain_str(host).unwrap_or(host)
}

pub(crate) fn is_public_suffix(host: &str) -> bool {
    psl::suffix(host.as_bytes()).is_some_and(|s| s.is_known() && s.as_bytes() == host.as_bytes())
}

/// The key a per-site rule is stored under: the host without `www.`. `None` for anything that
/// is not a site, including a bare public suffix, so a rule can never cover all of `co.uk`.
pub(crate) fn site_key(url_or_host: &str) -> Option<String> {
    let host = host_of(url_or_host)?;
    let key = match host.strip_prefix("www.") {
        Some(rest) if rest.contains('.') && !is_public_suffix(rest) => rest.to_string(),
        _ => host,
    };
    (!is_public_suffix(&key)).then_some(key)
}

/// The host and its parents down to the registrable domain, most specific first.
pub(crate) fn chain(host: &str) -> impl Iterator<Item = &str> {
    let shortest = registrable(host).len();
    std::iter::successors(Some(host), |h| h.split_once('.').map(|(_, parent)| parent))
        .take_while(move |h| h.len() >= shortest)
}

/// The most specific rule covering the URL, with the key it was stored under.
pub(crate) fn lookup<'a, V>(rules: &'a BTreeMap<String, V>, url: &str) -> Option<(&'a str, &'a V)> {
    let host = host_of(url)?;
    let found = chain(&host).find_map(|h| rules.get_key_value(h));
    found.map(|(k, v)| (k.as_str(), v))
}

pub(crate) fn covered(sites: &BTreeSet<String>, url: &str) -> bool {
    host_of(url).is_some_and(|host| chain(&host).any(|h| sites.contains(h)))
}
