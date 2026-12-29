use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use opensearch_mixnet::{is_public_address, Lane};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinSet};

use crate::dns::DohResolver;
use crate::error::NetError;
use crate::gate::{bind_loopback, Gate};
use crate::tor::read_socks5_connect;

/// How a port reaches the internet.
#[derive(Clone)]
pub enum Dial {
    /// Straight from this computer, with names looked up over HTTPS.
    Direct,
    /// Through another SOCKS5 proxy at this `host:port`, such as a VPN's, which also looks up
    /// names. If it is down the connection fails: nothing goes out directly instead.
    Upstream(String),
    /// Through the relays of a mix network, the last of which looks up names.
    Mixnet(Lane),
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
    name: Option<Arc<RwLock<String>>>,
    accept: AbortHandle,
}

impl ProxyPort {
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Records connections made from now on under `name`, for a port opened before its use was
    /// known.
    pub fn rename(&self, name: &str) {
        if let Some(current) = &self.name {
            *current.write().unwrap_or_else(|e| e.into_inner()) = name.to_string();
        }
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

    /// Looks up `host` ahead of the connection that is about to be made to it.
    pub fn look_up(&self, host: &str) {
        let (doh, host) = (Arc::clone(&self.doh), host.to_string());
        self.runtime.spawn(async move {
            let _ = doh.resolve(&host).await;
        });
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
    let name = name.map(|name| Arc::new(RwLock::new(name)));
    let label = name.clone();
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
                let name = label.as_ref().map(|l| l.read().unwrap_or_else(|e| e.into_inner()).clone());
                let (gate, doh, dial) = (gate.clone(), Arc::clone(&doh), dial.clone());
                tokio::spawn(async move { handle(stream, &gate, &doh, name, &dial).await });
            }
        })
        .abort_handle();
    Ok(ProxyPort { addr, name, accept })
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
        Dial::Mixnet(lane) => match lane.connect(&host, port).await {
            Ok(mut remote) => return passage.carry(&mut stream, &mut remote).await,
            Err(e) => Err(DialError::Failed(format!("mixnet: {e}"))),
        },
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
    let addresses = ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect();
    connect_first(addresses).await.map_err(DialError::Failed)
}

/// Connects to whichever address answers first. Each gets a head start on the next, so usually
/// only one is tried, but one that is down does not hold up the page.
async fn connect_first(addresses: Vec<SocketAddr>) -> Result<TcpStream, String> {
    const HEAD_START: Duration = Duration::from_millis(250);
    const PATIENCE: Duration = Duration::from_secs(5);
    let mut waiting = addresses.into_iter();
    // Dropping the set ends the attempts that lost.
    let mut attempts = JoinSet::new();
    let mut last = "no answer".to_string();
    loop {
        let next = waiting.next();
        let more = next.is_some();
        if let Some(address) = next {
            attempts.spawn(async move {
                match tokio::time::timeout(PATIENCE, TcpStream::connect(address)).await {
                    Ok(connected) => connected.map_err(|e| e.to_string()),
                    Err(_) => Err("timed out".to_string()),
                }
            });
        }
        let answered = if more {
            match tokio::time::timeout(HEAD_START, attempts.join_next()).await {
                Ok(answered) => answered,
                Err(_) => continue,
            }
        } else {
            attempts.join_next().await
        };
        match answered {
            Some(Ok(Ok(remote))) => return Ok(remote),
            Some(Ok(Err(e))) => last = e,
            Some(Err(_)) => {}
            None => return Err(last),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_silent_address_does_not_hold_up_the_next() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let good = listener.local_addr().unwrap();
        // Set aside for documentation, so nothing answers there.
        let silent = "192.0.2.1:9".parse().unwrap();
        let refused = "127.0.0.1:1".parse().unwrap();
        let began = std::time::Instant::now();
        let connected = connect_first(vec![silent, refused, good]).await.unwrap();
        assert_eq!(connected.peer_addr().unwrap(), good);
        assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
        assert!(connect_first(vec![refused]).await.is_err());
        assert!(connect_first(Vec::new()).await.is_err());
    }

    #[tokio::test]
    async fn a_port_can_be_named_after_it_is_opened() {
        let names = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&names);
        let blocker = Arc::new(crate::filter::TrackerBlocker::with_builtin_rules());
        let mut gate = Gate::new(blocker, Arc::default());
        gate.sink = Some(Arc::new(move |event| seen.lock().unwrap().push(event.source)));
        let doh = Arc::new(DohResolver::new("https://127.0.0.1:1/dns-query").unwrap());
        let proxy = ShieldedSocksProxy::start(&tokio::runtime::Handle::current(), gate, doh).unwrap();
        let port = proxy.listen("spare", Dial::Direct).unwrap();
        port.rename("Direct|example.org");
        let asked = socks5_connect(&format!("127.0.0.1:{}", port.port()), "ad.doubleclick.net", 443).await;
        assert!(asked.is_err());
        assert_eq!(*names.lock().unwrap(), ["Direct|example.org"]);
    }
}
