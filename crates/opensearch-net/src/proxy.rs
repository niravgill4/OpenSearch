use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use crate::dns::DohResolver;
use crate::error::NetError;
use crate::filter::TrackerBlocker;
use crate::tor::read_socks5_connect;

/// Loopback SOCKS5 privacy proxy for Direct WebView2 tabs.
///
/// Enforces:
/// 1. `OfflineLock` (blocks all outbound sockets when enabled)
/// 2. `TrackerBlocker` on every subresource/domain before any socket opens
/// 3. Strictly encrypted `DohResolver` DNS lookups (zero OS plaintext UDP/53 `getaddrinfo`)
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

                    let target_ips: Vec<IpAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
                        vec![ip]
                    } else if host.eq_ignore_ascii_case("localhost") {
                        vec![IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)]
                    } else {
                        resolver.resolve(&host).await.unwrap_or_default()
                    };

                    if target_ips.is_empty() {
                        let _ = stream
                            .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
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
