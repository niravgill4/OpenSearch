use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::AbortHandle;

use crate::dns::DohResolver;
use crate::error::NetError;
use crate::gate::{bind_loopback, Gate};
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

/// How a port reaches the internet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dial {
    /// Straight from this computer, with names looked up over HTTPS.
    Direct,
    /// Through another SOCKS5 proxy at this `host:port`, such as a VPN's, which also looks up
    /// names. If it is down the connection fails: nothing goes out directly instead.
    Upstream(String),
}

/// Loopback SOCKS5 proxy for traffic that does not use Tor.
///
/// Every connection passes the [`Gate`] (offline lock, filter, record). Names are never looked
/// up by the operating system, and this computer and private networks are out of reach.
pub struct ShieldedSocksProxy {
    port: ProxyPort,
    gate: Gate,
    doh: Arc<DohResolver>,
    runtime: tokio::runtime::Handle,
}

/// A port of the proxy, closed when dropped.
pub struct ProxyPort {
    addr: SocketAddr,
    accept: AbortHandle,
}

impl ProxyPort {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }
}

impl Drop for ProxyPort {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl ShieldedSocksProxy {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        gate: Gate,
        doh: Arc<DohResolver>,
    ) -> Result<Self, NetError> {
        let port = open_port(runtime, &gate, &doh, None, Dial::Direct)?;
        Ok(Self { port, gate, doh, runtime: runtime.clone() })
    }

    /// Opens another port, whose connections are recorded under `name`.
    pub fn listen(&self, name: &str, dial: Dial) -> Result<ProxyPort, NetError> {
        open_port(&self.runtime, &self.gate, &self.doh, Some(name.to_string()), dial)
    }

    pub fn port(&self) -> u16 {
        self.port.port()
    }

    pub fn socks5_addr(&self) -> String {
        self.port.addr.to_string()
    }
}

fn open_port(
    runtime: &tokio::runtime::Handle,
    gate: &Gate,
    doh: &Arc<DohResolver>,
    name: Option<String>,
    dial: Dial,
) -> Result<ProxyPort, NetError> {
    let (listener, addr) = bind_loopback()?;
    let (gate, doh) = (gate.clone(), Arc::clone(doh));
    let accept = runtime
        .spawn(async move {
            let Ok(listener) = TcpListener::from_std(listener) else {
                return;
            };
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    // A connection that failed before it was accepted must not close the port.
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                };
                let (gate, doh, name, dial) = (gate.clone(), Arc::clone(&doh), name.clone(), dial.clone());
                tokio::spawn(async move { handle(stream, &gate, &doh, name, &dial).await });
            }
        })
        .abort_handle();
    Ok(ProxyPort { addr, accept })
}

async fn handle(
    mut stream: TcpStream,
    gate: &Gate,
    doh: &DohResolver,
    name: Option<String>,
    dial: &Dial,
) {
    let _ = stream.set_nodelay(true);
    let Ok(Some((username, host, port))) = read_socks5_connect(&mut stream).await else {
        return;
    };
    let source = name.unwrap_or(username);
    let passage = gate.passage(&source, &host, port);
    if !passage.admit(&mut stream).await {
        return;
    }
    let connected = match dial {
        Dial::Direct => dial_direct(doh, &host, port).await,
        Dial::Upstream(proxy) => dial_upstream(proxy, &host, port).await,
    };
    match connected {
        Ok(mut remote) => {
            let _ = remote.set_nodelay(true);
            passage.carry(&mut stream, &mut remote).await;
        }
        Err(DialError::Forbidden) => {
            passage.block(&mut stream, "an address on this computer or its network").await
        }
        Err(DialError::Failed(reason)) => passage.fail(&mut stream, &reason).await,
    }
}

enum DialError {
    Forbidden,
    Failed(String),
}

async fn dial_direct(doh: &DohResolver, host: &str, port: u16) -> Result<TcpStream, DialError> {
    let mut ips: Vec<IpAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![ip],
        Err(_) => doh
            .resolve(host)
            .await
            .map_err(|e| DialError::Failed(format!("name lookup failed: {e}")))?,
    };
    // A public name may resolve to a private address, so check the addresses.
    ips.retain(|ip| is_public_address(*ip));
    if ips.is_empty() {
        return Err(DialError::Forbidden);
    }
    let mut last = "no answer".to_string();
    for ip in ips {
        let attempt = TcpStream::connect(SocketAddr::new(ip, port));
        match tokio::time::timeout(Duration::from_secs(5), attempt).await {
            Ok(Ok(remote)) => return Ok(remote),
            Ok(Err(e)) => last = e.to_string(),
            Err(_) => last = "timed out".to_string(),
        }
    }
    Err(DialError::Failed(last))
}

async fn dial_upstream(proxy: &str, host: &str, port: u16) -> Result<TcpStream, DialError> {
    if host.parse::<IpAddr>().is_ok_and(|ip| !is_public_address(ip)) || host == "localhost" {
        return Err(DialError::Forbidden);
    }
    match tokio::time::timeout(Duration::from_secs(15), socks5_connect(proxy, host, port)).await {
        Ok(Ok(remote)) => Ok(remote),
        Ok(Err(e)) => Err(DialError::Failed(format!("the VPN proxy did not connect: {e}"))),
        Err(_) => Err(DialError::Failed("the VPN proxy timed out".to_string())),
    }
}

/// Asks the SOCKS5 proxy at `proxy` to connect to `host`, letting it look the name up.
async fn socks5_connect(proxy: &str, host: &str, port: u16) -> std::io::Result<TcpStream> {
    let refused = |what: &str| std::io::Error::other(what.to_string());
    let name_len = u8::try_from(host.len()).map_err(|_| refused("host name too long"))?;
    let mut stream = TcpStream::connect(proxy).await?;
    stream.write_all(&[0x05, 0x01, 0x00]).await?;
    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice).await?;
    if choice != [0x05, 0x00] {
        return Err(refused("it wants a password"));
    }
    let mut request = vec![0x05, 0x01, 0x00, 0x03, name_len];
    request.extend_from_slice(host.as_bytes());
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request).await?;

    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    if head[1] != 0x00 {
        return Err(refused("it could not reach the site"));
    }
    let address_len = match head[3] {
        0x01 => 4,
        0x04 => 16,
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            len[0] as usize
        }
        _ => return Err(refused("it sent an invalid reply")),
    };
    let mut rest = vec![0u8; address_len + 2];
    stream.read_exact(&mut rest).await?;
    Ok(stream)
}
