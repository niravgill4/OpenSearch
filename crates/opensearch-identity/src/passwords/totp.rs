//! Time-based one-time codes (RFC 6238).

use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use url::Url;
use zeroize::Zeroizing;

use crate::{Error, Result, SecretBytes};

const MAX_KEY: usize = 128;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TotpAlgorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Debug, Clone)]
pub struct Totp {
    key: SecretBytes,
    digits: u32,
    period: u64,
    algorithm: TotpAlgorithm,
}

fn invalid() -> Error {
    Error::Invalid("one-time code key")
}

impl Totp {
    pub fn new(
        key: SecretBytes,
        digits: u32,
        period: u64,
        algorithm: TotpAlgorithm,
    ) -> Result<Self> {
        let key_ok = (1..=MAX_KEY).contains(&key.expose().len());
        if !key_ok || !(6..=8).contains(&digits) || !(1..=300).contains(&period) {
            return Err(invalid());
        }
        Ok(Totp {
            key,
            digits,
            period,
            algorithm,
        })
    }

    /// Accepts a base32 key as sites display it, or an `otpauth://totp/` URI.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.len() > 2048 {
            return Err(invalid());
        }
        if !text.to_ascii_lowercase().starts_with("otpauth://") {
            return Totp::new(decode_key(text)?, 6, 30, TotpAlgorithm::Sha1);
        }
        let uri = Url::parse(text).map_err(|_| invalid())?;
        if !uri
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("totp"))
        {
            return Err(invalid());
        }
        let (mut key, mut digits, mut period) = (None, 6, 30);
        let mut algorithm = TotpAlgorithm::Sha1;
        for (name, value) in uri.query_pairs() {
            match name.as_ref() {
                "secret" => key = Some(decode_key(&value)?),
                "digits" => digits = value.parse().map_err(|_| invalid())?,
                "period" => period = value.parse().map_err(|_| invalid())?,
                "algorithm" => algorithm = parse_algorithm(&value)?,
                _ => {}
            }
        }
        Totp::new(key.ok_or_else(invalid)?, digits, period, algorithm)
    }

    /// The code valid at `unix_time` seconds.
    pub fn code(&self, unix_time: u64) -> String {
        let counter = (unix_time / self.period).to_be_bytes();
        let key = self.key.expose();
        let tag = Zeroizing::new(match self.algorithm {
            TotpAlgorithm::Sha1 => sign::<Hmac<sha1::Sha1>>(key, &counter),
            TotpAlgorithm::Sha256 => sign::<Hmac<sha2::Sha256>>(key, &counter),
            TotpAlgorithm::Sha512 => sign::<Hmac<sha2::Sha512>>(key, &counter),
        });
        // Dynamic truncation, RFC 4226 section 5.3.
        let offset = usize::from(tag[tag.len() - 1] & 0x0f);
        let word = [
            tag[offset],
            tag[offset + 1],
            tag[offset + 2],
            tag[offset + 3],
        ];
        let number = u32::from_be_bytes(word) & 0x7fff_ffff;
        let width = self.digits as usize;
        format!("{:0width$}", number % 10u32.pow(self.digits))
    }

    /// Seconds until the code at `unix_time` changes.
    pub fn seconds_left(&self, unix_time: u64) -> u64 {
        self.period - unix_time % self.period
    }
}

fn sign<M: Mac + hmac::digest::KeyInit>(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <M as Mac>::new_from_slice(key).expect("HMAC takes keys of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn decode_key(text: &str) -> Result<SecretBytes> {
    let clean: Zeroizing<String> = Zeroizing::new(
        text.chars()
            .filter(|c| !matches!(c, ' ' | '-' | '='))
            .map(|c| c.to_ascii_uppercase())
            .collect(),
    );
    let bytes = BASE32_NOPAD
        .decode(clean.as_bytes())
        .map_err(|_| invalid())?;
    Ok(SecretBytes::new(bytes))
}

fn parse_algorithm(name: &str) -> Result<TotpAlgorithm> {
    match name.to_ascii_uppercase().as_str() {
        "SHA1" => Ok(TotpAlgorithm::Sha1),
        "SHA256" => Ok(TotpAlgorithm::Sha256),
        "SHA512" => Ok(TotpAlgorithm::Sha512),
        _ => Err(invalid()),
    }
}
