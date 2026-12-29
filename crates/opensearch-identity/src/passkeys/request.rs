//! What a website asks for. Everything here was written by the website, except the origin.

use data_encoding::BASE64URL_NOPAD as B64;
use serde::Deserialize;

use crate::site::registrable_domain;

const MAX_REQUEST: usize = 100_000;
const MAX_LIST: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Create,
    SignIn,
}

/// A request as the page sent it.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
pub struct Request {
    /// Which of the page's requests this is.
    pub number: u32,
    kind: String,
    challenge: String,
    rp_id: Option<String>,
    rp_name: String,
    user_id: String,
    user_name: String,
    algorithms: Vec<i64>,
    allowed: Vec<String>,
    excluded: Vec<String>,
    verification: String,
    attachment: String,
    quiet: bool,
}

/// A request that has been found to be one this website may make.
#[derive(Debug, Clone)]
pub struct Asked {
    pub number: u32,
    pub kind: Kind,
    pub origin: String,
    pub rp_id: String,
    pub rp_name: String,
    pub user_id: String,
    pub user_name: String,
    pub allowed: Vec<String>,
    pub excluded: Vec<String>,
    /// The website will not accept an answer without proof of who is there.
    pub must_verify: bool,
    /// The page only wants to offer passkeys, if there are any, while a form is filled in.
    pub quiet: bool,
    challenge: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The page took it back, by its number.
    Withdrawn(u32),
    /// Something this browser leaves to the system.
    System(u32),
    /// The website may not ask for this. The name of a DOMException.
    Forbidden(u32, &'static str),
    Unreadable,
}

impl Request {
    pub fn read(message: &str) -> Option<Self> {
        (message.len() <= MAX_REQUEST).then(|| serde_json::from_str(message).ok()).flatten()
    }

    /// Checks the request against the page that made it, whose address comes from the browser.
    pub fn check(self, page: &str) -> Result<Asked, Refusal> {
        let number = self.number;
        let kind = match self.kind.as_str() {
            "create" => Kind::Create,
            "get" => Kind::SignIn,
            "withdraw" => return Err(Refusal::Withdrawn(number)),
            _ => return Err(Refusal::Unreadable),
        };
        let page = url::Url::parse(page).map_err(|_| Refusal::Unreadable)?;
        let Some(url::Host::Domain(host)) = page.host() else {
            return Err(Refusal::Forbidden(number, "SecurityError"));
        };
        if page.scheme() != "https" {
            return Err(Refusal::Forbidden(number, "SecurityError"));
        }
        let rp_id = self.rp_id.filter(|id| !id.is_empty()).unwrap_or_else(|| host.to_string());
        // A site may ask for its parent domain, but not for one that others share, like co.uk.
        let above = host.strip_suffix(&rp_id).is_some_and(|rest| rest.ends_with('.'));
        if rp_id != host && !(above && registrable_domain(&rp_id).is_some()) {
            return Err(Refusal::Forbidden(number, "SecurityError"));
        }
        let binary = |text: &str| B64.decode(text.as_bytes()).is_ok();
        let lists_fit = self.allowed.len() <= MAX_LIST && self.excluded.len() <= MAX_LIST;
        if !binary(&self.challenge) || self.challenge.is_empty() || !lists_fit {
            return Err(Refusal::Forbidden(number, "TypeError"));
        }
        if kind == Kind::Create {
            let user_id = B64.decode(self.user_id.as_bytes()).unwrap_or_default();
            if !(1..=64).contains(&user_id.len()) {
                return Err(Refusal::Forbidden(number, "TypeError"));
            }
            // ES256 is the only kind made here. Security keys have to be asked for.
            const ES256: i64 = -7;
            let other_kind = !self.algorithms.is_empty() && !self.algorithms.contains(&ES256);
            if other_kind || self.attachment == "cross-platform" {
                return Err(Refusal::System(number));
            }
        }
        Ok(Asked {
            number,
            kind,
            origin: page.origin().ascii_serialization(),
            rp_name: short(&self.rp_name),
            rp_id,
            user_id: self.user_id,
            user_name: short(&self.user_name),
            allowed: self.allowed,
            excluded: self.excluded,
            must_verify: self.verification == "required",
            quiet: self.quiet,
            challenge: self.challenge,
        })
    }
}

/// `text` as it may be shown to the user: one line, not long, with nothing invisible in it.
fn short(text: &str) -> String {
    let hidden = |c: &char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    text.chars().filter(|c| !hidden(c)).take(64).collect::<String>().trim().to_string()
}

impl Asked {
    /// What is signed about the request. The order of the fields is part of the standard.
    pub(super) fn client_data(&self, kind: &str) -> String {
        format!(
            r#"{{"type":"{kind}","challenge":"{}","origin":{},"crossOrigin":false}}"#,
            self.challenge,
            serde_json::json!(self.origin),
        )
    }
}
