use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use arti_client::{BootstrapBehavior, TorClient, TorClientConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;

use crate::error::NetError;
use crate::filter::TrackerBlocker;

/// Current bootstrap state of the embedded `arti` Tor client.
#[derive(Debug, Clone, PartialEq)]
pub enum TorStatus {
    Idle,
    Bootstrapping(f32),
    Ready,
    Error(String),
}

type Tor = Arc<TorClient<tor_rtcompat::PreferredRuntime>>;

/// What every accepted connection needs.
#[derive(Clone)]
struct Bridge {
    client: watch::Receiver<Option<Tor>>,
    circuits: Arc<Mutex<HashMap<String, Tor>>>,
    status: Arc<Mutex<TorStatus>>,
    blocker: Arc<TrackerBlocker>,
    offline: Arc<AtomicBool>,
}

/// A SOCKS5 port whose connections all use one set of circuits, shared with no other port.
/// For callers, such as a WebView, that cannot send SOCKS credentials. Dropping it closes the port.
pub struct IsolatedListener {
    port: u16,
    key: String,
    accept: AbortHandle,
    circuits: Arc<Mutex<HashMap<String, Tor>>>,
}

impl IsolatedListener {
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for IsolatedListener {
    fn drop(&mut self) {
        self.accept.abort();
        if let Ok(mut circuits) = self.circuits.lock() {
            circuits.remove(&self.key);
        }
    }
}

/// In-process Rust Tor client (`arti-client`) exposed over an ephemeral loopback SOCKS5 bridge
/// with per-credential stream isolation, socket-level tracker blocking, and offline-lock checks.
pub struct EmbeddedTorProxy {
    addr: SocketAddr,
    status: Arc<Mutex<TorStatus>>,
    wake_bootstrap: Arc<Notify>,
    bridge: Bridge,
    runtime: tokio::runtime::Handle,
}

impl EmbeddedTorProxy {
    /// Binds an ephemeral `127.0.0.1:0` SOCKS5 listener and spawns the background `arti` bridge.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        blocker: Arc<TrackerBlocker>,
        offline_lock: Arc<AtomicBool>,
    ) -> Result<Self, NetError> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| NetError::DnsFailed(format!("Tor SOCKS5 bind failed: {e}")))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;
        let addr = std_listener
            .local_addr()
            .map_err(|e| NetError::DnsFailed(e.to_string()))?;

        let status = Arc::new(Mutex::new(TorStatus::Idle));
        let wake_bootstrap = Arc::new(Notify::new());
        let (client_tx, client_rx) = watch::channel(None);
        let bridge = Bridge {
            client: client_rx,
            circuits: Arc::new(Mutex::new(HashMap::new())),
            status: Arc::clone(&status),
            blocker,
            offline: offline_lock,
        };

        let status_bg = Arc::clone(&status);
        let wake_bg = Arc::clone(&wake_bootstrap);
        let bridge_bg = bridge.clone();

        runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };

            let config = TorClientConfig::default();
            let tor = match TorClient::builder()
                .config(config)
                .bootstrap_behavior(BootstrapBehavior::OnDemand)
                .create_unbootstrapped_async()
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    if let Ok(mut s) = status_bg.lock() {
                        *s = TorStatus::Error(e.to_string());
                    }
                    return;
                }
            };

            let tor_boot = Arc::clone(&tor);
            let status_boot = Arc::clone(&status_bg);
            tokio::spawn(async move {
                wake_bg.notified().await;
                if let Ok(mut s) = status_boot.lock() {
                    *s = TorStatus::Bootstrapping(0.05);
                }

                let tor_prog = Arc::clone(&tor_boot);
                let status_prog = Arc::clone(&status_boot);
                let poll_handle = tokio::spawn(async move {
                    loop {
                        let st = tor_prog.bootstrap_status();
                        if st.ready_for_traffic() {
                            if let Ok(mut s) = status_prog.lock() {
                                *s = TorStatus::Ready;
                            }
                            break;
                        }
                        if let Ok(mut s) = status_prog.lock() {
                            if !matches!(*s, TorStatus::Error(_)) {
                                *s = TorStatus::Bootstrapping(st.as_frac());
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                    }
                });

                match tor_boot.bootstrap().await {
                    Ok(()) => {
                        if let Ok(mut s) = status_boot.lock() {
                            *s = TorStatus::Ready;
                        }
                    }
                    Err(e) => {
                        poll_handle.abort();
                        if let Ok(mut s) = status_boot.lock() {
                            *s = TorStatus::Error(e.to_string());
                        }
                    }
                }
            });

            let _ = client_tx.send(Some(tor));
            serve(listener, bridge_bg, None).await;
        });

        Ok(Self {
            addr,
            status,
            wake_bootstrap,
            bridge,
            runtime: runtime.clone(),
        })
    }

    /// Opens a port with circuits of its own, named `key`. The key must be unique among the
    /// ports that are open.
    pub fn listen_isolated(&self, key: &str) -> Result<IsolatedListener, NetError> {
        let fail = |e: std::io::Error| NetError::DnsFailed(format!("Tor SOCKS5 bind failed: {e}"));
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(fail)?;
        std_listener.set_nonblocking(true).map_err(fail)?;
        let port = std_listener.local_addr().map_err(fail)?.port();
        let bridge = self.bridge.clone();
        let fixed = Some(key.to_string());
        let accept = self
            .runtime
            .spawn(async move {
                if let Ok(listener) = TcpListener::from_std(std_listener) {
                    serve(listener, bridge, fixed).await;
                }
            })
            .abort_handle();
        Ok(IsolatedListener {
            port,
            key: key.to_string(),
            accept,
            circuits: Arc::clone(&self.bridge.circuits),
        })
    }

    pub fn socks5_addr(&self) -> String {
        self.addr.to_string()
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn trigger_bootstrap(&self) {
        self.wake_bootstrap.notify_one();
    }

    pub fn status(&self) -> TorStatus {
        self.status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(TorStatus::Error("lock poisoned".to_string()))
    }
}

