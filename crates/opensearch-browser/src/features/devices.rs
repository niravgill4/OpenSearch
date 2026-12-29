//! Between the user's own devices: sending files nearby, keeping devices in step, getting back
//! into a vault, travelling without one, and separate personas.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use opensearch_identity::nearby::{self, PairingCode};
use opensearch_identity::recovery::{combine, split, RecoveryKey, RecoveryKit};
use opensearch_identity::sealed::{open_with_passphrase, seal_with_passphrase};
use opensearch_identity::sync::SyncState;
use opensearch_identity::Secret;
use opensearch_vault::{store_device_secret, Vault};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use zeroize::Zeroizing;

use super::offline::safe_name;
use super::{clean_path, Form};
use crate::app::{now, Job, OpenSearchApp};
use crate::pages::devices;
use crate::private_data::PrivateData;
use crate::search_page::count;

const PAIRING_TIME: Duration = Duration::from_secs(300);
const TRAVEL_FILE: &str = "opensearch-travel";
const MIN_PASSPHRASE: usize = 12;
/// How long a deletion is remembered, so that a device away for this long still hears of it.
const REMEMBER_DELETIONS_MS: u64 = 180 * 86_400_000;
const SHARES: u8 = 3;
const SHARES_NEEDED: u8 = 2;

/// Keeping devices in step through a folder both can reach, such as one a cloud drive copies.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Syncing {
    pub folder: PathBuf,
    pub passphrase: Secret,
    pub state: SyncState,
    pub last: u64,
}

/// What goes into a travel copy.
#[derive(Serialize, Deserialize)]
struct TravelCopy {
    vault: Vec<u8>,
    device_secret: Option<[u8; 32]>,
    recovery: Option<Vec<u8>>,
}

/// What a recovery kit protects.
#[derive(Serialize, Deserialize)]
struct Recoverable {
    passphrase: Secret,
    device_secret: Option<[u8; 32]>,
}

