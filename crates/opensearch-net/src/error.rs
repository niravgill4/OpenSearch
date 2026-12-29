use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetError {
    #[error("request blocked by privacy shield: {url}")]
    BlockedByShield { url: String },

    #[error("plaintext DNS is disabled; DoH resolution failed: {0}")]
    DnsFailed(String),

    #[error("HTTP/TLS transport error: {0}")]
    Transport(#[from] reqwest::Error),

    #[error("invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    #[error("download failed: {0}")]
    Download(&'static str),
    #[error("mixnet / oblivious routing error: {0}")]
    Mixnet(String),
}
