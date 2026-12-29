//! The user's end: chooses relays, builds connections through them, and carries streams.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::DuplexStream;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::time::timeout;

use crate::handshake::{Hello, Keys, Opener, Sealer};
use crate::link::{Frame, Kind, Line};
use crate::mux::{self, Ask, End};
use crate::relay::{FOR_END, FOR_RELAY, PASS_ON};
use crate::{Directory, MixError};

const PATIENCE: Duration = Duration::from_secs(20);
/// A connection sends all the time, so it does not stay open for nothing.
const IDLE: Duration = Duration::from_secs(60);

/// The network, as one directory describes it.
pub struct Mixnet {
    directory: Directory,
    first: Mutex<First>,
}

#[derive(Default)]
struct First {
    relay: Option<[u8; 16]>,
    line: Option<Line>,
}

impl Mixnet {
    pub fn new(directory: Directory) -> Arc<Self> {
        Arc::new(Self { directory, first: Mutex::default() })
    }

    pub fn directory(&self) -> &Directory {
        &self.directory
    }

    /// A lane has connections of its own, so that the last relay cannot tell that what goes
    /// through two lanes belongs together.
    pub fn lane(self: &Arc<Self>) -> Lane {
        Lane { net: Arc::clone(self), circuit: Arc::default() }
    }

    async fn build(&self) -> Result<Circuit, MixError> {
        let (line, route) = {
            let mut first = self.first.lock().await;
            let route = self.directory.route(first.relay)?;
            let id = route[0].id();
            let line = match first.line.take().filter(|line| line.is_open() && first.relay == Some(id)) {
                Some(line) => line,
                None => {
                    first.relay = None;
                    Line::connect(&route[0].address, &route[0].key()?).await?
                }
            };
            *first = First { relay: Some(id), line: Some(line.clone()) };
            (line, route)
        };
        let (id, back) = line.open()?;
        let mut circuit = Circuit { line, id, back, hops: Vec::new() };
        for relay in route {
            circuit.extend(relay.id(), &relay.key()?).await?;
        }
        Ok(circuit)
    }
}

/// Carries streams for one purpose, such as one website's tabs.
#[derive(Clone)]
pub struct Lane {
    net: Arc<Mixnet>,
    circuit: Arc<Mutex<Option<mpsc::Sender<Ask>>>>,
}

impl Lane {
    /// Connects to a website from the last relay.
    pub async fn connect(&self, host: &str, port: u16) -> Result<DuplexStream, MixError> {
        for _ in 0..2 {
            let asks = {
                let mut circuit = self.circuit.lock().await;
                match circuit.as_ref().filter(|c| !c.is_closed()) {
                    Some(asks) => asks.clone(),
                    None => {
                        let built = timeout(PATIENCE, self.net.build()).await.map_err(|_| MixError::Unreachable)??;
                        let (to, asks) = mpsc::channel(32);
                        tokio::spawn(built.run(asks, self.net.directory.rhythm.cells_up_per_second));
                        *circuit = Some(to.clone());
                        to
                    }
                }
            };
            let (reply, answer) = oneshot::channel();
            // The connection may have just been closed for want of use.
            if asks.send(Ask { host: host.to_string(), port, reply }).await.is_err() {
                continue;
            }
            return match timeout(PATIENCE, answer).await {
                Ok(Ok(answer)) => answer,
                Ok(Err(_)) => Err(MixError::Broken),
                Err(_) => Err(MixError::Refused),
            };
        }
        Err(MixError::Broken)
    }
}

struct Hop {
    sealer: Sealer,
    opener: Opener,
}

struct Circuit {
    line: Line,
    id: u32,
    back: mpsc::Receiver<Frame>,
    hops: Vec<Hop>,
}

impl Drop for Circuit {
    fn drop(&mut self) {
        self.line.close(self.id);
    }
}

fn wrap(hops: &mut [Hop], mark: u8, message: &[u8]) -> Vec<u8> {
    let mut layers = hops.iter_mut().rev();
    let last = layers.next().expect("a route has relays");
    let sealed = last.sealer.layer(mark, message);
    layers.fold(sealed, |inner, hop| hop.sealer.layer(PASS_ON, &inner))
}

/// What the furthest relay said, unless a relay on the way changed or invented it.
fn unwrap(hops: &mut [Hop], frame: Frame, mark: u8) -> Option<Vec<u8>> {
    let (last, before) = hops.split_last_mut()?;
    let mut data = Some(frame.data).filter(|_| frame.kind == Kind::Cell)?;
    for hop in before {
        data = hop.opener.layer(&data).filter(|(m, _)| *m == PASS_ON)?.1;
    }
    last.opener.layer(&data).filter(|(m, _)| *m == mark).map(|(_, data)| data)
}

impl Circuit {
    async fn extend(&mut self, relay: [u8; 16], key: &[u8]) -> Result<(), MixError> {
        let hello = Hello::new(key)?;
        let frame = if self.hops.is_empty() {
            Frame::new(self.id, Kind::Create, hello.message.clone())
        } else {
            let ask = [&relay, hello.message.as_slice()].concat();
            Frame::new(self.id, Kind::Cell, wrap(&mut self.hops, FOR_RELAY, &ask))
        };
        self.line.to.send(frame).await.map_err(|_| MixError::Broken)?;
        let answer = self.back.recv().await.ok_or(MixError::Broken)?;
        let reply = match answer.kind {
            Kind::Created if self.hops.is_empty() => answer.data,
            Kind::Cell if !self.hops.is_empty() => unwrap(&mut self.hops, answer, FOR_RELAY).ok_or(MixError::Impostor)?,
            _ => return Err(MixError::Unreachable),
        };
        let Keys { out, back } = hello.finish(&reply)?;
        self.hops.push(Hop { sealer: Sealer::new(&out), opener: Opener::new(&back) });
        Ok(())
    }

    async fn run(mut self, asks: mpsc::Receiver<Ask>, per_second: u32) {
        let (to_mux, cells) = mpsc::channel(256);
        let (send, mut leaving) = mpsc::channel::<Vec<u8>>(1);
        let mut mux = tokio::spawn(mux::run(End::Client { asks: Some(asks), idle: IDLE }, per_second, cells, send));
        loop {
            tokio::select! {
                _ = &mut mux => return,
                Some(cell) = leaving.recv() => {
                    let frame = Frame::new(self.id, Kind::Cell, wrap(&mut self.hops, FOR_END, &cell));
                    if self.line.to.send(frame).await.is_err() {
                        break;
                    }
                }
                frame = self.back.recv() => {
                    let Some(cell) = frame.and_then(|f| unwrap(&mut self.hops, f, FOR_END)) else { break };
                    if to_mux.send(cell).await.is_err() {
                        break;
                    }
                }
            }
        }
        mux.abort();
    }
}
