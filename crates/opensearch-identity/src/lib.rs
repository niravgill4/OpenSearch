//! Identity features for OpenSearch: saved logins, import from other browsers,
//! account recovery, passphrase sealing, nearby transfer, sync and email aliases.
//!
//! Nothing here talks to the internet. [`nearby`] works over a stream the caller
//! opens, and [`aliases`] only builds requests for the caller to send.
//! Persistent types are plain serde structs meant to live inside the encrypted
//! vault; their secret fields are plain text once serialized.

mod aead;
pub mod age;
pub mod aliases;
pub mod bookmarks;
mod codec;
mod error;
pub mod import;
pub mod nearby;
pub mod passkeys;
pub mod passwords;
pub mod recovery;
pub mod sealed;
mod secret;
mod site;
pub mod sync;

pub use error::{Error, Result};
pub use secret::{Secret, SecretBytes};
pub use site::registrable_domain;

/// A random 128-bit identifier in hex, unique across devices.
fn random_id() -> String {
    let bytes: [u8; 16] = rand::random();
    data_encoding::HEXLOWER.encode(&bytes)
}
