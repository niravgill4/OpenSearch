//! Getting the vault secret back after a lost passphrase.
//!
//! Printable key: a random 256-bit key, shown as a checksummed Crockford code.
//! [`RecoveryKit`] holds the secret under XChaCha20-Poly1305 with a key derived
//! (BLAKE3) from it.
//!
//! Friends: Shamir sharing over GF(256) by `blahaj` (the fork of `sharks` that
//! fixes RUSTSEC-2024-0398). The shared bytes are `secret || BLAKE3(secret)[..16]`,
//! so a wrong or forged share is noticed after combining. Fewer than the
//! threshold of shares reveal nothing about either part.

use blahaj::{Share, Sharks};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::{aead, codec, Error, Result, Secret, SecretBytes};

const KEY_TAG: u8 = 1;
const SHARE_TAG: u8 = 2;
const SET_ID_LEN: usize = 4;
const DIGEST_LEN: usize = 16;
/// `tag || set id || threshold`, followed by the share's x and y bytes.
const SHARE_HEADER: usize = 1 + SET_ID_LEN + 1;
const KIT_HEADER: &[u8] = b"OSRK\x01";
/// Largest secret or passphrase that can be wrapped.
pub const MAX_SECRET: usize = 1024;

pub struct RecoveryKey(SecretBytes);

impl RecoveryKey {
    pub fn generate() -> Self {
        let mut key = vec![0u8; 32];
        OsRng.fill_bytes(&mut key);
        RecoveryKey(SecretBytes::new(key))
    }

    /// The code to print: 60 characters in groups of five.
    pub fn to_printable(&self) -> Secret {
        let mut payload = Zeroizing::new(vec![KEY_TAG]);
        payload.extend_from_slice(self.0.expose());
        codec::encode(&payload)
    }

    /// Reads a typed code; case, spaces, dashes and O/0, I/L/1 mix-ups are accepted.
    pub fn parse(code: &str) -> Result<Self> {
        let payload = codec::decode(code)?;
        match payload.expose().split_first() {
            Some((&KEY_TAG, key)) if key.len() == 32 => {
                Ok(RecoveryKey(SecretBytes::new(key.to_vec())))
            }
            _ => Err(Error::Invalid("recovery key")),
        }
    }

    fn sealing_key(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(blake3::derive_key(
            "opensearch-identity recovery kit v1",
            self.0.expose(),
        ))
    }
}

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey([redacted])")
    }
}

/// A secret wrapped under a recovery key. Safe to store beside the vault.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecoveryKit {
    pub sealed: Vec<u8>,
}

impl RecoveryKit {
    pub fn seal(secret: &[u8], key: &RecoveryKey) -> Result<Self> {
        check_secret(secret)?;
        let sealed = aead::seal(&key.sealing_key(), KIT_HEADER.to_vec(), secret)?;
        Ok(RecoveryKit { sealed })
    }

    pub fn open(&self, key: &RecoveryKey) -> Result<SecretBytes> {
        let body = self
            .sealed
            .strip_prefix(KIT_HEADER)
            .filter(|body| body.len() <= MAX_SECRET + 40)
            .ok_or(Error::Invalid("recovery kit"))?;
        aead::open(&key.sealing_key(), KIT_HEADER, body, "recovery kit")
    }
}

fn check_secret(secret: &[u8]) -> Result<()> {
    match secret.len() {
        0 => Err(Error::Invalid("secret")),
        n if n > MAX_SECRET => Err(Error::TooLarge("secret")),
        _ => Ok(()),
    }
}

fn digest(secret: &[u8]) -> [u8; DIGEST_LEN] {
    let hash = blake3::derive_key("opensearch-identity shared secret check v1", secret);
    let mut out = [0u8; DIGEST_LEN];
    out.copy_from_slice(&hash[..DIGEST_LEN]);
    out
}

/// Splits `secret` into `shares` printable codes, any `threshold` of which restore it.
pub fn split(secret: &[u8], threshold: u8, shares: u8) -> Result<Vec<Secret>> {
    check_secret(secret)?;
    if threshold < 2 || shares < threshold {
        return Err(Error::Invalid("share threshold"));
    }
    let mut data = Zeroizing::new(secret.to_vec());
    data.extend_from_slice(&digest(secret));
    let mut set_id = [0u8; SET_ID_LEN];
    OsRng.fill_bytes(&mut set_id);

    let codes = Sharks(threshold)
        .dealer(&data)
        .take(usize::from(shares))
        .map(|share| {
            let mut payload = Zeroizing::new(vec![SHARE_TAG]);
            payload.extend_from_slice(&set_id);
            payload.push(threshold);
            payload.extend_from_slice(&Zeroizing::new(Vec::from(&share)));
            codec::encode(&payload)
        })
        .collect();
    Ok(codes)
}

