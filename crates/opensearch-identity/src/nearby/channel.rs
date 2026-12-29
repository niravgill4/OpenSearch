//! Frames on the wire: `u32 length || ChaCha20-Poly1305(kind || data)`. Each
//! direction has its own key and counts its frames, so a dropped, repeated or
//! reordered frame fails to open.

use std::future::Future;
use std::time::Duration;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

use super::handshake::Session;
use super::{Progress, MAX_PAYLOAD};
use crate::{Error, Result, SecretBytes};

const CHUNK: usize = 64 * 1024;
const TAG_LEN: usize = 16;
const MAX_FRAME: usize = 1 + CHUNK + TAG_LEN;
const IDLE_LIMIT: Duration = Duration::from_secs(30);

const START: u8 = 1;
const DATA: u8 = 2;
const END: u8 = 3;
const ACK: u8 = 4;

struct Direction {
    cipher: ChaCha20Poly1305,
    count: u64,
}

impl Direction {
    fn new(key: &[u8; 32]) -> Self {
        Direction {
            cipher: ChaCha20Poly1305::new(key.into()),
            count: 0,
        }
    }

    fn next_nonce(&mut self) -> Nonce {
        let mut nonce = [0u8; 12];
        nonce[4..].copy_from_slice(&self.count.to_be_bytes());
        self.count += 1;
        nonce.into()
    }
}

pub(super) struct Keys {
    sending: Direction,
    receiving: Direction,
}

impl Keys {
    pub fn new(sending: &[u8; 32], receiving: &[u8; 32]) -> Self {
        Keys {
            sending: Direction::new(sending),
            receiving: Direction::new(receiving),
        }
    }
}

async fn within<T>(operation: impl Future<Output = std::io::Result<T>>) -> Result<T> {
    match tokio::time::timeout(IDLE_LIMIT, operation).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(Error::Timeout),
    }
}

async fn write_all<S: AsyncWrite + Unpin>(stream: &mut S, bytes: &[u8]) -> Result<()> {
    within(async {
        stream.write_all(bytes).await?;
        stream.flush().await
    })
    .await
}

/// Both sides write and read at once, so neither blocks on a small buffer.
pub(super) async fn exchange_fixed<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    mine: &[u8],
    theirs: &mut [u8],
) -> Result<()> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    tokio::try_join!(write_all(&mut writer, mine), async {
        within(reader.read_exact(theirs))
            .await
            .map_err(|error| match error {
                Error::Timeout => error,
                _ => Error::Pairing,
            })
    })?;
    Ok(())
}

impl Session {
    async fn write_frame<S: AsyncWrite + Unpin>(
        &mut self,
        stream: &mut S,
        kind: u8,
        data: &[u8],
    ) -> Result<()> {
        let mut plain = Zeroizing::new(Vec::with_capacity(1 + data.len()));
        plain.push(kind);
        plain.extend_from_slice(data);
        let sending = &mut self.keys.sending;
        let nonce = sending.next_nonce();
        let sealed = sending
            .cipher
            .encrypt(&nonce, plain.as_slice())
            .map_err(|_| Error::Transfer)?;
        let mut frame = Vec::with_capacity(4 + sealed.len());
        frame.extend_from_slice(&(sealed.len() as u32).to_be_bytes());
        frame.extend_from_slice(&sealed);
        write_all(stream, &frame).await
    }

    /// Returns the frame as `kind || data`.
    async fn read_frame<S: AsyncRead + Unpin>(
        &mut self,
        stream: &mut S,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let cut = |error| match error {
            Error::Timeout => Error::Timeout,
            _ => Error::Transfer,
        };
        let mut length = [0u8; 4];
        within(stream.read_exact(&mut length)).await.map_err(cut)?;
        let length = u32::from_be_bytes(length) as usize;
        if !(1 + TAG_LEN..=MAX_FRAME).contains(&length) {
            return Err(Error::Transfer);
        }
        let mut sealed = vec![0u8; length];
        within(stream.read_exact(&mut sealed)).await.map_err(cut)?;
        let receiving = &mut self.keys.receiving;
        let nonce = receiving.next_nonce();
        receiving
            .cipher
            .decrypt(&nonce, sealed.as_slice())
            .map(Zeroizing::new)
            .map_err(|_| Error::Transfer)
    }

    pub async fn send<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        stream: &mut S,
        payload: &[u8],
        progress: &mut impl FnMut(Progress),
    ) -> Result<()> {
        let total = payload.len() as u64;
        self.write_frame(stream, START, &total.to_be_bytes())
            .await?;
        let mut done = 0;
        for chunk in payload.chunks(CHUNK) {
            self.write_frame(stream, DATA, chunk).await?;
            done += chunk.len() as u64;
            progress(Progress {
                sending: true,
                done,
                total,
            });
        }
        self.write_frame(stream, END, &[]).await?;
        match self.read_frame(stream).await?.as_slice() {
            [ACK] => Ok(()),
            _ => Err(Error::Transfer),
        }
    }

    pub async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
        &mut self,
        stream: &mut S,
        progress: &mut impl FnMut(Progress),
    ) -> Result<SecretBytes> {
        let total = match self.read_frame(stream).await?.split_first() {
            Some((&START, size)) => {
                u64::from_be_bytes(size.try_into().map_err(|_| Error::Transfer)?)
            }
            _ => return Err(Error::Transfer),
        };
        if total > MAX_PAYLOAD as u64 {
            return Err(Error::TooLarge("payload"));
        }
        // Reserved once, so no unwiped copies are left behind by growth.
        let mut payload = Zeroizing::new(Vec::with_capacity(total as usize));
        loop {
            let frame = self.read_frame(stream).await?;
            match frame.split_first() {
                Some((&DATA, data)) if payload.len() + data.len() <= total as usize => {
                    payload.extend_from_slice(data);
                    progress(Progress {
                        sending: false,
                        done: payload.len() as u64,
                        total,
                    });
                }
                Some((&END, [])) if payload.len() as u64 == total => break,
                _ => return Err(Error::Transfer),
            }
        }
        self.write_frame(stream, ACK, &[]).await?;
        Ok(SecretBytes::new(std::mem::take(&mut *payload)))
    }
}
