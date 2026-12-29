//! One proof of age: an ISO 18013-5 document signed by its issuer, and the key it belongs to.

use ciborium::Value;
use data_encoding::BASE64URL_NOPAD as B64;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{AgeError, AgeQuestion, PROOF_OF_AGE};
use crate::Secret;

const MAX_PROOF: usize = 100_000;
/// CBOR's tag for bytes that are themselves CBOR.
const ENCODED: u64 = 24;

#[derive(Clone, Serialize, Deserialize)]
pub struct Proof {
    /// The issuer's document, in base64url.
    document: Secret,
    key: Secret,
    /// Every age the document says the user has reached.
    ages: Vec<u8>,
    valid_from: u64,
    pub valid_until: u64,
}

pub(super) fn encode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).expect("writing to memory cannot fail");
    out
}

fn decode(bytes: &[u8]) -> Result<Value, AgeError> {
    ciborium::de::from_reader_with_recursion_limit(bytes, 16).map_err(|_| AgeError::BadProof)
}

fn wrapped(value: &Value) -> Value {
    Value::Tag(ENCODED, Box::new(Value::Bytes(encode(value))))
}

fn unwrap(value: &Value) -> Result<Value, AgeError> {
    match value {
        Value::Tag(ENCODED, inner) => decode(inner.as_bytes().ok_or(AgeError::BadProof)?),
        _ => Err(AgeError::BadProof),
    }
}

/// The value under `key` in a CBOR map.
fn get<'a>(map: &'a Value, key: &Value) -> Result<&'a Value, AgeError> {
    let entries = map.as_map().ok_or(AgeError::BadProof)?;
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v).ok_or(AgeError::BadProof)
}

fn named<'a>(map: &'a Value, key: &str) -> Result<&'a Value, AgeError> {
    get(map, &Value::from(key))
}

fn time(value: &Value) -> Result<u64, AgeError> {
    let text = match value {
        Value::Tag(0, text) => text.as_text(),
        _ => None,
    };
    parse_time(text.ok_or(AgeError::BadProof)?).ok_or(AgeError::BadProof)
}

/// Reads `2026-12-29T07:00:00Z`, the only form ISO 18013-5 allows.
fn parse_time(text: &str) -> Option<u64> {
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !text.ends_with('Z') || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970, counting years from March so that a leap day ends its year.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day - 1 - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second).ok()
}

/// The age in `age_over_18`.
pub(super) fn age_in(claim: &str) -> Option<u8> {
    claim.strip_prefix("age_over_").filter(|n| n.len() == 2)?.parse().ok()
}

impl Proof {
    /// Checks what an issuer sent for one of `keys` before it is kept. Whether the issuer is one
    /// to be trusted is for the websites to decide.
    pub(super) fn accept(credential: &str, keys: &[SigningKey]) -> Result<Self, AgeError> {
        if credential.len() > MAX_PROOF {
            return Err(AgeError::BadProof);
        }
        let document = decode(&B64.decode(credential.trim_end_matches('=').as_bytes()).map_err(|_| AgeError::BadProof)?)?;
        let signed = named(&document, "issuerAuth")?.as_array().ok_or(AgeError::BadProof)?;
        let statement = unwrap(&decode(signed.get(2).and_then(Value::as_bytes).ok_or(AgeError::BadProof)?)?)?;
        if named(&statement, "docType")?.as_text() != Some(PROOF_OF_AGE)
            || named(&statement, "digestAlgorithm")?.as_text() != Some("SHA-256")
        {
            return Err(AgeError::BadProof);
        }

        let device = named(named(&statement, "deviceKeyInfo")?, "deviceKey")?;
        let coordinate = |n: i64| get(device, &Value::from(n)).ok()?.as_bytes().cloned();
        let key = keys
            .iter()
            .find(|key| {
                let point = key.verifying_key().to_encoded_point(false);
                coordinate(-2).as_deref() == point.x().map(|x| &x[..])
                    && coordinate(-3).as_deref() == point.y().map(|y| &y[..])
            })
            .ok_or(AgeError::BadProof)?;

        let digests = named(named(&statement, "valueDigests")?, PROOF_OF_AGE)?;
        let mut ages = Vec::new();
        for item in items(&document)? {
            let claim = unwrap(item)?;
            if get(digests, named(&claim, "digestID")?)?.as_bytes().map(Vec::as_slice)
                != Some(&Sha256::digest(encode(item))[..])
            {
                return Err(AgeError::BadProof);
            }
            let age = named(&claim, "elementIdentifier")?.as_text().and_then(age_in);
            if let (Some(age), Some(true)) = (age, named(&claim, "elementValue")?.as_bool()) {
                ages.push(age);
            }
        }
        if ages.is_empty() {
            return Err(AgeError::BadProof);
        }
        let validity = named(&statement, "validityInfo")?;
        Ok(Self {
            document: Secret::new(B64.encode(&encode(&document))),
            key: Secret::new(B64.encode(&key.to_bytes())),
            ages,
            valid_from: time(named(validity, "validFrom")?)?,
            valid_until: time(named(validity, "validUntil")?)?,
        })
    }

