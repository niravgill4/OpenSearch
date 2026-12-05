use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use opensearch_vault::HybridPublicKey;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use crate::error::NetError;
use crate::filter::TrackerBlocker;
use crate::mixnet::{MixNode, PeeledHop, SphinxPacket, SPHINX_PACKET_SIZE};

/// Public descriptor for a networked PQ Sphinx mix relay.
#[derive(Clone)]
pub struct MixRelayInfo {
    pub id: [u8; 16],
    pub addr: SocketAddr,
    pub public_key: HybridPublicKey,
}

/// Request serialized inside the innermost Sphinx layer for the exit relay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitHttpRequest {
    pub method: String,
    pub url: String,
    pub body: Vec<u8>,
}

/// Response encrypted by the exit relay with the client's ephemeral `reply_key`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExitHttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Live TCP PQ Sphinx mixnet relay (and optional HTTPS exit node).
pub struct MixNodeServer {
    id: [u8; 16],
    addr: SocketAddr,
    public_key: HybridPublicKey,
}

impl MixNodeServer {
    /// Starts a TCP mixnet relay on `bind_addr` (use `"127.0.0.1:0"` for ephemeral port).
    pub fn start(
        runtime: &tokio::runtime::Handle,
        id: [u8; 16],
        bind_addr: &str,
        directory: Arc<tokio::sync::RwLock<HashMap<[u8; 16], SocketAddr>>>,
        allow_exit: bool,
        blocker: Arc<TrackerBlocker>,
        http_client: reqwest::Client,
    ) -> Result<Self, NetError> {
        let std_listener = std::net::TcpListener::bind(bind_addr)
            .map_err(|e| NetError::Mixnet(format!("mix node bind failed: {e}")))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| NetError::Mixnet(e.to_string()))?;
        let addr = std_listener
            .local_addr()
            .map_err(|e| NetError::Mixnet(e.to_string()))?;

        let node = Arc::new(MixNode::generate(id));
        let public_key = node.public_key().clone();

        runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let node = Arc::clone(&node);
                let dir = Arc::clone(&directory);
                let blk = Arc::clone(&blocker);
                let client = http_client.clone();

