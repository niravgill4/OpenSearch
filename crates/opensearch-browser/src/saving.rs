//! The vault, and adding websites and folders to the library.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use opensearch_crawler::{collect_local_dir, AsyncCrawler, ContentDeduplicator, CrawlConfig};
use opensearch_index::DocumentInput;
use opensearch_net::FingerprintShield;
use opensearch_vault::{load_or_create_device_secret, Argon2Params, Vault};
use rand::RngCore;
use zeroize::Zeroizing;

use crate::app::{embedder, Job, OpenSearchApp};
use crate::library::Library;
use crate::private_data::{self, PrivateData, Snapshot};
use crate::search_page::count;
use crate::tabs::{self, Typed, HOME};

const MIN_PASSPHRASE: usize = 8;
/// Documents added at a time, so that searches never wait long for the library.
const BATCH: usize = 16;

impl OpenSearchApp {
    /// Opens the vault, or creates it if there is none.
    pub(crate) fn open_vault(&mut self, passphrase: String) {
        let passphrase = Zeroizing::new(passphrase);
        let tab = self.tab().id;
        if self.vault.is_some() || self.vault_busy {
            return;
        }
        let is_new = !self.paths.vault.exists();
        if is_new && passphrase.chars().count() < MIN_PASSPHRASE {
            self.tell(tab, format!("Use at least {MIN_PASSPHRASE} characters."));
            return;
        }
        let secret = self.device_secret.as_ref().map(|key| Zeroizing::new(*key.as_bytes()));
        if is_new && secret.is_none() {
            self.tell(tab, "The key that ties a vault to this computer could not be made, so no vault was created.");
            return;
        }
        self.vault_busy = true;
        self.tell(tab, if is_new { "Creating your vault…" } else { "Unlocking…" });
        let (path, epoch) = (self.paths.vault.clone(), self.vault_epoch);
        self.spawn_blocking(move || {
            let opened = open_or_create(&path, passphrase.as_bytes(), secret.as_deref(), is_new);
            Box::new(move |app| app.vault_opened(tab, epoch, is_new, opened))
        });
    }

    fn vault_opened(&mut self, tab: u64, epoch: u64, is_new: bool, opened: Result<Opened, String>) {
        // Everything was erased while this was running, so what it loaded must not come back.
        if epoch != self.vault_epoch {
            return;
        }
        self.vault_busy = false;
        match opened {
            Ok((vault, mut library, private)) => {
                let mut current = self.library.write().unwrap_or_else(PoisonError::into_inner);
                let had_more = !current.is_empty() || !self.private.is_empty();
                library.merge(std::mem::replace(&mut *current, Library::new(embedder())));
                *current = library;
                let saved = current.len();
                drop(current);
                let newer = std::mem::replace(&mut self.private, private);
                self.private.merge(newer);
                self.delete_lost_maps();
                self.filters.ads().read().unwrap().apply_settings(&self.private.ads);
                self.vault = Some(Arc::new(Mutex::new(vault)));
                self.vault_opened_at = Some(std::time::Instant::now());
                if had_more {
                    self.save_soon_after_opening();
                }
                self.redraw_own_pages();
                let what = if is_new { "Vault created" } else { "Vault unlocked" };
                self.tell(tab, format!("{what}. It holds {}.", count(saved, "page", "pages")));
            }
            Err(e) => self.tell(tab, e),
        }
    }

    fn save_soon_after_opening(&mut self) {
        self.changed();
        self.save_vault(false);
    }

    /// Writes the vault in the background, and says so if the user asked for it.
    pub(crate) fn save_vault(&mut self, asked: bool) {
        let tab = self.tab().id;
        let Some(vault) = self.vault.clone() else {
            // Without a vault there is nowhere to save. The change is saved once there is one.
            self.take_changed();
            return;
        };
        if self.vault_busy {
            return;
        }
        self.take_changed();
        self.vault_busy = true;
        let (library, private) = (Arc::clone(&self.library), self.private.clone());
        let epoch = self.vault_epoch;
        self.spawn_blocking(move || {
            let written = write(&vault, &library, &private);
            drop(vault);
            Box::new(move |app| {
                if epoch != app.vault_epoch {
                    return;
                }
                app.vault_busy = false;
                match written {
                    // Saying so redraws the page, which would clear a form being filled in.
                    Ok(_) if !asked => {}
                    Ok(saved) => app.tell(tab, format!("Saved {} to the vault.", count(saved, "page", "pages"))),
                    Err(e) => {
                        app.changed();
                        app.tell(tab, format!("The vault could not be saved: {e}"));
                    }
                }
            })
        });
    }

