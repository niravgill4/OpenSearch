use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use opensearch_crawler::{CrawlerError, FetchedPage, PageFetcher};
use reqwest::header::{COOKIE, SET_COOKIE};
use reqwest::Proxy;

use crate::dns::DohResolver;
use crate::error::NetError;
use crate::filter::{sanitize_url, TrackerBlocker};
use crate::fingerprint::FingerprintShield;
use crate::fpi::{FirstPartyCookieJar, IsolationPartition};

/// Per-tab network routing policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutingPolicy {
    /// Direct hardened `rustls` TLS 1.3 + DoH + Tracker Blocker + FPI.
    DirectShielded,
    /// Routes all TCP and DNS (`socks5h://`) through a Tor/arti SOCKS5 endpoint with
    /// stream isolation credentials so each `(top_level_site, tab_id)` gets its own circuit.
    TorIsolated {
        socks5_addr: String,
        isolation_id: String,
    },
}

/// Hardened HTTP/TLS client enforcing tracker blocking, URL sanitization, DoH,
/// First-Party Isolation, and optional per-tab Tor stream isolation.
#[derive(Clone)]
pub struct ShieldedClient {
    http: reqwest::Client,
    blocker: Arc<TrackerBlocker>,
    doh: Arc<DohResolver>,
    policy: RoutingPolicy,
    jar: Arc<Mutex<FirstPartyCookieJar>>,
}

impl ShieldedClient {
    pub fn new(
        policy: RoutingPolicy,
        blocker: TrackerBlocker,
        doh_endpoint: &str,
    ) -> Result<Self, NetError> {
        // Redirect targets are held to the same rules as the first address.
        let redirect_blocker = blocker.clone();
        let redirects = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 {
                attempt.error("too many redirects")
            } else if redirect_blocker.should_block(attempt.url().as_str()) {
                attempt.error("redirect to a blocked address")
            } else {
                attempt.follow()
            }
        });

        let mut builder = reqwest::Client::builder()
            .user_agent(FingerprintShield::STANDARD_USER_AGENT)
            .timeout(Duration::from_secs(15))
            .no_proxy()
            .redirect(redirects);

        if let RoutingPolicy::TorIsolated {
            ref socks5_addr,
            ref isolation_id,
        } = policy
        {
            // `socks5h://` forces remote DNS resolution over the Tor circuit (zero local DNS leak).
            let proxy_url = format!("socks5h://{socks5_addr}");
            let proxy = Proxy::all(&proxy_url)?.basic_auth(isolation_id, isolation_id);
            builder = builder.proxy(proxy);
        }

        let http = builder.build()?;
        let doh = Arc::new(DohResolver::new(doh_endpoint)?);

        Ok(Self {
            http,
            blocker: Arc::new(blocker),
            doh,
            policy,
            jar: Arc::new(Mutex::new(FirstPartyCookieJar::new())),
        })
    }

    pub fn policy(&self) -> &RoutingPolicy {
        &self.policy
    }

    pub fn doh(&self) -> &DohResolver {
        &self.doh
    }

    pub fn blocker(&self) -> &TrackerBlocker {
        &self.blocker
    }

    /// Fetches `raw_url` through the privacy shield using `partition` for First-Party Isolation.
    pub async fn fetch_shielded(
        &self,
        raw_url: &str,
        partition: &IsolationPartition,
    ) -> Result<FetchedPage, NetError> {
        if self.blocker.should_block(raw_url) {
            return Err(NetError::BlockedByShield {
                url: raw_url.to_string(),
            });
        }

        let clean_url = sanitize_url(raw_url);
        let mut req = self
            .http
            .get(&clean_url)
            .header("Accept-Language", FingerprintShield::STANDARD_ACCEPT_LANGUAGE);

        if let Ok(jar) = self.jar.lock() {
            if let Some(cookie_hdr) = jar.cookie_header_for(partition, &clean_url) {
                req = req.header(COOKIE, cookie_hdr);
            }
        }

        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        if let Ok(mut jar) = self.jar.lock() {
            for val in resp.headers().get_all(SET_COOKIE) {
                if let Ok(s) = val.to_str() {
                    jar.store_set_cookie(partition, &clean_url, s);
                }
            }
        }

        let body = resp.text().await?;
        Ok(FetchedPage {
            status,
            content_type,
            body,
        })
    }
}

impl ShieldedClient {
    /// Sends `body` to a service the user has an account with. Cookies are neither sent nor kept.
    pub async fn post(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: String,
    ) -> Result<(u16, Vec<u8>), NetError> {
        if self.blocker.should_block(url) {
            return Err(NetError::BlockedByShield { url: url.to_string() });
        }
        let mut request = self.http.post(url).body(body);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.send().await?;
        Ok((response.status().as_u16(), response.bytes().await?.to_vec()))
    }
}

impl ShieldedClient {
    /// Reads `len` bytes of a large file, starting at `start`. Cookies are neither sent nor kept.
    pub async fn fetch_range(&self, url: &str, start: u64, len: u64) -> Result<Vec<u8>, NetError> {
        if self.blocker.should_block(url) {
            return Err(NetError::BlockedByShield { url: url.to_string() });
        }
        let Some(last) = start.checked_add(len).and_then(|end| end.checked_sub(1)) else {
            return Ok(Vec::new());
        };
        let mut response = self
            .http
            .get(url)
            .header(reqwest::header::RANGE, format!("bytes={start}-{last}"))
            // Compression would count different bytes.
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .timeout(Duration::from_secs(120))
            .send()
            .await?
            .error_for_status()?;
        // A server that ignores the range would send all of it.
        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(NetError::Download("the server does not send parts of files"));
        }
        let mut out = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            out.extend_from_slice(&chunk);
            if out.len() as u64 > len {
                return Err(NetError::Download("the server sent more than was asked for"));
            }
        }
        Ok(out)
    }
}

impl PageFetcher for ShieldedClient {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<FetchedPage, CrawlerError>> + Send + 'a>> {
        Box::pin(async move {
            let partition = IsolationPartition::new(url, "crawler");
            self.fetch_shielded(url, &partition)
                .await
                .map_err(|e| CrawlerError::Io(std::io::Error::other(e.to_string())))
        })
    }
}