    pub fn is_valid(&self, now: u64) -> bool {
        // Clocks differ a little.
        self.valid_from <= now + 300 && now < self.valid_until
    }

    pub fn shows(&self, age: u8) -> bool {
        self.ages.contains(&age)
    }

    /// The answer to `question`, as the form to send to it. The proof is used up.
    pub fn answer(self, question: &AgeQuestion) -> Result<String, AgeError> {
        let document = decode(&B64.decode(self.document.expose().as_bytes()).map_err(|_| AgeError::BadProof)?)?;
        let key = B64.decode(self.key.expose().as_bytes()).map_err(|_| AgeError::BadProof)?;
        let key = SigningKey::from_slice(&key).map_err(|_| AgeError::BadProof)?;

        // Only the claims that were asked for are shown.
        let mut shown = Vec::new();
        for item in items(&document)? {
            let claim = unwrap(item)?;
            let age = named(&claim, "elementIdentifier")?.as_text().and_then(age_in);
            if age.is_some_and(|age| question.ages().any(|a| a == age)) {
                shown.push(item.clone());
            }
        }

        let nothing = wrapped(&Value::Map(Vec::new()));
        let authentication = wrapped(&Value::Array(vec![
            Value::from("DeviceAuthentication"),
            question.transcript(),
            Value::from(PROOF_OF_AGE),
            nothing.clone(),
        ]));
        const ES256: i64 = -7;
        let protected = encode(&Value::Map(vec![(Value::from(1), Value::from(ES256))]));
        let to_sign = encode(&Value::Array(vec![
            Value::from("Signature1"),
            Value::Bytes(protected.clone()),
            Value::Bytes(Vec::new()),
            Value::Bytes(encode(&authentication)),
        ]));
        let signature: Signature = key.sign(&to_sign);
        let signature = Value::Array(vec![
            Value::Bytes(protected),
            Value::Map(Vec::new()),
            Value::Null,
            Value::Bytes(signature.to_vec()),
        ]);

        let map = |entries: Vec<(&str, Value)>| Value::Map(entries.into_iter().map(|(k, v)| (Value::from(k), v)).collect());
        let response = map(vec![
            ("version", Value::from("1.0")),
            (
                "documents",
                Value::Array(vec![map(vec![
                    ("docType", Value::from(PROOF_OF_AGE)),
                    (
                        "issuerSigned",
                        map(vec![
                            ("nameSpaces", map(vec![(PROOF_OF_AGE, Value::Array(shown))])),
                            ("issuerAuth", named(&document, "issuerAuth")?.clone()),
                        ]),
                    ),
                    (
                        "deviceSigned",
                        map(vec![("nameSpaces", nothing), ("deviceAuth", map(vec![("deviceSignature", signature)]))]),
                    ),
                ])]),
            ),
            ("status", Value::from(0)),
        ]);
        Ok(question.form(&B64.encode(&encode(&response))))
    }
}

fn items(document: &Value) -> Result<&Vec<Value>, AgeError> {
    named(named(document, "nameSpaces")?, PROOF_OF_AGE)?.as_array().ok_or(AgeError::BadProof)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_ages_are_read() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-29T00:00:10Z"), Some(1_798_502_410));
        assert_eq!(parse_time("2000-02-29T00:00:00Z"), Some(951_782_400));
        assert_eq!(parse_time("2026-12-29T00:00:10+01:00"), None);
        assert_eq!(parse_time("2026-1é"), None);
        assert_eq!((age_in("age_over_18"), age_in("age_over_8"), age_in("birth_date")), (Some(18), None, None));
    }
}
