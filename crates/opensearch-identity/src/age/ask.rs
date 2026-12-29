//! A website's question about age: OpenID for Verifiable Presentations 1.0, in the narrow form
//! the profile allows.

use std::collections::HashMap;

use ciborium::Value;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::proof::{age_in, encode};
use super::{AgeError, PROOF_OF_AGE};

const MAX_LINK: usize = 20_000;

/// A question that asks for nothing but age.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgeQuestion {
    /// Where the answer goes, always over https.
    pub answer_to: String,
    client_id: String,
    nonce: String,
    state: Option<String>,
    /// The name the question gives each document it wants, with the ages wanted in it.
    wanted: Vec<(String, Vec<u8>)>,
}

#[derive(Deserialize)]
struct Dcql {
    credentials: Vec<Wanted>,
}

#[derive(Deserialize)]
struct Wanted {
    id: String,
    format: String,
    meta: Meta,
    #[serde(default)]
    claims: Vec<Claim>,
}

#[derive(Deserialize)]
struct Meta {
    doctype_value: String,
}

#[derive(Deserialize)]
struct Claim {
    path: Vec<serde_json::Value>,
}

impl AgeQuestion {
    pub fn is_link(link: &str) -> bool {
        link.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("av://")) && link.contains("response_type=")
    }

    /// Reads an `av://` link.
    pub fn read(link: &str) -> Result<Self, AgeError> {
        if !Self::is_link(link) || link.len() > MAX_LINK {
            return Err(AgeError::NotAge);
        }
        let (_, query) = link.split_once('?').ok_or(AgeError::NotAge)?;
        let mut fields = HashMap::new();
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            // Two answers to one question would leave it open which was checked.
            if fields.insert(name.into_owned(), value.into_owned()).is_some() {
                return Err(AgeError::Invalid);
            }
        }
        let mut take = |name: &str| fields.remove(name).filter(|v| !v.is_empty());
        if take("response_type").as_deref() != Some("vp_token") || take("response_mode").as_deref() != Some("direct_post") {
            return Err(AgeError::Invalid);
        }
        let answer_to = take("response_uri").ok_or(AgeError::Invalid)?;
        let client_id = take("client_id").ok_or(AgeError::Invalid)?;
        // The client is known only by where the answer goes, so nobody can pose as another.
        if client_id.strip_prefix("redirect_uri:") != Some(&answer_to) {
            return Err(AgeError::Invalid);
        }
        let address = url::Url::parse(&answer_to).map_err(|_| AgeError::Invalid)?;
        if address.scheme() != "https" || address.host().is_none() {
            return Err(AgeError::Invalid);
        }
        let query: Dcql = serde_json::from_str(&take("dcql_query").ok_or(AgeError::Invalid)?).map_err(|_| AgeError::Invalid)?;
        let wanted = query.credentials.into_iter().map(wanted).collect::<Result<Vec<_>, _>>()?;
        if wanted.is_empty() {
            return Err(AgeError::Invalid);
        }
        // One proof answers one request, and showing two at once would tie them together.
        if wanted.len() > 1 {
            return Err(AgeError::AsksForMore);
        }
        Ok(Self { answer_to, client_id, nonce: take("nonce").ok_or(AgeError::Invalid)?, state: take("state"), wanted })
    }

    /// The ages it wants to know the user has reached.
    pub fn ages(&self) -> impl Iterator<Item = u8> + '_ {
        self.wanted.iter().flat_map(|(_, ages)| ages.iter().copied())
    }

    /// The host that receives the answer.
    pub fn host(&self) -> String {
        url::Url::parse(&self.answer_to).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
    }

    /// Ties the answer to this one question, so that it is worth nothing anywhere else.
    pub(super) fn transcript(&self) -> Value {
        let info = encode(&Value::Array(vec![
            Value::from(self.client_id.as_str()),
            Value::from(self.nonce.as_str()),
            // The answer is not encrypted to a key of the website, only by https.
            Value::Null,
            Value::from(self.answer_to.as_str()),
        ]));
        let handover = Value::Array(vec![
            Value::from("OpenID4VPHandover"),
            Value::Bytes(Sha256::digest(info).to_vec()),
        ]);
        Value::Array(vec![Value::Null, Value::Null, handover])
    }

    pub(super) fn form(&self, response: &str) -> String {
        let token: serde_json::Map<String, serde_json::Value> =
            self.wanted.iter().map(|(id, _)| (id.clone(), serde_json::json!([response]))).collect();
        self.with_state(&[("vp_token", &serde_json::Value::from(token).to_string())])
    }

    /// What to send when the user says no.
    pub fn refusal(&self) -> String {
        self.with_state(&[("error", "access_denied")])
    }

    fn with_state(&self, fields: &[(&str, &str)]) -> String {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.extend_pairs(fields);
        if let Some(state) = &self.state {
            form.append_pair("state", state);
        }
        form.finish()
    }
}

fn wanted(wanted: Wanted) -> Result<(String, Vec<u8>), AgeError> {
    if wanted.format != "mso_mdoc" || wanted.meta.doctype_value != PROOF_OF_AGE {
        return Err(AgeError::AsksForMore);
    }
    let ages = wanted
        .claims
        .iter()
        .map(|claim| match claim.path.as_slice() {
            [space, name] if space == PROOF_OF_AGE => name.as_str().and_then(age_in),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>()
        .ok_or(AgeError::AsksForMore)?;
    if ages.is_empty() {
        return Err(AgeError::Invalid);
    }
    Ok((wanted.id, ages))
}
