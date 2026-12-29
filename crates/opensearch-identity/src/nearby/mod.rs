//! Encrypted transfer between two devices on the same network.
//!
//! Composition: symmetric SPAKE2 (`spake2` crate, Ed25519 group) turns the short
//! pairing code into a strong shared key, so an attacker on the network gets one
//! guess per connection and nothing to test offline. BLAKE3 keyed hashes over
//! both hello messages derive the two key-confirmation tags and one traffic key
//! per direction. Data then travels as length-prefixed ChaCha20-Poly1305 frames
//! numbered by a counter nonce, ending with an authenticated end marker and an
//! acknowledgement. The `spake2` crate has not had an independent audit.
//!
//! **One code, one attempt:** after any error, make a new [`PairingCode`].

mod channel;
mod handshake;

use std::net::IpAddr;

use rand::rngs::OsRng;
use rand::Rng;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::{Error, Result, Secret, SecretBytes};
use handshake::{Mode, Session};

/// Largest payload in one direction.
pub const MAX_PAYLOAD: usize = 256 * 1024 * 1024;
const CODE_DIGITS: usize = 6;

/// Six digits, shown on one device and typed on the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingCode(Secret);

impl PairingCode {
    pub fn generate() -> Self {
        let number: u32 = OsRng.gen_range(0..10u32.pow(CODE_DIGITS as u32));
        PairingCode(Secret::new(format!("{number:0CODE_DIGITS$}")))
    }

    /// Reads a typed code, ignoring spaces and dashes.
    pub fn parse(typed: &str) -> Result<Self> {
        let digits: String = typed
            .chars()
            .filter(|c| !matches!(c, ' ' | '-'))
            .take(CODE_DIGITS + 1)
            .collect();
        if digits.len() != CODE_DIGITS || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Error::Invalid("pairing code"));
        }
        Ok(PairingCode(Secret::new(digits)))
    }

    /// The code as text to show the user.
    pub fn digits(&self) -> &str {
        self.0.expose()
    }
}

/// Bytes moved so far in the direction currently running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub sending: bool,
    pub done: u64,
    pub total: u64,
}

/// Sends `payload` to the peer running [`receive`]. Succeeds only once the peer
/// has acknowledged the whole payload.
pub async fn serve_once<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    code: &PairingCode,
    payload: &[u8],
    mut progress: impl FnMut(Progress),
) -> Result<()> {
    check_size(payload)?;
    let mut session = Session::open(&mut stream, code, Mode::Send).await?;
    session.send(&mut stream, payload, &mut progress).await
}

/// Receives the payload of a peer running [`serve_once`].
pub async fn receive<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    code: &PairingCode,
    mut progress: impl FnMut(Progress),
) -> Result<SecretBytes> {
    let mut session = Session::open(&mut stream, code, Mode::Receive).await?;
    session.receive(&mut stream, &mut progress).await
}

/// Swaps payloads with a peer that also runs `exchange`, for two-way sync.
pub async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    code: &PairingCode,
    my_payload: &[u8],
    mut progress: impl FnMut(Progress),
) -> Result<SecretBytes> {
    check_size(my_payload)?;
    let mut session = Session::open(&mut stream, code, Mode::Exchange).await?;
    if session.goes_first {
        session.send(&mut stream, my_payload, &mut progress).await?;
        session.receive(&mut stream, &mut progress).await
    } else {
        let theirs = session.receive(&mut stream, &mut progress).await?;
        session.send(&mut stream, my_payload, &mut progress).await?;
        Ok(theirs)
    }
}

fn check_size(payload: &[u8]) -> Result<()> {
    if payload.len() > MAX_PAYLOAD {
        return Err(Error::TooLarge("payload"));
    }
    Ok(())
}

/// Addresses of this machine that another device could connect to, private IPv4
/// first. Loopback and IPv6 link-local addresses are left out.
pub fn local_addresses() -> Vec<IpAddr> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut addresses: Vec<IpAddr> = interfaces
        .iter()
        .map(|interface| interface.ip())
        .filter(|ip| match ip {
            IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_unspecified(),
            IpAddr::V6(v6) => {
                !v6.is_loopback() && !v6.is_unspecified() && (v6.segments()[0] & 0xffc0) != 0xfe80
            }
        })
        .collect();
    addresses.sort_by_key(|ip| {
        let rank = match ip {
            IpAddr::V4(v4) if v4.is_private() => 0,
            IpAddr::V4(v4) if !v4.is_link_local() => 1,
            IpAddr::V4(_) => 2,
            IpAddr::V6(_) => 3,
        };
        (rank, *ip)
    });
    addresses.dedup();
    addresses
}
