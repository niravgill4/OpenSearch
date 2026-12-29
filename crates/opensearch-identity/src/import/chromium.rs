//! Chrome, Edge, Brave and Vivaldi share these formats.

use rusqlite::Connection;
use serde_json::Value;

use super::{is_web_url, sqlite, HistoryEntry, MAX_HISTORY};
use crate::bookmarks::{Bookmark, MAX_BOOKMARKS, MAX_FOLDER_DEPTH};
use crate::{Error, Result};

/// Seconds between 1601-01-01, Chromium's epoch, and 1970-01-01.
const EPOCH_OFFSET: u64 = 11_644_473_600;

fn unix_seconds(chromium_microseconds: u64) -> u64 {
    (chromium_microseconds / 1_000_000).saturating_sub(EPOCH_OFFSET)
}

pub(super) fn bookmarks(json: &str) -> Result<Vec<Bookmark>> {
    // serde_json refuses documents nested deeper than 128, which bounds `walk`.
    let document: Value =
        serde_json::from_str(json).map_err(|_| Error::Invalid("bookmark file"))?;
    let roots = document["roots"]
        .as_object()
        .ok_or(Error::Invalid("bookmark file"))?;
    let mut found = Vec::new();
    for root in roots.values() {
        walk(root, &mut Vec::new(), &mut found);
    }
    Ok(found)
}

fn walk(node: &Value, folder: &mut Vec<String>, found: &mut Vec<Bookmark>) {
    let name = node["name"].as_str().unwrap_or_default();
    if let Some(children) = node["children"].as_array() {
        let nest = folder.len() < MAX_FOLDER_DEPTH;
        if nest {
            folder.push(name.to_owned());
        }
        for child in children {
            walk(child, folder, found);
        }
        if nest {
            folder.pop();
        }
    } else if let Some(url) = node["url"].as_str() {
        if found.len() >= MAX_BOOKMARKS {
            return;
        }
        let added = node["date_added"].as_str().and_then(|d| d.parse().ok());
        found.push(Bookmark {
            url: url.to_owned(),
            title: name.to_owned(),
            folder: folder.clone(),
            added: added.map_or(0, unix_seconds),
            ..Bookmark::default()
        });
    }
}

pub(super) fn history(db: &Connection) -> Result<Vec<HistoryEntry>> {
    sqlite::require_tables(db, &["urls"])?;
    let entries = sqlite::history(
        db,
        "SELECT url, title, visit_count, last_visit_time FROM urls \
         WHERE hidden = 0 ORDER BY last_visit_time DESC LIMIT ?1",
        MAX_HISTORY,
        unix_seconds,
    )?;
    Ok(entries.into_iter().filter(|e| is_web_url(&e.url)).collect())
}
