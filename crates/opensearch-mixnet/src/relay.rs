//! A relay: passes cells on, each after a random wait, and never knows both who and where to.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::{sleep, Instant};

use crate::handshake::{Keys, Opener, RelayKey, Sealer, HELLO};
use crate::link::{accept, Frame, Kind, Line, ToLink};
use crate::mux::{self, End};
use crate::{Directory, MixError, Rhythm};

/// Marks on layers.
pub(crate) const PASS_ON: u8 = 0;
pub(crate) const FOR_RELAY: u8 = 1;
pub(crate) const FOR_END: u8 = 2;

const MOST_LINKS: usize = 4000;
const MOST_CIRCUITS: usize = 4000;

/// Where the last relay of a connection may connect to.
#[derive(Clone, Debug)]
pub struct ExitPolicy {
    pub ports: Vec<u16>,
    /// Also computers in private networks. Only for tests.
    pub private_too: bool,
}

impl Default for ExitPolicy {
    fn default() -> Self {
        Self { ports: vec![80, 443], private_too: false }
    }
}

struct Shared {
    key: RelayKey,
    directory: RwLock<Directory>,
    exit: Option<ExitPolicy>,
    lines: Mutex<HashMap<[u8; 16], Line>>,
    circuits: AtomicUsize,
}

