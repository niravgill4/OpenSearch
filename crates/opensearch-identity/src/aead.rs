//! XChaCha20-Poly1305 with a random 192-bit nonce, output as `nonce || ciphertext`.
//! The random nonce is long enough that reuse under one key is not a concern.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::rngs::OsRng;
use rand::RngCore;

use crate::{Error, Result, SecretBytes};

const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

/// Appends `nonce || ciphertext` to `header`, which is authenticated as well.
pub(crate) fn seal(key: &[u8; 32], mut header: Vec<u8>, plaintext: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let payload = Payload {
        msg: plaintext,
        aad: &header,
    };
    let ciphertext = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), payload)
        .map_err(|_| Error::TooLarge("plaintext"))?;
    header.extend_from_slice(&nonce);
    header.extend_from_slice(&ciphertext);
    Ok(header)
}

pub(crate) fn open(
    key: &[u8; 32],
    header: &[u8],
    body: &[u8],
    what: &'static str,
) -> Result<SecretBytes> {
    if body.len() < NONCE_LEN + TAG_LEN {
        return Err(Error::Invalid(what));
    }
    let (nonce, ciphertext) = body.split_at(NONCE_LEN);
    let payload = Payload {
        msg: ciphertext,
        aad: header,
    };
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(nonce), payload)
        .map(SecretBytes::new)
        .map_err(|_| Error::Authentication(what))
}
