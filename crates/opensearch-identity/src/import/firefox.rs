//! Firefox keeps bookmarks, tags and history together in `places.sqlite`.

use std::collections::HashMap;

use rusqlite::Connection;

use super::{is_web_url, sqlite, HistoryEntry, MAX_HISTORY};
use crate::bookmarks::{Bookmark, MAX_BOOKMARKS, MAX_FOLDER_DEPTH};
use crate::Result;

const TYPE_BOOKMARK: i64 = 1;
const TYPE_FOLDER: i64 = 2;
const TAGS_ROOT: &str = "tags________";

pub(super) fn history(db: &Connection) -> Result<Vec<HistoryEntry>> {
    sqlite::require_tables(db, &["moz_places"])?;
    let entries = sqlite::history(
        db,
        "SELECT url, title, visit_count, last_visit_date FROM moz_places \
         WHERE hidden = 0 AND last_visit_date IS NOT NULL \
         ORDER BY last_visit_date DESC LIMIT ?1",
        MAX_HISTORY,
        |microseconds| microseconds / 1_000_000,
    )?;
    Ok(entries.into_iter().filter(|e| is_web_url(&e.url)).collect())
}

struct Folder {
    parent: i64,
    title: String,
    guid: String,
}

struct Entry {
    place: i64,
    parent: i64,
    url: String,
    title: String,
    added: i64,
}

pub(super) fn bookmarks(db: &Connection) -> Result<Vec<Bookmark>> {
    sqlite::require_tables(db, &["moz_places", "moz_bookmarks"])?;
    let folders = folders(db)?;
    let tags_root = folders
        .iter()
        .find(|(_, f)| f.guid == TAGS_ROOT)
        .map(|(id, _)| *id);
    // A tag is a folder under the tags root holding one entry per tagged page.
    let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
    let mut plain = Vec::new();
    for entry in entries(db)? {
        match folders.get(&entry.parent) {
            Some(tag) if Some(tag.parent) == tags_root => {
                tags.entry(entry.place).or_default().push(tag.title.clone());
            }
            _ => plain.push(entry),
        }
    }
    Ok(plain
        .into_iter()
        .filter(|e| is_web_url(&e.url))
        .map(|e| Bookmark {
            folder: path(&folders, e.parent),
            tags: tags.get(&e.place).cloned().unwrap_or_default(),
            added: u64::try_from(e.added).unwrap_or(0) / 1_000_000,
            url: e.url,
            title: e.title,
            ..Bookmark::default()
        })
        .collect())
}

fn folders(db: &Connection) -> Result<HashMap<i64, Folder>> {
    let mut query =
        db.prepare("SELECT id, parent, title, guid FROM moz_bookmarks WHERE type = ?1 LIMIT ?2")?;
    let rows = query.query_map((TYPE_FOLDER, MAX_BOOKMARKS as i64), |row| {
        let folder = Folder {
            parent: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
            title: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            guid: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        };
        Ok((row.get::<_, i64>(0)?, folder))
    })?;
    Ok(rows.filter_map(|row| row.ok()).collect())
}

fn entries(db: &Connection) -> Result<Vec<Entry>> {
    let mut query = db.prepare(
        "SELECT b.fk, b.parent, p.url, b.title, b.dateAdded FROM moz_bookmarks b \
         JOIN moz_places p ON p.id = b.fk WHERE b.type = ?1 LIMIT ?2",
    )?;
    // Tag entries count towards the limit too, hence the factor of two.
    let rows = query.query_map((TYPE_BOOKMARK, 2 * MAX_BOOKMARKS as i64), |row| {
        Ok(Entry {
            place: row.get(0)?,
            parent: row.get::<_, Option<i64>>(1)?.unwrap_or(0),
            url: row.get(2)?,
            title: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            added: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
        })
    })?;
    Ok(rows.filter_map(|row| row.ok()).collect())
}

/// Folder names from the top. The depth limit also ends parent cycles.
fn path(folders: &HashMap<i64, Folder>, mut id: i64) -> Vec<String> {
    let mut names = Vec::new();
    while let Some(folder) = folders.get(&id) {
        if folder.guid == "root________" || names.len() >= MAX_FOLDER_DEPTH {
            break;
        }
        let name = match folder.guid.as_str() {
            "menu________" => "Bookmarks Menu",
            "toolbar_____" => "Bookmarks Toolbar",
            "unfiled_____" => "Other Bookmarks",
            "mobile______" => "Mobile Bookmarks",
            _ => &folder.title,
        };
        names.push(name.to_owned());
        id = folder.parent;
    }
    names.reverse();
    names
}
