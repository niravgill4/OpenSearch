//! Where the browser keeps its files.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The files of one installation.
#[derive(Debug, Clone)]
pub struct Paths {
    pub vault: PathBuf,
    pub device_key: PathBuf,
    pub settings: PathBuf,
    pub onboarded: PathBuf,
    pub personas: PathBuf,
    pub filters: PathBuf,
    /// The persona this installation belongs to. Empty for the main one.
    pub persona: String,
}

const VAULT: &str = "opensearch.osvault";
const DEVICE_KEY: &str = "opensearch.device.key";
const ONBOARDED: &str = ".opensearch.onboarded";

impl Paths {
    pub fn in_folder(folder: &Path) -> Self {
        Self {
            vault: folder.join(VAULT),
            device_key: folder.join(DEVICE_KEY),
            settings: folder.join("settings.json"),
            onboarded: folder.join(ONBOARDED),
            personas: folder.join("personas"),
            filters: folder.join("filters"),
            persona: std::env::var("OPENSEARCH_PERSONA").unwrap_or_default(),
        }
    }

    /// The recovery kit, which lies beside the vault so that both are copied together.
    pub fn recovery(&self) -> PathBuf {
        self.vault.with_file_name("opensearch.recovery")
    }

    /// The signed list of a mix network's relays.
    pub fn relays(&self) -> PathBuf {
        self.settings.with_file_name("relays.json")
    }

    /// Encrypted maps, whose names and keys are in the vault.
    pub fn maps(&self) -> PathBuf {
        self.settings.with_file_name("maps")
    }

    pub fn addons(&self) -> PathBuf {
        self.settings.with_file_name("addons")
    }

    /// The user's own data folder. `OPENSEARCH_DATA` overrides it, for a portable copy or a test.
    ///
    /// Earlier versions used whatever folder the program was started from, so a vault there is
    /// moved over. If that fails it is used where it is.
    pub fn locate() -> Self {
        if let Some(folder) = std::env::var_os("OPENSEARCH_DATA") {
            let folder = PathBuf::from(folder);
            let _ = std::fs::create_dir_all(&folder);
            return Self::in_folder(&folder);
        }
        let started_from = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let Some(folder) = user_data_folder() else {
            return Self::in_folder(&started_from);
        };
        if std::fs::create_dir_all(&folder).is_err() || !adopt(&started_from, &folder) {
            return Self::in_folder(&started_from);
        }
        Self::in_folder(&folder)
    }
}

fn user_data_folder() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".local/share")
    };
    Some(base.join("OpenSearch"))
}

/// Moves an older version's files from `old` into `new`. Returns `false` if `old` must be used.
fn adopt(old: &Path, new: &Path) -> bool {
    let (from, to) = (Paths::in_folder(old), Paths::in_folder(new));
    if to.vault.exists() || !from.vault.exists() || from.vault == to.vault {
        return true;
    }
    // The vault cannot be opened without its device key, so either both move or neither does.
    if from.device_key.exists() && std::fs::copy(&from.device_key, &to.device_key).is_err() {
        return false;
    }
    if std::fs::copy(&from.vault, &to.vault).is_err() {
        let _ = std::fs::remove_file(&to.vault);
        let _ = std::fs::remove_file(&to.device_key);
        return false;
    }
    let _ = std::fs::copy(&from.onboarded, &to.onboarded);
    for moved in [&from.vault, &from.device_key, &from.onboarded] {
        let _ = std::fs::remove_file(moved);
    }
    true
}

/// The user's downloads folder, or their home folder if they have none.
pub fn downloads_folder() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let home = home.map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    Some(home.join("Downloads")).filter(|f| f.is_dir()).unwrap_or(home)
}

/// Writes a new file in the user's downloads folder, never over one that is there.
pub fn save_new(name: &str, contents: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let folder = downloads_folder();
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, "txt"));
    for number in 1..1000 {
        let number = if number == 1 { String::new() } else { format!(" ({number})") };
        let path = folder.join(format!("{stem}{number}.{ending}"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(contents)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

const SESSION_PREFIX: &str = "opensearch_session_";

/// A folder for this run's website data, which is deleted at exit.
pub fn new_session_folder() -> PathBuf {
    remove_abandoned_sessions();
    static STARTED: AtomicU32 = AtomicU32::new(0);
    let run = STARTED.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("{SESSION_PREFIX}{}_{run}", std::process::id()));
    let _ = std::fs::create_dir_all(&folder);
    folder
}

/// Deletes website data left by runs that crashed, but not that of a copy still running.
fn remove_abandoned_sessions() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(SESSION_PREFIX)?.split('_').next()?.parse::<u32>().ok());
        if pid.is_some_and(|pid| !process_is_running(pid)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(windows)]
fn process_is_running(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
    };
    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let running = WaitForSingleObject(handle, 0) == WAIT_TIMEOUT;
        CloseHandle(handle);
        running
    }
}

#[cfg(not(windows))]
fn process_is_running(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_vault_moves_with_its_key_and_never_replaces_a_newer_one() {
        let base = std::env::temp_dir().join(format!("os_paths_{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join(VAULT), b"vault").unwrap();
        std::fs::write(old.join(DEVICE_KEY), b"key").unwrap();
        assert!(adopt(&old, &new));
        assert_eq!(std::fs::read(new.join(VAULT)).unwrap(), b"vault");
        assert_eq!(std::fs::read(new.join(DEVICE_KEY)).unwrap(), b"key");
        assert!(!old.join(VAULT).exists());

        std::fs::write(old.join(VAULT), b"other").unwrap();
        assert!(adopt(&old, &new));
        assert_eq!(std::fs::read(new.join(VAULT)).unwrap(), b"vault");
        assert_eq!(std::fs::read(old.join(VAULT)).unwrap(), b"other");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
