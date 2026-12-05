use thiserror::Error;

#[derive(Debug, Error)]
pub enum IndexError {
    #[error("vault error: {0}")]
    Vault(#[from] opensearch_vault::VaultError),

    #[error("serialization error: {0}")]
    Serialization(#[from] bincode::Error),

    #[error("FST error: {0}")]
    Fst(#[from] fst::Error),

    #[error("corrupt index header")]
    CorruptHeader,

    #[error("PIR error: {0}")]
    Pir(String),
}
