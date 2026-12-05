use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use url::Url;

const TRACKING_PARAMS: &[&str] = &[
    "fbclid", "gclid", "dclid", "msclkid", "mc_cid", "mc_eid", "yclid", "_hsenc", "_hsmi",
];

/// Canonicalizes a URL by lowercasing scheme/host, stripping fragments and tracking query
/// parameters (`utm_*`, `fbclid`, `gclid`, etc.), and sorting remaining query pairs.
pub fn canonicalize_url(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    parsed.set_fragment(None);

    let filtered_pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| {
            let kl = k.to_lowercase();
            !kl.starts_with("utm_") && !TRACKING_PARAMS.contains(&kl.as_str())
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if filtered_pairs.is_empty() {
        parsed.set_query(None);
    } else {
        let mut sorted = filtered_pairs;
        sorted.sort();
        let mut ser = parsed.query_pairs_mut();
        ser.clear();
        for (k, v) in sorted {
            ser.append_pair(&k, &v);
        }
    }

    Some(parsed.to_string())
}

/// Minimal `robots.txt` rule set for `*` and `OpenSearch` user-agents.
#[derive(Debug, Clone, Default)]
pub struct RobotsRules {
    pub disallow: Vec<String>,
    pub allow: Vec<String>,
    pub crawl_delay_ms: Option<u64>,
}

impl RobotsRules {
    pub fn parse(body: &str) -> Self {
        let mut rules = Self::default();
        let mut in_relevant_group = false;

        for line in body.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, val)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_lowercase();
            let val = val.trim();

            match key.as_str() {
                "user-agent" => {
                    let ua = val.to_lowercase();
                    in_relevant_group = ua == "*" || ua.contains("opensearch");
                }
                "disallow" if in_relevant_group && !val.is_empty() => {
                    rules.disallow.push(val.to_string());
                }
                "allow" if in_relevant_group && !val.is_empty() => {
                    rules.allow.push(val.to_string());
                }
                "crawl-delay" if in_relevant_group => {
                    if let Ok(secs) = val.parse::<f64>() {
                        rules.crawl_delay_ms = Some((secs * 1000.0) as u64);
                    }
                }
                _ => {}
            }
        }
        rules
    }

    /// Returns `true` if `path` is permitted under longest-match Allow/Disallow precedence.
    pub fn is_allowed(&self, path: &str) -> bool {
        let best_allow = self
            .allow
            .iter()
            .filter(|p| path.starts_with(p.as_str()))
            .map(|p| p.len())
            .max()
            .unwrap_or(0);
        let best_disallow = self
            .disallow
            .iter()
            .filter(|p| path.starts_with(p.as_str()))
            .map(|p| p.len())
            .max()
            .unwrap_or(0);

        best_allow >= best_disallow
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct CrawlTask {
    pub url: String,
    pub host: String,
    pub depth: u32,
    pub priority: u32,
}

#[derive(Debug, Eq, PartialEq)]
struct ReadyHost {
    next_ready: Instant,
    host: String,
}

impl Ord for ReadyHost {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Min-heap by `next_ready`
        other.next_ready.cmp(&self.next_ready)
    }
}

impl PartialOrd for ReadyHost {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Mercator-style two-level URL frontier enforcing per-host politeness delays and deduplication.
pub struct UrlFrontier {
    seen: HashSet<String>,
    host_queues: HashMap<String, VecDeque<CrawlTask>>,
    host_heap: BinaryHeap<ReadyHost>,
    default_delay: Duration,
    max_depth: u32,
}

impl UrlFrontier {
    pub fn new(default_delay: Duration, max_depth: u32) -> Self {
        Self {
            seen: HashSet::new(),
            host_queues: HashMap::new(),
            host_heap: BinaryHeap::new(),
            default_delay,
            max_depth,
        }
    }

    /// Enqueues a URL if it hasn't been seen and `depth <= max_depth`.
    pub fn push(&mut self, raw_url: &str, depth: u32, priority: u32) -> bool {
        if depth > self.max_depth {
            return false;
        }
        let Some(canon) = canonicalize_url(raw_url) else {
            return false;
        };
        if !self.seen.insert(canon.clone()) {
            return false;
        }
        let Ok(parsed) = Url::parse(&canon) else {
            return false;
        };
        let Some(host) = parsed.host_str().map(|h| h.to_lowercase()) else {
            return false;
        };

        let queue = self.host_queues.entry(host.clone()).or_default();
        let was_empty = queue.is_empty();
        queue.push_back(CrawlTask {
            url: canon,
            host: host.clone(),
            depth,
            priority,
        });

        if was_empty {
            self.host_heap.push(ReadyHost {
                next_ready: Instant::now(),
                host,
            });
        }
        true
    }

    /// Pops the next task whose host politeness window has elapsed (or returns `None` if empty).
    pub fn pop_ready(&mut self, host_delay: Option<Duration>) -> Option<CrawlTask> {
        let top = self.host_heap.peek()?;
        if top.next_ready > Instant::now() {
            return None;
        }
        let ReadyHost { host, .. } = self.host_heap.pop()?;
        let queue = self.host_queues.get_mut(&host)?;
        let task = queue.pop_front()?;

        if !queue.is_empty() {
            let delay = host_delay.unwrap_or(self.default_delay);
            self.host_heap.push(ReadyHost {
                next_ready: Instant::now() + delay,
                host,
            });
        }
        Some(task)
    }

    pub fn is_empty(&self) -> bool {
        self.host_heap.is_empty()
    }
}
