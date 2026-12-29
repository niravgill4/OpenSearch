//! What the two ends of a connection say to each other: many streams, in cells of one size that
//! leave at a constant rate. Cells arrive in any order and are put back in theirs.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::{interval, timeout, Instant, MissedTickBehavior};

use crate::handshake::LAYER;
use crate::link::MOST;
use crate::{is_public_address, ExitPolicy, MixError, HOPS};

/// One cell fills a frame once every relay has added its layer.
pub(crate) const CELL: usize = MOST - HOPS * LAYER;
const HEAD: usize = 8 + 1 + 4 + 2;
const ROOM: usize = CELL - HEAD;
/// How many cells of a stream may be on their way, and how many are confirmed at once.
const WINDOW: usize = 128;
const CONFIRM: usize = 32;
const MOST_STREAMS: usize = 256;
/// How far cells may overtake each other.
const MOST_WAITING: usize = 4096;
const SILENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Say {
    Nothing,
    Open,
    Opened,
    Refused,
    Data,
    /// Nothing more follows in this direction.
    End,
    /// The stream is of no more use to the sender.
    Drop,
    Confirm,
}

const SAYINGS: [Say; 8] = [Say::Nothing, Say::Open, Say::Opened, Say::Refused, Say::Data, Say::End, Say::Drop, Say::Confirm];

struct Message {
    stream: u32,
    say: Say,
    data: Vec<u8>,
}

impl Message {
    fn new(stream: u32, say: Say) -> Self {
        Self { stream, say, data: Vec::new() }
    }

    fn write(&self, number: u64) -> Vec<u8> {
        let mut cell = vec![0; CELL];
        cell[..8].copy_from_slice(&number.to_be_bytes());
        cell[8] = self.say as u8;
        cell[9..13].copy_from_slice(&self.stream.to_be_bytes());
        cell[13..HEAD].copy_from_slice(&(self.data.len() as u16).to_be_bytes());
        cell[HEAD..HEAD + self.data.len()].copy_from_slice(&self.data);
        cell
    }

    fn read(cell: &[u8]) -> Option<(u64, Self)> {
        if cell.len() != CELL {
            return None;
        }
        let len = u16::from_be_bytes([cell[13], cell[14]]) as usize;
        let message = Self {
            say: *SAYINGS.get(cell[8] as usize)?,
            stream: u32::from_be_bytes(cell[9..13].try_into().ok()?),
            data: cell.get(HEAD..HEAD + len)?.to_vec(),
        };
        Some((u64::from_be_bytes(cell[..8].try_into().ok()?), message))
    }
}

/// Asks the other end to connect to a website.
pub(crate) struct Ask {
    pub host: String,
    pub port: u16,
    pub reply: oneshot::Sender<Result<DuplexStream, MixError>>,
}

/// Which end this is.
pub(crate) enum End {
    /// Closes the connection when it had no streams for this long, or as soon as there are none
    /// and nobody can ask for more.
    Client { asks: Option<mpsc::Receiver<Ask>>, idle: Duration },
    Exit(ExitPolicy),
}

