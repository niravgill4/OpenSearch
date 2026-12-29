//! Printable codes: Crockford base32 of `payload || BLAKE3(payload)[..4]`, in
//! groups of five. The checksum catches typos; it is not an authentication tag.

use data_encoding::{Encoding, Specification};
use zeroize::Zeroizing;

use crate::{Error, Result, Secret, SecretBytes};

const CHECKSUM_LEN: usize = 4;
const MAX_CODE_CHARS: usize = 4096;

fn crockford() -> Encoding {
    let mut spec = Specification::new();
    spec.symbols.push_str("0123456789ABCDEFGHJKMNPQRSTVWXYZ");
    spec.translate.from.push_str("abcdefghjkmnpqrstvwxyzOoIiLl");
    spec.translate.to.push_str("ABCDEFGHJKMNPQRSTVWXYZ001111");
    spec.ignore.push_str(" -\t\r\n");
    spec.encoding().expect("the specification is constant")
}

fn checksum(payload: &[u8]) -> [u8; CHECKSUM_LEN] {
    let hash = blake3::derive_key("opensearch-identity printable checksum v1", payload);
    [hash[0], hash[1], hash[2], hash[3]]
}

pub(crate) fn encode(payload: &[u8]) -> Secret {
    let mut data = Zeroizing::new(payload.to_vec());
    data.extend_from_slice(&checksum(payload));
    let symbols = Zeroizing::new(crockford().encode(&data));
    let mut grouped = String::with_capacity(symbols.len() * 6 / 5);
    for (i, symbol) in symbols.chars().enumerate() {
        if i > 0 && i % 5 == 0 {
            grouped.push('-');
        }
        grouped.push(symbol);
    }
    Secret::new(grouped)
}

pub(crate) fn decode(code: &str) -> Result<SecretBytes> {
    if code.len() > MAX_CODE_CHARS {
        return Err(Error::TooLarge("code"));
    }
    let data = Zeroizing::new(
        crockford()
            .decode(code.as_bytes())
            .map_err(|_| Error::Checksum)?,
    );
    let split = data
        .len()
        .checked_sub(CHECKSUM_LEN)
        .ok_or(Error::Checksum)?;
    let (payload, sum) = data.split_at(split);
    if checksum(payload) != sum {
        return Err(Error::Checksum);
    }
    Ok(SecretBytes::new(payload.to_vec()))
}