/// What a single share says about itself, to label it or group a pile of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareInfo {
    pub set_id: u32,
    pub threshold: u8,
    pub index: u8,
}

struct ParsedShare {
    info: ShareInfo,
    data: SecretBytes,
}

fn parse_share(code: &str) -> Option<ParsedShare> {
    let payload = codec::decode(code).ok()?;
    let bytes = payload.expose();
    let body_len = bytes.len().checked_sub(SHARE_HEADER)?;
    let valid_len = (2 + DIGEST_LEN..=1 + MAX_SECRET + DIGEST_LEN).contains(&body_len);
    if bytes[0] != SHARE_TAG || !valid_len {
        return None;
    }
    let mut set_id = [0u8; SET_ID_LEN];
    set_id.copy_from_slice(&bytes[1..1 + SET_ID_LEN]);
    let data = &bytes[SHARE_HEADER..];
    let info = ShareInfo {
        set_id: u32::from_be_bytes(set_id),
        threshold: bytes[1 + SET_ID_LEN],
        index: data[0],
    };
    (info.threshold >= 2 && info.index != 0).then(|| ParsedShare {
        info,
        data: SecretBytes::new(data.to_vec()),
    })
}

pub fn share_info(code: &str) -> Result<ShareInfo> {
    parse_share(code)
        .map(|share| share.info)
        .ok_or(Error::BadShare { position: 1 })
}

/// Restores the secret from at least `threshold` shares of one set.
pub fn combine(codes: &[&str]) -> Result<SecretBytes> {
    if codes.len() > 255 {
        return Err(Error::TooLarge("share list"));
    }
    let mut parsed: Vec<ParsedShare> = Vec::with_capacity(codes.len());
    for (i, code) in codes.iter().enumerate() {
        let share = parse_share(code).ok_or(Error::BadShare { position: i + 1 })?;
        if let Some(first) = parsed.first() {
            let same_set = first.info.set_id == share.info.set_id
                && first.info.threshold == share.info.threshold
                && first.data.expose().len() == share.data.expose().len();
            if !same_set {
                return Err(Error::MixedShares);
            }
        }
        if parsed.iter().any(|p| p.info.index == share.info.index) {
            return Err(Error::DuplicateShare);
        }
        parsed.push(share);
    }
    let need = parsed.first().map_or(2, |p| p.info.threshold);
    if parsed.len() < usize::from(need) {
        return Err(Error::NotEnoughShares {
            need,
            have: parsed.len(),
        });
    }
    recover(need, &parsed)
}

fn recover(threshold: u8, parsed: &[ParsedShare]) -> Result<SecretBytes> {
    let failed = Error::Authentication("recovery shares");
    let shares = parsed
        .iter()
        .map(|p| Share::try_from(p.data.expose()).map_err(|_| failed.clone()))
        .collect::<Result<Vec<_>>>()?;
    let data = Zeroizing::new(
        Sharks(threshold)
            .recover(&shares)
            .map_err(|_| failed.clone())?,
    );
    let split = data.len().checked_sub(DIGEST_LEN).ok_or(failed.clone())?;
    let (secret, check) = data.split_at(split);
    if !bool::from(digest(secret).ct_eq(check)) {
        return Err(failed);
    }
    Ok(SecretBytes::new(secret.to_vec()))
}

/// A self-contained page to print: a title, instructions and labelled codes.
/// Every value is HTML-escaped. The result contains the codes in clear text.
pub fn printable_sheet(title: &str, instructions: &str, codes: &[(&str, &Secret)]) -> String {
    let title = escape(title);
    let mut html = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
<title>{title}</title><style>body{{font-family:sans-serif;margin:2em}}\
code{{display:block;font-size:14pt;overflow-wrap:anywhere}}\
section{{border:1px solid #000;padding:1em;margin:1em 0;break-inside:avoid}}</style></head>\n\
<body><h1>{title}</h1><p>{}</p>\n",
        escape(instructions)
    );
    for (label, code) in codes {
        html.push_str(&format!(
            "<section><h2>{}</h2><code>{}</code></section>\n",
            escape(label),
            escape(code.expose())
        ));
    }
    html.push_str("</body></html>\n");
    html
}

fn escape(text: &str) -> std::borrow::Cow<'_, str> {
    html_escape::encode_safe(text)
}
