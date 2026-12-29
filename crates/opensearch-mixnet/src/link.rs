//! An encrypted line between two computers, which carries the cells of many connections in
//! frames of one size.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::handshake::{Hello, Keys, Opener, RelayKey, Sealer, HELLO, REPLY};
use crate::MixError;

const VERSION: &[u8; 8] = b"OSMIX/1\n";
const FRAME: usize = 4096;
pub(crate) const MOST: usize = FRAME - 7;
const PATIENCE: Duration = Duration::from_secs(10);
/// An idle link says so at this interval, so that a dead one is noticed.
const STILL_HERE: Duration = Duration::from_secs(30);
const QUEUE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Nothing,
    /// A hello for a new connection.
    Create,
    Created,
    Cell,
    Destroy,
}

#[derive(Debug)]
pub(crate) struct Frame {
    pub circuit: u32,
    pub kind: Kind,
    pub data: Vec<u8>,
}

impl Frame {
    pub fn new(circuit: u32, kind: Kind, data: Vec<u8>) -> Self {
        Self { circuit, kind, data }
    }

    fn write(&self) -> Vec<u8> {
        let mut out = vec![0; FRAME];
        out[..4].copy_from_slice(&self.circuit.to_be_bytes());
        out[4] = self.kind as u8;
        out[5..7].copy_from_slice(&(self.data.len() as u16).to_be_bytes());
        out[7..7 + self.data.len()].copy_from_slice(&self.data);
        out
    }

    fn read(frame: &[u8]) -> Option<Self> {
        let kind = [Kind::Nothing, Kind::Create, Kind::Created, Kind::Cell, Kind::Destroy];
        let len = u16::from_be_bytes([frame[5], frame[6]]) as usize;
        Some(Self {
            circuit: u32::from_be_bytes(frame[..4].try_into().ok()?),
            kind: *kind.get(frame[4] as usize)?,
            data: frame.get(7..7 + len)?.to_vec(),
        })
    }
}

/// Where frames for the other end go.
pub(crate) type ToLink = mpsc::Sender<Frame>;

/// Takes care of a line whose keys are agreed. `heard` gets every frame, and is dropped with
/// the line.
fn start<S>(stream: S, ours: &[u8; 32], theirs: &[u8; 32], mut heard: impl FnMut(Frame) + Send + 'static) -> ToLink
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (mut read, mut write) = tokio::io::split(stream);
    let (to_link, mut frames) = mpsc::channel::<Frame>(QUEUE);
    let (mut sealer, mut opener) = (Sealer::new(ours), Opener::new(theirs));
    let reader = tokio::spawn(async move {
        let mut sealed = vec![0; FRAME + 16];
        while let Ok(Ok(_)) = timeout(STILL_HERE * 3, read.read_exact(&mut sealed)).await {
            let Some(frame) = opener.open(&sealed).as_deref().and_then(Frame::read) else { break };
            heard(frame);
        }
    });
    tokio::spawn(async move {
        while !reader.is_finished() {
            let frame = match timeout(STILL_HERE, frames.recv()).await {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(_) => Frame::new(0, Kind::Nothing, Vec::new()),
            };
            if write.write_all(&sealer.seal(&frame.write())).await.is_err() {
                break;
            }
        }
        reader.abort();
    });
    to_link
}

/// Answers a computer that connected.
pub(crate) async fn accept(
    mut stream: TcpStream,
    key: &RelayKey,
    heard: impl FnOnce(ToLink) -> Box<dyn FnMut(Frame) + Send>,
) -> Result<(), MixError> {
    let _ = stream.set_nodelay(true);
    let mut hello = vec![0; VERSION.len() + HELLO];
    timeout(PATIENCE, stream.read_exact(&mut hello)).await.map_err(|_| MixError::Broken)?.map_err(|_| MixError::Broken)?;
    let (version, hello) = hello.split_at(VERSION.len());
    if version != VERSION {
        return Err(MixError::Broken);
    }
    let (reply, Keys { out, back }) = key.answer(hello)?;
    stream.write_all(&reply).await.map_err(|_| MixError::Broken)?;
    // Whoever listens needs the way back first, so the frames wait until it is there.
    let (first, wait) = std::sync::mpsc::channel::<Box<dyn FnMut(Frame) + Send>>();
    let mut listener = None;
    let to_link = start(stream, &back, &out, move |frame| {
        let listener = listener.get_or_insert_with(|| wait.recv().unwrap_or_else(|_| Box::new(|_| {})));
        listener(frame);
    });
    let _ = first.send(heard(to_link));
    Ok(())
}

type Circuits = Arc<Mutex<Option<HashMap<u32, mpsc::Sender<Frame>>>>>;

/// A line to a relay, shared by every connection that goes there.
#[derive(Clone)]
pub(crate) struct Line {
    pub to: ToLink,
    circuits: Circuits,
    next: Arc<AtomicU32>,
}

/// Empties the list when the line is gone, so that its connections notice.
struct Ending(Circuits);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.lock().unwrap().take();
    }
}

impl Line {
    pub async fn connect(address: &str, relay: &[u8]) -> Result<Self, MixError> {
        let hello = Hello::new(relay)?;
        let connect = async {
            let mut stream = TcpStream::connect(address).await?;
            let _ = stream.set_nodelay(true);
            stream.write_all(&[VERSION, hello.message.as_slice()].concat()).await?;
            let mut reply = vec![0; REPLY];
            stream.read_exact(&mut reply).await?;
            Ok::<_, std::io::Error>((stream, reply))
        };
        let (stream, reply) = timeout(PATIENCE, connect).await.map_err(|_| MixError::Unreachable)?.map_err(|_| MixError::Unreachable)?;
        let keys = hello.finish(&reply)?;
        let circuits: Circuits = Arc::new(Mutex::new(Some(HashMap::new())));
        let ending = Ending(Arc::clone(&circuits));
        let to = start(stream, &keys.out, &keys.back, move |frame| {
            let mut all = ending.0.lock().unwrap();
            let Some(all) = all.as_mut() else { return };
            let last = frame.kind == Kind::Destroy;
            let id = frame.circuit;
            // One that does not keep up is given up, so that it cannot hold up the others.
            if all.get(&id).is_some_and(|c| c.try_send(frame).is_err()) || last {
                all.remove(&id);
            }
        });
        Ok(Self { to, circuits, next: Arc::new(AtomicU32::new(1)) })
    }

    pub fn is_open(&self) -> bool {
        !self.to.is_closed() && self.circuits.lock().unwrap().is_some()
    }

    /// Starts a connection on this line: its number, and what comes back on it.
    pub fn open(&self) -> Result<(u32, mpsc::Receiver<Frame>), MixError> {
        let (to, from) = mpsc::channel(QUEUE);
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.circuits.lock().unwrap().as_mut().ok_or(MixError::Broken)?.insert(id, to);
        Ok((id, from))
    }

    pub fn close(&self, id: u32) {
        if let Some(all) = self.circuits.lock().unwrap().as_mut() {
            all.remove(&id);
        }
        let _ = self.to.try_send(Frame::new(id, Kind::Destroy, Vec::new()));
    }
}
