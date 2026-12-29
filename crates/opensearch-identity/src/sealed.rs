//! Passphrase sealing for backups and travel mode exports.
//!
//! Layout: `"OSSEALED" || version || m_cost || t_cost || p_cost || salt(16) ||
//! nonce(24) || ciphertext`. The key is Argon2id(passphrase, salt) and everything
//! before the nonce is the AEAD's associated data, so the parameters cannot be
//! altered. Parameters are range-checked before any memory is allocated.

use argon2::{Algorithm, Argon2, Params, Version};
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::Zeroizing;

use crate::{aead, Error, Result, SecretBytes};

const MAGIC: &[u8; 8] = b"OSSEALED";
const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const HEADER_LEN: usize = MAGIC.len() + 1 + 12 + SALT_LEN;
/// Largest plaintext that can be sealed.
pub const MAX_PLAINTEXT: usize = 256 * 1024 * 1024;
const MAX_SEALED: usize = MAX_PLAINTEXT + HEADER_LEN + 40;

/// Argon2id cost. Opening refuses anything above 512 MiB, 10 passes or 8 lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for SealParams {
    fn default() -> Self {
        SealParams {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 4,
        }
    }
}

impl SealParams {
    fn derive(self, passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
        let in_bounds = (1..=8).contains(&self.p_cost)
            && (1..=10).contains(&self.t_cost)
            && (8 * self.p_cost..=512 * 1024).contains(&self.m_cost_kib);
        if !in_bounds {
            return Err(Error::Invalid("key derivation parameters"));
        }
        let params = Params::new(self.m_cost_kib, self.t_cost, self.p_cost, Some(32))
            .map_err(|_| Error::Invalid("key derivation parameters"))?;
        let mut key = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), salt, key.as_mut())
            .map_err(|_| Error::Invalid("passphrase"))?;
        Ok(key)
    }
}

pub fn seal_with_passphrase(bytes: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    seal_with_params(bytes, passphrase, SealParams::default())
}

pub fn seal_with_params(bytes: &[u8], passphrase: &str, params: SealParams) -> Result<Vec<u8>> {
    if bytes.len() > MAX_PLAINTEXT {
        return Err(Error::TooLarge("plaintext"));
    }
    if passphrase.is_empty() {
        return Err(Error::Invalid("passphrase"));
    }
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let mut header = Vec::with_capacity(HEADER_LEN);
    header.extend_from_slice(MAGIC);
    header.push(VERSION);
    for value in [params.m_cost_kib, params.t_cost, params.p_cost] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    header.extend_from_slice(&salt);
    let key = params.derive(passphrase, &salt)?;
    aead::seal(&key, header, bytes)
}

pub fn open_with_passphrase(sealed: &[u8], passphrase: &str) -> Result<SecretBytes> {
    if sealed.len() > MAX_SEALED {
        return Err(Error::TooLarge("sealed data"));
    }
    if sealed.len() < HEADER_LEN || !sealed.starts_with(MAGIC) || sealed[MAGIC.len()] != VERSION {
        return Err(Error::Invalid("sealed data header"));
    }
    let (header, body) = sealed.split_at(HEADER_LEN);
    let word = |at: usize| {
        let start = MAGIC.len() + 1 + at * 4;
        u32::from_le_bytes([
            header[start],
            header[start + 1],
            header[start + 2],
            header[start + 3],
        ])
    };
    let params = SealParams {
        m_cost_kib: word(0),
        t_cost: word(1),
        p_cost: word(2),
    };
    let key = params.derive(passphrase, &header[HEADER_LEN - SALT_LEN..])?;
    aead::open(&key, header, body, "sealed data")
}
