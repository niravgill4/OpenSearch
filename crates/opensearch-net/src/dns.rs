use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::NetError;

/// DNS-over-HTTPS (RFC 8484) resolver with an encrypted-memory-friendly TTL cache
/// and single-flight in-flight query coalescing.
/// Never falls back to OS plaintext UDP/53 `getaddrinfo`.
pub struct DohResolver {
    /// Tried in order until one answers.
    endpoints: Vec<String>,
    client: reqwest::Client,
    cache: Mutex<HashMap<String, (Vec<IpAddr>, Instant)>>,
    inflight: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl DohResolver {
    /// Creates a new DoH resolver pointing at `endpoint` (e.g. `https://1.1.1.1/dns-query`).
    pub fn new(endpoint: impl Into<String>) -> Result<Self, NetError> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            // A page asks for dozens of names at once. Over HTTP/2 they share one connection
            // instead of each making its own.
            .http2_prior_knowledge()
            // Notices a connection that died, for example while the computer slept.
            .http2_keep_alive_interval(Duration::from_secs(3))
            .http2_keep_alive_timeout(Duration::from_secs(2))
            .build()?;
        Ok(Self {
            endpoints: vec![endpoint.into()],
            client,
            cache: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
        })
    }

    /// Adds a resolver to ask when the ones before it do not answer.
    pub fn with_fallback(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoints.push(endpoint.into());
        self
    }

    /// Pre-warms the TLS/HTTP2 connection to the DoH endpoint in the background.
    pub async fn warm_up(&self) {
        let _ = self.resolve("example.com").await;
    }

    /// Resolves `domain` to addresses strictly via DoH (`application/dns-message`).
    pub async fn resolve(&self, domain: &str) -> Result<Vec<IpAddr>, NetError> {
        let key = domain.to_lowercase();
        if let Some(answer) = self.get_cached(&key) {
            return answer;
        }

        // One lookup per name at a time: the others wait for it and use its answer.
        let turn = Arc::clone(self.inflight.lock().unwrap().entry(key.clone()).or_default());
        let _turn = turn.lock().await;
        if let Some(answer) = self.get_cached(&key) {
            return answer;
        }
        let result = self.resolve_uncached(&key).await;
        if result.is_err() {
            let until = Instant::now() + Duration::from_secs(3);
            self.cache.lock().unwrap().insert(key.clone(), (Vec::new(), until));
        }
        self.inflight.lock().unwrap().remove(&key);
        result
    }

    /// The remembered answer. A recent failure is remembered too, as an empty list, so that a
    /// page's many requests do not each wait for the same lookup to time out.
    fn get_cached(&self, key: &str) -> Option<Result<Vec<IpAddr>, NetError>> {
        if let Ok(guard) = self.cache.lock() {
            if let Some((ips, expires)) = guard.get(key) {
                if *expires > Instant::now() {
                    return Some(if ips.is_empty() {
                        Err(NetError::DnsFailed(format!("{key} could not be looked up")))
                    } else {
                        Ok(ips.clone())
                    });
                }
            }
        }
        None
    }

