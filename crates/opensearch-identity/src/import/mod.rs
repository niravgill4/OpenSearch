//! Reading data out of other browsers. Every path comes from the caller and every
//! file is treated as hostile. Saved passwords come only from CSV files the user
//! exported; other browsers' encrypted password databases are not touched.

mod chromium;
mod firefox;
mod netscape;
mod passwords_csv;
mod profiles;
mod sqlite;

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bookmarks::Bookmark;
use crate::{Error, Result};

pub use passwords_csv::{parse_password_csv, CsvFormat, CsvImport};
pub use profiles::{find_profiles, Browser, BrowserProfile};

const MAX_BOOKMARK_FILE: u64 = 64 * 1024 * 1024;
const MAX_CSV_FILE: u64 = 16 * 1024 * 1024;
const MAX_HISTORY: usize = 100_000;

/// What a file holds, judged by its content rather than its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    NetscapeBookmarks,
    ChromiumBookmarks,
    ChromiumHistory,
    FirefoxPlaces,
    PasswordCsv(CsvFormat),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u64,
    /// Unix seconds.
    pub last_visit: u64,
}

pub fn detect(path: &Path) -> Result<SourceKind> {
    let unknown = Error::Invalid("import file");
    let head = head(path)?;
    if is_sqlite(&head) {
        return sqlite::with_copy(path, |db| {
            if sqlite::has_table(db, "moz_places")? {
                Ok(SourceKind::FirefoxPlaces)
            } else if sqlite::has_table(db, "urls")? {
                Ok(SourceKind::ChromiumHistory)
            } else {
                Err(unknown)
            }
        });
    }
    let text = String::from_utf8_lossy(&head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.to_ascii_uppercase().starts_with("<!DOCTYPE NETSCAPE") {
        Ok(SourceKind::NetscapeBookmarks)
    } else if text.starts_with('{') && text.contains("\"roots\"") {
        Ok(SourceKind::ChromiumBookmarks)
    } else {
        passwords_csv::detect_header(text)
            .map(SourceKind::PasswordCsv)
            .ok_or(unknown)
    }
}

/// Bookmarks from an HTML export, a Chromium `Bookmarks` file or `places.sqlite`.
pub fn read_bookmarks(path: &Path) -> Result<Vec<Bookmark>> {
    // Databases are told apart after copying, so that they are copied only once.
    if is_sqlite(&head(path)?) {
        return sqlite::with_copy(path, firefox::bookmarks);
    }
    match detect(path)? {
        SourceKind::NetscapeBookmarks => Ok(netscape::parse(&read_text(path, MAX_BOOKMARK_FILE)?)),
        SourceKind::ChromiumBookmarks => chromium::bookmarks(&read_text(path, MAX_BOOKMARK_FILE)?),
        _ => Err(Error::Invalid("bookmark file")),
    }
}

/// The most recent web history from a Chromium `History` or Firefox `places.sqlite`.
pub fn read_history(path: &Path) -> Result<Vec<HistoryEntry>> {
    if !is_sqlite(&head(path)?) {
        return Err(Error::Invalid("history file"));
    }
    sqlite::with_copy(path, |db| {
        if sqlite::has_table(db, "moz_places")? {
            firefox::history(db)
        } else {
            chromium::history(db)
        }
    })
}

/// Logins from a password export. The caller should tell the user to delete the
/// CSV afterwards, since it holds every password in clear text.
pub fn read_passwords_csv(path: &Path) -> Result<CsvImport> {
    let text = zeroize::Zeroizing::new(read_text(path, MAX_CSV_FILE)?);
    parse_password_csv(&text)
}

/// Opens regular files only; a pipe or device could block or never end.
fn open_file(path: &Path) -> Result<File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(Error::Invalid("import file"));
    }
    Ok(File::open(path)?)
}

fn head(path: &Path) -> Result<Vec<u8>> {
    let mut head = Vec::new();
    open_file(path)?.take(4096).read_to_end(&mut head)?;
    Ok(head)
}

fn is_sqlite(head: &[u8]) -> bool {
    head.starts_with(b"SQLite format 3\0")
}

fn read_text(path: &Path, max: u64) -> Result<String> {
    let file = open_file(path)?;
    let size = file.metadata()?.len().min(max);
    let mut bytes = Vec::with_capacity(size as usize + 1);
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(Error::TooLarge("import file"));
    }
    String::from_utf8(bytes).map_err(|_| Error::Invalid("text encoding"))
}

fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}
