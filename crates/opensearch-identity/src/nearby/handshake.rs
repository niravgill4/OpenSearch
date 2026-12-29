//! Hello: `"OSN1" || mode || SPAKE2 message`. Then each side proves it derived
//! the same key with a tag bound to its own hello.

use spake2::{Ed25519Group, Identity, Password, Spake2};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite};
use zeroize::Zeroizing;

use super::channel::{exchange_fixed, Keys};
use super::PairingCode;
use crate::{Error, Result};

const MAGIC: &[u8; 4] = b"OSN1";
const SPAKE_LEN: usize = 33;
const HELLO_LEN: usize = MAGIC.len() + 1 + SPAKE_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Send = 1,
    Receive = 2,
    Exchange = 3,
}

impl Mode {
    fn expected_peer(self) -> u8 {
        match self {
            Mode::Send => Mode::Receive as u8,
            Mode::Receive => Mode::Send as u8,
            Mode::Exchange => Mode::Exchange as u8,
        }
    }
}

pub(super) struct Session {
    pub keys: Keys,
    /// Which side of an exchange sends first; the two sides always differ.
    pub goes_first: bool,
}

impl Session {
    pub async fn open<S: AsyncRead + AsyncWrite + Unpin>(
        stream: &mut S,
        code: &PairingCode,
        mode: Mode,
    ) -> Result<Session> {
        let (spake, message) = Spake2::<Ed25519Group>::start_symmetric(
            &Password::new(code.digits().as_bytes()),
            &Identity::new(b"opensearch-identity nearby v1"),
        );
        let mut mine = [0u8; HELLO_LEN];
        mine[..4].copy_from_slice(MAGIC);
        mine[4] = mode as u8;
        if message.len() != SPAKE_LEN {
            return Err(Error::Pairing);
        }
        mine[5..].copy_from_slice(&message);

        let mut theirs = [0u8; HELLO_LEN];
        exchange_fixed(stream, &mine, &mut theirs).await?;
        // An identical message is our own, reflected back.
        let ours_reflected = theirs[5..] == mine[5..];
        if &theirs[..4] != MAGIC || theirs[4] != mode.expected_peer() || ours_reflected {
            return Err(Error::Pairing);
        }
        let shared = Zeroizing::new(spake.finish(&theirs[5..]).map_err(|_| Error::Pairing)?);
        Self::confirm(stream, &shared, &mine, &theirs).await
    }

    async fn confirm<S: AsyncRead + AsyncWrite + Unpin>(
        stream: &mut S,
        shared: &[u8],
        mine: &[u8; HELLO_LEN],
        theirs: &[u8; HELLO_LEN],
    ) -> Result<Session> {
        let goes_first = mine[..] < theirs[..];
        let (low, high) = if goes_first {
            (mine, theirs)
        } else {
            (theirs, mine)
        };
        let mut material = Zeroizing::new(shared.to_vec());
        material.extend_from_slice(low);
        material.extend_from_slice(high);
        let master = Zeroizing::new(blake3::derive_key(
            "opensearch-identity nearby master v1",
            &material,
        ));
        let derive = |label: &[u8], hello: &[u8]| {
            let mut hasher = blake3::Hasher::new_keyed(&master);
            hasher.update(label);
            hasher.update(hello);
            Zeroizing::new(*hasher.finalize().as_bytes())
        };

        let my_tag = derive(b"confirm", mine);
        let mut their_tag = [0u8; 32];
        exchange_fixed(stream, &my_tag[..], &mut their_tag).await?;
        if !bool::from(their_tag.ct_eq(&derive(b"confirm", theirs)[..])) {
            return Err(Error::Pairing);
        }
        Ok(Session {
            keys: Keys::new(&derive(b"traffic", mine), &derive(b"traffic", theirs)),
            goes_first,
        })
    }
}
