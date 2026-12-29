//! The list of relays, signed by whoever publishes it. Everyone must use the same list: a list
//! made for one person would give that person away.

use data_encoding::BASE64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::seq::SliceRandom;
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::handshake::PUBLIC_KEY;
use crate::{MixError, HOPS};

const MOST_RELAYS: usize = 2000;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayEntry {
    pub name: String,
    /// Who runs it. A connection never uses two relays of the same operator.
    pub operator: String,
    /// Host name or address, with the port.
    pub address: String,
    /// In base64, as `opensearch-relay new-key` prints it.
    pub key: String,
    /// Whether it connects to websites.
    #[serde(default)]
    pub exit: bool,
}

impl RelayEntry {
    pub(crate) fn key(&self) -> Result<Vec<u8>, MixError> {
        BASE64.decode(self.key.as_bytes()).ok().filter(|k| k.len() == PUBLIC_KEY).ok_or(MixError::BadDirectory)
    }

    /// What other relays call it.
    pub(crate) fn id(&self) -> [u8; 16] {
        blake3::hash(self.key.as_bytes()).as_bytes()[..16].try_into().expect("16 bytes")
    }
}

/// How connections behave. The same for everyone, since a rhythm of one's own would stand out.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rhythm {
    pub cells_up_per_second: u32,
    pub cells_down_per_second: u32,
    /// How long a relay holds a cell on average.
    pub delay_ms: u32,
}

impl Default for Rhythm {
    fn default() -> Self {
        // 60 kB/s up and 250 kB/s down.
        Self { cells_up_per_second: 16, cells_down_per_second: 64, delay_ms: 50 }
    }
}

impl Rhythm {
    /// A random delay. Times drawn like this give no hint of which cell came first.
    pub(crate) fn delay(&self) -> std::time::Duration {
        let mean = f64::from(self.delay_ms) / 1000.0;
        let chance: f64 = rand::thread_rng().gen_range(f64::EPSILON..1.0);
        std::time::Duration::from_secs_f64((-chance.ln() * mean).min(mean * 10.0))
    }

    fn is_sane(&self) -> bool {
        (1..=1000).contains(&self.cells_up_per_second)
            && (1..=1000).contains(&self.cells_down_per_second)
            && self.delay_ms <= 5000
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Directory {
    pub name: String,
    /// In seconds since 1970.
    pub expires: u64,
    #[serde(default)]
    pub rhythm: Rhythm,
    pub relays: Vec<RelayEntry>,
}

/// A directory as it is published.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Signed {
    directory: String,
    signature: String,
}

impl Signed {
    pub fn read(text: &str) -> Result<Self, MixError> {
        serde_json::from_str(text).map_err(|_| MixError::BadDirectory)
    }

    /// The directory, if the publisher with the public key `publisher` signed it.
    pub fn check(&self, publisher: &str, now: u64) -> Result<Directory, MixError> {
        let decode = |text: &str| BASE64.decode(text.trim().as_bytes()).map_err(|_| MixError::BadSignature);
        let key: [u8; 32] = decode(publisher)?.try_into().map_err(|_| MixError::BadSignature)?;
        let key = VerifyingKey::from_bytes(&key).map_err(|_| MixError::BadSignature)?;
        let signature = Signature::from_slice(&decode(&self.signature)?).map_err(|_| MixError::BadSignature)?;
        key.verify(self.directory.as_bytes(), &signature).map_err(|_| MixError::BadSignature)?;
        let directory: Directory = serde_json::from_str(&self.directory).map_err(|_| MixError::BadDirectory)?;
        if directory.expires <= now {
            return Err(MixError::Expired);
        }
        let fine = directory.relays.iter().all(|r| r.key().is_ok() && !r.operator.trim().is_empty());
        if !fine || !directory.rhythm.is_sane() || directory.relays.len() > MOST_RELAYS {
            return Err(MixError::BadDirectory);
        }
        directory.route(None)?;
        Ok(directory)
    }
}

/// The key that signs a directory.
pub struct Publisher(SigningKey);

impl Publisher {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    /// What users enter to recognise its lists.
    pub fn public(&self) -> String {
        BASE64.encode(self.0.verifying_key().as_bytes())
    }

