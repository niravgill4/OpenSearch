//! Agreeing on keys with a relay, and the sealed layers made with them.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use opensearch_vault::{HybridCiphertext, HybridKeypair, HybridPublicKey};
use rand::rngs::OsRng;
use rand::RngCore;
use rand_chacha::rand_core::SeedableRng;
use rand_chacha::ChaCha20Rng;

use crate::MixError;

pub(crate) const PUBLIC_KEY: usize = 32 + 1568;
const CIPHERTEXT: usize = 32 + 1568;
pub(crate) const HELLO: usize = PUBLIC_KEY + CIPHERTEXT;
pub(crate) const REPLY: usize = CIPHERTEXT + 32;
/// What a layer adds: its number, the seal and its mark.
pub(crate) const LAYER: usize = 8 + 16 + 1;

/// A relay's lasting key.
pub struct RelayKey {
    pair: HybridKeypair,
    public: Vec<u8>,
}

impl RelayKey {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let pair = HybridKeypair::generate(&mut ChaCha20Rng::from_seed(seed));
        let public = pair.public.to_bytes();
        Self { pair, public }
    }

    pub fn new_seed() -> [u8; 32] {
        let mut seed = [0; 32];
        OsRng.fill_bytes(&mut seed);
        seed
    }

    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// Answers a hello. Only the holder of the key can work out the same secrets.
    pub(crate) fn answer(&self, hello: &[u8]) -> Result<(Vec<u8>, Keys), MixError> {
        if hello.len() != HELLO {
            return Err(MixError::Broken);
        }
        let (once, sealed) = hello.split_at(PUBLIC_KEY);
        let broken = |_| MixError::Broken;
        let to_us = self.pair.secret.decapsulate(&HybridCiphertext::from_bytes(sealed).map_err(broken)?).map_err(broken)?;
        let (reply, to_them) = HybridPublicKey::from_bytes(once).map_err(broken)?.encapsulate(&mut OsRng).map_err(broken)?;
        let mut reply = reply.to_bytes();
        let (keys, proof) = keys(to_us.as_bytes(), to_them.as_bytes(), &[&self.public, hello, &reply]);
        reply.extend_from_slice(&proof);
        Ok((reply, keys))
    }
}

/// The keys for one hop.
pub(crate) struct Keys {
    /// For what goes away from the one who said hello.
    pub out: [u8; 32],
    pub back: [u8; 32],
}

fn keys(first: &[u8; 32], second: &[u8; 32], said: &[&[u8]]) -> (Keys, [u8; 32]) {
    let mut hash = blake3::Hasher::new_derive_key("opensearch mixnet handshake v1");
    hash.update(first).update(second);
    for part in said {
        // Every part has a fixed size, so they cannot run into each other.
        hash.update(part);
    }
    let mut all = [0u8; 96];
    hash.finalize_xof().fill(&mut all);
    let part = |n: usize| all[n * 32..(n + 1) * 32].try_into().expect("32 bytes");
    (Keys { out: part(0), back: part(1) }, part(2))
}

/// A hello that waits for its answer.
pub(crate) struct Hello {
    once: HybridKeypair,
    to_them: opensearch_vault::LockedKey,
    relay: Vec<u8>,
    pub message: Vec<u8>,
}

impl Hello {
    pub fn new(relay: &[u8]) -> Result<Self, MixError> {
        let once = HybridKeypair::generate(&mut OsRng);
        let (sealed, to_them) = HybridPublicKey::from_bytes(relay)
            .and_then(|key| key.encapsulate(&mut OsRng))
            .map_err(|_| MixError::BadDirectory)?;
        let mut message = once.public.to_bytes();
        message.extend_from_slice(&sealed.to_bytes());
        Ok(Self { once, to_them, relay: relay.to_vec(), message })
    }

    pub fn finish(self, reply: &[u8]) -> Result<Keys, MixError> {
        if reply.len() != REPLY {
            return Err(MixError::Broken);
        }
        let (sealed, proof) = reply.split_at(CIPHERTEXT);
        let to_us = HybridCiphertext::from_bytes(sealed)
            .and_then(|sealed| self.once.secret.decapsulate(&sealed))
            .map_err(|_| MixError::Broken)?;
        let (keys, expected) = keys(self.to_them.as_bytes(), to_us.as_bytes(), &[&self.relay, &self.message, sealed]);
        // The hashes compare in constant time.
        if blake3::Hash::from(expected) != blake3::Hash::from(<[u8; 32]>::try_from(proof).expect("32 bytes")) {
            return Err(MixError::Impostor);
        }
        Ok(keys)
    }
}

