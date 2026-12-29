/// Errors of this crate. No variant carries input text, so none can leak a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("{0} is too large")]
    TooLarge(&'static str),
    #[error("invalid {0}")]
    Invalid(&'static str),
    #[error("not found")]
    NotFound,
    #[error("{0} failed authentication: wrong key or altered data")]
    Authentication(&'static str),
    #[error("checksum mismatch: check what was typed")]
    Checksum,
    #[error("share number {position} in the list has a typo or is not a share")]
    BadShare { position: usize },
    #[error("these shares come from different recovery sets")]
    MixedShares,
    #[error("the same share was entered twice")]
    DuplicateShare,
    #[error("not enough shares: need {need}, have {have}")]
    NotEnoughShares { need: u8, have: usize },
    #[error("pairing failed: wrong code or interference")]
    Pairing,
    #[error("the transfer was cut off or altered")]
    Transfer,
    #[error("the other device stopped responding")]
    Timeout,
    #[error("the alias service answered with status {0}")]
    Service(u16),
    #[error("could not read the browser database")]
    Database,
    #[error("I/O error: {0}")]
    Io(std::io::ErrorKind),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error.kind())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Error::Database
    }
}