/// Accepts SOCKS5 connections and carries them over Tor. With `fixed_key` every connection
/// shares that key's circuits; without it the SOCKS username picks them.
async fn serve(listener: TcpListener, bridge: Bridge, fixed_key: Option<String>) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            break;
        };
        let _ = stream.set_nodelay(true);
        let mut bridge = bridge.clone();
        let fixed_key = fixed_key.clone();

        tokio::spawn(async move {
            let Ok(Some((username, target_host, port))) = read_socks5_connect(&mut stream).await
            else {
                return;
            };

            if bridge.offline.load(Ordering::Relaxed)
                || bridge.blocker.should_block_host(&target_host)
            {
                // 0x02 = Connection not allowed by ruleset
                let _ = stream
                    .write_all(&[0x05, 0x02, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                    .await;
                return;
            }

            let Ok(tor) = bridge.client.wait_for(Option::is_some).await.map(|c| c.clone()) else {
                return;
            };
            let Some(tor) = tor else { return };
            let iso_tor = {
                let mut circuits = bridge.circuits.lock().unwrap();
                circuits
                    .entry(fixed_key.unwrap_or(username))
                    .or_insert_with(|| tor.isolated_client())
                    .clone()
            };

            match iso_tor.connect((target_host.as_str(), port)).await {
                Ok(mut tor_stream) => {
                    if let Ok(mut s) = bridge.status.lock() {
                        *s = TorStatus::Ready;
                    }
                    if stream
                        .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                        .await
                        .is_ok()
                    {
                        let _ = tokio::io::copy_bidirectional_with_sizes(
                            &mut stream,
                            &mut tor_stream,
                            65536,
                            65536,
                        )
                        .await;
                    }
                }
                Err(_) => {
                    let _ = stream
                        .write_all(&[0x05, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                        .await;
                }
            }
        });
    }
}

pub(crate) async fn read_socks5_connect(
    client: &mut TcpStream,
) -> std::io::Result<Option<(String, String, u16)>> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    if head[0] != 0x05 {
        return Ok(None);
    }
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods).await?;

    let mut isolation_key = "default".to_string();
    if methods.contains(&0x02) {
        client.write_all(&[0x05, 0x02]).await?;
        let mut ver = [0u8; 2];
        client.read_exact(&mut ver).await?;
        let ulen = ver[1] as usize;
        let mut ubuf = vec![0u8; ulen];
        client.read_exact(&mut ubuf).await?;
        let mut plen_buf = [0u8; 1];
        client.read_exact(&mut plen_buf).await?;
        let mut pbuf = vec![0u8; plen_buf[0] as usize];
        client.read_exact(&mut pbuf).await?;
        isolation_key = String::from_utf8_lossy(&ubuf).into_owned();
        client.write_all(&[0x01, 0x00]).await?;
    } else if methods.contains(&0x00) {
        client.write_all(&[0x05, 0x00]).await?;
    } else {
        client.write_all(&[0x05, 0xFF]).await?;
        return Ok(None);
    }

    let mut req = [0u8; 4];
    client.read_exact(&mut req).await?;
    if req[0] != 0x05 || req[1] != 0x01 {
        client
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await?;
        return Ok(None);
    }

    let target_host = match req[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            Ipv4Addr::from(ip).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            let mut dom = vec![0u8; len[0] as usize];
            client.read_exact(&mut dom).await?;
            String::from_utf8_lossy(&dom).into_owned()
        }
        0x04 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            Ipv6Addr::from(ip).to_string()
        }
        _ => {
            client
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await?;
            return Ok(None);
        }
    };

    let mut port_buf = [0u8; 2];
    client.read_exact(&mut port_buf).await?;
    let port = u16::from_be_bytes(port_buf);

    Ok(Some((isolation_key, target_host, port)))
}
