//! Email aliases: a fresh address per site, so a leak or spam names its source.
//!
//! This module only builds requests and reads responses; the app does the HTTP.
//! The formats follow the services' published source and documentation and have
//! **not been verified against the live services**.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::site::Site;
use crate::{Error, Result, Secret};

const MAX_RESPONSE: usize = 64 * 1024;
const MAX_ADDRESS: usize = 254;
const MAX_LOCAL_PART: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AliasService {
    #[default]
    PlusAddress,
    AddyIo,
    SimpleLogin,
}

/// An HTTP request for the app to send. The API key sits in a redacted header.
#[derive(Debug, Clone)]
pub struct AliasRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, Secret)>,
    pub body: String,
}

/// An alias created by a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAlias {
    pub email: String,
    pub remote_id: String,
    pub active: bool,
}

fn request(url: String, auth: (&'static str, Secret), body: Value) -> Result<AliasRequest> {
    let key = auth.1.expose();
    if key.ends_with(' ') || !key.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err(Error::Invalid("API key"));
    }
    Ok(AliasRequest {
        method: "POST",
        url,
        headers: vec![
            auth,
            ("Content-Type", Secret::new("application/json")),
            ("Accept", Secret::new("application/json")),
            ("X-Requested-With", Secret::new("XMLHttpRequest")),
        ],
        body: body.to_string(),
    })
}

fn site_name(page_url: &str) -> Result<String> {
    Site::parse(page_url)
        .map(|site| site.name().to_owned())
        .ok_or(Error::Invalid("page address"))
}

/// addy.io: `domain` is the alias domain from the user's account, such as
/// `anonaddy.me`. The site's name goes in the description.
pub fn addy_create(api_key: &Secret, domain: &str, page_url: &str) -> Result<AliasRequest> {
    if api_key.is_empty() {
        return Err(Error::Invalid("API key"));
    }
    if domain.is_empty() || domain.len() > MAX_ADDRESS {
        return Err(Error::Invalid("alias domain"));
    }
    let description: String = site_name(page_url)?.chars().take(200).collect();
    let body = json!({
        "domain": domain,
        "description": description,
        "format": "random_characters",
    });
    let bearer = Secret::new(format!("Bearer {}", api_key.expose()));
    let url = "https://app.addy.io/api/v1/aliases".to_owned();
    request(url, ("Authorization", bearer), body)
}

/// SimpleLogin: a random alias, with the site's name as hostname and note.
pub fn simplelogin_create(api_key: &Secret, page_url: &str) -> Result<AliasRequest> {
    if api_key.is_empty() {
        return Err(Error::Invalid("API key"));
    }
    let site = site_name(page_url)?;
    let mut url = Url::parse("https://app.simplelogin.io/api/alias/random/new")
        .expect("the address is constant");
    url.query_pairs_mut().append_pair("hostname", &site);
    let body = json!({ "note": site });
    request(url.into(), ("Authentication", api_key.clone()), body)
}

fn parse_json(status: u16, body: &[u8]) -> Result<Value> {
    if !(200..300).contains(&status) {
        return Err(Error::Service(status));
    }
    if body.len() > MAX_RESPONSE {
        return Err(Error::TooLarge("service response"));
    }
    serde_json::from_slice(body).map_err(|_| Error::Invalid("service response"))
}

fn new_alias(email: &Value, id: &Value, active: &Value) -> Result<NewAlias> {
    let invalid = Error::Invalid("service response");
    let email = email.as_str().filter(|e| is_address(e));
    let remote_id = match id {
        Value::String(text) if text.len() <= 64 => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return Err(invalid),
    };
    Ok(NewAlias {
        email: email.ok_or(invalid)?.to_owned(),
        remote_id,
        active: active.as_bool().unwrap_or(true),
    })
}

pub fn parse_addy_response(status: u16, body: &[u8]) -> Result<NewAlias> {
    let document = parse_json(status, body)?;
    let data = &document["data"];
    new_alias(&data["email"], &data["id"], &data["active"])
}

pub fn parse_simplelogin_response(status: u16, body: &[u8]) -> Result<NewAlias> {
    let document = parse_json(status, body)?;
    let email = match &document["email"] {
        Value::Null => &document["alias"],
        email => email,
    };
    new_alias(email, &document["id"], &document["enabled"])
}

fn is_address(text: &str) -> bool {
    let clean = !text
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || "<>\"(),;:\\".contains(c));
    let parts = text.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty() && domain.contains('.') && !domain.contains('@')
    });
    clean && parts && text.len() <= MAX_ADDRESS
}

/// `you+example.com@host` for providers that deliver plus addresses, replacing
/// any tag already there. Anyone can strip the tag, so this hides nothing.
pub fn plus_address(email: &str, page_url: &str) -> Result<String> {
    let email = email.trim();
    let invalid = Error::Invalid("email address");
    if !is_address(email) {
        return Err(invalid);
    }
    let (local, domain) = email.split_once('@').ok_or(invalid.clone())?;
    let base = local.split('+').next().unwrap_or_default();
    let room = MAX_LOCAL_PART.saturating_sub(base.len() + 1);
    let tag: String = site_name(page_url)?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        .take(room)
        .collect();
    let tag = tag.trim_matches('.');
    if base.is_empty() || tag.is_empty() {
        return Err(invalid);
    }
    Ok(format!("{base}+{tag}@{domain}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AliasRecord {
    pub alias: String,
    /// Registrable domain of the site that was given the alias.
    pub site: String,
    pub service: AliasService,
    pub created: u64,
}

/// Which address was given to which site.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AliasBook {
    pub records: Vec<AliasRecord>,
}

impl AliasBook {
    pub fn record(
        &mut self,
        alias: &str,
        page_url: &str,
        service: AliasService,
        now: u64,
    ) -> Result<()> {
        if !is_address(alias) {
            return Err(Error::Invalid("email address"));
        }
        let site = site_name(page_url)?;
        let known = self
            .records
            .iter()
            .any(|r| r.alias == alias && r.site == site);
        if !known {
            if self.records.len() >= 100_000 {
                return Err(Error::TooLarge("alias book"));
            }
            self.records.push(AliasRecord {
                alias: alias.to_owned(),
                site,
                service,
                created: now,
            });
        }
        Ok(())
    }

    /// Aliases already used at this site.
    pub fn for_site(&self, page_url: &str) -> Vec<&AliasRecord> {
        let Ok(site) = site_name(page_url) else {
            return Vec::new();
        };
        self.records.iter().filter(|r| r.site == site).collect()
    }

    /// Sites that were given this alias: where a leaked address came from.
    pub fn sites_for(&self, alias: &str) -> Vec<&str> {
        self.records
            .iter()
            .filter(|r| r.alias.eq_ignore_ascii_case(alias))
            .map(|r| r.site.as_str())
            .collect()
    }

    pub fn remove(&mut self, alias: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.alias != alias);
        self.records.len() != before
    }
}
