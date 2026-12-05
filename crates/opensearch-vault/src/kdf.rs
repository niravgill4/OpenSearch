use argon2::{Algorithm, Argon2, Params, Version};
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::memory::LockedKey;

/// Argon2id parameters for master key derivation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Argon2Params {
    /// Memory cost in KiB (production default: 262_144 KiB = 256 MiB).
    pub m_cost_kib: u32,
    /// Number of iterations (production default: 4).
    pub t_cost: u32,
    /// Degree of parallelism (production default: 4).
    pub p_cost: u32,
}

impl Argon2Params {
    /// High-security production preset (256 MiB RAM, 4 iterations, 4 lanes).
    pub const fn production() -> Self {
        Self {
            m_cost_kib: 262_144,
            t_cost: 4,
            p_cost: 4,
        }
    }

    /// Fast preset for automated unit/integration tests.
    pub const fn testing() -> Self {
        Self {
            m_cost_kib: 1024,
            t_cost: 1,
            p_cost: 1,
        }
    }

    pub fn to_bytes(self) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&self.m_cost_kib.to_le_bytes());
        out[4..8].copy_from_slice(&self.t_cost.to_le_bytes());
        out[8..12].copy_from_slice(&self.p_cost.to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8; 12]) -> Self {
        Self {
            m_cost_kib: u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            t_cost: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            p_cost: u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        }
    }
}

impl Default for Argon2Params {
    fn default() -> Self {
        Self::production()
    }
}

/// Derives the 32-byte Master Key (`MK`) from a passphrase, 32-byte salt, and optional TPM secret.
pub fn derive_master_key(
    passphrase: &[u8],
    salt: &[u8; 32],
    params: Argon2Params,
    tpm_secret: Option<&[u8; 32]>,
) -> Result<LockedKey, VaultError> {
    let argon2_params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
        .map_err(|e| VaultError::KeyDerivation(e.to_string()))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon2_params);

    let mut passphrase_key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase, salt, passphrase_key.as_mut())
        .map_err(|e| VaultError::KeyDerivation(e.to_string()))?;

    let mut ikm = Zeroizing::new([0u8; 64]);
    ikm[0..32].copy_from_slice(passphrase_key.as_ref());
    if let Some(tpm) = tpm_secret {
        ikm[32..64].copy_from_slice(tpm);
    }

    let mk = blake3::derive_key("opensearch-vault-master-key-v1", ikm.as_ref());
    Ok(LockedKey::new(mk))
}

/// Derives a domain-separated 32-byte subkey using BLAKE3 KDF.
pub fn derive_subkey(parent: &LockedKey, context: &str) -> LockedKey {
    let derived = blake3::derive_key(context, parent.as_bytes());
    LockedKey::new(derived)
}

/// Domain-separated Data Encryption Keys (DEKs) stored encrypted in the vault superblock.
pub struct Keyring {
    pub dek_index: LockedKey,
    pub dek_history: LockedKey,
    pub dek_cookies: LockedKey,
    pub dek_ai: LockedKey,
    pub integrity_key: LockedKey,
}

impl Keyring {
    pub const SERIALIZED_LEN: usize = 160;

    /// Generates a fresh random `Keyring`.
    pub fn generate<R: rand::RngCore + rand::CryptoRng>(rng: &mut R) -> Self {
        let mut gen_key = || {
            let mut buf = [0u8; 32];
            rng.fill_bytes(&mut buf);
            LockedKey::new(buf)
        };
        Self {
            dek_index: gen_key(),
            dek_history: gen_key(),
            dek_cookies: gen_key(),
            dek_ai: gen_key(),
            integrity_key: gen_key(),
        }
    }

    /// Serializes all 5 keys into a zeroizing 160-byte array.
    pub fn to_bytes(&self) -> Zeroizing<[u8; Self::SERIALIZED_LEN]> {
        let mut out = Zeroizing::new([0u8; Self::SERIALIZED_LEN]);
        out[0..32].copy_from_slice(self.dek_index.as_bytes());
        out[32..64].copy_from_slice(self.dek_history.as_bytes());
        out[64..96].copy_from_slice(self.dek_cookies.as_bytes());
        out[96..128].copy_from_slice(self.dek_ai.as_bytes());
        out[128..160].copy_from_slice(self.integrity_key.as_bytes());
        out
    }

    /// Deserializes a `Keyring` from a 160-byte slice.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        if bytes.len() != Self::SERIALIZED_LEN {
            return Err(VaultError::InvalidFormat);
        }
        let read_key = |offset: usize| -> LockedKey {
            let mut buf = [0u8; 32];
            buf.copy_from_slice(&bytes[offset..offset + 32]);
            LockedKey::new(buf)
        };
        Ok(Self {
            dek_index: read_key(0),
            dek_history: read_key(32),
            dek_cookies: read_key(64),
            dek_ai: read_key(96),
            integrity_key: read_key(128),
        })
    }
}
