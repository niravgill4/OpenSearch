use thiserror::Error;

/// Errors returned by `opensearch-vault` cryptographic and storage operations.
#[derive(Debug, Error)]
pub enum VaultError {
    #[error("invalid vault magic or unsupported format version")]
    InvalidFormat,

    #[error("invalid passphrase or authentication tag mismatch")]
    AuthenticationFailed,

    #[error("page {page_id} failed integrity or AAD verification (tampered or reordered)")]
    TamperedPage { page_id: u64 },

    #[error("merkle root mismatch: vault contents may have been rolled back or modified")]
    MerkleMismatch,

    #[error("vault is locked")]
    Locked,

    #[error("key derivation failed: {0}")]
    KeyDerivation(String),

    #[error("post-quantum hybrid KEM operation failed")]
    KemFailed,

    #[error("page index {page_id} out of bounds")]
    PageOutOfBounds { page_id: u64 },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
