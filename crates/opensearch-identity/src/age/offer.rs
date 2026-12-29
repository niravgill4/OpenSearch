//! Fetching proofs from an issuer: OpenID for Verifiable Credential Issuance 1.0, with the code
//! an issuer hands out after it has checked the user's age. The caller sends the messages.

use data_encoding::BASE64URL_NOPAD as B64;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{AgeError, Proof, PROOF_OF_AGE};
use crate::Secret;

const CODE_GRANT: &str = "urn:ietf:params:oauth:grant-type:pre-authorized_code";
/// How many proofs to ask for, unless the issuer allows fewer.
const BATCH: usize = 30;
const SCHEMES: [&str; 4] = ["av-vci://", "av://", "openid-credential-offer://", "https://"];

/// What an issuer offers.
#[derive(Clone)]
pub struct Offer {
    pub issuer: String,
    code: Secret,
    configurations: Vec<String>,
    /// The issuer also gives the user a short code by another way, to be typed in.
    pub needs_pin: bool,
}

impl Offer {
    pub fn is_link(link: &str) -> bool {
        let start = link.split('?').next().unwrap_or_default().to_ascii_lowercase();
        SCHEMES.iter().any(|s| start.starts_with(s))
            && (link.contains("credential_offer=") || link.contains("credential_offer_uri="))
    }

    /// The offer in the link, or the https address it has to be fetched from.
    pub fn read(link: &str) -> Result<Result<Self, String>, AgeError> {
        if !Self::is_link(link) {
            return Err(AgeError::NotAge);
        }
        let query = link.split_once('?').map(|(_, q)| q).unwrap_or_default();
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            match &*name {
                "credential_offer" => return Self::from_json(&value).map(Ok),
                "credential_offer_uri" => return secure(&value).map(Err),
                _ => {}
            }
        }
        Err(AgeError::NotAge)
    }

    pub fn from_json(text: &str) -> Result<Self, AgeError> {
        #[derive(Deserialize)]
        struct Raw {
            credential_issuer: String,
            credential_configuration_ids: Vec<String>,
            #[serde(default)]
            grants: Value,
        }
        let raw: Raw = serde_json::from_str(text).map_err(|_| AgeError::Invalid)?;
        let grant = &raw.grants[CODE_GRANT];
        // The other way leads through a sign-in page that must know this browser beforehand.
        let code = grant["pre-authorized_code"].as_str().ok_or(AgeError::Unsupported)?;
        Ok(Self {
            issuer: secure(&raw.credential_issuer)?,
            code: Secret::new(code),
            configurations: raw.credential_configuration_ids,
            needs_pin: grant["tx_code"].is_object(),
        })
    }

    /// The form that turns the offer's code into permission to fetch the proofs.
    pub fn token_form(&self, pin: &str) -> String {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", CODE_GRANT).append_pair("pre-authorized_code", self.code.expose());
        if self.needs_pin {
            form.append_pair("tx_code", pin.trim());
        }
        form.finish()
    }

    /// Works out from the issuer's description of itself how to fetch the proofs.
    pub fn plan(&self, about: &Value) -> Result<Issuing, AgeError> {
        if about["credential_issuer"].as_str() != Some(&self.issuer) {
            return Err(AgeError::Invalid);
        }
        let known = &about["credential_configurations_supported"];
        let configuration = self
            .configurations
            .iter()
            .find(|id| known[id.as_str()]["doctype"] == PROOF_OF_AGE && known[id.as_str()]["format"] == "mso_mdoc")
            .ok_or(AgeError::Unsupported)?;
        let limit = about["batch_credential_issuance"]["batch_size"].as_u64().unwrap_or(1).max(1);
        let keys = (0..BATCH.min(limit as usize)).map(|_| SigningKey::random(&mut rand::rngs::OsRng)).collect();
        let place = |name: &str| about[name].as_str().map(secure).transpose();
        Ok(Issuing {
            issuer: self.issuer.clone(),
            configuration: configuration.clone(),
            credential_endpoint: place("credential_endpoint")?.ok_or(AgeError::Invalid)?,
            nonce_endpoint: place("nonce_endpoint")?,
            authorization_server: match about["authorization_servers"][0].as_str() {
                Some(server) => secure(server)?,
                None => self.issuer.clone(),
            },
            keys,
        })
    }
}

