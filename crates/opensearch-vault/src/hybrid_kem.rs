use ml_kem::kem::{Decapsulate, Encapsulate};
use ml_kem::{Encoded, EncodedSizeUser, KemCore, MlKem1024};
use rand::{CryptoRng, RngCore};
use x25519_dalek::{PublicKey as X25519Public, StaticSecret as X25519Secret};
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::memory::LockedKey;

type MlKemEk = <MlKem1024 as KemCore>::EncapsulationKey;
type MlKemDk = <MlKem1024 as KemCore>::DecapsulationKey;

/// Post-quantum hybrid public key (`X25519` + `ML-KEM-1024`).
#[derive(Clone)]
pub struct HybridPublicKey {
    pub x25519: X25519Public,
    pub ml_kem_ek: MlKemEk,
}

/// Post-quantum hybrid secret key (`X25519` + `ML-KEM-1024`).
pub struct HybridSecretKey {
    x25519: X25519Secret,
    ml_kem_dk: MlKemDk,
}

/// Combined ciphertext produced by hybrid encapsulation.
pub struct HybridCiphertext {
    pub x25519_ephemeral: X25519Public,
    pub ml_kem_ct: ml_kem::Ciphertext<MlKem1024>,
}

impl HybridCiphertext {
    /// Serializes the hybrid ciphertext (`32 + 1568 = 1600` bytes for `ML-KEM-1024`).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(32 + self.ml_kem_ct.len());
        out.extend_from_slice(self.x25519_ephemeral.as_bytes());
        out.extend_from_slice(self.ml_kem_ct.as_slice());
        out
    }

    /// Deserializes a hybrid ciphertext from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        let expected_ct_len = std::mem::size_of::<ml_kem::Ciphertext<MlKem1024>>();
        if bytes.len() != 32 + expected_ct_len {
            return Err(VaultError::InvalidFormat);
        }
        let mut x_bytes = [0u8; 32];
        x_bytes.copy_from_slice(&bytes[0..32]);
        let mut ml_kem_ct = ml_kem::Ciphertext::<MlKem1024>::default();
        ml_kem_ct.as_mut_slice().copy_from_slice(&bytes[32..]);
        Ok(Self {
            x25519_ephemeral: X25519Public::from(x_bytes),
            ml_kem_ct,
        })
    }
}

/// A hybrid keypair combining classical ECDH (`X25519`) and NIST `ML-KEM-1024`.
pub struct HybridKeypair {
    pub public: HybridPublicKey,
    pub secret: HybridSecretKey,
}

impl HybridKeypair {
    /// Generates a fresh `X25519` + `ML-KEM-1024` keypair.
    pub fn generate<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let x25519_sk = X25519Secret::random_from_rng(&mut *rng);
        let x25519_pk = X25519Public::from(&x25519_sk);
        let (ml_kem_dk, ml_kem_ek) = MlKem1024::generate(rng);

        Self {
            public: HybridPublicKey {
                x25519: x25519_pk,
                ml_kem_ek,
            },
            secret: HybridSecretKey {
                x25519: x25519_sk,
                ml_kem_dk,
            },
        }
    }
}

impl HybridPublicKey {
    /// Encapsulates a fresh 32-byte shared secret using both `X25519` and `ML-KEM-1024`.
    pub fn encapsulate<R: RngCore + CryptoRng>(
        &self,
        rng: &mut R,
    ) -> Result<(HybridCiphertext, LockedKey), VaultError> {
        let eph_sk = X25519Secret::random_from_rng(&mut *rng);
        let eph_pk = X25519Public::from(&eph_sk);
        let x25519_ss = eph_sk.diffie_hellman(&self.x25519);

        let (ml_kem_ct, ml_kem_ss) = self
            .ml_kem_ek
            .encapsulate(rng)
            .map_err(|_| VaultError::KemFailed)?;

        let combined = combine_shared_secrets(x25519_ss.as_bytes(), ml_kem_ss.as_slice());
        Ok((
            HybridCiphertext {
                x25519_ephemeral: eph_pk,
                ml_kem_ct,
            },
            combined,
        ))
    }

    /// Serializes the hybrid public key to bytes (`32 + 1568 = 1600` bytes).
    pub fn to_bytes(&self) -> Vec<u8> {
        let ek_bytes = self.ml_kem_ek.as_bytes();
        let mut out = Vec::with_capacity(32 + ek_bytes.len());
        out.extend_from_slice(self.x25519.as_bytes());
        out.extend_from_slice(ek_bytes.as_slice());
        out
    }

    /// Deserializes a hybrid public key from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, VaultError> {
        if bytes.len() <= 32 {
            return Err(VaultError::InvalidFormat);
        }
        let mut x_bytes = [0u8; 32];
        x_bytes.copy_from_slice(&bytes[0..32]);
        let ek_encoded = Encoded::<MlKemEk>::try_from(&bytes[32..])
            .map_err(|_| VaultError::InvalidFormat)?;
        let ml_kem_ek = MlKemEk::from_bytes(&ek_encoded);
        Ok(Self {
            x25519: X25519Public::from(x_bytes),
            ml_kem_ek,
        })
    }
}

impl HybridSecretKey {
    /// Decapsulates the hybrid ciphertext to recover the 32-byte shared secret.
    pub fn decapsulate(&self, ct: &HybridCiphertext) -> Result<LockedKey, VaultError> {
        let x25519_ss = self.x25519.diffie_hellman(&ct.x25519_ephemeral);
        let ml_kem_ss = self
            .ml_kem_dk
            .decapsulate(&ct.ml_kem_ct)
            .map_err(|_| VaultError::KemFailed)?;
        Ok(combine_shared_secrets(
            x25519_ss.as_bytes(),
            ml_kem_ss.as_slice(),
        ))
    }
}

fn combine_shared_secrets(x25519_ss: &[u8], ml_kem_ss: &[u8]) -> LockedKey {
    let mut ikm = Zeroizing::new(Vec::with_capacity(x25519_ss.len() + ml_kem_ss.len()));
    ikm.extend_from_slice(x25519_ss);
    ikm.extend_from_slice(ml_kem_ss);
    let key = blake3::derive_key("opensearch-hybrid-kem-v1", &ikm);
    LockedKey::new(key)
}
