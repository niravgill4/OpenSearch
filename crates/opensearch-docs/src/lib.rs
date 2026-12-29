//! Document reading for OpenSearch: file extraction, ZIM archives, a sanitizing
//! reader view, page versions, comparison tables, signed topic packs and saved
//! sites. Pure logic: no network and no UI. Every input is treated as hostile.

pub mod compare;
pub mod files;
mod html;
pub mod maps;
pub mod offline;
pub mod packs;
pub mod reader;
mod text;
pub mod versions;
pub mod zim;

#[derive(Debug, thiserror::Error)]
pub enum DocsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported file type: {0}")]
    UnsupportedType(String),
    #[error("input exceeds the {0} limit")]
    TooLarge(&'static str),
    #[error("malformed input: {0}")]
    Malformed(String),
    #[error("signature verification failed")]
    Signature,
    #[error("no such item")]
    NotFound,
}

impl DocsError {
    pub(crate) fn malformed(reason: impl std::fmt::Display) -> Self {
        Self::Malformed(reason.to_string())
    }
}
