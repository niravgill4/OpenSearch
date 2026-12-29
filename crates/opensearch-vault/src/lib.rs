pub mod dpapi;
pub mod error;
pub mod hybrid_kem;
pub mod kdf;
pub mod memory;
pub mod page_store;

pub use dpapi::{load_or_create_device_secret, store_device_secret};

pub use error::VaultError;
pub use hybrid_kem::{HybridCiphertext, HybridKeypair, HybridPublicKey, HybridSecretKey};
pub use kdf::{derive_master_key, derive_subkey, Argon2Params, Keyring};
pub use memory::{harden_process_memory, zeroizing_vec, LockedKey};
pub use page_store::{Vault, PAGE_PAYLOAD_SIZE, PAGE_SIZE, SUPERBLOCK_SIZE};
