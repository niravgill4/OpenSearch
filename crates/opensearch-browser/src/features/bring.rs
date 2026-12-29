//! Bringing bookmarks, history and passwords over from another browser.

use std::path::{Path, PathBuf};

use opensearch_identity::bookmarks::Bookmark;
use opensearch_identity::import::{
    detect, find_profiles, read_bookmarks, read_history, read_passwords_csv, BrowserProfile, CsvImport,
    HistoryEntry, SourceKind,
};

use super::clean_path;
use crate::app::{now, OpenSearchApp};
use crate::pages::bring;
use crate::private_data::Visit;
use crate::search_page::count;

enum Found {
    Bookmarks(Vec<Bookmark>),
    History(Vec<HistoryEntry>),
    Passwords(CsvImport),
}

impl OpenSearchApp {
    pub(super) fn bring_command(&mut self, name: &str, value: &str) -> bool {
        let profile = |value: &str| value.parse().ok().and_then(|n: usize| profiles().into_iter().nth(n));
        let file = match name {
            "import_bookmarks" => profile(value).and_then(|p| p.bookmarks),
            "import_history" => profile(value).and_then(|p| p.history),
            "import_file" => Some(clean_path(value)),
            _ => return false,
        };
        let tab = self.tab().id;
        let Some(file) = file else {
            self.tell(tab, "That browser's files are no longer there.");
            return true;
        };
        self.tell(tab, "Reading…");
        let wants_history = name == "import_history";
        self.spawn_blocking(move || {
            let found = read(&file, wants_history);
            Box::new(move |app| match found {
                Ok(found) => app.brought(tab, found),
                Err(e) => app.tell(tab, format!("That file could not be read: {e}")),
            })
        });
        true
    }

    pub(super) fn bring_page(&self, name: &str) -> Option<String> {
        (name == "import").then(|| bring::import(&profiles(), self.vault.is_some(), self.tab().notice.as_deref()))
    }

    fn brought(&mut self, tab: u64, found: Found) {
        let message = match found {
            Found::Bookmarks(list) => {
                format!("Added {}.", count(self.private.bookmarks.import(list), "bookmark", "bookmarks"))
            }
            Found::History(list) => {
                let forget = &self.private.forget;
                let visits: Vec<Visit> = list
                    .into_iter()
                    .filter(|h| forget.should_remember(&h.url, &h.title).remember)
                    .map(|h| Visit { url: h.url, title: h.title, time: h.last_visit })
                    .collect();
                let added = visits.len();
                self.private.history.extend(visits);
                self.private.history.sort_by_key(|v| v.time);
                self.private.history.dedup();
                format!("Added {} to the pages you’ve read.", count(added, "page", "pages"))
            }
            Found::Passwords(_) if self.vault.is_none() => {
                "Open your vault first, so that the passwords can be kept.".to_string()
            }
            Found::Passwords(csv) => {
                let added = self.private.passwords.import(csv.logins, now());
                let skipped = match csv.skipped {
                    0 => String::new(),
                    n => format!(" {} left out because they had no website or password.", count(n, "row was", "rows were")),
                };
                format!(
                    "Added {}.{skipped} Now delete the file you exported: anyone who opens it can read every password.",
                    count(added, "password", "passwords")
                )
            }
        };
        self.changed();
        self.tell(tab, message);
    }
}

fn profiles() -> Vec<BrowserProfile> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    find_profiles(&home.map(PathBuf::from).into_iter().collect::<Vec<_>>())
}

fn read(file: &Path, wants_history: bool) -> opensearch_identity::Result<Found> {
    Ok(match detect(file)? {
        SourceKind::PasswordCsv(_) => Found::Passwords(read_passwords_csv(file)?),
        SourceKind::ChromiumHistory => Found::History(read_history(file)?),
        // Firefox keeps both in one file.
        SourceKind::FirefoxPlaces if wants_history => Found::History(read_history(file)?),
        _ => Found::Bookmarks(read_bookmarks(file)?),
    })
}