    async fn resolve_uncached(&self, key: &str) -> Result<Vec<IpAddr>, NetError> {
        let mut last = NetError::DnsFailed("no resolver is set".to_string());
        for endpoint in &self.endpoints {
            match self.ask(endpoint, key).await {
                Ok((ips, _)) if ips.is_empty() => {
                    return Err(NetError::DnsFailed(format!("{key} does not exist")));
                }
                Ok((ips, ttl)) => {
                    if let Ok(mut guard) = self.cache.lock() {
                        let ttl = Duration::from_secs(ttl.clamp(60, 3600) as u64);
                        guard.insert(key.to_string(), (ips.clone(), Instant::now() + ttl));
                    }
                    return Ok(ips);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// The addresses `endpoint` gives for `name`: IPv4 if there are any, otherwise IPv6.
    async fn ask(&self, endpoint: &str, name: &str) -> Result<(Vec<IpAddr>, u32), NetError> {
        let v4 = self.query(endpoint, build_dns_query(name, TYPE_A)?).await?;
        if !v4.0.is_empty() {
            return Ok(v4);
        }
        self.query(endpoint, build_dns_query(name, TYPE_AAAA)?).await
    }

    async fn query(&self, endpoint: &str, wire: Vec<u8>) -> Result<(Vec<IpAddr>, u32), NetError> {
        let failed = |e: reqwest::Error| NetError::DnsFailed(e.to_string());
        let resp = self
            .client
            .post(endpoint)
            .header("Content-Type", "application/dns-message")
            .header("Accept", "application/dns-message")
            .body(wire)
            .send()
            .await
            .map_err(failed)?;
        if !resp.status().is_success() {
            return Err(NetError::DnsFailed(format!("DoH HTTP {}", resp.status())));
        }
        parse_dns_response(&resp.bytes().await.map_err(failed)?)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoints[0]
    }
}

const TYPE_A: u16 = 1;
const TYPE_AAAA: u16 = 28;

/// Builds a minimal RFC 1035 DNS `A` (type 1, class IN) query packet.
pub fn build_dns_a_query(domain: &str) -> Result<Vec<u8>, NetError> {
    build_dns_query(domain, TYPE_A)
}

fn build_dns_query(domain: &str, record_type: u16) -> Result<Vec<u8>, NetError> {
    let mut pkt = Vec::with_capacity(64);
    // Header: ID=0x0000 (recommended by RFC 8484), Flags=0x0100 (RD=1), QDCOUNT=1
    pkt.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for label in domain.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(NetError::DnsFailed("invalid DNS label".to_string()));
        }
        pkt.push(label.len() as u8);
        pkt.extend_from_slice(label.as_bytes());
    }
    pkt.push(0x00); // root label
    pkt.extend_from_slice(&record_type.to_be_bytes());
    pkt.extend_from_slice(&[0x00, 0x01]); // QCLASS = IN
    Ok(pkt)
}

/// Parses IPv4 `A` records and minimum TTL from an RFC 1035 DNS response packet.
pub fn parse_dns_response(pkt: &[u8]) -> Result<(Vec<IpAddr>, u32), NetError> {
    if pkt.len() < 12 {
        return Err(NetError::DnsFailed("truncated DNS header".to_string()));
    }
    let qdcount = u16::from_be_bytes([pkt[4], pkt[5]]) as usize;
    let ancount = u16::from_be_bytes([pkt[6], pkt[7]]) as usize;

    let mut offset = 12;
    for _ in 0..qdcount {
        offset = skip_dns_name(pkt, offset)?;
        if offset + 4 > pkt.len() {
            return Err(NetError::DnsFailed("truncated question".to_string()));
        }
        offset += 4; // QTYPE + QCLASS
    }

    let mut ips = Vec::new();
    let mut min_ttl = u32::MAX;
    for _ in 0..ancount {
        offset = skip_dns_name(pkt, offset)?;
        if offset + 10 > pkt.len() {
            return Err(NetError::DnsFailed("truncated RR header".to_string()));
        }
        let rtype = u16::from_be_bytes([pkt[offset], pkt[offset + 1]]);
        let rclass = u16::from_be_bytes([pkt[offset + 2], pkt[offset + 3]]);
        let ttl = u32::from_be_bytes([
            pkt[offset + 4],
            pkt[offset + 5],
            pkt[offset + 6],
            pkt[offset + 7],
        ]);
        let rdlength = u16::from_be_bytes([pkt[offset + 8], pkt[offset + 9]]) as usize;
        offset += 10;
        if offset + rdlength > pkt.len() {
            return Err(NetError::DnsFailed("truncated RDATA".to_string()));
        }
        if rtype == TYPE_A && rclass == 1 && rdlength == 4 {
            let ip = Ipv4Addr::new(
                pkt[offset],
                pkt[offset + 1],
                pkt[offset + 2],
                pkt[offset + 3],
            );
            ips.push(IpAddr::V4(ip));
            min_ttl = min_ttl.min(ttl);
        }
        if rtype == TYPE_AAAA && rclass == 1 && rdlength == 16 {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&pkt[offset..offset + 16]);
            ips.push(IpAddr::V6(Ipv6Addr::from(octets)));
            min_ttl = min_ttl.min(ttl);
        }
        offset += rdlength;
    }

    Ok((ips, if min_ttl == u32::MAX { 60 } else { min_ttl }))
}

fn skip_dns_name(pkt: &[u8], mut offset: usize) -> Result<usize, NetError> {
    loop {
        if offset >= pkt.len() {
            return Err(NetError::DnsFailed("unexpected end of DNS name".to_string()));
        }
        let len = pkt[offset];
        if len & 0xC0 == 0xC0 {
            // Compression pointer (2 bytes)
            if offset + 2 > pkt.len() {
                return Err(NetError::DnsFailed("truncated DNS pointer".to_string()));
            }
            return Ok(offset + 2);
        }
        offset += 1;
        if len == 0 {
            return Ok(offset);
        }
        offset += len as usize;
    }
}
