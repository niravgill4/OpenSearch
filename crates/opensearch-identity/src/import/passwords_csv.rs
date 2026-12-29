//! Password exports, recognized by their column names.

use csv::{ReaderBuilder, StringRecord};

use super::MAX_CSV_FILE;
use crate::passwords::{Login, MAX_LOGINS};
use crate::{Error, Result, Secret};

/// Which export layout a CSV file follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CsvFormat {
    /// Chrome, Edge, Brave and Vivaldi.
    Chromium,
    Firefox,
    Bitwarden,
    OnePassword,
}

#[derive(Debug, Clone)]
pub struct CsvImport {
    pub format: CsvFormat,
    pub logins: Vec<Login>,
    /// Rows that are not logins or lack a site or password.
    pub skipped: usize,
}

struct Columns {
    site: usize,
    username: usize,
    password: usize,
    notes: Option<usize>,
    totp: Option<usize>,
    kind: Option<usize>,
    created: Option<usize>,
}

fn recognize(header: &StringRecord) -> Option<(CsvFormat, Columns)> {
    let names: Vec<String> = header
        .iter()
        .map(|h| h.trim_start_matches('\u{feff}').trim().to_ascii_lowercase())
        .collect();
    let find = |wanted: &str| names.iter().position(|n| n == wanted);
    let (format, site) = if let Some(site) = find("login_uri") {
        (CsvFormat::Bitwarden, site)
    } else if find("formactionorigin").is_some() || find("httprealm").is_some() {
        (CsvFormat::Firefox, find("url")?)
    } else if find("title").is_some() {
        (
            CsvFormat::OnePassword,
            find("url").or_else(|| find("website"))?,
        )
    } else {
        (CsvFormat::Chromium, find("url")?)
    };
    let (username, password) = match format {
        CsvFormat::Bitwarden => (find("login_username")?, find("login_password")?),
        _ => (find("username")?, find("password")?),
    };
    let columns = Columns {
        site,
        username,
        password,
        notes: find("note").or_else(|| find("notes")),
        totp: find("login_totp").or_else(|| find("otpauth")),
        kind: find("type"),
        created: find("timecreated"),
    };
    Some((format, columns))
}

/// Recognizes the layout from the start of a file.
pub(super) fn detect_header(text: &str) -> Option<CsvFormat> {
    let mut reader = ReaderBuilder::new().from_reader(text.as_bytes());
    recognize(reader.headers().ok()?).map(|(format, _)| format)
}

impl Columns {
    fn login(&self, row: &StringRecord) -> Option<Login> {
        let cell = |at: usize| row.get(at).unwrap_or_default();
        let optional = |at: Option<usize>| at.map(cell).unwrap_or_default();
        if self.kind.is_some_and(|at| cell(at) != "login") {
            return None;
        }
        // Bitwarden joins several addresses with commas.
        let site = cell(self.site)
            .split(",http")
            .next()
            .unwrap_or_default()
            .trim();
        if site.is_empty() || cell(self.password).is_empty() {
            return None;
        }
        let totp = optional(self.totp);
        Some(Login {
            site: site.to_owned(),
            username: cell(self.username).to_owned(),
            password: Secret::new(cell(self.password)),
            notes: Secret::new(optional(self.notes)),
            totp: (!totp.is_empty()).then(|| Secret::new(totp)),
            // Firefox writes milliseconds.
            created: optional(self.created).parse::<u64>().unwrap_or(0) / 1000,
            ..Login::default()
        })
    }
}

pub fn parse_password_csv(text: &str) -> Result<CsvImport> {
    if text.len() as u64 > MAX_CSV_FILE {
        return Err(Error::TooLarge("password export"));
    }
    let unknown = Error::Invalid("password export");
    let mut reader = ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.as_bytes());
    let header = reader.headers().map_err(|_| unknown.clone())?;
    let (format, columns) = recognize(header).ok_or(unknown.clone())?;
    let mut import = CsvImport {
        format,
        logins: Vec::new(),
        skipped: 0,
    };
    for row in reader.records() {
        let row = row.map_err(|_| unknown.clone())?;
        if import.logins.len() >= MAX_LOGINS {
            return Err(Error::TooLarge("password export"));
        }
        match columns.login(&row) {
            Some(login) => import.logins.push(login),
            None => import.skipped += 1,
        }
    }
    Ok(import)
}
