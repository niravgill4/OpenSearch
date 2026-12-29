//! Checking that the browser keeps its promises, and what it downloaded.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use opensearch_net::{HostFilter, IsolationPartition};

use crate::app::{Job, OpenSearchApp};
use crate::pages::checks;
use crate::tabs::Route;

/// The result of one check. `passed` is `None` when it could not be made.
pub struct Check {
    pub what: &'static str,
    pub passed: Option<bool>,
    pub detail: String,
}

pub struct Download {
    pub name: String,
    pub from: String,
    pub path: String,
    /// `None` while it is being worked out, or if the download failed.
    pub sha256: Option<String>,
    pub failed: bool,
}

impl OpenSearchApp {
    pub(super) fn checks_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "leak_check" => self.check_for_leaks(),
            "download_compare" => {
                let wanted: String = value.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase();
                let same = self.downloads.iter().find(|d| d.sha256.as_deref() == Some(&wanted));
                let words = match same {
                    Some(download) => format!("{} matches. It is the file the publisher meant.", download.name),
                    None if wanted.len() != 64 => "That is not a SHA-256 checksum. It has 64 letters and digits.".to_string(),
                    None => "No download matches that. Delete the file, and do not open it.".to_string(),
                };
                self.tell(self.tab().id, words);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn checks_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        match name {
            "leaks" => Some(checks::leaks(&self.leaks, notice)),
            "downloads" => Some(checks::downloads(&self.downloads, notice)),
            _ => None,
        }
    }

    /// Notes a finished download and works out its checksum.
    pub(crate) fn downloaded(&mut self, from: String, path: Option<std::path::PathBuf>, success: bool) {
        let path = path.unwrap_or_default();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.status = if success { format!("Downloaded {name}") } else { format!("{name} could not be downloaded.") };
        let shown = path.display().to_string();
        self.downloads.insert(0, Download { name, from, path: shown.clone(), sha256: None, failed: !success });
        self.redraw_own_pages();
        if !success {
            return;
        }
        self.spawn_blocking(move || {
            let sum = sha256(&path);
            Box::new(move |app| {
                if let Some(download) = app.downloads.iter_mut().find(|d| d.path == shown) {
                    download.failed = sum.is_none();
                    download.sha256 = sum;
                }
                app.redraw_own_pages();
            })
        });
    }

    fn check_for_leaks(&mut self) {
        let tab = self.tab().id;
        self.leaks.clear();
        self.leaks.push(Check {
            what: "Known trackers are refused",
            passed: Some(self.filters.blocks("doubleclick.net").is_some()),
            detail: "Tried doubleclick.net.".to_string(),
        });
        self.leaks.extend(webview_connections());
        self.tell(tab, "Checking. Tor can take a minute…");
        let direct = self.client(Route::Direct, "leaks");
        let tor = self.client(Route::Tor, "leaks");
        self.spawn(async move {
            let get = |client: Result<opensearch_net::ShieldedClient, String>, url: String| async move {
                let page = client?.fetch_shielded(&url, &IsolationPartition::new(&url, "leaks")).await;
                page.map(|page| page.body).map_err(|_| "It did not answer.".to_string())
            };
            let (mine, over_tor, inside) = tokio::join!(
                get(direct.clone(), "https://1.1.1.1/cdn-cgi/trace".to_string()),
                get(tor, "https://check.torproject.org/api/ip".to_string()),
                reaches_this_computer(direct),
            );
            let mine = mine.map(|text| address_in_trace(&text));
            let checks = [check_tor(&mine, over_tor), inside];
            Box::new(move |app: &mut OpenSearchApp| {
                app.leaks.push(Check {
                    what: "Websites see this address in ordinary tabs",
                    passed: None,
                    detail: match mine {
                        Ok(address) if !address.is_empty() => format!("{address}. This is your real address, unless a VPN is on."),
                        _ => "It could not be found out.".to_string(),
                    },
                });
                app.leaks.extend(checks);
                app.tell(tab, "Finished.");
            }) as Job
        });
    }
}

