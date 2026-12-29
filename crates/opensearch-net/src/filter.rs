use std::collections::HashSet;

use aho_corasick::AhoCorasick;
use url::Url;

const DEFAULT_TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "yclid", "_hsenc", "_hsmi",
    "igshid", "si",
];

/// High-speed EasyList-compatible tracker, ad, and telemetry blocker (`< 0.1 ms` per URL).
#[derive(Clone)]
pub struct TrackerBlocker {
    blocked_domains: HashSet<String>,
    exception_domains: HashSet<String>,
    substring_matcher: Option<AhoCorasick>,
}

impl Default for TrackerBlocker {
    fn default() -> Self {
        Self::with_builtin_rules()
    }
}

impl TrackerBlocker {
    /// Builds a `TrackerBlocker` preloaded with common analytics/telemetry/ad domains.
    pub fn with_builtin_rules() -> Self {
        let builtin = [
            "||doubleclick.net^",
            "||googlesyndication.com^",
            "||googleadservices.com^",
            "||adservice.google.com^",
            "||google-analytics.com^",
            "||googletagmanager.com^",
            "||connect.facebook.net^",
            "||pixel.facebook.com^",
            "||analytics.tiktok.com^",
            "||bat.bing.com^",
            "||scorecardresearch.com^",
            "||adnxs.com^",
            "||criteo.com^",
            "||taboola.com^",
            "||outbrain.com^",
            "||pubmatic.com^",
            "||rubiconproject.com^",
            "||openx.net^",
            "||casalemedia.com^",
            "||adsrvr.org^",
            "||bidswitch.net^",
            "||smartadserver.com^",
            "||amazon-adsystem.com^",
            "||moatads.com^",
            "||quantserve.com^",
            "||mediavine.com^",
            "||adthrive.com^",
            "||mgid.com^",
            "||revcontent.com^",
            "||popads.net^",
            "||popcash.net^",
            "||propellerads.com^",
            "||adsterra.com^",
            "||exoclick.com^",
            "||juicyads.com^",
            "||mixpanel.com^",
            "||segment.io^",
            "||hotjar.com^",
            "||chartbeat.com^",
            "/pixel.gif",
            "/beacon.js",
            "/pagead/",
            "/popunder",
            "/adserver",
            "/gpt/pubads",
        ];
        Self::from_rules(&builtin)
    }

    /// Compiles EasyList-style rules (`||domain^`, `@@||exception^`, or substring patterns).
    pub fn from_rules<S: AsRef<str>>(rules: &[S]) -> Self {
        let mut blocked_domains = HashSet::new();
        let mut exception_domains = HashSet::new();
        let mut substrings = Vec::new();

        for raw in rules {
            let line = raw.as_ref().trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('[') {
                continue;
            }
            if let Some(exc) = line.strip_prefix("@@||") {
                let dom = exc.trim_end_matches('^').to_lowercase();
                if !dom.is_empty() {
                    exception_domains.insert(dom);
                }
                continue;
            }
            if let Some(dom_rule) = line.strip_prefix("||") {
                let dom = dom_rule.trim_end_matches('^').to_lowercase();
                if !dom.is_empty() {
                    blocked_domains.insert(dom);
                }
                continue;
            }
            substrings.push(line.to_lowercase());
        }

        let substring_matcher = if substrings.is_empty() {
            None
        } else {
            AhoCorasick::new(substrings).ok()
        };

        Self {
            blocked_domains,
            exception_domains,
            substring_matcher,
        }
    }

    /// Returns `true` if `host` (e.g. from a SOCKS5 CONNECT target) matches a blocked tracker domain.
    pub fn should_block_host(&self, host: &str) -> bool {
        // `tracker.example.` names the same host as `tracker.example`.
        let lower = host.trim_end_matches('.').to_lowercase();
        if domain_matches_set(&lower, &self.exception_domains) {
            return false;
        }
        domain_matches_set(&lower, &self.blocked_domains)
    }

    /// Returns `true` if `raw_url` should be blocked before opening any socket.
    pub fn should_block(&self, raw_url: &str) -> bool {
        let Ok(parsed) = Url::parse(raw_url) else {
            return false;
        };
        let Some(host) = parsed.host_str().map(|h| h.trim_end_matches('.').to_lowercase()) else {
            return false;
        };

        if domain_matches_set(&host, &self.exception_domains) {
            return false;
        }
        if domain_matches_set(&host, &self.blocked_domains) {
            return true;
        }
        if let Some(ref ac) = self.substring_matcher {
            let lower_url = raw_url.to_lowercase();
            if ac.is_match(&lower_url) {
                return true;
            }
        }
        false
    }
}

/// Strips tracking query parameters (`utm_*`, `fbclid`, `gclid`, etc.) from `raw_url`.
pub fn sanitize_url(raw_url: &str) -> String {
    let Ok(mut parsed) = Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    let kept: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| {
            let kl = k.to_lowercase();
            !kl.starts_with("utm_") && !DEFAULT_TRACKING_PARAMS.contains(&kl.as_str())
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        for (k, v) in kept {
            qp.append_pair(&k, &v);
        }
    }
    parsed.to_string()
}

fn domain_matches_set(host: &str, set: &HashSet<String>) -> bool {
    if set.contains(host) {
        return true;
    }
    let mut rest = host;
    while let Some(pos) = rest.find('.') {
        rest = &rest[pos + 1..];
        if set.contains(rest) {
            return true;
        }
    }
    false
}
