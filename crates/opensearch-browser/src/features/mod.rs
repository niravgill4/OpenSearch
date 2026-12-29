//! Everything beyond opening pages and searching. Each module adds commands and pages to the
//! application; `app.rs` passes on whatever it does not handle itself.

mod accounts;
mod addons;
mod assistant;
mod bring;
mod checks;
mod devices;
mod help;
mod maps;
mod offline;
mod organise;
mod age;
mod masked;
mod mixnet;
mod passkeys;
mod preferences;
mod proof;
mod reading;
mod voice;

use std::path::PathBuf;

use crate::app::OpenSearchApp;

pub(crate) use addons::{load as load_addons, Installed};
pub(crate) use assistant::Assistant;
pub(crate) use checks::{Check, Download};
pub(crate) use devices::Syncing;
pub(crate) use help::{Found, Help, Kind, Models};
pub(crate) use age::AgeAsk;
pub(crate) use passkeys::PasskeyAsk;
pub(crate) use preferences::{source_address, SOURCES};
pub(crate) use proof::{record_connection, source_name, Records, RECORDS_KEPT};

impl OpenSearchApp {
    /// Runs a command that `app.rs` does not know. Returns whether anything here did.
    pub(crate) fn feature_command(&mut self, name: &str, value: &str) -> bool {
        self.reading_command(name, value)
            || self.proof_command(name, value)
            || self.organise_command(name, value)
            || self.accounts_command(name, value)
            || self.bring_command(name, value)
            || self.offline_command(name, value)
            || self.devices_command(name, value)
            || self.preferences_command(name, value)
            || self.checks_command(name, value)
            || self.help_command(name, value)
            || self.assistant_command(name, value)
            || self.addons_command(name, value)
            || self.voice_command(name, value)
            || self.maps_command(name, value)
            || self.passkeys_command(name, value)
            || self.age_command(name, value)
            || self.mixnet_command(name, value)
            || self.masked_command(name, value)
            || self.choose_file(name, value)
    }

    /// The browser's own page at `opensearch://name?…`, if there is one.
    pub(crate) fn feature_page(&self, name: &str) -> Option<String> {
        self.reading_page(name)
            .or_else(|| self.proof_page(name))
            .or_else(|| self.organise_page(name))
            .or_else(|| self.accounts_page(name))
            .or_else(|| self.bring_page(name))
            .or_else(|| self.offline_page(name))
            .or_else(|| self.devices_page(name))
            .or_else(|| self.preferences_page(name))
            .or_else(|| self.checks_page(name))
            .or_else(|| self.help_page(name))
            .or_else(|| self.assistant_page(name))
            .or_else(|| self.addons_page(name))
            .or_else(|| self.voice_page(name))
            .or_else(|| self.age_page(name))
            .or_else(|| self.mixnet_page(name))
            .or_else(|| self.masked_page(name))
            .or_else(|| self.maps_page(name))
    }

    /// Shows the system's window for choosing a file, then runs `command:its location`.
    fn choose_file(&mut self, name: &str, command: &str) -> bool {
        if name != "choose_file" {
            return false;
        }
        #[cfg(windows)]
        {
            let command = command.to_string();
            self.spawn_blocking(move || {
                let file = rfd::FileDialog::new().pick_file();
                Box::new(move |app| {
                    if let Some(file) = file {
                        app.command(&format!("{command}:{}", file.display()));
                    }
                })
            });
        }
        #[cfg(not(windows))]
        let _ = command;
        true
    }

    /// The value of `key` in the current page's own address.
    pub(crate) fn page_argument(&self, key: &str) -> Option<String> {
        argument(self.tab().url(), key)
    }

    /// Opens one of the browser's own pages with arguments.
    pub(crate) fn open_page(&mut self, name: &str, arguments: &[(&str, &str)]) {
        self.open(&own_address(name, arguments));
    }
}

pub(crate) fn own_address(name: &str, arguments: &[(&str, &str)]) -> String {
    let mut words = url::form_urlencoded::Serializer::new(String::new());
    words.extend_pairs(arguments);
    match words.finish() {
        none if none.is_empty() => format!("opensearch://{name}"),
        words => format!("opensearch://{name}?{words}"),
    }
}

pub(crate) fn argument(address: &str, key: &str) -> Option<String> {
    let (_, words) = address.split_once('?')?;
    url::form_urlencoded::parse(words.as_bytes())
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.into_owned())
}

/// A location as people paste it, which may have quotation marks round it.
pub(crate) fn clean_path(typed: &str) -> PathBuf {
    PathBuf::from(typed.trim().trim_matches('"'))
}

/// A form sent with `data-send-all`, as its fields' names and values.
pub(crate) struct Form(serde_json::Map<String, serde_json::Value>);

impl Form {
    pub fn read(json: &str) -> Self {
        Self(serde_json::from_str(json).unwrap_or_default())
    }

    pub fn text(&self, field: &str) -> &str {
        self.0.get(field).and_then(|v| v.as_str()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_carry_their_arguments() {
        let address = own_address("versions", &[("url", "https://a.example/?x=1&y=é")]);
        assert_eq!(argument(&address, "url").as_deref(), Some("https://a.example/?x=1&y=é"));
        assert_eq!(argument(&address, "other"), None);
        assert_eq!(own_address("ask", &[]), "opensearch://ask");
    }
}
