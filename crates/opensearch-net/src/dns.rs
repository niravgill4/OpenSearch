use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Notify;

use crate::error::NetError;

/// DNS-over-HTTPS (RFC 8484) resolver with an encrypted-memory-friendly TTL cache
/// and single-flight in-flight query coalescing.
/// Never falls back to OS plaintext UDP/53 `getaddrinfo`.
pub struct DohResolver {
    endpoint: String,
    client: reqwest::Client,
    cache: Mutex<HashMap<String, (Vec<IpAddr>, Instant)>>,
    inflight: Mutex<HashMap<String, Arc<Notify>>>,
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
            .build()?;
        Ok(Self {
            endpoint: endpoint.into(),
            client,
            cache: Mutex::new(HashMap::new()),
            inflight: Mutex::new(HashMap::new()),
        })
    }

    /// Pre-warms the TLS/HTTP2 connection to the DoH endpoint in the background.
    pub async fn warm_up(&self) {
        let _ = self.resolve("example.com").await;
    }

    /// Resolves `domain` to IPv4 addresses strictly via DoH (`application/dns-message`).
    pub async fn resolve(&self, domain: &str) -> Result<Vec<IpAddr>, NetError> {
        let key = domain.to_lowercase();
        if let Some(ips) = self.get_cached(&key) {
            return Ok(ips);
        }

        // Coalesce concurrent requests for the same hostname into a single DoH roundtrip.
        let (notify, is_leader) = {
            let mut guard = self.inflight.lock().unwrap();
            if let Some(existing) = guard.get(&key) {
                (Arc::clone(existing), false)
            } else {
                let n = Arc::new(Notify::new());
                guard.insert(key.clone(), Arc::clone(&n));
                (n, true)
            }
        };

        if !is_leader {
            notify.notified().await;
            if let Some(ips) = self.get_cached(&key) {
                return Ok(ips);
            }
        }

        let result = self.resolve_uncached(&key).await;

        if is_leader {
            if let Ok(mut guard) = self.inflight.lock() {
                guard.remove(&key);
            }
            notify.notify_waiters();
        }

        result
    }

    fn get_cached(&self, key: &str) -> Option<Vec<IpAddr>> {
        if let Ok(guard) = self.cache.lock() {
            if let Some((ips, expires)) = guard.get(key) {
                if *expires > Instant::now() {
                    return Some(ips.clone());
                }
            }
        }
        None
    }

    async fn resolve_uncached(&self, key: &str) -> Result<Vec<IpAddr>, NetError> {
        let wire_query = build_dns_a_query(key)?;
        let resp = self
            .client
            .post(&self.endpoint)
            .header("Content-Type", "application/dns-message")
            .header("Accept", "application/dns-message")
            .body(wire_query)
            .send()
            .await
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;

        if !resp.status().is_success() {
            return Err(NetError::DnsFailed(format!("DoH HTTP {}", resp.status())));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;
        let (ips, min_ttl) = parse_dns_a_response(&bytes)?;
        if ips.is_empty() {
            return Err(NetError::DnsFailed(format!("no A records for {key}")));
        }

        if let Ok(mut guard) = self.cache.lock() {
            let ttl = Duration::from_secs(min_ttl.clamp(60, 3600) as u64);
            guard.insert(key.to_string(), (ips.clone(), Instant::now() + ttl));
        }
        Ok(ips)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

/// Builds a minimal RFC 1035 DNS `A` (type 1, class IN) query packet.
pub fn build_dns_a_query(domain: &str) -> Result<Vec<u8>, NetError> {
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
    pkt.extend_from_slice(&[0x00, 0x01]); // QTYPE = A
    pkt.extend_from_slice(&[0x00, 0x01]); // QCLASS = IN
    Ok(pkt)
}

/// Parses IPv4 `A` records and minimum TTL from an RFC 1035 DNS response packet.
pub fn parse_dns_a_response(pkt: &[u8]) -> Result<(Vec<IpAddr>, u32), NetError> {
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
        if rtype == 1 && rclass == 1 && rdlength == 4 {
            let ip = Ipv4Addr::new(
                pkt[offset],
                pkt[offset + 1],
                pkt[offset + 2],
                pkt[offset + 3],
            );
            ips.push(IpAddr::V4(ip));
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
