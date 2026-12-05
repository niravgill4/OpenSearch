use std::net::SocketAddr;
use std::sync::Arc;

use opensearch_index::{PirClient, PirShardServer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::error::NetError;

/// Networked HTTP server exposing a `PirShardServer` replica at `POST /pir`.
pub struct PirHttpServer {
    addr: SocketAddr,
}

impl PirHttpServer {
    pub fn start(
        runtime: &tokio::runtime::Handle,
        bind_addr: &str,
        shard: Arc<PirShardServer>,
    ) -> Result<Self, NetError> {
        let std_listener = std::net::TcpListener::bind(bind_addr)
            .map_err(|e| NetError::Mixnet(format!("PIR shard bind failed: {e}")))?;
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
                let shard = Arc::clone(&shard);
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(4096);
                    let mut tmp = [0u8; 2048];
                    let mut header_end = None;
                    let mut content_len = 0usize;

                    loop {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = find_double_crlf(&buf) {
                                header_end = Some(pos + 4);
                                content_len = parse_content_length(&buf[..pos]);
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + content_len {
                                let body = &buf[end..end + content_len];
                                let resp_bytes = match shard.answer(body) {
                                    Ok(ans) => build_http_response(200, &ans),
                                    Err(e) => build_http_response(400, e.to_string().as_bytes()),
                                };
                                let _ = stream.write_all(&resp_bytes).await;
                                return;
                            }
                        }
                        if buf.len() > 1024 * 1024 {
                            return;
                        }
                    }
                });
            }
        });

        Ok(Self { addr })
    }

    pub fn url(&self) -> String {
        format!("http://{}/pir", self.addr)
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

/// Client querying two non-colluding `PirHttpServer` shards in parallel over HTTP.
pub struct PirHttpClient;

impl PirHttpClient {
    pub async fn query(
        client: &reqwest::Client,
        shard_a_url: &str,
        shard_b_url: &str,
        num_records: usize,
        target_index: usize,
    ) -> Result<Vec<u8>, NetError> {
        let (mask_a, mask_b) = PirClient::create_queries(num_records, target_index)
            .map_err(|e| NetError::Mixnet(format!("PIR query build failed: {e}")))?;

        let (res_a, res_b) = tokio::join!(
            client.post(shard_a_url).body(mask_a).send(),
            client.post(shard_b_url).body(mask_b).send()
        );

        let bytes_a = res_a?.bytes().await?;
        let bytes_b = res_b?.bytes().await?;

        PirClient::reconstruct(&bytes_a, &bytes_b)
            .map_err(|e| NetError::Mixnet(format!("PIR reconstruct failed: {e}")))
    }
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(headers: &[u8]) -> usize {
    let text = String::from_utf8_lossy(headers);
    for line in text.lines() {
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(n) = val.trim().parse::<usize>() {
                    return n;
                }
            }
        }
    }
    0
}

fn build_http_response(status: u16, body: &[u8]) -> Vec<u8> {
    let reason = if status == 200 { "OK" } else { "Bad Request" };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(body);
    out
}
