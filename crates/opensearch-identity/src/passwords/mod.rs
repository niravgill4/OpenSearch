//! Saved logins: storage, matching to pages, health checks, generators,
//! one-time codes and the form-filling script.

mod fill;
mod generate;
mod totp;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::site::Site;
use crate::{Error, Result, Secret};

pub use fill::{fill_script, fill_script_for};
pub use generate::{generate_passphrase, generate_password, GeneratorOptions};
pub use totp::{Totp, TotpAlgorithm};

pub const MAX_LOGINS: usize = 100_000;

/// One saved login. Times are Unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    pub id: String,
    /// URL or host name where the login belongs.
    pub site: String,
    pub username: String,
    pub password: Secret,
    pub notes: Secret,
    /// Base32 key or `otpauth://` URI.
    pub totp: Option<Secret>,
    pub created: u64,
    pub updated: u64,
    pub used: u64,
}

impl Login {
    /// The one-time code at `now`, if this login has a readable TOTP key.
    pub fn totp_code(&self, now: u64) -> Option<String> {
        let totp = Totp::parse(self.totp.as_ref()?.expose()).ok()?;
        Some(totp.code(now))
    }

    fn check(&self) -> Result<()> {
        let fields = [
            ("site", self.site.len(), 2048),
            ("username", self.username.len(), 512),
            ("password", self.password.expose().len(), 4096),
            ("notes", self.notes.expose().len(), 32 * 1024),
            (
                "one-time code key",
                self.totp.as_ref().map_or(0, |t| t.expose().len()),
                2048,
            ),
        ];
        if let Some((name, ..)) = fields.iter().find(|(_, len, max)| len > max) {
            return Err(Error::TooLarge(name));
        }
        if Site::parse(&self.site).is_none() {
            return Err(Error::Invalid("site"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PasswordStore {
    pub logins: Vec<Login>,
}

impl PasswordStore {
    /// Stores a new login under a fresh id and returns that id.
    pub fn add(&mut self, mut login: Login, now: u64) -> Result<String> {
        login.check()?;
        if self.logins.len() >= MAX_LOGINS {
            return Err(Error::TooLarge("password store"));
        }
        login.id = crate::random_id();
        login.created = if login.created == 0 {
            now
        } else {
            login.created
        };
        login.updated = now;
        let id = login.id.clone();
        self.logins.push(login);
        Ok(id)
    }

    /// Replaces the login with the same id, keeping its creation and use times.
    pub fn update(&mut self, mut login: Login, now: u64) -> Result<()> {
        login.check()?;
        let slot = self.logins.iter_mut().find(|l| l.id == login.id);
        let slot = slot.ok_or(Error::NotFound)?;
        login.created = slot.created;
        login.used = slot.used;
        login.updated = now;
        *slot = login;
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> bool {
        let before = self.logins.len();
        self.logins.retain(|l| l.id != id);
        self.logins.len() != before
    }

    pub fn get(&self, id: &str) -> Option<&Login> {
        self.logins.iter().find(|l| l.id == id)
    }

    pub fn mark_used(&mut self, id: &str, now: u64) -> bool {
        let login = self.logins.iter_mut().find(|l| l.id == id);
        login.map(|l| l.used = now).is_some()
    }

    /// Adds imported logins, skipping invalid ones and exact repeats
    /// (same site, username and password). Returns how many were added.
    pub fn import(&mut self, logins: Vec<Login>, now: u64) -> usize {
        let key = |l: &Login| {
            let mut hasher = blake3::Hasher::new();
            for part in [&l.site, &l.username, l.password.expose()] {
                hasher.update(&(part.len() as u64).to_le_bytes());
                hasher.update(part.as_bytes());
            }
            *hasher.finalize().as_bytes()
        };
        let mut seen: std::collections::HashSet<_> = self.logins.iter().map(key).collect();
        let mut added = 0;
        for login in logins {
            if seen.insert(key(&login)) && self.add(login, now).is_ok() {
                added += 1;
            }
        }
        added
    }

    /// Case-insensitive search of site, username and notes.
    pub fn search(&self, query: &str) -> Vec<&Login> {
        let query = query.to_lowercase();
        let hit = |text: &str| text.to_lowercase().contains(&query);
        self.logins
            .iter()
            .filter(|l| hit(&l.site) || hit(&l.username) || hit(l.notes.expose()))
            .collect()
    }

    /// Logins that may be offered on `page_url`: https pages only, same port,
    /// same host or same registrable domain. Exact host comes first, then the
    /// bare domain, then sibling hosts; recently used before older.
    pub fn matches_for(&self, page_url: &str) -> Vec<&Login> {
        let Some(page) = secure_page(page_url) else {
            return Vec::new();
        };
        let mut found: Vec<(u8, &Login)> = self
            .logins
            .iter()
            .filter_map(|l| Some((match_rank(&Site::parse(&l.site)?, &page)?, l)))
            .collect();
        found.sort_by_key(|(rank, l)| (*rank, std::cmp::Reverse(l.used)));
        found.into_iter().map(|(_, l)| l).collect()
    }

    /// Logins whose password is easy to guess. A heuristic, not a breach check.
    pub fn weak(&self) -> Vec<&Login> {
        self.logins.iter().filter(|l| is_weak(l)).collect()
    }

    /// Groups of logins that share one password.
    pub fn reused(&self) -> Vec<Vec<&Login>> {
        let mut groups: BTreeMap<[u8; 32], Vec<&Login>> = BTreeMap::new();
        for login in self.logins.iter().filter(|l| !l.password.is_empty()) {
            let hash = blake3::hash(login.password.expose().as_bytes());
            groups.entry(hash.into()).or_default().push(login);
        }
        groups.into_values().filter(|g| g.len() > 1).collect()
    }
}

/// The page, only if a password may be filled into it at all.
fn secure_page(page_url: &str) -> Option<Site> {
    if !page_url.contains("://") {
        return None;
    }
    Site::parse(page_url).filter(|page| page.scheme == "https")
}

fn match_rank(saved: &Site, page: &Site) -> Option<u8> {
    if saved.port != page.port {
        return None;
    }
    if saved.host == page.host {
        return Some(0);
    }
    let domain = page.domain.as_ref()?;
    if saved.domain.as_ref() != Some(domain) {
        return None;
    }
    Some(if &saved.host == domain { 1 } else { 2 })
}

const COMMON: [&str; 16] = [
    "password",
    "123456",
    "12345678",
    "123456789",
    "1234567890",
    "qwerty",
    "qwerty123",
    "letmein",
    "iloveyou",
    "admin",
    "welcome",
    "monkey",
    "dragon",
    "abc123",
    "football",
    "password1",
];

fn is_weak(login: &Login) -> bool {
    let password = login.password.expose();
    if password.is_empty() {
        return false;
    }
    let lower = zeroize::Zeroizing::new(password.to_lowercase());
    let user = login.username.to_lowercase();
    let core = lower.trim_end_matches(|c: char| c.is_ascii_digit() || c == '!');
    if COMMON.contains(&lower.as_str()) || COMMON.contains(&core) {
        return true;
    }
    if user.len() >= 4 && lower.contains(&user) {
        return true;
    }
    let mut distinct: Vec<char> = password.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    let length = password.chars().count();
    let classes = [
        password.chars().any(|c| c.is_ascii_lowercase()),
        password.chars().any(|c| c.is_ascii_uppercase()),
        password.chars().any(|c| c.is_ascii_digit()),
        password.chars().any(|c| !c.is_ascii_alphanumeric()),
    ]
    .iter()
    .filter(|present| **present)
    .count();
    length < 10 || distinct.len() < 5 || (length < 16 && classes < 2)
}