fn check_tor(mine: &Result<String, String>, answer: Result<String, String>) -> Check {
    let what = "Tor tabs hide your address";
    let answer = answer.and_then(|body| {
        serde_json::from_str::<serde_json::Value>(&body).map_err(|_| "The answer could not be read.".to_string())
    });
    match answer {
        Ok(answer) => {
            let address = answer["IP"].as_str().unwrap_or_default().to_string();
            let hidden = answer["IsTor"].as_bool().unwrap_or_default() && mine.as_ref().ok() != Some(&address);
            let detail = if hidden { format!("The Tor Project saw {address}, which is not yours.") } else { format!("The Tor Project saw {address}, which is not a Tor address.") };
            Check { what, passed: Some(hidden), detail }
        }
        Err(e) => Check { what, passed: None, detail: format!("Tor could not be tried. {e}") },
    }
}

fn address_in_trace(text: &str) -> String {
    text.lines().find_map(|line| line.strip_prefix("ip=")).unwrap_or_default().to_string()
}

/// Whether a web page could reach programs on this computer: listens, and tries.
async fn reaches_this_computer(client: Result<opensearch_net::ShieldedClient, String>) -> Check {
    let what = "Websites cannot reach programs on this computer";
    let unknown = |detail: &str| Check { what, passed: None, detail: detail.to_string() };
    let (Ok(client), Ok(listener)) = (client, tokio::net::TcpListener::bind("127.0.0.1:0").await) else {
        return unknown("It could not be tried.");
    };
    let Ok(address) = listener.local_addr() else {
        return unknown("It could not be tried.");
    };
    let reached = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&reached);
    let listening = tokio::spawn(async move {
        if listener.accept().await.is_ok() {
            seen.store(true, Ordering::Relaxed);
        }
    });
    let url = format!("http://{address}/");
    let _ = tokio::time::timeout(Duration::from_secs(5), client.fetch_shielded(&url, &IsolationPartition::new(&url, "leaks"))).await;
    listening.abort();
    let reached = reached.load(Ordering::Relaxed);
    Check { what, passed: Some(!reached), detail: "Tried to open a connection from a page to this computer.".to_string() }
}

/// Whether the processes that show websites are connected to anything but this browser's proxy.
#[cfg(windows)]
fn webview_connections() -> Option<Check> {
    let outside = crate::windows_connections::outside_connections()?;
    Some(Check {
        what: "Websites have no connection of their own",
        passed: Some(outside.is_empty()),
        detail: if outside.is_empty() {
            "Every connection of the processes that show websites goes to OpenSearch’s own proxy.".to_string()
        } else {
            format!("Connected past the proxy to {}.", outside.join(", "))
        },
    })
}

#[cfg(not(windows))]
fn webview_connections() -> Option<Check> {
    None
}

fn sha256(path: &std::path::Path) -> Option<String> {
    use sha2::Digest;
    let mut hash = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(path).ok()?, &mut hash).ok()?;
    Some(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tor_passes_only_with_another_address_that_tor_confirms() {
        let mine = Ok("203.0.113.9".to_string());
        let says = |tor: bool, ip: &str| Ok(format!(r#"{{"IsTor":{tor},"IP":"{ip}"}}"#));
        assert_eq!(check_tor(&mine, says(true, "198.51.100.1")).passed, Some(true));
        assert_eq!(check_tor(&mine, says(false, "198.51.100.1")).passed, Some(false));
        assert_eq!(check_tor(&mine, says(true, "203.0.113.9")).passed, Some(false));
        assert_eq!(check_tor(&mine, Err("x".into())).passed, None);
        assert_eq!(address_in_trace("h=1.1.1.1\nip=203.0.113.9\nts=1"), "203.0.113.9");
    }

    #[test]
    fn checksums_are_the_usual_ones() {
        let path = std::env::temp_dir().join(format!("os_sum_{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(sha256(&path).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_file(path).unwrap();
    }
}