impl OpenSearchApp {
    pub(super) fn devices_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "nearby_send" => self.send_nearby(clean_path(value)),
            "nearby_get" => self.get_nearby(&Form::read(value)),
            "sync_setup" => {
                let form = Form::read(value);
                let folder = clean_path(form.text("folder"));
                let id = self.tab().id;
                if !folder.is_dir() {
                    self.tell(id, "There is no folder with that name.");
                } else if form.text("passphrase").chars().count() < MIN_PASSPHRASE {
                    self.tell(id, format!("Use at least {MIN_PASSPHRASE} characters for the passphrase."));
                } else {
                    self.private.syncing.folder = folder;
                    self.private.syncing.passphrase = Secret::new(form.text("passphrase"));
                    self.sync_now();
                }
            }
            "sync_now" => self.sync_now(),
            "sync_stop" => {
                self.private.syncing = Syncing::default();
                self.changed();
                self.redraw_own_pages();
            }
            "recovery_make" => self.make_recovery(&Form::read(value)),
            "recovery_use" => self.use_recovery(&Form::read(value)),
            "travel_leave" => self.leave_for_travel(&Form::read(value)),
            "travel_return" => self.return_from_travel(&Form::read(value)),
            "persona_new" => self.add_persona(value),
            "persona_open" => self.open_persona(value),
            "persona_delete" => self.delete_persona(value),
            _ => return false,
        }
        true
    }

    pub(super) fn devices_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        let open = self.vault.is_some();
        Some(match name {
            "nearby" => devices::nearby(notice),
            "sync" => devices::sync(&self.private.syncing, open, now(), notice),
            "recovery" => devices::recovery(open, self.paths.recovery().exists(), notice),
            "travel" => devices::travel(self.paths.vault.exists(), notice),
            "personas" => devices::personas(&self.settings.personas, &self.paths.persona, notice),
            _ => return None,
        })
    }

    fn send_nearby(&mut self, file: PathBuf) {
        let tab = self.tab().id;
        let addresses = nearby::local_addresses();
        if addresses.is_empty() {
            return self.tell(tab, "This computer is not on a network that another device could reach.");
        }
        let name = safe_name(&file.file_name().unwrap_or_default().to_string_lossy());
        let payload = match std::fs::metadata(&file) {
            Ok(about) if about.is_file() && about.len() < nearby::MAX_PAYLOAD as u64 - 1024 => std::fs::read(&file),
            Ok(about) if about.is_file() => return self.tell(tab, "That file is too large. The limit is 256 MB."),
            _ => return self.tell(tab, "There is no file with that name."),
        };
        let payload = match payload {
            Ok(bytes) => pack_file(&name, &bytes),
            Err(e) => return self.tell(tab, format!("That file could not be read: {e}")),
        };
        // One guess only: a wrong code ends the attempt, and the next one has another code.
        let code = PairingCode::generate();
        let digits = code.digits().to_string();
        let report = self.reporter();
        self.tell(tab, "Getting ready…");
        self.spawn(async move {
            let sent = async {
                let listener = tokio::net::TcpListener::bind(("0.0.0.0", 0)).await.map_err(|e| e.to_string())?;
                let port = listener.local_addr().map_err(|e| e.to_string())?.port();
                let shown = addresses.iter().filter(|a| a.is_ipv4()).map(|a| format!("{a}:{port}")).collect();
                report(Box::new(move |app: &mut OpenSearchApp| {
                    if let Some(tab) = app.tab_by_id(tab) {
                        tab.show_instead(devices::waiting(&name, &digits, shown));
                    }
                }));
                let (stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
                nearby::serve_once(stream, &code, &payload, |_| {}).await.map_err(|e| e.to_string())
            };
            let result = tokio::time::timeout(PAIRING_TIME, sent).await;
            Box::new(move |app: &mut OpenSearchApp| {
                if let Some(tab) = app.tab_by_id(tab) {
                    tab.show_website();
                }
                app.tell(tab, match result {
                    Ok(Ok(())) => "Sent.".to_string(),
                    Ok(Err(e)) => format!("Nothing was sent: {e}. Send it again to get a new code."),
                    Err(_) => "Nobody connected within five minutes, so sending was stopped.".to_string(),
                });
            }) as Job
        });
    }

    fn get_nearby(&mut self, form: &Form) {
        let tab = self.tab().id;
        let address: Option<SocketAddr> = form.text("address").trim().parse().ok();
        // Only the local network: this does not go through the privacy proxy.
        let Some(address) = address.filter(|a| is_local(a.ip())) else {
            return self.tell(tab, "Type the address as the other device shows it, such as 192.168.1.20:51000.");
        };
        let Ok(code) = PairingCode::parse(form.text("code")) else {
            return self.tell(tab, "The code has six digits.");
        };
        self.tell(tab, "Connecting…");
        self.spawn(async move {
            let got = async {
                let stream = tokio::net::TcpStream::connect(address).await.map_err(|e| e.to_string())?;
                nearby::receive(stream, &code, |_| {}).await.map_err(|e| e.to_string())
            };
            let result = tokio::time::timeout(PAIRING_TIME, got).await;
            Box::new(move |app: &mut OpenSearchApp| match result {
                Ok(Ok(payload)) => match unpack_file(payload.expose()) {
                    Some((name, bytes)) => app.save_download(&safe_name(&name), bytes),
                    None => app.tell(tab, "What arrived was not a file."),
                },
                Ok(Err(e)) => app.tell(tab, format!("Nothing arrived: {e}. Ask for a new code.")),
                Err(_) => app.tell(tab, "The other device did not answer in time."),
            }) as Job
        });
    }

    fn sync_now(&mut self) {
        let tab = self.tab().id;
        if self.private.syncing.folder.as_os_str().is_empty() {
            return;
        }
        note_changes(&mut self.private, now() * 1000);
        let syncing = self.private.syncing.clone();
        self.tell(tab, "Bringing your devices into step…");
        let epoch = self.vault_epoch;
        self.spawn_blocking(move || {
            let merged = exchange_files(&syncing);
            Box::new(move |app| {
                if epoch != app.vault_epoch {
                    return;
                }
                match merged {
                    Ok((theirs, devices, unread)) => {
                        // Changes made while the files were read are kept as well.
                        note_changes(&mut app.private, now() * 1000);
                        app.private.syncing.state.merge(&theirs);
                        apply_state(&mut app.private);
                        app.private.syncing.last = now();
                        app.changed();
                        app.redraw_own_pages();
                        let unread = match unread {
                            0 => String::new(),
                            n => format!(" {} not be opened, perhaps because it uses another passphrase.", count(n, "file could", "files could")),
                        };
                        app.tell(tab, format!("In step with {}.{unread}", count(devices, "other device", "other devices")));
                    }
                    Err(e) => app.tell(tab, format!("Your devices could not be brought into step: {e}")),
                }
            })
        });
    }

    /// Makes a way into the vault that does not need its passphrase or this computer.
    fn make_recovery(&mut self, form: &Form) {
        let tab = self.tab().id;
        let passphrase = Secret::new(form.text("passphrase"));
        let shared = form.text("kind") == "shares";
        let device_secret = self.device_secret.as_ref().map(|k| *k.as_bytes());
        let (vault, kit_file) = (self.paths.vault.clone(), self.paths.recovery());
        self.tell(tab, "Checking your passphrase…");
        self.save_vault_now();
        self.spawn_blocking(move || {
            let made = (|| {
                Vault::open(&vault, passphrase.expose().as_bytes(), device_secret.as_ref())
                    .map_err(|_| "That is not your vault's passphrase.".to_string())?;
                let key = RecoveryKey::generate();
                let secret = Zeroizing::new(
                    serde_json::to_vec(&Recoverable { passphrase, device_secret }).map_err(|e| e.to_string())?,
                );
                let kit = RecoveryKit::seal(&secret, &key).map_err(|e| e.to_string())?;
                let printable = key.to_printable();
                let codes = if shared {
                    split(printable.expose().as_bytes(), SHARES_NEEDED, SHARES).map_err(|e| e.to_string())?
                } else {
                    vec![printable]
                };
                std::fs::write(&kit_file, serde_json::to_vec(&kit).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                Ok::<_, String>(codes)
            })();
            Box::new(move |app| match made {
                Ok(codes) => {
                    if let Some(tab) = app.tab_by_id(tab) {
                        tab.show_instead(devices::recovery_codes(&codes));
                    }
                }
                Err(e) => app.tell(tab, e),
            })
        });
    }

    fn use_recovery(&mut self, form: &Form) {
        let tab = self.tab().id;
        let opened = (|| {
            let codes: Vec<&str> = form.text("codes").lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            let key = match codes.as_slice() {
                [] => return Err("Type your recovery code.".to_string()),
                [one] => RecoveryKey::parse(one),
                many => combine(many).and_then(|key| RecoveryKey::parse(&String::from_utf8_lossy(key.expose()))),
            }
            .map_err(|e| format!("That code could not be read: {e}"))?;
            let kit = std::fs::read(self.paths.recovery()).map_err(|_| "There is no recovery kit beside this vault.".to_string())?;
            let kit: RecoveryKit = serde_json::from_slice(&kit).map_err(|_| "The recovery kit is damaged.".to_string())?;
            let secret = kit.open(&key).map_err(|_| "That code does not belong to this vault.".to_string())?;
            serde_json::from_slice::<Recoverable>(secret.expose()).map_err(|_| "The recovery kit is damaged.".to_string())
        })();
        match opened {
            Ok(secret) => {
                // On another computer the vault's own key has to come back first.
                if let Some(device) = secret.device_secret {
                    match store_device_secret(&self.paths.device_key, &device) {
                        Ok(key) => self.device_secret = Some(key),
                        Err(e) => return self.tell(tab, format!("The vault's key could not be put back: {e}")),
                    }
                }
                self.open_vault(secret.passphrase.expose().to_string());
            }
            Err(e) => self.tell(tab, e),
        }
    }

    /// Seals the vault into one file and removes everything else from this computer.
    fn leave_for_travel(&mut self, form: &Form) {
        let tab = self.tab().id;
        let passphrase = Secret::new(form.text("passphrase"));
        if passphrase.expose().chars().count() < MIN_PASSPHRASE {
            return self.tell(tab, format!("Use at least {MIN_PASSPHRASE} characters."));
        }
        if self.vault_busy {
            return self.tell(tab, "The vault is busy. Try again in a moment.");
        }
        self.save_vault_now();
        let copied = (|| {
            let copy = TravelCopy {
                vault: std::fs::read(&self.paths.vault).map_err(|e| e.to_string())?,
                device_secret: self.device_secret.as_ref().map(|k| *k.as_bytes()),
                recovery: std::fs::read(self.paths.recovery()).ok(),
            };
            let plain = Zeroizing::new(bincode::serialize(&copy).map_err(|e| e.to_string())?);
            let sealed = seal_with_passphrase(&plain, passphrase.expose()).map_err(|e| e.to_string())?;
            let file = crate::paths::save_new(&format!("{TRAVEL_FILE}.ostravel"), &sealed).map_err(|e| e.to_string())?;
            // Nothing is erased until the copy is known to open.
            let back = std::fs::read(&file).map_err(|e| e.to_string())?;
            open_with_passphrase(&back, passphrase.expose()).map_err(|e| e.to_string())?;
            Ok::<_, String>(file)
        })();
        match copied {
            Ok(file) => {
                self.wipe_everything();
                let id = self.tab().id;
                if let Some(tab) = self.tab_by_id(id) {
                    tab.show_instead(devices::ready_to_travel(&file));
                }
            }
            Err(e) => self.tell(tab, format!("The copy could not be made, so nothing was removed: {e}")),
        }
    }

    fn return_from_travel(&mut self, form: &Form) {
        let tab = self.tab().id;
        if self.paths.vault.exists() {
            return self.tell(tab, "There is already a vault on this computer. Erase it first if you want this one instead.");
        }
        let restored = (|| {
            let sealed = std::fs::read(clean_path(form.text("file"))).map_err(|e| e.to_string())?;
            let plain = open_with_passphrase(&sealed, form.text("passphrase"))
                .map_err(|_| "That passphrase does not open this file.".to_string())?;
            let copy: TravelCopy = bincode::deserialize(plain.expose()).map_err(|_| "The file is damaged.".to_string())?;
            if let Some(device) = copy.device_secret {
                self.device_secret =
                    Some(store_device_secret(&self.paths.device_key, &device).map_err(|e| e.to_string())?);
            }
            if let Some(kit) = copy.recovery {
                std::fs::write(self.paths.recovery(), kit).map_err(|e| e.to_string())?;
            }
            std::fs::write(&self.paths.vault, copy.vault).map_err(|e| e.to_string())
        })();
        match restored {
            Ok(()) => {
                self.open("opensearch://vault");
                let id = self.tab().id;
                self.tell(id, "Your vault is back. Open it with its usual passphrase, then delete the travel file.");
            }
            Err(e) => self.tell(tab, e),
        }
    }

    fn add_persona(&mut self, name: &str) {
        let (tab, name) = (self.tab().id, safe_name(name));
        if self.settings.personas.iter().any(|p| p.eq_ignore_ascii_case(&name)) {
            return self.tell(tab, "There is already a persona with that name.");
        }
        self.settings.personas.push(name);
        self.save_settings();
        self.redraw_own_pages();
    }

    /// Starts another copy of the browser that keeps its files in a folder of its own.
    fn open_persona(&mut self, name: &str) {
        let tab = self.tab().id;
        if !self.settings.personas.iter().any(|p| p == name) {
            return;
        }
        let folder = self.paths.personas.join(name);
        let started = std::fs::create_dir_all(&folder).and_then(|()| std::env::current_exe()).and_then(|program| {
            std::process::Command::new(program)
                .env("OPENSEARCH_DATA", &folder)
                .env("OPENSEARCH_PERSONA", name)
                .spawn()
        });
        if let Err(e) = started {
            self.tell(tab, format!("{name} could not be opened: {e}"));
        }
    }

    fn delete_persona(&mut self, name: &str) {
        let tab = self.tab().id;
        if !self.settings.personas.iter().any(|p| p == name) {
            return;
        }
        let folder = self.paths.personas.join(name);
        let removed = if folder.exists() { std::fs::remove_dir_all(&folder) } else { Ok(()) };
        match removed {
            Ok(()) => {
                self.settings.personas.retain(|p| p != name);
                self.save_settings();
                self.redraw_own_pages();
            }
            Err(e) => self.tell(tab, format!("{name} could not be deleted. Close its window first. ({e})")),
        }
    }
}

fn is_local(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn pack_file(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut packed = (name.len() as u32).to_le_bytes().to_vec();
    packed.extend_from_slice(name.as_bytes());
    packed.extend_from_slice(bytes);
    packed
}

fn unpack_file(packed: &[u8]) -> Option<(String, &[u8])> {
    let (length, rest) = packed.split_first_chunk::<4>()?;
    let (name, bytes) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    Some((std::str::from_utf8(name).ok()?.to_string(), bytes))
}

/// Everything kept in step, as (kind, id, value).
fn synced_items(private: &PrivateData) -> Vec<(&'static str, String, Value)> {
    let value = |item: &dyn erased::Item| item.value();
    let mut items = Vec::new();
    items.extend(private.bookmarks.bookmarks.iter().map(|b| ("bookmark", b.id.clone(), value(b))));
    items.extend(private.passwords.logins.iter().map(|l| ("login", l.id.clone(), value(l))));
    items.extend(private.passkeys.passkeys.iter().map(|p| ("passkey", p.id.clone(), value(p))));
    items.extend(private.aliases.records.iter().map(|a| ("alias", a.alias.clone(), value(a))));
    items.extend(private.projects.iter().map(|p| ("project", p.name.clone(), value(p))));
    items.extend(private.highlights.iter().map(|h| ("highlight", format!("{}#{}", h.url, h.created), value(h))));
    items
}

mod erased {
    pub trait Item {
        fn value(&self) -> serde_json::Value;
    }

    impl<T: serde::Serialize> Item for T {
        fn value(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}

const KINDS: [&str; 6] = ["bookmark", "login", "passkey", "alias", "project", "highlight"];

/// Records what was added, changed or deleted here since last time.
fn note_changes(private: &mut PrivateData, now_ms: u64) {
    let items = synced_items(private);
    let state = &mut private.syncing.state;
    if state.device.is_empty() {
        state.device = format!("{:032x}", rand::random::<u128>());
    }
    for kind in KINDS {
        let gone: Vec<String> = state
            .live(kind)
            .map(|r| r.id.clone())
            .filter(|id| !items.iter().any(|(k, i, _)| *k == kind && i == id))
            .collect();
        for id in gone {
            state.delete(kind, &id, now_ms);
        }
    }
    for (kind, id, value) in items {
        if state.get(kind, &id) != Some(&value) {
            // An item too large to send stays on this device.
            let _ = state.put(kind, &id, value, now_ms);
        }
    }
    state.expire_tombstones(now_ms, REMEMBER_DELETIONS_MS);
}

/// Makes the user's data match the merged state. Items never put into it stay as they are.
fn apply_state(private: &mut PrivateData) {
    fn read<T: DeserializeOwned>(state: &SyncState, kind: &str) -> Vec<T> {
        state.live(kind).filter_map(|r| serde_json::from_value(r.value.clone()).ok()).collect()
    }
    let state = &private.syncing.state;
    private.bookmarks.bookmarks = read(state, "bookmark");
    private.passwords.logins = read(state, "login");
    private.passkeys.passkeys = read(state, "passkey");
    private.aliases.records = read(state, "alias");
    private.projects = read(state, "project");
    private.highlights = read(state, "highlight");
}

/// Reads what the other devices left in the folder and leaves this device's own file there.
/// Returns their merged state, how many there were, and how many could not be read.
fn exchange_files(syncing: &Syncing) -> Result<(SyncState, usize, usize), String> {
    let pass = syncing.passphrase.expose();
    let mine = format!("{}.ossync", syncing.state.device);
    let mut merged = syncing.state.clone();
    let (mut devices, mut unread) = (0, 0);
    for entry in std::fs::read_dir(&syncing.folder).map_err(|e| e.to_string())?.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.extension().is_none_or(|e| e != "ossync") || name.to_string_lossy() == mine {
            continue;
        }
        let theirs = std::fs::read(&path).ok().and_then(|sealed| {
            SyncState::from_json(open_with_passphrase(&sealed, pass).ok()?.expose()).ok()
        });
        match theirs {
            Some(theirs) => {
                merged.merge(&theirs);
                devices += 1;
            }
            None => unread += 1,
        }
    }
    let plain = Zeroizing::new(serde_json::to_vec(&merged).map_err(|e| e.to_string())?);
    let sealed = seal_with_passphrase(&plain, pass).map_err(|e| e.to_string())?;
    write_whole(&syncing.folder.join(mine), &sealed).map_err(|e| e.to_string())?;
    Ok((merged, devices, unread))
}

/// Replaces a file in one step, so that a cloud drive never copies half of it.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let next = path.with_extension("new");
    std::fs::write(&next, bytes)?;
    std::fs::rename(next, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensearch_identity::bookmarks::Bookmark;

    fn device(folder: &Path) -> PrivateData {
        let mut private = PrivateData::default();
        private.syncing.folder = folder.to_path_buf();
        private.syncing.passphrase = Secret::new("a long passphrase");
        private
    }

    fn sync(private: &mut PrivateData, now_ms: u64) {
        note_changes(private, now_ms);
        let (theirs, _, unread) = exchange_files(&private.syncing).unwrap();
        assert_eq!(unread, 0);
        private.syncing.state.merge(&theirs);
        apply_state(private);
    }

    #[test]
    fn two_devices_end_up_with_the_same_things() {
        let folder = std::env::temp_dir().join(format!("os_sync_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (mut laptop, mut desktop) = (device(&folder), device(&folder));
        let page = |url: &str| Bookmark { url: url.to_string(), ..Bookmark::default() };
        let gone = laptop.bookmarks.add(page("https://a.example/")).unwrap();
        desktop.bookmarks.add(page("https://b.example/")).unwrap();
        laptop.projects.push(crate::private_data::Project { name: "Trip".into(), ..Default::default() });
        sync(&mut laptop, 1000);
        sync(&mut desktop, 2000);
        sync(&mut laptop, 3000);
        assert_eq!(laptop.bookmarks.bookmarks.len(), 2);
        assert_eq!(desktop.projects.len(), 1);

        laptop.bookmarks.remove(&gone);
        sync(&mut laptop, 4000);
        sync(&mut desktop, 5000);
        assert_eq!(desktop.bookmarks.bookmarks.len(), 1, "a deletion must reach the other device");
        assert_eq!(desktop.bookmarks.bookmarks[0].url, "https://b.example/");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn files_survive_the_trip_and_junk_does_not_crash() {
        assert_eq!(unpack_file(&pack_file("a b.txt", b"hello")), Some(("a b.txt".to_string(), &b"hello"[..])));
        assert_eq!(unpack_file(&[255, 255, 255, 255, 1]), None);
        assert_eq!(unpack_file(&[1]), None);
        assert!(is_local("192.168.1.4".parse().unwrap()) && !is_local("8.8.8.8".parse().unwrap()));
    }
}
