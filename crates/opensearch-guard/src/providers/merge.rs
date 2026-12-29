//! Combining several sources by reciprocal rank fusion.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Provider, WebHit};

/// The usual damping constant: it stops one source's first place dominating.
const RRF_K: f64 = 60.0;
const MAX_PER_PROVIDER: usize = 100;

const TRACKING_PARAMS: &[&str] = &[
    "fbclid",
    "gclid",
    "gbraid",
    "wbraid",
    "dclid",
    "msclkid",
    "mc_cid",
    "mc_eid",
    "yclid",
    "_hsenc",
    "_hsmi",
    "igshid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "oly_enc_id",
    "vero_id",
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MergedHit {
    pub hit: WebHit,
    pub providers: Vec<String>,
    pub score: f64,
    pub why: String,
}

/// The address without tracking parameters.
fn untracked(mut url: Url) -> Url {
    let shares = url.host_str().is_some_and(|h| {
        ["youtube.com", "youtu.be", "spotify.com"]
            .iter()
            .any(|s| h == *s || h.ends_with(&format!(".{s}")))
    });
    if let Some(query) = url.query() {
        let kept: Vec<&str> = query
            .split('&')
            .filter(|pair| {
                let key = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
                !(pair.is_empty()
                    || key.starts_with("utm_")
                    || TRACKING_PARAMS.contains(&key.as_str())
                    || (shares && key == "si"))
            })
            .collect();
        let kept = kept.join("&");
        url.set_query((!kept.is_empty()).then_some(kept.as_str()));
    }
    url
}

/// An identity for "the same page": scheme, `www.`, trailing slash, fragment, tracking
/// parameters and parameter order are all ignored. Only for comparing, not for fetching.
pub fn canonical_url(address: &str) -> Option<String> {
    let url = Url::parse(address.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let url = untracked(url);
    let host = url.host_str()?.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let mut query: Vec<&str> = url
        .query()
        .map(|q| q.split('&').collect())
        .unwrap_or_default();
    query.sort_unstable();
    let query = if query.is_empty() {
        String::new()
    } else {
        format!("?{}", query.join("&"))
    };
    Some(format!(
        "https://{host}{port}{}{query}",
        url.path().trim_end_matches('/')
    ))
}

struct Found {
    hit: WebHit,
    ranks: Vec<(&'static str, usize)>,
}

pub fn merge(results: Vec<(Provider, Vec<WebHit>)>) -> Vec<MergedHit> {
    let mut order: HashMap<String, usize> = HashMap::new();
    let mut found: Vec<Found> = Vec::new();
    for (provider, hits) in results {
        for (index, mut hit) in hits.into_iter().take(MAX_PER_PROVIDER).enumerate() {
            let (Some(key), Ok(url)) = (canonical_url(&hit.url), Url::parse(hit.url.trim())) else {
                continue;
            };
            hit.url = untracked(url).to_string();
            let at = *order.entry(key).or_insert(found.len());
            if at == found.len() {
                found.push(Found {
                    hit,
                    ranks: vec![(provider.name(), index + 1)],
                });
                continue;
            }
            let existing = &mut found[at];
            if existing.hit.url.starts_with("http:") && hit.url.starts_with("https:") {
                existing.hit.url = hit.url;
            }
            if existing
                .ranks
                .iter()
                .all(|(name, _)| *name != provider.name())
            {
                existing.ranks.push((provider.name(), index + 1));
            }
        }
    }
    let mut merged: Vec<MergedHit> = found.into_iter().map(fuse).collect();
    // Stable, so that ties keep the order in which the sources listed them.
    merged.sort_by(|a, b| b.score.total_cmp(&a.score));
    merged
}

fn fuse(found: Found) -> MergedHit {
    let score = found
        .ranks
        .iter()
        .map(|&(_, rank)| 1.0 / (RRF_K + rank as f64))
        .sum();
    let parts: Vec<String> = found
        .ranks
        .iter()
        .map(|(name, rank)| format!("#{rank} by {name}"))
        .collect();
    let why = match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("Ranked {} and {last}", rest.join(", ")),
        _ => format!("Ranked {}", parts.join("")),
    };
    let providers = found
        .ranks
        .iter()
        .map(|(name, _)| name.to_string())
        .collect();
    MergedHit {
        hit: found.hit,
        providers,
        score,
        why,
    }
}
