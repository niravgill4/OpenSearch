use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use crate::dns::DohResolver;
use crate::error::NetError;
use crate::filter::TrackerBlocker;
use crate::tor::read_socks5_connect;

/// Whether `ip` is an address on the public internet. Websites must not be able to use the
/// browser to reach this computer or the network it is on.
pub fn is_public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(v6),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(a == 0
        || a >= 224
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        // Carrier-grade NAT, 100.64.0.0/10.
        || (a == 100 && (64..128).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    // Only global unicast, 2000::/3, is public.
    ip.segments()[0] & 0xe000 == 0x2000
}

/// Loopback SOCKS5 privacy proxy for Direct WebView2 tabs.
///
/// Enforces:
/// 1. `OfflineLock` (blocks all outbound sockets when enabled)
/// 2. `TrackerBlocker` on every subresource/domain before any socket opens
/// 3. Strictly encrypted `DohResolver` DNS lookups (zero OS plaintext UDP/53 `getaddrinfo`)
/// 4. No connections to this computer or private networks (see [`is_public_address`])
pub struct ShieldedSocksProxy {
    addr: SocketAddr,
}

impl ShieldedSocksProxy {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        blocker: Arc<TrackerBlocker>,
        doh: Arc<DohResolver>,
        offline_lock: Arc<AtomicBool>,
    ) -> Result<Self, NetError> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| NetError::DnsFailed(format!("Shielded SOCKS5 bind failed: {e}")))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;
        let addr = std_listener
            .local_addr()
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;

        runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let blk = Arc::clone(&blocker);
                let resolver = Arc::clone(&doh);
                let offline = Arc::clone(&offline_lock);

                tokio::spawn(async move {
                    let _ = stream.set_nodelay(true);
                    let Ok(Some((_iso, host, port))) = read_socks5_connect(&mut stream).await else {
                        return;
                    };

                    if offline.load(Ordering::Relaxed) || blk.should_block_host(&host) {
                        let _ = stream
                            .write_all(&[0x05, 0x02, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                        return;
                    }

                    let mut target_ips: Vec<IpAddr> = match host.parse::<IpAddr>() {
                        Ok(ip) => vec![ip],
                        Err(_) => resolver.resolve(&host).await.unwrap_or_default(),
                    };
                    let resolved = !target_ips.is_empty();
                    // A public name may resolve to a private address, so check the addresses.
                    target_ips.retain(|ip| is_public_address(*ip));

                    if target_ips.is_empty() {
                        let code = if resolved { 0x02 } else { 0x04 };
                        let _ = stream
                            .write_all(&[0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                        return;
                    }

                    let mut connected = None;
                    for ip in target_ips {
                        if let Ok(Ok(remote)) = tokio::time::timeout(
                            std::time::Duration::from_millis(2500),
                            TcpStream::connect(SocketAddr::new(ip, port)),
                        )
                        .await
                        {
                            let _ = remote.set_nodelay(true);
                            connected = Some(remote);
                            break;
                        }
                    }

                    match connected {
                        Some(mut remote) => {
                            if stream
                                .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                                .await
                                .is_ok()
                            {
                                let _ = tokio::io::copy_bidirectional_with_sizes(
                                    &mut stream,
                                    &mut remote,
                                    65536,
                                    65536,
                                )
                                .await;
                            }
                        }
                        None => {
                            let _ = stream
                                .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                                .await;
                        }
                    }
                });
            }
        });

        Ok(Self { addr })
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn socks5_addr(&self) -> String {
        self.addr.to_string()
    }
}