    pub fn sign(&self, directory: &Directory) -> Signed {
        let text = serde_json::to_string(directory).expect("a directory can be written");
        let signature = BASE64.encode(&self.0.sign(text.as_bytes()).to_bytes());
        Signed { directory: text, signature }
    }
}

impl Directory {
    pub(crate) fn find(&self, id: &[u8; 16]) -> Option<&RelayEntry> {
        self.relays.iter().find(|r| r.id() == *id)
    }

    /// Random relays of different operators for a connection, beginning with `first` if given.
    /// Always beginning with the same one means that a bad relay sees either nothing of a user
    /// or something, instead of something of everybody in the end.
    pub(crate) fn route(&self, first: Option<[u8; 16]>) -> Result<Vec<&RelayEntry>, MixError> {
        let mut relays: Vec<&RelayEntry> = self.relays.iter().collect();
        relays.shuffle(&mut rand::thread_rng());
        let first = first.and_then(|id| self.find(&id));
        let apart = |a: &RelayEntry, b: &RelayEntry| a.operator.trim().to_lowercase() != b.operator.trim().to_lowercase();
        for last in relays.iter().filter(|r| r.exit && first.is_none_or(|f| apart(f, r))) {
            let mut route: Vec<&RelayEntry> = first.into_iter().collect();
            for relay in &relays {
                if route.len() < HOPS - 1 && apart(relay, last) && route.iter().all(|r| apart(r, relay)) {
                    route.push(relay);
                }
            }
            if route.len() == HOPS - 1 {
                route.push(last);
                return Ok(route);
            }
        }
        // The first relay may be the only one that can be the last, or its operator be.
        if first.is_some() { self.route(None) } else { Err(MixError::TooFewRelays) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relay(name: &str, operator: &str, exit: bool) -> RelayEntry {
        let key = BASE64.encode(&[name.len() as u8; PUBLIC_KEY]);
        RelayEntry { name: name.into(), operator: operator.into(), address: "a:1".into(), key, exit }
    }

    #[test]
    fn routes_mix_operators_and_end_at_an_exit() {
        let mut directory = Directory {
            name: "Test".into(),
            expires: 100,
            rhythm: Rhythm::default(),
            relays: vec![relay("a", "Ana", true), relay("bb", "Ben", false), relay("ccc", "Cleo", false), relay("dddd", " ana", false)],
        };
        for first in [None, Some(directory.relays[1].id()), Some(directory.relays[0].id()), Some([9; 16])] {
            let route = directory.route(first).unwrap();
            assert_eq!(route.len(), HOPS);
            assert!(route[2].name == "a" && route[..2].iter().all(|r| r.operator.trim().to_lowercase() != "ana"));
        }
        let first = directory.relays[1].id();
        assert_eq!(directory.route(Some(first)).unwrap()[0].name, "bb");

        let publisher = Publisher::from_seed([5; 32]);
        let signed = publisher.sign(&directory);
        assert!(signed.check(&publisher.public(), 99).is_ok());
        assert_eq!(signed.check(&publisher.public(), 100).err(), Some(MixError::Expired));
        assert_eq!(signed.check(&Publisher::from_seed([6; 32]).public(), 99).err(), Some(MixError::BadSignature));
        let mut changed = signed.clone();
        changed.directory = changed.directory.replace("Ben", "Bea");
        assert_eq!(changed.check(&publisher.public(), 99).err(), Some(MixError::BadSignature));

        directory.relays.remove(2);
        assert_eq!(publisher.sign(&directory).check(&publisher.public(), 0).err(), Some(MixError::TooFewRelays));
    }
}
