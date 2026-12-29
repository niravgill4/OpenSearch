//! The checks and record-keeping every outgoing connection passes through, whatever its route.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::filter::TrackerBlocker;

/// Decides which hosts may be contacted.
pub trait HostFilter: Send + Sync {
    /// Why `host` must not be contacted, or `None` if it may be.
    fn blocks(&self, host: &str) -> Option<String>;
}

impl HostFilter for TrackerBlocker {
    fn blocks(&self, host: &str) -> Option<String> {
        self.should_block_host(host).then(|| "tracker or ad".to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The connection was made. A `Closed` event with its size follows.
    Opened,
    Closed,
    Blocked(String),
    Failed(String),
}

/// One attempted connection. `source` is the name of the port it came through, such as a tab's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionEvent {
    pub source: String,
    pub host: String,
    pub port: u16,
    pub outcome: Outcome,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

pub type ConnectionSink = Arc<dyn Fn(ConnectionEvent) + Send + Sync>;

/// Shared by every proxy, so that the offline switch, the filter and the record cover them all.
#[derive(Clone)]
pub struct Gate {
    pub filter: Arc<dyn HostFilter>,
    pub offline: Arc<AtomicBool>,
    pub sink: Option<ConnectionSink>,
}

const REFUSED_BY_RULE: u8 = 0x02;
const UNREACHABLE: u8 = 0x04;

/// One connection on its way through the gate.
pub(crate) struct Passage<'a> {
    gate: &'a Gate,
    source: &'a str,
    host: &'a str,
    port: u16,
}

impl Gate {
    pub fn new(filter: Arc<dyn HostFilter>, offline: Arc<AtomicBool>) -> Self {
        Self { filter, offline, sink: None }
    }

    pub(crate) fn passage<'a>(&'a self, source: &'a str, host: &'a str, port: u16) -> Passage<'a> {
        Passage { gate: self, source, host, port }
    }

    fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }
}

impl Passage<'_> {
    /// Refuses the connection, and returns `false`, if a rule forbids it.
    pub(crate) async fn admit(&self, client: &mut TcpStream) -> bool {
        let reason = if self.gate.is_offline() {
            Some("offline lock".to_string())
        } else {
            self.gate.filter.blocks(self.host)
        };
        match reason {
            Some(reason) => {
                self.block(client, &reason).await;
                false
            }
            None => true,
        }
    }

    pub(crate) async fn block(&self, client: &mut TcpStream, reason: &str) {
        self.record(Outcome::Blocked(reason.to_string()), 0, 0);
        reply(client, REFUSED_BY_RULE).await;
    }

    pub(crate) async fn fail(&self, client: &mut TcpStream, reason: &str) {
        self.record(Outcome::Failed(reason.to_string()), 0, 0);
        reply(client, UNREACHABLE).await;
    }

    /// Carries bytes both ways until either side closes or the offline lock is turned on.
    pub(crate) async fn carry<S>(&self, client: &mut TcpStream, remote: &mut S)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        self.record(Outcome::Opened, 0, 0);
        if !reply(client, 0x00).await {
            return;
        }
        let mut client = Counted::new(client);
        {
            let copy = tokio::io::copy_bidirectional_with_sizes(&mut client, remote, 65536, 65536);
            tokio::select! {
                _ = copy => {}
                _ = self.went_offline() => {}
            }
        }
        self.record(Outcome::Closed, client.read, client.written);
    }

    async fn went_offline(&self) {
        while !self.gate.is_offline() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    fn record(&self, outcome: Outcome, bytes_up: u64, bytes_down: u64) {
        if let Some(sink) = &self.gate.sink {
            sink(ConnectionEvent {
                source: self.source.to_string(),
                host: self.host.to_string(),
                port: self.port,
                outcome,
                bytes_up,
                bytes_down,
            });
        }
    }
}

async fn reply(client: &mut TcpStream, code: u8) -> bool {
    client
        .write_all(&[0x05, code, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await
        .is_ok()
}

/// Counts bytes, so that a connection cut short is still recorded with its size.
struct Counted<'a> {
    inner: &'a mut TcpStream,
    read: u64,
    written: u64,
}

impl<'a> Counted<'a> {
    fn new(inner: &'a mut TcpStream) -> Self {
        Self { inner, read: 0, written: 0 }
    }
}

impl AsyncRead for Counted<'_> {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = std::pin::Pin::new(&mut *self.inner).poll_read(cx, buf);
        self.read += (buf.filled().len() - before) as u64;
        polled
    }
}

impl AsyncWrite for Counted<'_> {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        let polled = std::pin::Pin::new(&mut *self.inner).poll_write(cx, buf);
        if let std::task::Poll::Ready(Ok(n)) = polled {
            self.written += n as u64;
        }
        polled
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut *self.inner).poll_flush(cx)
    }

    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut *self.inner).poll_shutdown(cx)
    }
}

/// A listening port on this computer, open until dropped.
pub(crate) fn bind_loopback() -> Result<(std::net::TcpListener, std::net::SocketAddr), crate::NetError> {
    let fail = |e: std::io::Error| crate::NetError::DnsFailed(format!("could not open a local port: {e}"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(fail)?;
    listener.set_nonblocking(true).map_err(fail)?;
    let addr = listener.local_addr().map_err(fail)?;
    Ok((listener, addr))
}
