//! Topic packs: one signed, compressed file of documents for offline use.
//!
//! Layout: magic, version, flags, plain length, payload length, signer's public
//! key, zstd payload, ed25519 signature over everything before it. A valid
//! signature only proves who signed; compare the fingerprint to decide trust.

use std::io::Read;

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::DocsError;

const MAGIC: &[u8; 4] = b"OSPK";
const VERSION: u16 = 1;
const HEADER_LEN: usize = 56;
const SIGNATURE_LEN: usize = 64;
const DOMAIN: &[u8] = b"opensearch-pack-v1";
const MAX_PACK_BYTES: usize = 128 << 20;
const MAX_PLAIN_BYTES: u64 = 128 << 20;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub topic: String,
    pub version: String,
    pub author: String,
    pub description: String,
    /// Unix seconds.
    pub created: u64,
    pub license: String,
}

/// Every field is required: defaults would let a few bytes of a hostile pack
/// stand for a whole document in memory.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackDoc {
    pub url: String,
    pub title: String,
    pub headings: Vec<String>,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Pack {
    pub manifest: Manifest,
    pub docs: Vec<PackDoc>,
}

/// An ed25519 secret key. Store it only inside the encrypted vault.
#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct PackKey {
    secret: [u8; 32],
}

impl PackKey {
    pub fn public_key(&self) -> [u8; 32] {
        SigningKey::from_bytes(&self.secret)
            .verifying_key()
            .to_bytes()
    }
}

impl std::fmt::Debug for PackKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PackKey(..)")
    }
}

#[derive(Debug, Clone)]
pub struct VerifiedPack {
    pub pack: Pack,
    pub signer_public_key: [u8; 32],
    pub fingerprint: String,
}

pub fn generate_signing_key() -> PackKey {
    let mut secret = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut secret);
    PackKey { secret }
}

/// 128 bits of the key's hash as eight groups of four hex digits.
pub fn fingerprint(public_key: &[u8; 32]) -> String {
    let hash = blake3::hash(public_key);
    let groups: Vec<String> = hash.as_bytes()[..16]
        .chunks(2)
        .map(|p| format!("{:02X}{:02X}", p[0], p[1]))
        .collect();
    groups.join(" ")
}

fn signed_message(content: &[u8]) -> Vec<u8> {
    [DOMAIN, blake3::hash(content).as_bytes()].concat()
}

pub fn write_signed(pack: &Pack, signing_key: &PackKey) -> Result<Vec<u8>, DocsError> {
    let plain = serde_json::to_vec(pack).map_err(DocsError::malformed)?;
    if plain.len() as u64 > MAX_PLAIN_BYTES {
        return Err(DocsError::TooLarge("pack content"));
    }
    let payload = zstd::encode_all(&plain[..], 9)?;
    let key = SigningKey::from_bytes(&signing_key.secret);
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len() + SIGNATURE_LEN);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(plain.len() as u64).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    out.extend_from_slice(key.verifying_key().as_bytes());
    out.extend_from_slice(&payload);
    let signature = key.sign(&signed_message(&out));
    out.extend_from_slice(&signature.to_bytes());
    if out.len() > MAX_PACK_BYTES {
        return Err(DocsError::TooLarge("pack file"));
    }
    Ok(out)
}

struct Envelope<'a> {
    content: &'a [u8],
    plain_len: u64,
    public_key: [u8; 32],
    signature: [u8; SIGNATURE_LEN],
}

fn open_envelope(bytes: &[u8]) -> Result<Envelope<'_>, DocsError> {
    let bad = || DocsError::Malformed("not a topic pack, or damaged".into());
    if bytes.len() > MAX_PACK_BYTES {
        return Err(DocsError::TooLarge("pack file"));
    }
    let (content, signature) = bytes.split_last_chunk::<SIGNATURE_LEN>().ok_or_else(bad)?;
    let header = content.first_chunk::<HEADER_LEN>().ok_or_else(bad)?;
    let number = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| header[at + i]));
    if &header[..4] != MAGIC || header[4..6] != VERSION.to_le_bytes() || header[6..8] != [0, 0] {
        return Err(DocsError::Malformed(
            "not a topic pack of a supported version".into(),
        ));
    }
    let (plain_len, payload_len) = (number(8), number(16));
    if payload_len != (content.len() - HEADER_LEN) as u64 {
        return Err(bad());
    }
    if plain_len > MAX_PLAIN_BYTES {
        return Err(DocsError::TooLarge("pack content"));
    }
    let public_key = std::array::from_fn(|i| header[24 + i]);
    Ok(Envelope {
        content,
        plain_len,
        public_key,
        signature: *signature,
    })
}

/// Checks the signature before decompressing or parsing anything.
pub fn read_verified(bytes: &[u8]) -> Result<VerifiedPack, DocsError> {
    let envelope = open_envelope(bytes)?;
    let key = VerifyingKey::from_bytes(&envelope.public_key).map_err(|_| DocsError::Signature)?;
    key.verify_strict(
        &signed_message(envelope.content),
        &Signature::from_bytes(&envelope.signature),
    )
    .map_err(|_| DocsError::Signature)?;

    let mut plain = Vec::new();
    zstd::Decoder::new(&envelope.content[HEADER_LEN..])?
        .take(envelope.plain_len + 1)
        .read_to_end(&mut plain)?;
    if plain.len() as u64 != envelope.plain_len {
        return Err(DocsError::Malformed(
            "pack length does not match its header".into(),
        ));
    }
    Ok(VerifiedPack {
        pack: serde_json::from_slice(&plain).map_err(DocsError::malformed)?,
        signer_public_key: envelope.public_key,
        fingerprint: fingerprint(&envelope.public_key),
    })
}
