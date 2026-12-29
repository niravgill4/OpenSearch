//! Filter list subscriptions. The app downloads them; they are never bundled, because
//! EasyList/EasyPrivacy (GPL-3.0+ or CC BY-SA 3.0+) and uBlock's lists (GPL-3.0) carry
//! their own licences.

use serde::{Deserialize, Serialize};

use crate::text::{clean, truncate};

pub const DAY: u64 = 86_400;
const DEFAULT_EXPIRY: u64 = 4 * DAY;
const MIN_EXPIRY: u64 = 3_600;
const MAX_EXPIRY: u64 = 14 * DAY;
const MAX_LIST_BYTES: usize = 32 * 1024 * 1024;
const MIN_RULES: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListSource {
    pub name: String,
    pub url: String,
    pub enabled: bool,
    /// Zero means never downloaded.
    pub last_updated: u64,
    pub etag: Option<String>,
    /// From the list's `! Expires:` header; zero means the default of four days.
    pub expires_secs: u64,
}

impl ListSource {
    pub fn defaults() -> Vec<ListSource> {
        [
            ("EasyList", "https://easylist.to/easylist/easylist.txt"),
            (
                "EasyPrivacy",
                "https://easylist.to/easylist/easyprivacy.txt",
            ),
            (
                "uBlock filters - Unbreak",
                "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
            ),
            (
                "uBlock filters - Privacy",
                "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
            ),
        ]
        .into_iter()
        .map(|(name, url)| ListSource {
            name: name.into(),
            url: url.into(),
            enabled: true,
            ..ListSource::default()
        })
        .collect()
    }

    pub fn needs_update(&self, now: u64) -> bool {
        let expiry = if self.expires_secs == 0 {
            DEFAULT_EXPIRY
        } else {
            self.expires_secs
        };
        // A clock that moved backwards must not postpone updates indefinitely.
        self.enabled
            && (self.last_updated == 0
                || now < self.last_updated
                || now - self.last_updated >= expiry)
    }

    /// Records a download, only if the text really is a filter list.
    pub fn apply_download(
        &mut self,
        text: &str,
        etag: Option<String>,
        now: u64,
    ) -> Result<ListInfo, ListError> {
        let info = validate_list(text)?;
        self.expires_secs = info.expires_secs;
        self.etag = etag.map(|e| clean(&e, 256));
        self.last_updated = now;
        Ok(info)
    }

    /// The server answered "304 Not Modified".
    pub fn mark_not_modified(&mut self, now: u64) {
        self.last_updated = now;
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListInfo {
    pub title: Option<String>,
    pub rules: usize,
    pub expires_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ListError {
    #[error("the download is empty")]
    Empty,
    #[error("the download is too large to be a filter list")]
    TooLarge,
    #[error("the server sent a web page instead of a filter list")]
    Html,
    #[error("the download was cut off")]
    Truncated,
    #[error("the text does not look like a filter list")]
    NotAList,
    #[error("the list has too few rules to be complete")]
    TooFewRules,
}

pub fn validate_list(text: &str) -> Result<ListInfo, ListError> {
    if text.len() > MAX_LIST_BYTES {
        return Err(ListError::TooLarge);
    }
    let start =
        truncate(text.trim_start_matches('\u{feff}').trim_start(), 1024).to_ascii_lowercase();
    if start.is_empty() {
        return Err(ListError::Empty);
    }
    if start.starts_with('<') || start.contains("<!doctype") || start.contains("<html") {
        return Err(ListError::Html);
    }
    if text.contains('\0') {
        return Err(ListError::NotAList);
    }
    if !text.ends_with('\n') {
        return Err(ListError::Truncated);
    }
    let rules = count_rules(text)?;
    Ok(ListInfo {
        title: header(text, "Title:").map(|t| clean(t, 200)),
        rules,
        expires_secs: expiry(text),
    })
}

fn count_rules(text: &str) -> Result<usize, ListError> {
    let (mut rules, mut prose, mut syntax) = (0usize, 0usize, 0usize);
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.is_empty()
            || line.starts_with('!')
            || line.starts_with("[Adblock")
            || line.starts_with("# ")
        {
            continue;
        }
        let cosmetic = ["##", "#@#", "#?#", "#$#"].iter().any(|m| line.contains(m));
        let pattern = line.split('$').next().unwrap_or(line);
        if !cosmetic && (pattern.contains(char::is_whitespace) || line.starts_with(['{', '<', '}']))
        {
            prose += 1;
            continue;
        }
        rules += 1;
        syntax +=
            usize::from(cosmetic || line.contains(['|', '^', '/', '*', '$', '&', '=', '?', '_']));
    }
    if prose * 10 > rules + prose || syntax * 2 < rules {
        return Err(ListError::NotAList);
    }
    if rules < MIN_RULES {
        return Err(ListError::TooFewRules);
    }
    Ok(rules)
}

fn header<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .take(50)
        .filter_map(|line| line.trim().strip_prefix('!'))
        .find_map(|comment| comment.trim_start().strip_prefix(key))
        .map(str::trim)
}

/// Reads values such as `4 days (update frequency)`, `12 hours` or `5d`.
fn expiry(text: &str) -> u64 {
    let Some(value) = header(text, "Expires:") else {
        return DEFAULT_EXPIRY;
    };
    let digits = value
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(value.len());
    let Ok(amount) = value[..digits].parse::<u64>() else {
        return DEFAULT_EXPIRY;
    };
    let unit = if value[digits..].trim_start().starts_with('h') {
        3_600
    } else {
        DAY
    };
    amount.saturating_mul(unit).clamp(MIN_EXPIRY, MAX_EXPIRY)
}
