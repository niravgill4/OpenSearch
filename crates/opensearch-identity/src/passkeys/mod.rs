//! Passkeys kept with everything else private, instead of in the operating system.
//!
//! This is the authenticator half of WebAuthn. The browser says which website is asking, from
//! what it knows itself, and [`Request::check`] refuses any other site's passkeys.

mod request;

use data_encoding::BASE64URL_NOPAD as B64;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{DerSignature, SigningKey};
use p256::pkcs8::EncodePublicKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::Secret;

pub use request::{Asked, Kind, Refusal, Request};

/// Runs in every website before its own scripts, and sends what they ask for passkeys here.
/// `name` is what the browser calls to answer, different in every run.
pub fn page_script(name: &str) -> String {
    include_str!("page.js").replace("__NAME__", name)
}

/// Answers request `id` in the page, but only if it is still a page of `origin`.
pub fn answer_script(name: &str, origin: &str, id: u32, answer: &Answer) -> String {
    let answer = match answer {
        Answer::Done(value) => json!({ "done": value }),
        Answer::System => json!({ "system": true }),
        Answer::Refused(error) => json!({ "error": error }),
    };
    format!("location.origin === {} && window.{name} && window.{name}({id}, {answer})", json!(origin))
}

pub enum Answer {
    Done(Value),
    /// Let Windows, a phone or a security key do it.
    System,
    /// The name of a DOMException.
    Refused(&'static str),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Passkey {
    /// The credential's id, in base64url like the other binary fields.
    pub id: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_id: String,
    pub user_name: String,
    pub key: Secret,
    pub created: u64,
    #[serde(default)]
    pub last_used: u64,
}

/// What is true at the moment of signing.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    pub now: u64,
    /// The user has just proved who they are, rather than only agreed.
    pub verified: bool,
    /// The passkey is copied to the user's other devices.
    pub copied: bool,
}

impl Moment {
    fn flags(&self) -> u8 {
        const PRESENT: u8 = 0x01;
        const VERIFIED: u8 = 0x04;
        const MAY_BE_COPIED: u8 = 0x08;
        const COPIED: u8 = 0x10;
        PRESENT
            | MAY_BE_COPIED
            | if self.verified { VERIFIED } else { 0 }
            | if self.copied { COPIED } else { 0 }
    }
}

/// Makes the passkey a website asked for, and the answer to give it.
pub fn create(asked: &Asked, moment: Moment) -> (Passkey, Value) {
    let key = SigningKey::random(&mut rand::rngs::OsRng);
    let id: [u8; 32] = rand::random();
    let point = key.verifying_key().to_encoded_point(false);
    let (x, y) = (point.x().expect("not compressed"), point.y().expect("not compressed"));

    let mut data = authenticator_data(&asked.rp_id, moment.flags() | 0x40);
    data.extend([0; 16]); // No model of authenticator is named.
    data.extend((id.len() as u16).to_be_bytes());
    data.extend(id);
    // The public key as COSE: an elliptic curve key for ES256 on P-256.
    data.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
    data.extend(x);
    data.extend([0x22, 0x58, 0x20]);
    data.extend(y);

    // {"fmt": "none", "attStmt": {}, "authData": …}
    let mut attestation = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
    attestation.push(u8::try_from(data.len()).expect("always 164 bytes"));
    attestation.extend(&data);

    let spki = p256::PublicKey::from(key.verifying_key()).to_public_key_der().expect("a valid key can be encoded");
    let answer = json!({
        "id": B64.encode(&id),
        "clientDataJSON": B64.encode(asked.client_data("webauthn.create").as_bytes()),
        "attestationObject": B64.encode(&attestation),
        "authenticatorData": B64.encode(&data),
        "publicKey": B64.encode(spki.as_bytes()),
        "publicKeyAlgorithm": -7,
        "residentKey": true,
    });
    let passkey = Passkey {
        id: B64.encode(&id),
        rp_id: asked.rp_id.clone(),
        rp_name: asked.rp_name.clone(),
        user_id: asked.user_id.clone(),
        user_name: asked.user_name.clone(),
        key: Secret::new(B64.encode(&key.to_bytes())),
        created: moment.now,
        last_used: 0,
    };
    (passkey, answer)
}

impl Passkey {
    /// Signs in with this passkey, or `None` if its key is damaged.
    pub fn sign(&mut self, asked: &Asked, moment: Moment) -> Option<Value> {
        let key = SigningKey::from_slice(&B64.decode(self.key.expose().as_bytes()).ok()?).ok()?;
        let client_data = asked.client_data("webauthn.get");
        // The counter stays 0, as it must for passkeys that several devices share.
        let data = authenticator_data(&self.rp_id, moment.flags());
        let mut signed = data.clone();
        signed.extend(Sha256::digest(client_data.as_bytes()));
        let signature: DerSignature = key.sign(&signed);
        self.last_used = moment.now;
        Some(json!({
            "id": self.id,
            "clientDataJSON": B64.encode(client_data.as_bytes()),
            "authenticatorData": B64.encode(&data),
            "signature": B64.encode(signature.as_bytes()),
            "userHandle": self.user_id,
        }))
    }
}

fn authenticator_data(rp_id: &str, flags: u8) -> Vec<u8> {
    let mut data = Sha256::digest(rp_id.as_bytes()).to_vec();
    data.push(flags);
    data.extend([0; 4]);
    data
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PasskeyStore {
    pub passkeys: Vec<Passkey>,
}

impl PasskeyStore {
    /// The passkeys that would answer `asked`, the last used first.
    pub fn matching(&self, asked: &Asked) -> Vec<&Passkey> {
        let mut found: Vec<&Passkey> = self
            .passkeys
            .iter()
            .filter(|p| p.rp_id == asked.rp_id && (asked.allowed.is_empty() || asked.allowed.contains(&p.id)))
            .collect();
        found.sort_by_key(|p| std::cmp::Reverse((p.last_used, p.created)));
        found
    }

    /// Whether the website said that a passkey here must not get a second one beside it.
    pub fn excluded(&self, asked: &Asked) -> bool {
        self.passkeys.iter().any(|p| p.rp_id == asked.rp_id && asked.excluded.contains(&p.id))
    }

    /// Keeps a new passkey. It replaces one for the same account, as the standard asks.
    pub fn add(&mut self, passkey: Passkey) {
        self.passkeys.retain(|p| p.rp_id != passkey.rp_id || p.user_id != passkey.user_id);
        self.passkeys.push(passkey);
    }

    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.passkeys.len();
        self.passkeys.retain(|p| p.id != id);
        self.passkeys.len() < before
    }
}