    /// Writes the vault before returning, for when the browser is closing.
    pub(crate) fn save_vault_now(&mut self) {
        if let (Some(vault), true) = (&self.vault, self.has_unsaved()) {
            if let Err(e) = write(vault, &self.library, &self.private) {
                eprintln!("The vault could not be saved: {e}");
            }
        }
    }

    /// Closes the vault and forgets what it held, keeping the file.
    pub(crate) fn lock_vault(&mut self) {
        self.save_vault_now();
        self.take_changed();
        self.empty_memory();
        self.open("opensearch://vault");
    }

    fn empty_memory(&mut self) {
        self.vault_epoch += 1;
        self.vault_busy = false;
        self.vault = None;
        self.take_changed();
        *self.library.write().unwrap_or_else(PoisonError::into_inner) = Library::new(embedder());
        self.private = PrivateData::default();
        self.filters.forget_hosts();
        self.filters.ads().read().unwrap().apply_settings(&self.private.ads);
        for tab in &mut self.tabs {
            tab.search = None;
            tab.help = None;
        }
        self.assistant = None;
        self.open_map = None;
        self.drop_ready_tab();
        self.redraw_own_pages();
    }

    /// Destroys the vault, its key, the library and all website data, then checks that they are
    /// gone. The vault cannot be read without the key even if a copy of the file survives.
    pub(crate) fn wipe_everything(&mut self) {
        if let Some(vault) = &self.vault {
            let _ = vault.lock().unwrap_or_else(PoisonError::into_inner).panic_wipe();
        }
        self.empty_memory();
        self.device_secret = None;
        let left_behind = self.forget_session();
        let route = self.default_route();
        self.tabs.clear();
        self.active = 0;
        self.add_first_tab(route, HOME);

        let mut unfinished: Vec<PathBuf> = Vec::new();
        for path in [&self.paths.device_key, &self.paths.vault, &with_new(&self.paths.vault), &self.paths.recovery()] {
            if destroy(path).is_err() {
                unfinished.push(path.clone());
            }
        }
        for file in std::fs::read_dir(self.paths.maps()).into_iter().flatten().flatten() {
            if destroy(&file.path()).is_err() {
                unfinished.push(file.path());
            }
        }
        unfinished.extend(left_behind);
        self.wipe_result = Some(unfinished);
        self.device_secret = load_or_create_device_secret(&self.paths.device_key).ok();
        self.open("opensearch://erased");
    }

    pub(crate) fn crawl(&mut self, typed: &str) {
        self.crawl_address = typed.trim().to_string();
        let tab = self.tab().id;
        let seed = match tabs::understand(typed) {
            Some(Typed::Address(url)) if tabs::is_web_url(&url) => url,
            _ => {
                self.tell(tab, "That is not a website address.");
                return;
            }
        };
        let client = match self.client(self.tab().route, &format!("crawl-{tab}")) {
            Ok(client) => client,
            Err(e) => {
                self.tell(tab, e);
                return;
            }
        };
        let crawler = AsyncCrawler::with_fetcher(
            client,
            CrawlConfig {
                max_pages: 15,
                max_depth: 1,
                default_delay: Duration::from_millis(150),
                request_timeout: Duration::from_secs(20),
                user_agent: FingerprintShield::STANDARD_USER_AGENT.to_string(),
                respect_robots: true,
                same_host: true,
            },
        );
        let host = tabs::host_of(&seed).unwrap_or_default();
        self.tell(tab, format!("Reading {host}…"));
        let (report, library, epoch) = (self.reporter(), Arc::clone(&self.library), self.vault_epoch);
        self.spawn(async move {
            let progress = |done: usize| {
                let words = format!("Reading {host}: {} so far…", count(done, "page", "pages"));
                report(Box::new(move |app: &mut OpenSearchApp| app.tell(tab, words)));
            };
            let pages = crawler.collect(&[&seed], &mut ContentDeduplicator::new(3), progress).await;
            let documents: Vec<DocumentInput> = pages.into_iter().map(|page| page.document).collect();
            let found = documents.len();
            let _ = tokio::task::spawn_blocking(move || add_in_batches(&library, documents)).await;
            Box::new(move |app: &mut OpenSearchApp| {
                let message = if found == 0 {
                    format!("Nothing could be read from {host}. It may be down, or it may not allow this.")
                } else {
                    format!("Added {} from {host}.", count(found, "page", "pages"))
                };
                app.documents_added(tab, epoch, message);
            }) as Job
        });
    }