fn secure(address: &str) -> Result<String, AgeError> {
    let parsed = url::Url::parse(address).map_err(|_| AgeError::Invalid)?;
    let fine = parsed.scheme() == "https" && parsed.username().is_empty() && parsed.password().is_none();
    fine.then(|| address.to_string()).ok_or(AgeError::Invalid)
}

/// Where a service describes itself: the standard's place, and where older ones put it.
fn well_known(service: &str, name: &str) -> Vec<String> {
    let Ok(url) = url::Url::parse(service) else { return Vec::new() };
    let path = url.path().trim_end_matches('/').to_string();
    let mut standard = url.clone();
    standard.set_path(&format!("/.well-known/{name}{path}"));
    let mut older = url;
    older.set_path(&format!("{path}/.well-known/{name}"));
    let mut both = vec![standard.to_string(), older.to_string()];
    both.dedup();
    both
}

pub fn issuer_metadata_urls(issuer: &str) -> Vec<String> {
    well_known(issuer, "openid-credential-issuer")
}

pub fn authorization_metadata_urls(server: &str) -> Vec<String> {
    let mut all = well_known(server, "oauth-authorization-server");
    all.extend(well_known(server, "openid-configuration"));
    all
}

/// A batch being fetched. Every proof gets a key of its own.
pub struct Issuing {
    pub issuer: String,
    configuration: String,
    pub credential_endpoint: String,
    pub nonce_endpoint: Option<String>,
    pub authorization_server: String,
    keys: Vec<SigningKey>,
}

impl Issuing {
    /// The address that takes [`Offer::token_form`], from the server's description of itself.
    pub fn token_endpoint(about: &Value) -> Result<String, AgeError> {
        secure(about["token_endpoint"].as_str().ok_or(AgeError::Invalid)?)
    }

    /// The request for the proofs, which shows that this browser holds every key.
    pub fn request(&self, nonce: Option<&str>, now: u64) -> String {
        let proofs: Vec<String> = self
            .keys
            .iter()
            .map(|key| {
                let point = key.verifying_key().to_encoded_point(false);
                let coordinate = |c: Option<&p256::FieldBytes>| B64.encode(c.expect("not compressed"));
                let jwk = json!({ "kty": "EC", "crv": "P-256", "x": coordinate(point.x()), "y": coordinate(point.y()) });
                let header = json!({ "typ": "openid4vci-proof+jwt", "alg": "ES256", "jwk": jwk });
                let mut payload = json!({ "aud": self.issuer, "iat": now });
                if let Some(nonce) = nonce {
                    payload["nonce"] = nonce.into();
                }
                let signed = format!("{}.{}", B64.encode(header.to_string().as_bytes()), B64.encode(payload.to_string().as_bytes()));
                let signature: Signature = key.sign(signed.as_bytes());
                format!("{signed}.{}", B64.encode(&signature.to_bytes()))
            })
            .collect();
        json!({ "credential_configuration_id": self.configuration, "proofs": { "jwt": proofs } }).to_string()
    }

    /// The proofs in the issuer's reply.
    pub fn proofs(&self, reply: &Value) -> Result<Vec<Proof>, AgeError> {
        let sent = reply["credentials"].as_array().ok_or(AgeError::Unsupported)?;
        let proofs = sent
            .iter()
            .take(self.keys.len())
            .map(|c| Proof::accept(c["credential"].as_str().ok_or(AgeError::BadProof)?, &self.keys))
            .collect::<Result<Vec<_>, _>>()?;
        if proofs.is_empty() { Err(AgeError::BadProof) } else { Ok(proofs) }
    }
}