                tokio::spawn(async move {
                    let mut buf = vec![0u8; SPHINX_PACKET_SIZE];
                    while stream.read_exact(&mut buf).await.is_ok() {
                        let reply = handle_incoming_frame(
                            &node,
                            &dir,
                            allow_exit,
                            &blk,
                            &client,
                            &buf,
                        )
                        .await;
                        if stream.write_all(&reply).await.is_err() {
                            break;
                        }
                    }
                });
            }
        });

        Ok(Self {
            id,
            addr,
            public_key,
        })
    }

    pub fn info(&self) -> MixRelayInfo {
        MixRelayInfo {
            id: self.id,
            addr: self.addr,
            public_key: self.public_key.clone(),
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

async fn handle_incoming_frame(
    node: &MixNode,
    directory: &tokio::sync::RwLock<HashMap<[u8; 16], SocketAddr>>,
    allow_exit: bool,
    blocker: &TrackerBlocker,
    http_client: &reqwest::Client,
    raw_frame: &[u8],
) -> Vec<u8> {
    let Ok(packet) = SphinxPacket::from_bytes(raw_frame.to_vec()) else {
        return random_frame();
    };
    let Ok(peeled) = node.peel(&packet) else {
        return random_frame();
    };

    match peeled {
        PeeledHop::Forward {
            next_node_id,
            packet,
        } => {
            let next_addr = { directory.read().await.get(&next_node_id).copied() };
            let Some(addr) = next_addr else {
                return random_frame();
            };
            forward_sphinx_frame(addr, packet.as_bytes())
                .await
                .unwrap_or_else(|_| random_frame())
        }
        PeeledHop::Final { is_cover, payload } => {
            if is_cover || !allow_exit || payload.len() < 32 {
                return random_frame();
            }
            let mut reply_key = [0u8; 32];
            reply_key.copy_from_slice(&payload[0..32]);
            let Ok(req) = bincode::deserialize::<ExitHttpRequest>(&payload[32..]) else {
                return encrypt_exit_reply(&reply_key, &ExitHttpResponse { status: 400, body: Vec::new() });
            };

            let resp = execute_exit_request(blocker, http_client, req).await;
            encrypt_exit_reply(&reply_key, &resp)
        }
    }
}

async fn forward_sphinx_frame(addr: SocketAddr, frame: &[u8]) -> Result<Vec<u8>, NetError> {
    let mut stream = TcpStream::connect(addr)
        .await
        .map_err(|e| NetError::Mixnet(format!("mix hop connect failed: {e}")))?;
    stream
        .write_all(frame)
        .await
        .map_err(|e| NetError::Mixnet(format!("mix hop write failed: {e}")))?;
    let mut reply = vec![0u8; SPHINX_PACKET_SIZE];
    stream
        .read_exact(&mut reply)
        .await
        .map_err(|e| NetError::Mixnet(format!("mix hop read failed: {e}")))?;
    Ok(reply)
}

async fn execute_exit_request(
    blocker: &TrackerBlocker,
    http_client: &reqwest::Client,
    req: ExitHttpRequest,
) -> ExitHttpResponse {
    let Ok(parsed) = Url::parse(&req.url) else {
        return ExitHttpResponse {
            status: 400,
            body: b"invalid url".to_vec(),
        };
    };
    if let Some(host) = parsed.host_str() {
        if blocker.should_block_host(host) {
            return ExitHttpResponse {
                status: 403,
                body: b"blocked by OpenSearch TrackerBlocker".to_vec(),
            };
        }
    }

    let method = req.method.to_ascii_uppercase();
    let builder = match method.as_str() {
        "POST" => http_client.post(parsed).body(req.body),
        _ => http_client.get(parsed),
    };

    match builder.send().await {
        Ok(r) => {
            let status = r.status().as_u16();
            let mut body = r.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
            // Cap response body so encrypted ExitHttpResponse fits inside an 8,192 B frame.
            let max_body = SPHINX_PACKET_SIZE - 128;
            if body.len() > max_body {
                body.truncate(max_body);
            }
            ExitHttpResponse { status, body }
        }
        Err(e) => ExitHttpResponse {
            status: 502,
            body: format!("exit fetch failed: {e}").into_bytes(),
        },
    }
}

fn encrypt_exit_reply(reply_key: &[u8; 32], resp: &ExitHttpResponse) -> Vec<u8> {
    let Ok(mut serialized) = bincode::serialize(resp) else {
        return random_frame();
    };
    let max_plain = SPHINX_PACKET_SIZE - 24 - 16 - 2;
    if serialized.len() > max_plain {
        serialized.truncate(max_plain);
    }

    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let cipher = XChaCha20Poly1305::new(reply_key.into());
    let Ok(ct) = cipher.encrypt(XNonce::from_slice(&nonce), serialized.as_slice()) else {
        return random_frame();
    };
    let ct_len = (ct.len() as u16).to_be_bytes();

    let mut frame = vec![0u8; SPHINX_PACKET_SIZE];
    frame[0..24].copy_from_slice(&nonce);
    frame[24..26].copy_from_slice(&ct_len);
    frame[26..26 + ct.len()].copy_from_slice(&ct);
    if 26 + ct.len() < SPHINX_PACKET_SIZE {
        OsRng.fill_bytes(&mut frame[26 + ct.len()..]);
    }
    frame
}

fn decrypt_exit_reply(reply_key: &[u8; 32], frame: &[u8]) -> Result<ExitHttpResponse, NetError> {
    if frame.len() != SPHINX_PACKET_SIZE {
        return Err(NetError::Mixnet("invalid exit reply frame size".to_string()));
    }
    let nonce = XNonce::from_slice(&frame[0..24]);
    let ct_len = u16::from_be_bytes([frame[24], frame[25]]) as usize;
    if ct_len == 0 || 26 + ct_len > SPHINX_PACKET_SIZE {
        return Err(NetError::Mixnet("invalid exit reply length".to_string()));
    }
    let cipher = XChaCha20Poly1305::new(reply_key.into());
    let plain = cipher
        .decrypt(nonce, &frame[26..26 + ct_len])
        .map_err(|_| NetError::Mixnet("exit reply AEAD decryption failed".to_string()))?;
    bincode::deserialize(&plain)
        .map_err(|e| NetError::Mixnet(format!("exit reply decode failed: {e}")))
}

fn random_frame() -> Vec<u8> {
    let mut frame = vec![0u8; SPHINX_PACKET_SIZE];
    OsRng.fill_bytes(&mut frame);
    frame
}

/// Client for sending real HTTP requests and cover frames over a 3-hop PQ Sphinx mixnet.
pub struct MixnetClient;

impl MixnetClient {
    /// Sends an HTTP request through `route` (entry -> middle -> exit) and decrypts the exit reply.
    pub async fn send_request(
        route: &[MixRelayInfo],
        method: &str,
        url: &str,
        body: Vec<u8>,
    ) -> Result<ExitHttpResponse, NetError> {
        if route.is_empty() {
            return Err(NetError::Mixnet("mixnet route cannot be empty".to_string()));
        }

        let mut reply_key = [0u8; 32];
        OsRng.fill_bytes(&mut reply_key);

        let req = ExitHttpRequest {
            method: method.to_string(),
            url: url.to_string(),
            body,
        };
        let req_bytes = bincode::serialize(&req)
            .map_err(|e| NetError::Mixnet(format!("request encode failed: {e}")))?;

        let mut payload = Vec::with_capacity(32 + req_bytes.len());
        payload.extend_from_slice(&reply_key);
        payload.extend_from_slice(&req_bytes);

        let sphinx_route: Vec<([u8; 16], &HybridPublicKey)> =
            route.iter().map(|r| (r.id, &r.public_key)).collect();
        let packet = SphinxPacket::build(&sphinx_route, &payload, false)?;

        let reply_frame = forward_sphinx_frame(route[0].addr, packet.as_bytes()).await?;
        decrypt_exit_reply(&reply_key, &reply_frame)
    }

    /// Sends an indistinguishable 8,192-byte dummy cover packet through `route`.
    pub async fn send_cover_frame(route: &[MixRelayInfo]) -> Result<(), NetError> {
        if route.is_empty() {
            return Err(NetError::Mixnet("mixnet route cannot be empty".to_string()));
        }
        let mut noise = [0u8; 128];
        OsRng.fill_bytes(&mut noise);
        let sphinx_route: Vec<([u8; 16], &HybridPublicKey)> =
            route.iter().map(|r| (r.id, &r.public_key)).collect();
        let packet = SphinxPacket::build(&sphinx_route, &noise, true)?;
        let _ = forward_sphinx_frame(route[0].addr, packet.as_bytes()).await?;
        Ok(())
    }
}

/// Local loopback SOCKS5 bridge that forwards HTTP requests over a 3-hop PQ Sphinx mixnet.
pub struct MixnetSocksProxy {
    addr: SocketAddr,
}

impl MixnetSocksProxy {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        route: Vec<MixRelayInfo>,
        blocker: Arc<TrackerBlocker>,
    ) -> Result<Self, NetError> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")
            .map_err(|e| NetError::Mixnet(format!("Mixnet SOCKS5 bind failed: {e}")))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| NetError::Mixnet(e.to_string()))?;
        let addr = std_listener
            .local_addr()
            .map_err(|e| NetError::Mixnet(e.to_string()))?;

        runtime.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                return;
            };
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let _ = stream.set_nodelay(true);
                let r = route.clone();
                let blk = Arc::clone(&blocker);
                tokio::spawn(async move {
                    let Ok(Some((_iso, host, port))) = crate::tor::read_socks5_connect(&mut stream).await else {
                        return;
                    };
                    if blk.should_block_host(&host) || r.is_empty() {
                        let _ = stream
                            .write_all(&[0x05, 0x02, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                        return;
                    }
                    // Acknowledge SOCKS5 connect and tunnel HTTP/GET over MixnetClient if plain HTTP,
                    // or reject unsupported raw TLS tunneling cleanly.
                    if port == 80 {
                        let _ = stream
                            .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                        let mut req_buf = vec![0u8; 4096];
                        if let Ok(n) = stream.read(&mut req_buf).await {
                            let req_str = String::from_utf8_lossy(&req_buf[..n]);
                            let path = req_str
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/");
                            let url = format!("http://{host}{path}");
                            if let Ok(resp) = MixnetClient::send_request(&r, "GET", &url, Vec::new()).await {
                                let header = format!(
                                    "HTTP/1.1 {} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    resp.status,
                                    resp.body.len()
                                );
                                let _ = stream.write_all(header.as_bytes()).await;
                                let _ = stream.write_all(&resp.body).await;
                            }
                        }
                    } else {
                        let _ = stream
                            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                            .await;
                    }
                });
            }
        });

        Ok(Self { addr })
    }

    pub fn socks5_addr(&self) -> String {
        self.addr.to_string()
    }
}
