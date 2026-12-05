use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("vault error: {0}")]
    Vault(#[from] opensearch_vault::VaultError),

    #[error("serialization error: {0}")]
    Serialization(#[from] bincode::Error),

    #[error("vector dimension mismatch: expected {expected}, got {actual}")]
    DimensionMismatch { expected: usize, actual: usize },

    #[error("corrupt AI vector index header")]
    CorruptHeader,
}
