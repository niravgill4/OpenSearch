//! Read-only use of another program's database, which may be locked or hostile.
//! The file and its journals are copied into a private temporary folder that is
//! deleted afterwards.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::limits::Limit;
use rusqlite::{Connection, OpenFlags};

use super::{open_file, HistoryEntry};
use crate::{Error, Result};

const MAX_DATABASE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_VALUE: i32 = 1024 * 1024;
const QUERY_TIME: Duration = Duration::from_secs(30);

pub(super) fn with_copy<T>(path: &Path, read: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    // Declared before the connection, so it is deleted after the database closes.
    let folder = tempfile::tempdir()?;
    let copy = folder.path().join("db");
    copy_capped(path, &copy)?;
    // Recent changes can still sit in the journals.
    for suffix in ["-wal", "-journal"] {
        let journal = with_suffix(path, suffix);
        if journal.is_file() {
            copy_capped(&journal, &with_suffix(&copy, suffix))?;
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let mut db = Connection::open_with_flags(&copy, flags)?;
    harden(&mut db)?;
    read(&db)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Copies contents only, so a read-only original does not give a read-only copy.
fn copy_capped(from: &Path, to: &Path) -> Result<()> {
    let mut source = open_file(from)?.take(MAX_DATABASE + 1);
    let mut target = std::fs::File::create(to)?;
    if std::io::copy(&mut source, &mut target)? > MAX_DATABASE {
        return Err(Error::TooLarge("browser database"));
    }
    Ok(())
}

fn harden(db: &mut Connection) -> Result<()> {
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE)?;
    db.pragma_update(None, "trusted_schema", false)?;
    let deadline = Instant::now() + QUERY_TIME;
    db.progress_handler(10_000, Some(move || Instant::now() > deadline))?;
    Ok(())
}

/// True only for an ordinary table: a view or virtual table could run anything.
pub(super) fn has_table(db: &Connection, name: &str) -> Result<bool> {
    let count: i64 = db.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1 \
         AND sql NOT LIKE 'CREATE VIRTUAL%'",
        [name],
        |row| row.get(0),
    )?;
    Ok(count == 1)
}

pub(super) fn require_tables(db: &Connection, names: &[&str]) -> Result<()> {
    for name in names {
        if !has_table(db, name)? {
            return Err(Error::Database);
        }
    }
    Ok(())
}

/// Runs a `url, title, visit count, time` query, skipping rows of the wrong types.
pub(super) fn history(
    db: &Connection,
    sql: &str,
    limit: usize,
    seconds: impl Fn(u64) -> u64,
) -> Result<Vec<HistoryEntry>> {
    let mut query = db.prepare(sql)?;
    let mut rows = query.query([limit as i64])?;
    let mut entries = Vec::new();
    while let Some(row) = rows.next()? {
        let number = |at| -> u64 {
            let value: Option<i64> = row.get(at).unwrap_or(None);
            value.and_then(|v| u64::try_from(v).ok()).unwrap_or(0)
        };
        let Ok(url) = row.get::<_, String>(0) else {
            continue;
        };
        entries.push(HistoryEntry {
            url,
            title: row
                .get::<_, Option<String>>(1)
                .unwrap_or(None)
                .unwrap_or_default(),
            visits: number(2),
            last_visit: seconds(number(3)),
        });
    }
    Ok(entries)
}
