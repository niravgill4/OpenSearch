use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Hard cap on a single IPC message frame (16 MiB) to prevent OOM DoS from a compromised tab.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("IPC frame exceeds max size ({len} > {MAX_FRAME_BYTES})")]
    FrameTooLarge { len: usize },

    #[error("serialization error: {0}")]
    Codec(#[from] bincode::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabRoutingMode {
    DirectShielded,
    TorIsolated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHitDto {
    pub doc_id: u32,
    pub url: String,
    pub title: String,
    pub snippet: String,
    pub score: f32,
}

/// Messages sent from a sandboxed Tab Worker to the trusted Broker Process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BrokerRequest {
    Ping,
    FetchUrl {
        tab_id: u64,
        url: String,
        top_level_site: String,
        routing: TabRoutingMode,
    },
    SearchQuery {
        query: String,
        limit: usize,
    },
    Autocomplete {
        prefix: String,
        limit: usize,
    },
}

/// Responses sent from the trusted Broker Process back to a Tab Worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum BrokerResponse {
    Pong,
    FetchedDocument {
        status: u16,
        content_type: Option<String>,
        body: String,
        preload_js: String,
    },
    Blocked {
        reason: String,
    },
    SearchResults {
        total_hits: usize,
        elapsed_micros: u64,
        results: Vec<SearchHitDto>,
    },
    Suggestions(Vec<String>),
    Error(String),
}

/// Encodes a serializable message into a `[u32 LE len | payload]` frame.
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, IpcError> {
    let payload = bincode::serialize(msg)?;
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge { len: payload.len() });
    }
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes a single `[u32 LE len | payload]` frame from a byte slice.
pub fn decode_frame<T: DeserializeOwned>(frame: &[u8]) -> Result<T, IpcError> {
    if frame.len() < 4 {
        return Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "truncated frame header",
        )));
    }
    let len = u32::from_le_bytes(frame[0..4].try_into().unwrap()) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge { len });
    }
    if frame.len() < 4 + len {
        return Err(IpcError::Io(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "truncated frame payload",
        )));
    }
    Ok(bincode::deserialize(&frame[4..4 + len])?)
}

/// Writes a length-prefixed frame asynchronously.
pub async fn write_frame_async<W: AsyncWrite + Unpin, T: Serialize>(
    writer: &mut W,
    msg: &T,
) -> Result<(), IpcError> {
    let frame = encode_frame(msg)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads a length-prefixed frame asynchronously, enforcing `MAX_FRAME_BYTES`.
pub async fn read_frame_async<R: AsyncRead + Unpin, T: DeserializeOwned>(
    reader: &mut R,
) -> Result<T, IpcError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge { len });
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(bincode::deserialize(&payload)?)
}