/// Seals messages with numbers that never repeat.
pub(crate) struct Sealer {
    cipher: XChaCha20Poly1305,
    next: u64,
}

impl Sealer {
    pub fn new(key: &[u8; 32]) -> Self {
        Self { cipher: XChaCha20Poly1305::new(key.into()), next: 0 }
    }

    /// Seals `text` for a link, whose messages arrive in order.
    pub fn seal(&mut self, text: &[u8]) -> Vec<u8> {
        self.next += 1;
        self.cipher.encrypt(&nonce(self.next), text).expect("small messages can be sealed")
    }

    /// Seals a layer of a cell, which may arrive in another order.
    pub fn layer(&mut self, mark: u8, inner: &[u8]) -> Vec<u8> {
        let mut text = Vec::with_capacity(inner.len() + 1);
        text.push(mark);
        text.extend_from_slice(inner);
        let sealed = self.seal(&text);
        let mut out = self.next.to_be_bytes().to_vec();
        out.extend_from_slice(&sealed);
        out
    }
}

/// How far a cell may be behind the newest.
const WINDOW: u64 = 4096;

pub(crate) struct Opener {
    cipher: XChaCha20Poly1305,
    newest: u64,
    seen: Vec<u64>,
}

impl Opener {
    pub fn new(key: &[u8; 32]) -> Self {
        Self { cipher: XChaCha20Poly1305::new(key.into()), newest: 0, seen: vec![0; WINDOW as usize] }
    }

    pub fn open(&mut self, sealed: &[u8]) -> Option<Vec<u8>> {
        let text = self.cipher.decrypt(&nonce(self.newest + 1), sealed).ok()?;
        self.newest += 1;
        Some(text)
    }

    /// Opens a layer: its mark and what is inside. A cell that comes twice is refused, because
    /// a relay could follow a connection by sending its cells again.
    pub fn layer(&mut self, sealed: &[u8]) -> Option<(u8, Vec<u8>)> {
        let number = u64::from_be_bytes(sealed.get(..8)?.try_into().ok()?);
        let slot = (number % WINDOW) as usize;
        if number == 0 || number + WINDOW <= self.newest || self.seen[slot] == number {
            return None;
        }
        let mut text = self.cipher.decrypt(&nonce(number), &sealed[8..]).ok()?;
        self.seen[slot] = number;
        self.newest = self.newest.max(number);
        if text.is_empty() {
            return None;
        }
        let mark = text.remove(0);
        Some((mark, text))
    }
}

fn nonce(number: u64) -> XNonce {
    let mut nonce = [0u8; 24];
    nonce[..8].copy_from_slice(&number.to_be_bytes());
    nonce.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree_and_nobody_else_can_answer() {
        let relay = RelayKey::from_seed([1; 32]);
        let hello = Hello::new(relay.public()).unwrap();
        assert_eq!(hello.message.len(), HELLO);
        let (reply, theirs) = relay.answer(&hello.message).unwrap();
        assert_eq!(reply.len(), REPLY);
        let ours = hello.finish(&reply).unwrap();
        assert!(ours.out == theirs.out && ours.back == theirs.back && ours.out != ours.back);

        let hello = Hello::new(relay.public()).unwrap();
        let (reply, _) = RelayKey::from_seed([2; 32]).answer(&hello.message).unwrap();
        assert_eq!(hello.finish(&reply).err(), Some(MixError::Impostor));
    }

    #[test]
    fn layers_open_once_in_any_order() {
        let (mut sealer, mut opener) = (Sealer::new(&[3; 32]), Opener::new(&[3; 32]));
        let mut cells: Vec<_> = (0..5000u32).map(|n| sealer.layer(7, &n.to_be_bytes())).collect();
        let late = cells.remove(0);
        cells.swap(3, 90);
        for cell in &cells {
            assert_eq!(opener.layer(cell).unwrap().0, 7);
            assert!(opener.layer(cell).is_none(), "twice");
        }
        assert!(opener.layer(&late).is_none(), "too old to know whether it came before");
        let mut changed = sealer.layer(7, b"x");
        *changed.last_mut().unwrap() ^= 1;
        assert!(opener.layer(&changed).is_none());
        assert!(opener.layer(&[]).is_none() && opener.layer(&[0; 8]).is_none());
    }
}
