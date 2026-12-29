use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use arti_client::{BootstrapBehavior, TorClient, TorClientConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;

use crate::error::NetError;
use crate::gate::{bind_loopback, Gate};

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
    gate: Gate,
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
        gate: Gate,
    ) -> Result<Self, NetError> {
        let (std_listener, addr) = bind_loopback()?;
        let status = Arc::new(Mutex::new(TorStatus::Idle));
        let wake_bootstrap = Arc::new(Notify::new());
        let (client_tx, client_rx) = watch::channel(None);
        let bridge = Bridge {
            client: client_rx,
            circuits: Arc::new(Mutex::new(HashMap::new())),
            status: Arc::clone(&status),
            gate,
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

            tokio::spawn(keep_bootstrapping(Arc::clone(&tor), status_bg, wake_bg));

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
        let (std_listener, addr) = bind_loopback()?;
        let port = addr.port();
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

/// Connects to the Tor network each time it is asked to, so that a failed attempt can be retried.
async fn keep_bootstrapping(tor: Tor, status: Arc<Mutex<TorStatus>>, wake: Arc<Notify>) {
    let set = |new: TorStatus| {
        if let Ok(mut s) = status.lock() {
            *s = new;
        }
    };
    loop {
        wake.notified().await;
        if tor.bootstrap_status().ready_for_traffic() {
            set(TorStatus::Ready);
            continue;
        }
        set(TorStatus::Bootstrapping(0.05));
        let bootstrap = tor.bootstrap();
        tokio::pin!(bootstrap);
        loop {
            tokio::select! {
                result = &mut bootstrap => {
                    set(match result {
                        Ok(()) => TorStatus::Ready,
                        Err(e) => TorStatus::Error(e.to_string()),
                    });
                    break;
                }
                _ = tokio::time::sleep(std::time::Duration::from_millis(350)) => {
                    set(TorStatus::Bootstrapping(tor.bootstrap_status().as_frac()));
                }
            }
        }
    }
}

/// Accepts SOCKS5 connections and carries them over Tor. With `fixed_key` every connection
/// shares that key's circuits; without it the SOCKS username picks them.
async fn serve(listener: TcpListener, bridge: Bridge, fixed_key: Option<String>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            continue;
        };
        tokio::spawn(carry_over_tor(stream, bridge.clone(), fixed_key.clone()));
    }
}

async fn carry_over_tor(mut stream: TcpStream, mut bridge: Bridge, fixed_key: Option<String>) {
    let _ = stream.set_nodelay(true);
    let Ok(Some((username, host, port))) = read_socks5_connect(&mut stream).await else {
        return;
    };
    let source = fixed_key.unwrap_or(username);
    let gate = bridge.gate.clone();
    let passage = gate.passage(&source, &host, port);
    if !passage.admit(&mut stream).await {
        return;
    }

    let Ok(tor) = bridge.client.wait_for(Option::is_some).await.map(|c| c.clone()) else {
        return;
    };
    let Some(tor) = tor else { return };
    let isolated = {
        let mut circuits = bridge.circuits.lock().unwrap();
        circuits
            .entry(source.clone())
            .or_insert_with(|| tor.isolated_client())
            .clone()
    };

    match isolated.connect((host.as_str(), port)).await {
        Ok(mut remote) => {
            if let Ok(mut s) = bridge.status.lock() {
                *s = TorStatus::Ready;
            }
            passage.carry(&mut stream, &mut remote).await;
        }
        Err(e) => passage.fail(&mut stream, &e.to_string()).await,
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