    pub(crate) fn index_folder(&mut self, typed: &str) {
        self.folder = typed.trim().trim_matches('"').to_string();
        let (tab, folder) = (self.tab().id, PathBuf::from(&self.folder));
        if !folder.is_dir() {
            self.tell(tab, "There is no folder with that name.");
            return;
        }
        self.tell(tab, "Reading the folder…");
        let (library, epoch) = (Arc::clone(&self.library), self.vault_epoch);
        self.spawn_blocking(move || {
            let documents = collect_local_dir(&folder, &mut ContentDeduplicator::new(0), &read_document);
            let found = documents.len();
            add_in_batches(&library, documents);
            Box::new(move |app| {
                let message = if found == 0 {
                    "There was nothing in that folder that can be searched.".to_string()
                } else {
                    format!("Added {}.", count(found, "file", "files"))
                };
                app.documents_added(tab, epoch, message);
            })
        });
    }

    pub(crate) fn documents_added(&mut self, tab: u64, epoch: u64, message: String) {
        if epoch != self.vault_epoch {
            // Everything was erased or locked meanwhile, so these must go as well.
            *self.library.write().unwrap_or_else(PoisonError::into_inner) = Library::new(embedder());
            return;
        }
        self.changed();
        self.redraw_own_pages();
        self.tell(tab, message);
    }
}

type Opened = (Vault, Library, PrivateData);

fn open_or_create(
    path: &Path,
    passphrase: &[u8],
    secret: Option<&[u8; 32]>,
    is_new: bool,
) -> Result<Opened, String> {
    if is_new {
        let mut vault = Vault::create(path, passphrase, Argon2Params::production(), secret)
            .map_err(|e| format!("The vault could not be created: {e}"))?;
        let (library, private) = (Library::new(embedder()), PrivateData::default());
        Snapshot::take(&library, &private)?.write(&mut vault)?;
        return Ok((vault, library, private));
    }
    let mut vault = Vault::open(path, passphrase, secret).map_err(|_| {
        "The vault did not open. Check your passphrase. A vault copied from another computer only opens there."
            .to_string()
    })?;
    let (library, private) = private_data::read(&mut vault, embedder())
        .map_err(|e| format!("The vault opened, but it could not be read, so it was left as it is. {e}"))?;
    Ok((vault, library, private))
}

/// Returns how many documents were saved.
fn write(vault: &Mutex<Vault>, library: &RwLock<Library>, private: &PrivateData) -> Result<usize, String> {
    let mut vault = vault.lock().unwrap_or_else(PoisonError::into_inner);
    let (snapshot, saved) = {
        let library = library.read().unwrap_or_else(PoisonError::into_inner);
        (Snapshot::take(&library, private)?, library.len())
    };
    snapshot.write(&mut vault)?;
    Ok(saved)
}

pub(crate) fn add_in_batches(library: &RwLock<Library>, documents: Vec<DocumentInput>) {
    let mut documents = documents.into_iter();
    loop {
        let batch: Vec<DocumentInput> = documents.by_ref().take(BATCH).collect();
        if batch.is_empty() {
            return;
        }
        library.write().unwrap_or_else(PoisonError::into_inner).add_all(batch);
    }
}

/// The title and text of a PDF, Office file, book or picture. Files come from anywhere, so one
/// that upsets its reader is passed over like any other that cannot be read.
pub(crate) fn read_document(path: &Path) -> Option<(String, String)> {
    let read = std::panic::catch_unwind(|| opensearch_docs::files::extract_file(path));
    read.ok()?.ok().map(|file| (file.title, file.text))
}

fn with_new(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    PathBuf::from(name)
}

/// Overwrites the start of a file, which holds the keys, and deletes it. A drive may keep an
/// old copy of what was overwritten, so a file's secrecy must not rest on this alone.
fn destroy(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut noise = vec![0u8; 64 * 1024];
    rand::rngs::OsRng.fill_bytes(&mut noise);
    let length = std::fs::metadata(path)?.len().min(noise.len() as u64) as usize;
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    file.write_all(&noise[..length])?;
    file.sync_all()?;
    drop(file);
    std::fs::remove_file(path)?;
    if path.exists() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    Ok(())
}