/// A running relay, stopped when dropped.
pub struct Relay {
    pub address: SocketAddr,
    shared: Arc<Shared>,
    accepting: AbortHandle,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Relay {
    pub async fn start(listener: TcpListener, key: RelayKey, directory: Directory, exit: Option<ExitPolicy>) -> std::io::Result<Self> {
        let address = listener.local_addr()?;
        let shared = Arc::new(Shared {
            key,
            directory: RwLock::new(directory),
            exit,
            lines: Mutex::default(),
            circuits: AtomicUsize::new(0),
        });
        let (relay, links) = (Arc::clone(&shared), Arc::new(Semaphore::new(MOST_LINKS)));
        let accepting = tokio::spawn(async move {
            loop {
                let Ok(permit) = Arc::clone(&links).acquire_owned().await else { return };
                let Ok((stream, _)) = listener.accept().await else {
                    sleep(Duration::from_millis(20)).await;
                    continue;
                };
                let relay = Arc::clone(&relay);
                tokio::spawn(async move {
                    let shared = Arc::clone(&relay);
                    // The permit goes with the link and is given back when that closes.
                    let _ = accept(stream, &relay.key, move |to| Box::new(link(shared, to, permit))).await;
                });
            }
        })
        .abort_handle();
        Ok(Self { address, shared, accepting })
    }

    pub fn use_directory(&self, directory: Directory) {
        *self.shared.directory.write().unwrap() = directory;
    }

    /// How many connections pass through now.
    pub fn circuits(&self) -> usize {
        self.shared.circuits.load(Ordering::Relaxed)
    }
}

/// Hands the frames of a link to its connections.
fn link<T: Send>(shared: Arc<Shared>, to: ToLink, permit: T) -> impl FnMut(Frame) + Send {
    let mut circuits: HashMap<u32, mpsc::Sender<Frame>> = HashMap::new();
    move |frame| {
        let _ = &permit;
        let id = frame.circuit;
        match frame.kind {
            Kind::Create => {
                circuits.retain(|_, c| !c.is_closed());
                if circuits.contains_key(&id) || shared.circuits.load(Ordering::Relaxed) >= MOST_CIRCUITS {
                    let _ = to.try_send(Frame::new(id, Kind::Destroy, Vec::new()));
                    return;
                }
                let (tell, frames) = mpsc::channel(256);
                circuits.insert(id, tell);
                let (shared, to) = (Arc::clone(&shared), to.clone());
                tokio::spawn(async move {
                    shared.circuits.fetch_add(1, Ordering::Relaxed);
                    let _ = circuit(&shared, &to, id, frames, frame.data).await;
                    let _ = to.try_send(Frame::new(id, Kind::Destroy, Vec::new()));
                    shared.circuits.fetch_sub(1, Ordering::Relaxed);
                });
            }
            Kind::Cell => {
                if circuits.get(&id).is_some_and(|c| c.try_send(frame).is_err()) {
                    circuits.remove(&id);
                }
            }
            Kind::Destroy => {
                circuits.remove(&id);
            }
            Kind::Nothing | Kind::Created => {}
        }
    }
}

/// The way on to the next relay, closed when dropped.
struct Next {
    line: Line,
    id: u32,
    back: mpsc::Receiver<Frame>,
}

impl Drop for Next {
    fn drop(&mut self) {
        self.line.close(self.id);
    }
}

/// Sends a frame after a random wait.
fn later(rhythm: &Rhythm, to: &ToLink, frame: Frame) {
    let (wait, to) = (rhythm.delay(), to.clone());
    tokio::spawn(async move {
        sleep(wait).await;
        // If the line is too slow, the cell is lost and the connection ends.
        let _ = to.try_send(frame);
    });
}

/// One connection, from its first message to its end.
async fn circuit(shared: &Shared, prev: &ToLink, id: u32, mut frames: mpsc::Receiver<Frame>, hello: Vec<u8>) -> Option<()> {
    let (reply, Keys { out, back }) = shared.key.answer(&hello).ok()?;
    prev.send(Frame::new(id, Kind::Created, reply)).await.ok()?;
    let (mut opener, mut sealer) = (Opener::new(&out), Sealer::new(&back));
    let rhythm = shared.directory.read().unwrap().rhythm;
    // Cells come at a known rate. Many more are an attack on the relays.
    let most = 4 * rhythm.cells_up_per_second.max(rhythm.cells_down_per_second) + 40;
    let (mut second, mut count) = (Instant::now(), 0);

    let mut next: Option<Next> = None;
    let (from_end, mut replies) = mpsc::channel::<Vec<u8>>(8);
    let mut end: Option<mpsc::Sender<Vec<u8>>> = None;
    let mut from_end = Some(from_end);

    loop {
        let from_next = async {
            match &mut next {
                Some(next) => next.back.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            frame = frames.recv() => {
                if second.elapsed() > Duration::from_secs(1) {
                    (second, count) = (Instant::now(), 0);
                }
                count += 1;
                if count > most {
                    return None;
                }
                match opener.layer(&frame?.data)? {
                    (PASS_ON, inner) => {
                        let next = next.as_ref()?;
                        later(&rhythm, &next.line.to, Frame::new(next.id, Kind::Cell, inner));
                    }
                    (FOR_RELAY, ask) if next.is_none() && end.is_none() => {
                        let there = extend(shared, &ask).await.ok()?;
                        next = Some(there);
                    }
                    (FOR_END, cell) if next.is_none() => {
                        if end.is_none() {
                            let policy = shared.exit.clone()?;
                            let (to_end, cells) = mpsc::channel(256);
                            tokio::spawn(mux::run(End::Exit(policy), rhythm.cells_down_per_second, cells, from_end.take()?));
                            end = Some(to_end);
                        }
                        end.as_ref()?.try_send(cell).ok()?;
                    }
                    _ => return None,
                }
            }
            frame = from_next => {
                let frame = frame?;
                let layer = match frame.kind {
                    Kind::Created => sealer.layer(FOR_RELAY, &frame.data),
                    Kind::Cell => sealer.layer(PASS_ON, &frame.data),
                    _ => return None,
                };
                later(&rhythm, prev, Frame::new(id, Kind::Cell, layer));
            }
            cell = replies.recv() => {
                later(&rhythm, prev, Frame::new(id, Kind::Cell, sealer.layer(FOR_END, &cell?)));
            }
        }
    }
}

/// Continues a connection to the relay it asks for, which must be in the directory.
async fn extend(shared: &Shared, ask: &[u8]) -> Result<Next, MixError> {
    let (relay, hello) = ask.split_first_chunk::<16>().filter(|(_, h)| h.len() == HELLO).ok_or(MixError::Broken)?;
    let (address, key) = {
        let directory = shared.directory.read().unwrap();
        let entry = directory.find(relay).ok_or(MixError::Unreachable)?;
        (entry.address.clone(), entry.key()?)
    };
    let line = {
        // Held while connecting, so that two connections do not make two lines.
        let mut lines = shared.lines.lock().await;
        match lines.get(relay).filter(|line| line.is_open()) {
            Some(line) => line.clone(),
            None => {
                let line = Line::connect(&address, &key).await?;
                lines.insert(*relay, line.clone());
                line
            }
        }
    };
    let (id, back) = line.open()?;
    let next = Next { line, id, back };
    next.line.to.send(Frame::new(id, Kind::Create, hello.to_vec())).await.map_err(|_| MixError::Broken)?;
    Ok(next)
}