struct Stream {
    /// `None` once the other end has said that nothing more follows.
    to_socket: Option<mpsc::UnboundedSender<Vec<u8>>>,
    may_send: Arc<Semaphore>,
    reader: AbortHandle,
    unconfirmed: usize,
    we_ended: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

struct Mux {
    streams: HashMap<u32, Stream>,
    waiting: HashMap<u32, oneshot::Sender<Result<DuplexStream, MixError>>>,
    dialing: usize,
    /// Short messages, sent before any data.
    first: VecDeque<Message>,
    queue: mpsc::Sender<Message>,
}

/// Runs one end of a connection until it is over.
pub(crate) async fn run(mut end: End, per_second: u32, mut cells: mpsc::Receiver<Vec<u8>>, send: mpsc::Sender<Vec<u8>>) {
    let (queue, mut queued) = mpsc::channel::<Message>(4);
    let (dialed_to, mut dialed) = mpsc::unbounded_channel::<(u32, Option<TcpStream>)>();
    let mut mux = Mux { streams: HashMap::new(), waiting: HashMap::new(), dialing: 0, first: VecDeque::new(), queue };
    let mut beat = interval(Duration::from_secs(1) / per_second);
    // A burst after a pause would show that there was one.
    beat.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let (mut sent, mut next, mut early) = (0u64, 0u64, BTreeMap::new());
    let (mut last_heard, mut last_used, mut next_stream) = (Instant::now(), Instant::now(), 1u32);

    loop {
        let ask = async {
            match &mut end {
                End::Client { asks: Some(asks), .. } => asks.recv().await,
                _ => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = beat.tick() => {
                let message = mux.first.pop_front().or_else(|| queued.try_recv().ok()).filter(|m| mux.still_wanted(m));
                let cell = message.unwrap_or_else(|| Message::new(0, Say::Nothing)).write(sent);
                sent += 1;
                if send.send(cell).await.is_err() || last_heard.elapsed() > SILENCE {
                    return;
                }
                if !(mux.streams.is_empty() && mux.waiting.is_empty()) {
                    last_used = Instant::now();
                } else if matches!(&end, End::Client { asks, idle } if asks.is_none() || last_used.elapsed() > *idle) {
                    return;
                }
            }
            cell = cells.recv() => {
                let Some((number, message)) = cell.as_deref().and_then(Message::read) else { return };
                last_heard = Instant::now();
                if number < next || early.insert(number, message).is_some() || early.len() > MOST_WAITING {
                    return;
                }
                while let Some(message) = early.remove(&next) {
                    next += 1;
                    if message.say == Say::Open {
                        let End::Exit(policy) = &end else { return };
                        if mux.streams.len() + mux.dialing >= MOST_STREAMS {
                            mux.first.push_back(Message::new(message.stream, Say::Refused));
                            continue;
                        }
                        mux.dialing += 1;
                        let (policy, dialed_to) = (policy.clone(), dialed_to.clone());
                        tokio::spawn(async move {
                            let _ = dialed_to.send((message.stream, dial(&message.data, &policy).await));
                        });
                    } else if !mux.heard(message) {
                        return;
                    }
                }
            }
            Some((stream, socket)) = dialed.recv() => {
                mux.dialing -= 1;
                match socket {
                    Some(socket) if !mux.streams.contains_key(&stream) => {
                        mux.first.push_back(Message::new(stream, Say::Opened));
                        mux.start(stream, socket);
                    }
                    _ => mux.first.push_back(Message::new(stream, Say::Refused)),
                }
            }
            ask = ask => {
                let Some(Ask { host, port, reply }) = ask else {
                    if let End::Client { asks, .. } = &mut end {
                        *asks = None;
                    }
                    continue;
                };
                let data = format!("{host}:{port}").into_bytes();
                if data.len() > 300 {
                    let _ = reply.send(Err(MixError::Refused));
                    continue;
                }
                mux.waiting.insert(next_stream, reply);
                mux.first.push_back(Message { stream: next_stream, say: Say::Open, data });
                next_stream += 1;
            }
        }
    }
}

impl Mux {
    /// Notes what is about to be sent, and whether it still matters.
    fn still_wanted(&mut self, message: &Message) -> bool {
        let Some(stream) = self.streams.get_mut(&message.stream) else {
            return !matches!(message.say, Say::Data | Say::Confirm | Say::End | Say::Drop);
        };
        match message.say {
            Say::Confirm => stream.unconfirmed = stream.unconfirmed.saturating_sub(CONFIRM),
            Say::End => stream.we_ended = true,
            Say::Drop => {
                self.streams.remove(&message.stream);
                return true;
            }
            _ => {}
        }
        if stream.we_ended && stream.to_socket.is_none() {
            self.streams.remove(&message.stream);
        }
        true
    }

    /// Whether the other end behaves.
    fn heard(&mut self, message: Message) -> bool {
        let id = message.stream;
        match message.say {
            Say::Nothing => {}
            Say::Open => return false,
            Say::Opened => {
                let Some(reply) = self.waiting.remove(&id) else { return false };
                let (ours, theirs) = tokio::io::duplex(64 * 1024);
                self.start(id, ours);
                let _ = reply.send(Ok(theirs));
            }
            Say::Refused => {
                let Some(reply) = self.waiting.remove(&id) else { return false };
                let _ = reply.send(Err(MixError::Refused));
            }
            Say::Data => {
                // Data for a stream we have dropped may still be on its way.
                let Some(stream) = self.streams.get_mut(&id) else { return true };
                stream.unconfirmed += 1;
                let Some(to_socket) = stream.to_socket.as_ref().filter(|_| stream.unconfirmed <= WINDOW) else { return false };
                let _ = to_socket.send(message.data);
            }
            Say::Confirm => {
                if let Some(stream) = self.streams.get(&id) {
                    if stream.may_send.available_permits() + CONFIRM > WINDOW {
                        return false;
                    }
                    stream.may_send.add_permits(CONFIRM);
                }
            }
            Say::End => {
                if let Some(stream) = self.streams.get_mut(&id) {
                    stream.to_socket = None;
                    if stream.we_ended {
                        self.streams.remove(&id);
                    }
                }
            }
            Say::Drop => {
                self.streams.remove(&id);
            }
        }
        true
    }

    fn start(&mut self, id: u32, socket: impl AsyncRead + AsyncWrite + Send + 'static) {
        let (mut read, mut write) = tokio::io::split(socket);
        let may_send = Arc::new(Semaphore::new(WINDOW));
        let (queue, permits) = (self.queue.clone(), Arc::clone(&may_send));
        let reader = tokio::spawn(async move {
            loop {
                let Ok(permit) = permits.acquire().await else { return };
                permit.forget();
                let mut data = vec![0; ROOM];
                match read.read(&mut data).await {
                    Ok(n) if n > 0 => {
                        data.truncate(n);
                        if queue.send(Message { stream: id, say: Say::Data, data }).await.is_err() {
                            return;
                        }
                    }
                    _ => {
                        let _ = queue.send(Message::new(id, Say::End)).await;
                        return;
                    }
                }
            }
        })
        .abort_handle();
        let (to_socket, mut from_mux) = mpsc::unbounded_channel::<Vec<u8>>();
        let queue = self.queue.clone();
        tokio::spawn(async move {
            let mut written = 0;
            while let Some(data) = from_mux.recv().await {
                if write.write_all(&data).await.is_err() {
                    let _ = queue.send(Message::new(id, Say::Drop)).await;
                    return;
                }
                written += 1;
                if written % CONFIRM == 0 {
                    let _ = queue.send(Message::new(id, Say::Confirm)).await;
                }
            }
            let _ = write.shutdown().await;
        });
        let stream = Stream { to_socket: Some(to_socket), may_send, reader, unconfirmed: 0, we_ended: false };
        self.streams.insert(id, stream);
    }
}

/// Connects the last relay to a website.
async fn dial(target: &[u8], policy: &ExitPolicy) -> Option<TcpStream> {
    let (host, port) = std::str::from_utf8(target).ok()?.rsplit_once(':')?;
    let port: u16 = port.parse().ok()?;
    if !policy.ports.contains(&port) {
        return None;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let addresses = match host.parse::<IpAddr>() {
        Ok(ip) => vec![(ip, port).into()],
        Err(_) => timeout(Duration::from_secs(5), tokio::net::lookup_host((host, port))).await.ok()?.ok()?.collect::<Vec<_>>(),
    };
    // A public name may lead to a private address, so the addresses are checked.
    for address in addresses.into_iter().filter(|a| policy.private_too || is_public_address(a.ip())).take(4) {
        if let Ok(Ok(socket)) = timeout(Duration::from_secs(5), TcpStream::connect(address)).await {
            let _ = socket.set_nodelay(true);
            return Some(socket);
        }
    }
    None
}
